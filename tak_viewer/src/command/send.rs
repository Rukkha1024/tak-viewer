//! Send one view request or an ordered JSON list to an open window.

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
    rows.into_iter()
        .enumerate()
        .map(|(i, request)| {
            let error = |message| format!("{}번째 요청을 확인해 주세요. {message}", i + 1);
            if request.deadline_ms.is_some() {
                return Err(error("deadline_ms는 보낼 때 자동으로 정해요.".into()));
            }
            request.validate().map_err(error)?;
            Ok(request)
        })
        .collect()
}

fn number<T: std::str::FromStr>(flag: &str, text: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("{flag} 뒤에 쓴 숫자를 확인해 주세요. {text}"))
}

fn parse(args: &[String]) -> Result<(u32, Vec<Request>), String> {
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
            "--frame" if request.frame.is_none() => request.frame = Some(number(flag, value()?)?),
            "--select" if request.select.is_none() => {
                request.select = Some(next_value(&mut args, flag, ValuePolicy::AllowEmpty)?.into());
            }
            "--range" if request.range.is_none() => {
                request.range = Some([number(flag, value()?)?, number(flag, value()?)?]);
            }
            "--clear-range" if !request.clear_range => request.clear_range = true,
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
    if state && !request.is_state() {
        return Err("--state와 화면 변경을 함께 요청할 수 없어요.".into());
    }
    request.validate()?;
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
    let results = match send(pid, requests) {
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
                Ok(state) if state["state_omitted"] == true => json!({"id":id,"ok":true,"state_omitted":true}),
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

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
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
