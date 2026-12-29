//! Send one action or an ordered JSON list to an open window.

pub const PICTURE: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--picture", ..OUTPUT_PATH
};
pub const PICTURE_VIEW: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--picture-view", ..OUTPUT_PATH
};
pub const EXPORT: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--export-c3d", optional: false, replace: false,
};
pub const BATCH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--export-c3d-batch", optional: false, replace: false,
};
pub const OUTPUT_PATH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--save-as", optional: false, replace: false,
};

use crate::platform::control::{self, Request};
use crate::storage::workspace;
use serde_json::{json, Value};
use std::io::Read;
use tak_core::cli_args::{next_value, ValuePolicy};
use tak_core::cli_json::PRODUCER;

fn batch(text: &str) -> Result<Vec<Request>, String> {
    // Deserialize each struct directly. An intermediate Value would collapse duplicate keys.
    struct Requests;
    impl<'de> serde::de::Visitor<'de> for Requests {
        type Value = Vec<Request>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("요청 목록")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            loop {
                let row = seq.next_element::<Request>().map_err(|e| -> A::Error {
                    serde::de::Error::custom(format!("{}번째 요청을 확인해 주세요. {e}", rows.len() + 1))
                })?;
                let Some(row) = row else { return Ok(rows) };
                rows.push(row);
                if rows.len() > 128 {
                    return Err(serde::de::Error::custom("요청은 한 번에 128개까지 보낼 수 있어요."));
                }
            }
        }
    }
    let mut input = serde_json::Deserializer::from_str(text.trim_start_matches('\u{feff}'));
    let rows = serde::Deserializer::deserialize_seq(&mut input, Requests)
        .and_then(|rows| input.end().map(|_| rows))
        .map_err(|e| format!("요청 목록 JSON을 읽을 수 없어요. {e}"))?;
    if !(1..=128).contains(&rows.len()) {
        return Err(format!(
            "요청은 한 번에 1~128개까지 보낼 수 있어요. 받은 개수는 {}개예요.",
            rows.len()
        ));
    }
    let count = rows.len();
    rows.into_iter()
        .enumerate()
        .map(|(i, mut request)| {
            let error = |message| format!("{}번째 요청을 확인해 주세요. {message}", i + 1);
            if request.deadline_ms.is_some() {
                return Err(error("deadline_ms는 보낼 때 자동으로 정해요.".into()));
            }
            request.validate().map_err(error)?;
            if request.list_settings && count != 1 {
                return Err(error("설정 목록은 다른 요청과 함께 보낼 수 없어요.".into()));
            }
            if request.exit && i + 1 != count {
                return Err(error("창 닫기는 마지막에만 쓸 수 있어요.".into()));
            }
            resolve_live_paths(&mut request).map_err(error)?;
            Ok(request)
        })
        .collect()
}

fn resolve_live_paths(request: &mut Request) -> Result<(), String> {
    if let Some(path) = request.picture.as_mut().or(request.picture_view.as_mut()) {
        let local = workspace::literal_path(&path.to_string_lossy());
        *path = std::env::current_dir().map_err(|e| e.to_string())?.join(local);
    }
    let batch = request.export_c3d_batch.is_some();
    if let Some(args) = request.export_c3d.as_mut().or(request.export_c3d_batch.as_mut()) {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        for i in tak_core::c3d::command::path_indices(args, batch)? {
            let path = cwd.join(workspace::literal_path(&args[i]));
            args[i] = path.into_os_string().into_string().map_err(|_| "경로를 읽을 수 없어요.")?;
        }
    }
    if let Some(path) = request.set.as_deref().and_then(|s| s.strip_prefix("static=")) {
        if path != "auto" {
            let local = workspace::literal_path(path);
            if !local.is_file() {
                return Err(format!("정적 촬영 파일을 찾을 수 없어요. {path}"));
            }
            let absolute = std::env::current_dir().map_err(|e| e.to_string())?.join(local);
            request.set = Some(format!("static={}", absolute.to_str().ok_or("파일 경로를 읽을 수 없어요.")?));
        }
    }
    if let Some(path) = &mut request.open {
        let local = workspace::literal_path(&path.to_string_lossy());
        if !local.is_file() {
            return Err(format!("열 파일을 찾을 수 없어요. {}", path.display()));
        }
        *path = std::env::current_dir().map_err(|e| e.to_string())?.join(local);
    }
    if let Some(path) = &mut request.save_as {
        let local = workspace::literal_path(path);
        *path = std::env::current_dir().map_err(|e| e.to_string())?.join(local)
            .into_os_string().into_string().map_err(|_| "저장 경로를 읽을 수 없어요.")?;
    }
    Ok(())
}

fn number<T: std::str::FromStr>(flag: &str, text: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("{flag} 뒤에 쓴 숫자를 확인해 주세요. {text}"))
}

pub(super) fn parse(args: &[String]) -> Result<(u32, Vec<Request>), String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let pid = number::<u32>("--send", next_value(&mut args, "--send", ValuePolicy::NonEmpty)?)?;
    if pid == 0 {
        return Err("뷰어 PID는 0보다 커야 해요.".into());
    }
    if args.peek() == Some(&"--from") {
        args.next();
        let path = next_value(&mut args, "--from", ValuePolicy::NonEmpty)?;
        if let Some(extra) = args.next() {
            return Err(format!("--from 뒤에는 파일 하나만 써 주세요. {extra}"));
        }
        let mut text = String::new();
        const LIMIT: u64 = 1024 * 1024;
        let size = std::fs::File::open(workspace::resolve_path(path))
            .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut text))
            .map_err(|e| format!("요청 파일을 읽을 수 없어요. {path} {e}"))?;
        if size as u64 > LIMIT {
            return Err(format!("요청 파일 크기가 1 MiB를 넘어요. {path}"));
        }
        return Ok((pid, batch(&text)?));
    }
    let mut request = Request::default();
    let mut state = false;
    while let Some(flag) = args.next() {
        let mut value = || next_value(&mut args, flag, ValuePolicy::NonEmpty);
        match flag {
            "--state" if !state => state = true,
            key if key == EXPORT.flag || key == BATCH.flag => {
                let mut options = Vec::new();
                for arg in args.by_ref() {
                    if arg == "--dry-run" {
                        if request.dry_run { return Err("--dry-run은 한 번만 써 주세요.".into()); }
                        request.dry_run = true;
                    } else { options.push(arg.to_owned()); }
                }
                if flag == EXPORT.flag { request.export_c3d = Some(options); }
                else { request.export_c3d_batch = Some(options); }
            }
            "--open" if request.open.is_none() => request.open = Some(value()?.into()),
            "--next" if !request.next => request.next = true,
            "--previous" if !request.previous => request.previous = true,
            "--close" if !request.close => request.close = true,
            "--exit" if !request.exit => request.exit = true,
            "--discard" if request.discard.is_none() => {
                request.discard = Some(args.next_if(|s| !s.starts_with("--")).unwrap_or("").into());
            }
            "--undo" if !request.undo => request.undo = true,
            "--redo" if !request.redo => request.redo = true,
            "--start-recording" if request.record.is_none() => request.record = Some(true),
            "--stop-recording" if request.record.is_none() => request.record = Some(false),
            "--restore-recording" if request.restore_recording.is_none() => {
                let n = value()?;
                request.restore_recording = Some(n.parse().map_err(|_| format!("녹화 번호를 확인해 주세요. {n}"))?);
            }
            "--save" if !request.save => request.save = true,
            key if key == PICTURE.flag && request.picture.is_none() => request.picture = Some(value()?.into()),
            key if key == PICTURE_VIEW.flag && request.picture_view.is_none() => request.picture_view = Some(value()?.into()),
            key if key == OUTPUT_PATH.flag && request.save_as.is_none() => request.save_as = Some(value()?.into()),
            "--dry-run" if !request.dry_run => request.dry_run = true,
            "--edit" if request.edit.is_none() => {
                let path = value()?;
                let mut rows = String::new();
                let size = std::fs::File::open(workspace::literal_path(path))
                    .and_then(|file| file.take(1048577).read_to_string(&mut rows))
                    .map_err(|e| format!("편집 목록을 읽을 수 없어요. {path} {e}"))?;
                if size > 1048576 {
                    return Err(format!("편집 목록 크기가 1 MiB를 넘어요. {path}"));
                }
                request.edit = Some(serde_json::from_str(rows.trim_start_matches('\u{feff}'))
                    .map_err(|e| format!("편집 목록을 확인해 주세요. {path} {e}"))?);
            }
            "--frame" if request.frame.is_none() => request.frame = Some(number(flag, value()?)?),
            "--select" if request.select.is_none() => {
                request.select = Some(next_value(&mut args, flag, ValuePolicy::AllowEmpty)?.into());
            }
            "--range" if request.range.is_none() => {
                request.range = Some([number(flag, value()?)?, number(flag, value()?)?]);
            }
            "--clear-range" if !request.clear_range => request.clear_range = true,
            "--set" if request.set.is_none() => request.set = Some(value()?.into()),
            "--list-settings" if !request.list_settings => request.list_settings = true,
            "--tab" if request.tab.is_none() && request.tab_id.is_none() => {
                let tab = value()?;
                if let Some(id) = tab.strip_prefix("id:") {
                    request.tab_id = Some(number(flag, id)?);
                } else {
                    request.tab = Some(number(flag, tab)?);
                }
            }
            "--id" | "--lookup" if request.id.is_none() => {
                request.id = Some(value()?.into());
                request.lookup = flag == "--lookup";
            }
            "--if-target" if request.if_target.is_none() => request.if_target = Some(number(flag, value()?)?),
            "--if-file" if request.if_file.is_none() => request.if_file = Some(number(flag, value()?)?),
            "--view" if request.view.is_none() => request.view = Some(number(flag, value()?)?),
            "--if-tab" if request.if_tab.is_none() => request.if_tab = Some(number(flag, value()?)?),
            "--if-window" if request.if_window.is_none() => request.if_window = Some(value()?.into()),
            _ => return Err(format!("알 수 없거나 반복된 옵션이에요. {flag}")),
        }
    }
    if state && (!request.is_state() || request.list_settings) {
        return Err("--state와 화면 변경을 함께 요청할 수 없어요.".into());
    }
    request.validate()?;
    resolve_live_paths(&mut request)?;
    Ok((pid, vec![request]))
}

fn report(
    args: &[String],
    send: impl FnOnce(u32, Vec<Request>) -> Result<Vec<Result<Value, String>>, String>,
) -> (i32, Value) {
    let mut output = json!({"producer": PRODUCER, "schema": 1});
    let (pid, mut requests) = match parse(args) {
        Ok(parsed) => parsed,
        Err(error) => {
            output["error"] = Value::String(error);
            return (2, output);
        }
    };
    output["pid"] = json!(pid);
    for request in &mut requests {
        request.prepare();
    }
    let ids: Vec<_> = requests.iter().map(|r| r.id.clone()).collect();
    output["ids"] = json!(ids);
    let reply = if requests.len() == 1 && requests[0].list_settings {
        Ok(vec![Ok(crate::app::layout::control_catalog())])
    } else {
        send(pid, requests)
    };
    let results = match reply {
        Ok(results) => results,
        Err(error) => {
            output["error"] = Value::String(error);
            return (1, output);
        }
    };
    let code = i32::from(results.iter().any(Result::is_err));
    output["results"] = Value::Array(
        results
            .into_iter()
            .zip(ids)
            .map(|(row, id)| match row {
                Ok(state) if state["state_omitted"] == true && state.get("job").is_none() =>
                    json!({"id":id,"ok":true,"state_omitted":true}),
                Ok(state) => json!({"id":id,"ok": true, "state": state}),
                Err(error) => json!({"id":id,"ok": false, "error": error}),
            })
            .collect(),
    );
    (code, output)
}

pub fn run(args: &[String]) -> i32 {
    let (code, output) = report(args, control::send);
    println!("{output}");
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_picture_options() {
        for flag in ["--picture", "--picture-view"] {
            let (_, rows) = parse(&args(&format!("5 --id x {flag} fresh.png"))).unwrap();
            assert!(!rows[0].is_state());
            for bad in ["a.tak", "a.TAKM", "a.png --save", "a.png --picture-view b.png"] {
                assert!(parse(&args(&format!("5 {flag} {bad}"))).is_err());
            }
        }
    }

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn live_export_resolves_only_paths_and_rejects_mixed_actions() {
        let (_, rows) = parse(&args("5 --id test --export-c3d-batch out --frames 1:2 a.takm --units cm b.takm --dry-run")).unwrap();
        let options = rows[0].export_c3d_batch.as_ref().unwrap();
        for i in [0, 3, 6] { assert!(std::path::Path::new(&options[i]).is_absolute()); }
        assert_eq!((&options[2][..], &options[5][..]), ("1:2", "cm"));
        assert!(rows[0].dry_run);
        assert!(parse(&args("5 --save --export-c3d out.c3d a.takm")).is_err());
        assert!(parse(&args("5 --export-c3d out.c3d --unknown a.takm")).is_err());
    }

    #[test]
    fn recording_commands_are_exclusive() {
        for (flag, on) in [("--start-recording", true), ("--stop-recording", false)] {
            let (_, rows) = parse(&args(&format!("7 {flag}"))).unwrap();
            assert_eq!(rows[0].record, Some(on));
            assert!(!rows[0].is_state());
        }
        assert_eq!(parse(&args("7 --restore-recording 2")).unwrap().1[0].restore_recording, Some(2));
        for line in ["7 --restore-recording 0", "7 --restore-recording 1 --undo",
                     "7 --start-recording --stop-recording", "7 --state --stop-recording"] {
            assert!(parse(&args(line)).is_err());
        }
    }

    #[test]
    fn d9_catalogue_never_contacts_a_window() {
        let (code, receipt) = report(&args("4294967295 --list-settings"), |_, _| {
            panic!("local catalogue tried to connect")
        });
        assert_eq!(code, 0);
        let state = &receipt["results"][0]["state"];
        assert!(state["values"]["speed"].is_string());
        assert!(state.get("window").is_none());
        assert_eq!(report(&args("1 --list-settings --if-tab 7"), |_, _| unreachable!()).0, 2);
        assert!(batch(r#"[{"list_settings":true},{"frame":2}]"#).is_err());
    }

    #[test]
    fn live_switches_use_one_guarded_row() {
        let (_, rows) = parse(&args("7 --set speed=2 --if-file 9")).unwrap();
        assert_eq!(rows[0].set.as_deref(), Some("speed=2"));
        assert_eq!(rows[0].kind(), control::Kind::View);
        assert_eq!(rows[0].if_file, Some(9));
        assert!(parse(&args("7 --list-settings")).unwrap().1[0].is_state());
        for line in ["7 --set names=on --set grid=off", "7 --state --set tab=new",
            "7 --list-settings --set names=off", "7 --set grid=off --discard X",
            "7 --set tab=close --view 2", "7 --set speed=2 --exit"] {
            assert!(parse(&args(line)).is_err(), "{line}");
        }
    }

    #[test]
    fn live_static_auto_is_a_keyword_and_other_names_are_paths() {
        let (_, rows) = parse(&args("7 --set static=auto")).unwrap();
        assert_eq!(rows[0].set.as_deref(), Some("static=auto"));
        assert_eq!(batch(r#"[{"set":"static=auto"}]"#).unwrap()[0].set.as_deref(), Some("static=auto"));
        let missing = parse(&args("7 --set static=./auto"));
        assert!(missing.is_err() || missing.unwrap().1[0].set.as_deref() != Some("static=auto"));
        let dir = tak_core::test_support::TempDir::new("send_static_auto");
        let file = dir.join("auto");
        std::fs::write(&file, b"").unwrap();
        let argv = vec!["7".to_owned(), "--set".to_owned(), format!("static={}", file.display())];
        let (_, rows) = parse(&argv).unwrap();
        let expected = format!("static={}", file.display());
        assert_eq!(rows[0].set.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn d7b_discard_token_round_trip_and_bare_refusal_input() {
        let (_, rows) = parse(&args("7 --close --discard abc --if-file 3")).unwrap();
        assert_eq!(rows[0].discard.as_deref(), Some("abc"));
        let from_json = batch(r#"[{"close":true,"discard":"abc","if_file":3}]"#).unwrap();
        assert_eq!(rows[0].discard, from_json[0].discard);
        for line in ["7 --close --discard", "7 --discard --close"] {
            assert_eq!(parse(&args(line)).unwrap().1[0].discard.as_deref(), Some(""));
        }
        assert_eq!(batch(r#"[{"close":true,"discard":true}]"#).unwrap()[0].discard.as_deref(), Some(""));
    }

    #[test]
    fn single_request_and_receipt() {
        let input = args("17 --if-window abc --if-tab 8 --tab 1 --view 2 --frame -2 --range -3 4 --select A,B");
        let (code, receipt) = report(&input, |pid, rows| {
            assert_eq!(pid, 17);
            assert_eq!(rows.len(), 1);
            let r = &rows[0];
            assert_eq!(r.if_window.as_deref(), Some("abc"));
            assert_eq!((r.if_tab, r.tab, r.view), (Some(8), Some(1), Some(2)));
            assert_eq!(r.range, Some([-3, 4]));
            assert_eq!(r.frame, Some(-2));
            assert_eq!(r.select.as_deref(), Some("A,B"));
            Ok(vec![Ok(json!({"frame": -2}))])
        });
        assert_eq!(code, 0);
        assert_eq!(receipt["schema"], 1);
        assert_eq!(receipt["producer"]["name"], "tak_viewer");
        assert_eq!(receipt["results"][0]["state"]["frame"], -2);
    }

    #[test]
    fn invalid_options_never_send() {
        for line in [
            "",
            "0",
            "7 --other",
            "7 --frame 1 --frame 2",
            "7 --range 2",
            "7 --select A,",
            "7 --range 1 2 --clear-range",
            "7 --tab 0",
            "7 --state --view 1",
            "7 --save --undo",
            "7 --save --view 1",
            "7 --next --previous",
            "7 --state --exit",
            "7 --discard",
            "7 --close --dry-run",
            "7 --lookup x --save",
            "7 --from a --frame 5",
        ] {
            let (code, receipt) = report(&args(line), |_, _| panic!("{line}"));
            assert_eq!(code, 2);
            assert!(receipt["error"].is_string());
        }
    }

    #[test]
    fn batch_reports_row_before_dispatch() {
        let rows = batch(r#"[{},{"clear_range":true},{"select":""}]"#).unwrap();
        assert!(rows[0].is_state());
        assert!(!rows[1].is_state());
        assert!(!rows[2].is_state());
        assert!(batch("[]").is_err());
        for text in [
            r#"[{},{"typo":5}]"#,
            r#"[{},{"frame":1,"frame":2}]"#,
            r#"[{},{"id":"x","id":"y"}]"#,
            r#"[{},{"kind":"read","frame":2}]"#,
            r#"[{},{"kind":"edit"}]"#,
            r#"[{},{"edit":null}]"#,
            r#"[{},{"edit":{}}]"#,
            r#"[{},{"kind":"view","close":true}]"#,
            r#"[{},{"exit":true},{}]"#,
            r#"[{},{"save":true,"save_as":"copy.takm"}]"#,
            r#"[{},{"deadline_ms":99}]"#,
            r#"[{},{"range":[1,2],"clear_range":true}]"#,
            "[{},[]]",
        ] {
            assert!(batch(text).unwrap_err().contains("2번째"));
        }
    }

    #[test]
    fn ids_guards_and_omitted_state_survive_transport() {
        let (code, result) = report(&args("17 --id xyz --tab id:8 --if-target 8 --if-file 3"), |_, rows| {
            let r = &rows[0];
            assert_eq!((r.tab_id, r.if_target, r.if_file), (Some(8), Some(8), Some(3)));
            assert_eq!(r.kind, Some(control::Kind::View));
            assert!(r.deadline_ms.is_some());
            Ok(vec![Ok(json!({"state_omitted":true}))])
        });
        assert_eq!(code, 0);
        assert_eq!(result["results"][0], json!({"id":"xyz","ok":true,"state_omitted":true}));
        assert!(parse(&args("17 --lookup xyz --frame 3")).is_err());
        assert!(parse(&args("17 --lookup xyz")).unwrap().1[0].lookup);
        let (_, lost) = report(&args("17 --frame 3"), |_, _| Err("lost".into()));
        assert!(lost["ids"][0].is_string());
    }

    #[test]
    fn failure_receipts_have_nonzero_exit() {
        let (code, receipt) = report(&args("12"), |_, _| Err("closed".into()));
        assert_eq!(code, 1);
        assert_eq!(receipt["error"], "closed");
        let (code, receipt) = report(&args("12 --state"), |_, rows| {
            assert!(rows[0].is_state());
            Ok(vec![Err("refused".into())])
        });
        assert_eq!(code, 1);
        assert_eq!(receipt["results"][0]["error"], "refused");
    }
}
