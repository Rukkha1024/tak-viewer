//! Windowless player. Apply one ordered list to private state, then commit once.
use super::{Recording, Studio, replay::Request, saves};
use crate::model::action_studio::SPEEDS;
use serde_json::{Value, json, value::RawValue};
use std::{collections::BTreeMap, path::{Path, PathBuf}};
use tak_core::cli_json::PRODUCER;

fn apply(s: &mut Studio, input: &[u8]) -> Result<(), String> {
    use Request::*;
    struct Rows;
    impl<'de> serde::de::Visitor<'de> for Rows {
        type Value = Vec<Box<RawValue>>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("편집 목록")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(row) = seq.next_element().map_err(|e| -> A::Error {
                serde::de::Error::custom(format!("{}번째 편집을 확인해 주세요. {e}", rows.len() + 1))
            })? {
                rows.push(row);
            }
            Ok(rows)
        }
    }
    let mut decoder = serde_json::Deserializer::from_slice(input);
    let rows = serde::Deserializer::deserialize_seq(&mut decoder, Rows).map_err(|e| e.to_string())?;
    decoder.end().map_err(|e| e.to_string())?;
    if rows.is_empty() { return Err("편집할 내용을 적어 주세요.".into()); }
    for (index, row) in rows.iter().enumerate() {
        let number = index + 1;
        if let Some(name) = zoom_row(row.get()) {
            return Err(format!("{number}번째 편집 {name}은(는) 확대 기능이에요. 확대 기능은 없어졌어요. 이 줄을 빼 주세요. 예전에 저장한 확대는 파일에 그대로 있어요."));
        }
        let op: Request = serde_json::from_str(row.get()).map_err(|e| format!("{number}번째 편집을 확인해 주세요. {e}"))?;
        let time = |t| (0.0..=s.length()).contains(&t);
        let valid = match op {
            Cut(t) => time(t),
            Trim(_, a, b) | Extract(a, b) => time(a) && time(b) && a < b,
            Speed(_, v) => SPEEDS.contains(&v),
            Cursor(c) => (1.0..=256.).contains(&c.size)
                && serde_json::from_str::<Value>(row.get()).ok().is_some_and(|v|
                    v["cursor"].as_object().is_some_and(|fields| fields.len() == 4)),
            Label(v) => (1.0..=128.).contains(&v),
            Hide(i, _, _) => i < s.actions().len(),
            _ => true,
        };
        if matches!(op, Cut(t) if valid && s.can_cut(t).is_none()) {
            return Err(format!("{number}번째 편집은 할 수 없어요. 자른 자리 양쪽에 60 ms가 남아야 해요. {op:?}"));
        }
        if !valid || !op.apply(s) {
            return Err(format!("{number}번째 편집을 적용할 수 없어요. 값과 구간을 확인해 주세요. {op:?}"));
        }
    }
    Ok(())
}

/// Rows of the zoom, which v0.143.0 to v0.152.0 took.
fn zoom_row(row: &str) -> Option<&'static str> {
    let row: BTreeMap<String, &RawValue> = serde_json::from_str(row).ok()?;
    ["add", "resize", "drop_zoom", "disable", "aim", "level", "zoom"].into_iter().find(|k| row.contains_key(*k))
}

fn commit(path: &Path, id: &str, bytes: &[u8], revision: &mut u64, token: &mut String) -> Result<(), String> {
    use tak_core::takm::actions::{self, EditBlock};
    let error = saves::save_edits(path, id, bytes, revision, token);
    if matches!(error.as_str(), actions::RECORDING_RUNNING | actions::RECORDING_RECENT | actions::RECORDING_CHANGED | actions::RECORDING_UNKNOWN) {
        return Err(error);
    }
    if error.is_empty() { return Ok(()); }
    match actions::read_edits_checked(path, id, 1, Some(token)) {
        Ok((n, EditBlock::Readable { .. } | EditBlock::None)) if n > *revision || (n == *revision && error != actions::OTHER_WINDOW) =>
            Err(format!("{error} 이전 녹화와 편집 기록은 남아 있어요. 다시 열어 저장 결과를 확인해 주세요. 현재 --if-edit {token}")),
        Ok(_) => Err(format!("{error} 현재 --if-edit {token}")),
        Err(_) => Err(error),
    }
}

const RETRY: &str = "먼저 --edit-recording FILE --recording N 으로 다시 읽고, --from rows.json --dry-run 으로 다시 미리 보세요. 구간과 길이를 확인한 뒤 미리보기의 확인값으로 저장해 주세요.";

pub(crate) fn execute(path: &Path, choice: Option<&str>, links: BTreeMap<String, PathBuf>,
                      input: Option<&[u8]>, dry: bool, expected: Option<&str>) -> Result<Value, String> {
    let mut r = Recording::open(path, None, choice, links, false)?;
    if let Some(current) = r.token.as_deref().filter(|_| input.is_some() && !dry) {
        if choice.and_then(|n| n.parse::<usize>().ok()).is_none() || expected != Some(current) {
            return Err(format!("녹화 번호와 편집본을 확인해 주세요. 현재 확인값 {current}. {RETRY}"));
        }
    }
    let s = &mut r.studio;
    let mut saved = false;
    if let Some(input) = input {
        let before = s.encode()?;
        apply(s, input).map_err(|e| format!("{e} 요청 예시를 보세요. tak_viewer --commands edit-recording"))?;
        let bytes = s.encode()?;
        if !dry {
            let id = r.id.as_deref().ok_or("독립 로그에는 저장할 수 없어요. --dry-run으로 확인해 주세요.")?;
            if !r.writable { return Err(format!("{} {RETRY}", r.storage)); }
            if before != bytes {
                commit(path, id, &bytes, &mut r.revision, r.token.as_mut().ok_or("편집본을 확인할 수 없어요.")?)
                    .map_err(|e| format!("{e} {RETRY}"))?;
                saved = true;
            }
        }
    }
    let mut state: Value = serde_json::from_slice(&s.encode()?).map_err(|e| e.to_string())?;
    // Kept in the file for older viewers. Nothing here shows them.
    for key in ["targets", "zooms", "zoom"] { state.as_object_mut().unwrap().remove(key); }
    // The rows count pieces. Parts that the file marks as removed are none.
    if let Some(clips) = state["clips"].as_array_mut() { clips.retain(|c| c["removed"] != true); }
    let actions: Vec<_> = s.actions().iter().enumerate().map(|(i, a)|
        json!({"seq":a.seq,"start":a.start,"keys":a.keys,"hidden":s.hidden(i)})).collect();
    Ok(json!({"producer":PRODUCER,"schema":2,"id":r.id,"revision":r.revision,"token":r.token,
        "dry_run":dry,"saved":saved,"output_ms":s.output_len(),"state":state,"actions":actions,
        "files":r.files,"warning":r.warning,"storage":r.storage}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tak_core::{takm, test_support::TempDir};
    const LOG: &[u8] = br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"stop","seq":2,"elapsed_ms":3000,"details":{}}
"#;

    #[test]
    fn recording_snapshot_pairs() {
        use std::fs;
        let dir = TempDir::new("pairs");
        let path = dir.join("sample.takm");
        let mut raw = Vec::new();
        takm::write(&mut raw, &tak_core::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
        let rows = br#"[{"cut":1500},{"remove":0}]"#;
        let run = |guard: Option<&str>| execute(&path, Some("1"), BTreeMap::new(), Some(rows), guard.is_none(), guard);
        let mut states = Vec::new();
        for duration in [6000, 9000] {
            fs::write(&path, &raw).unwrap();
            let mut rec = takm::actions::Recording::open(&path).unwrap();
            rec.append(0, 3000, br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"state","seq":2,"elapsed_ms":3000,"details":{}}
"#).unwrap();
            let early = fs::read(&path).unwrap();
            states.push(early.clone());
            let mut window = Recording::load(&path, None).unwrap();
            apply(&mut window.studio, rows).unwrap();
            let stop = format!("{{\"kind\":\"stop\",\"seq\":3,\"elapsed_ms\":{duration},\"details\":{{}}}}\n");
            rec.finish(1, duration, stop.as_bytes()).unwrap();
            drop(rec);
            let full = fs::read(&path).unwrap();
            states.push(full.clone());
            let reason = commit(&path, window.id.as_deref().unwrap(), &window.studio.encode().unwrap(),
                &mut window.revision.clone(), &mut window.token.clone().unwrap()).unwrap_err();
            assert_eq!(reason, takm::actions::RECORDING_CHANGED);
            let mut writer = saves::Writer::new(path.clone(), window.id.clone().unwrap(), window.revision, window.token.take().unwrap());
            writer.queue(window.studio.snapshot());
            let mut notice = String::new();
            writer.finish(&mut notice);
            assert_eq!(notice, takm::actions::RECORDING_CHANGED);
            assert_eq!(window.studio.output_len(), 1500.);
            assert!(fs::read(&path).unwrap() == full);
            drop(window);
            let reopened = Recording::load(&path, None).unwrap();
            println!("window length={} output={} storage={}", reopened.studio.length(), reopened.studio.output_len(), reopened.storage);
            assert_eq!(reopened.revision, 0);
            assert!(reopened.storage.is_empty(), "{}", reopened.storage);
            assert_eq!(reopened.studio.output_len(), duration as f64);
            drop(reopened);
            fs::write(&path, &full).unwrap();
            let preview = run(None).unwrap();
            let changed = execute(&path, Some("1"), BTreeMap::new(), Some(br#"[{"cut":1500},{"remove":1}]"#), false, preview["token"].as_str()).unwrap();
            assert_eq!(changed["output_ms"], 1500.);
            assert_ne!(changed["state"], preview["state"]);
            for size in [17, 23] {
                fs::write(&path, &full).unwrap();
                let edit = format!("[{{\"label\":{size}}}]");
                execute(&path, Some("1"), BTreeMap::new(), Some(edit.as_bytes()), false, preview["token"].as_str()).unwrap();
                states.push(fs::read(&path).unwrap());
            }
            let split = early.len();
            let start = full.windows(12).position(|w| w == b"@AR1,action,").unwrap();
            // Same ID and payload. Only the end flag or recorded clock differs.
            let end = full[split..].windows(5).position(|w| w == b",end,").unwrap() + split;
            let mut unfinished = full.clone();
            unfinished.splice(end..end+5, b",part,".iter().copied());
            states.push(unfinished);
            let mut clock = full.clone();
            clock[end - 1] = b'1';
            states.push(clock);
            let mut reordered = full[..start].to_vec();
            reordered.extend_from_slice(&full[split..]);
            reordered.extend_from_slice(&full[start..split]);
            states.push(reordered);
            let mut damaged = full.clone();
            let pos = damaged[split..].windows(6).position(|w| w == b",zstd,").unwrap() + split + 6;
            let digest = pos + damaged[pos..].iter().position(|&b| b == b',').unwrap() + 1;
            damaged[digest] = if damaged[digest] == b'a' { b'b' } else { b'a' };
            states.push(damaged);
        }
        for archive in [false, true] {
            let mut cases = Vec::new();
            for bytes in &states {
                if archive {
                    takm::write_v2_from_v1(&mut fs::File::create(&path).unwrap(), bytes).unwrap();
                } else { fs::write(&path, bytes).unwrap(); }
                let result = run(None).ok();
                assert_eq!(result.is_some(), cases.len() % 8 < 6);
                cases.push((fs::read(&path).unwrap(), result));
            }
            for (i, (_, a)) in cases.iter().enumerate() {
                let Some(a) = a else { continue };
                for (j, (bytes, b)) in cases.iter().enumerate() {
                    if i == j { continue; }
                    if let Some(b) = b {
                        assert_ne!(a["token"], b["token"], "{archive} {i} {j}");
                    }
                    fs::write(&path, bytes).unwrap();
                    assert!(run(a["token"].as_str()).is_err());
                    assert!(fs::read(&path).unwrap() == *bytes);
                }
            }
        }
    }

    #[test]
    fn cuts_of_the_command_are_as_long_as_those_of_the_window() {
        for (rows, output) in [(r#"[{"cut":1}]"#, None), (r#"[{"cut":59}]"#, None), (r#"[{"cut":2941}]"#, None),
            (r#"[{"cut":60}]"#, Some(3000.)), (r#"[{"cut":1000},{"cut":1059}]"#, None),
            (r#"[{"cut":100.2},{"extract":[160.2,500]}]"#, Some(2660.2)), (r#"[{"trim":[0,212.3,512.3]}]"#, Some(300.))] {
            let mut s = Studio::new(vec![], 3000., [1200., 760.]);
            let result = apply(&mut s, rows.as_bytes());
            assert_eq!(result.is_ok(), output.is_some(), "{rows} {result:?}");
            if let Some(ms) = output { assert!((s.output_len() - ms).abs() < 1e-9, "{rows} {}", s.output_len()); }
            else { assert!(result.unwrap_err().contains("60")); }
        }
    }

    #[test]
    fn recording_equal_revision_swap() {
        use std::fs;
        for archive in [false, true] {
            let dir = TempDir::new("edit_swap");
            let path = dir.join("test.takm");
            let mut raw = Vec::new();
            takm::write(&mut raw, &tak_core::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
            if archive {
                takm::write_v2_from_v1(&mut fs::File::create(&path).unwrap(), &raw).unwrap();
            } else { fs::write(&path, raw).unwrap(); }
            takm::actions::Recording::open(&path).unwrap().finish(0, 3000, LOG).unwrap();
            let run = |rows: &[u8], dry, guard: Option<&str>| execute(&path, Some("1"), BTreeMap::new(), Some(rows), dry, guard);
            let base = fs::read(&path).unwrap();
            let first = run(br#"[{"cut":1500}]"#, true, None).unwrap();
            let a = run(br#"[{"cut":1500}]"#, false, first["token"].as_str()).unwrap();
            let remove = br#"[{"remove":1}]"#;
            assert_eq!(run(remove, true, None).unwrap()["output_ms"], 1500.);
            fs::write(&path, base).unwrap();
            let b = run(br#"[{"cut":700}]"#, false, first["token"].as_str()).unwrap();
            assert_eq!(run(remove, true, None).unwrap()["output_ms"], 700.);
            assert_eq!(a["revision"], b["revision"]);
            let old = fs::read(&path).unwrap();
            let mut revision = a["revision"].as_u64().unwrap();
            let mut token = a["token"].as_str().unwrap().to_owned();
            let error = commit(&path, a["id"].as_str().unwrap(), b"stale", &mut revision, &mut token).unwrap_err();
            assert!(error.contains(b["token"].as_str().unwrap()));
            assert!(run(remove, false, a["token"].as_str()).unwrap_err().contains(b["token"].as_str().unwrap()));
            assert!(old == fs::read(&path).unwrap());
        }
    }

    #[test]
    fn recording_bad_row_number() {
        for bad in ["NaN", "-1", "false"] {
            let dir = TempDir::new("bad_rows");
            let path = dir.join("log.jsonl");
            std::fs::write(&path, LOG).unwrap();
            let mut r = Recording::load(&path, None).unwrap();
            let rows = format!(r#"[{{"cut":900}},{{"label":{bad}}}]"#);
            assert!(apply(&mut r.studio, rows.as_bytes()).unwrap_err().contains("2번째"));
            assert!(apply(&mut r.studio, br#"[{"cut":500},{"unknown":0}]"#).unwrap_err().contains("2번째"));
        }
    }

    fn takm_with(dir: &TempDir, log: &[u8], ms: u64) -> PathBuf {
        let src = dir.join("sample.tak");
        std::fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
        let path = takm::convert(&src, None).unwrap().out;
        takm::actions::Recording::open(&path).unwrap().finish(0, ms, log).unwrap();
        path
    }

    #[test]
    fn zoom_rows_are_refused_by_name() {
        let dir = TempDir::new("zoom_rows");
        let path = takm_with(&dir, LOG, 3000);
        let old = std::fs::read(&path).unwrap();
        for row in [r#"{"add":100}"#, r#"{"resize":[0,200,1400]}"#, r#"{"drop_zoom":0}"#, r#"{"aim":[0,[10,20]]}"#,
            r#"{"level":[0,4]}"#, r#"{"disable":[1,true]}"#, r#"{"zoom":[true,"Smooth",1.2]}"#] {
            let rows = format!(r#"[{{"cut":900}},{row}]"#);
            let e = execute(&path, Some("1"), BTreeMap::new(), Some(rows.as_bytes()), true, None).unwrap_err();
            assert!(e.contains("2번째") && e.contains("확대 기능은 없어졌어요"), "{e}");
        }
        assert!(std::fs::read(&path).unwrap() == old);
    }

    /// A file edited by an older viewer, zooms included: opening writes nothing, a new edit keeps them.
    #[test]
    fn old_file_with_zooms_opens_plays_and_saves() {
        use tak_core::takm::actions;
        let dir = TempDir::new("old_zooms");
        let path = takm_with(&dir, LOG, 3000);
        let zooms = serde_json::json!([{"start":100.0,"end":900.0,"level":3.0,"aim":[10.0,20.0],"disabled":false}]);
        let block = serde_json::json!({"version":1,"length":3000.0,
            "clips":[{"start":0.0,"end":1000.0,"speed":2.0,"removed":false},{"start":2000.0,"end":3000.0,"speed":1.0,"removed":false}],
            "zooms":zooms,"hidden":[],"size":[1200.0,760.0],"targets":[],"visibility":[true,true,true],
            "zoom":[true,"Smooth",2.5],"cursor":{"show":true,"size":38.0,"idle":false,"effect":"Ring"},"label":22.0});
        let first = Recording::load(&path, None).unwrap();
        let id = first.id.clone().unwrap();
        actions::write_edits_checked(&path, &id, 1, block.to_string().as_bytes(), Some(0), first.token.clone().as_mut()).unwrap();
        drop(first);
        let before = std::fs::read(&path).unwrap();
        let mut player = super::super::Player::new(&Default::default(), Recording::load(&path, None).unwrap());
        assert_eq!((player.studio.output_len(), player.studio.recorded_at(500.)), (1500., 2000.));
        assert!(player.storage.is_empty() && player.dirty.is_none());
        player.finish();
        drop(player);
        assert!(std::fs::read(&path).unwrap() == before, "opening wrote to the file");
        let saved = || {
            let (_, block) = actions::read_edits_checked(&path, &id, 1, None).unwrap();
            let actions::EditBlock::Readable { bytes, .. } = block else { panic!("no block") };
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let run = |dry, guard: Option<&str>| execute(&path, Some("1"), BTreeMap::new(), Some(br#"[{"restore":1}]"#), dry, guard).unwrap();
        let preview = run(true, None);
        assert_eq!((preview["output_ms"].as_f64(), &preview["schema"]), (Some(2000.), &serde_json::json!(2)));
        assert!(preview["state"].get("zooms").is_none() && preview["state"].get("zoom").is_none());
        run(false, preview["token"].as_str());
        let now = saved();
        assert_eq!((&now["zooms"], &now["zoom"]), (&zooms, &block["zoom"]));
        assert_eq!(now["clips"][0]["end"], 2000.0);
    }

    #[test]
    fn recording_zero_length() {
        let dir = TempDir::new("empty_recording");
        let src = dir.join("empty.tak");
        std::fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
        let path = takm::convert(&src, None).unwrap().out;
        let log = std::str::from_utf8(LOG).unwrap().replace("3000", "0");
        takm::actions::Recording::open(&path).unwrap().finish(0, 0, log.as_bytes()).unwrap();
        let run = |rows: &[u8], dry, guard: Option<&str>| execute(&path, Some("1"), BTreeMap::new(), Some(rows), dry, guard);
        let rows = br#"[{"label":16}]"#;
        let preview = run(rows, true, None).unwrap();
        assert_eq!(preview["output_ms"], 0.);
        let guard = preview["token"].as_str();
        for dry in [true, false] { assert!(run(br#"[{"extract":[0,0]}]"#, dry, guard).is_err()); }
        let saved = run(rows, false, guard).unwrap();
        assert_eq!(saved["state"], preview["state"]);
        let player = super::super::Player::new(&Default::default(), Recording::load(&path, None).unwrap());
        assert_eq!(player.studio.output_len(), 0.);
        assert_eq!(player.studio.label_size, 16.);
    }

    #[test]
    fn a_part_marked_as_removed_is_no_piece() {
        let dir = TempDir::new("marked_part");
        let path = takm_with(&dir, LOG, 3000);
        let mut r = Recording::load(&path, None).unwrap();
        let mut block: Value = serde_json::from_slice(&r.studio.encode().unwrap()).unwrap();
        block["clips"] = json!([{"start":0.,"end":1000.,"speed":1.,"removed":false},{"start":1000.,"end":2000.,"speed":4.,"removed":true},
            {"start":2000.,"end":3000.,"speed":1.,"removed":false}]);
        commit(&path, r.id.as_deref().unwrap(), block.to_string().as_bytes(), &mut r.revision, r.token.as_mut().unwrap()).unwrap();
        let first = execute(&path, Some("1"), BTreeMap::new(), None, true, None).unwrap();
        assert_eq!((first["state"]["clips"].as_array().unwrap().len(), &first["output_ms"]), (2, &json!(2000.)));
        // Piece 1 of the reply is piece 1 of the rows. The mark stays in the file.
        let guard = first["token"].as_str();
        let saved = execute(&path, Some("1"), BTreeMap::new(), Some(br#"[{"speed":[1,2]}]"#), false, guard).unwrap();
        assert_eq!(saved["state"]["clips"][1], json!({"start":2000.,"end":3000.,"speed":2.,"removed":false}));
        let block: Value = serde_json::from_slice(&Recording::load(&path, None).unwrap().studio.encode().unwrap()).unwrap();
        assert_eq!(block["clips"][1], json!({"start":1000.,"end":2000.,"speed":4.,"removed":true}));
    }

    #[test]
    fn recording_rows_match_reopened_player() {
        let dir = TempDir::new("all_rows");
        let src = dir.join("sample.tak");
        std::fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
        let path = takm::convert(&src, None).unwrap().out;
        let log = br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"step","seq":2,"elapsed_ms":100,"source":{"actor":"user","shortcut":"Right"},"details":{}}
{"kind":"stop","seq":3,"elapsed_ms":5000,"details":{}}
"#;
        takm::actions::Recording::open(&path).unwrap().finish(0, 5000, log).unwrap();
        let run = |rows: &[u8], dry, guard: Option<&str>| execute(&path, Some("1"), BTreeMap::new(), Some(rows), dry, guard);
        let rows = br#"["clean","undo",{"cut":1000},{"pin":1},{"cut":1500},{"cut":3500},
            {"remove":2},{"trim":[0,0,300]},{"speed":[1,16]},"undo","redo",
            {"extract":[2500,3000]},{"restore":3},{"cut":3200},{"join":3},
            {"hide":[0,false,true]},{"visibility":[true,false,true]},{"label":128},
            {"cursor":{"show":false,"size":256,"idle":true,"effect":"Filled"}}]"#;
        let preview = run(rows, true, None).unwrap();
        let guard = preview["token"].as_str();
        let old = std::fs::read(&path).unwrap();
        for bad in [r#"[{"cut":-1}]"#, r#"[{"trim":[0,0,0]}]"#, r#"[{"extract":[0,5000]}]"#,
            r#"[{"extract":[2000,1000]}]"#, r#"[{"extract":[4000,6000]}]"#, r#"[{"restore":0}]"#, r#"[{"join":1}]"#] {
            assert!(run(bad.as_bytes(), true, None).is_err());
            assert!(run(bad.as_bytes(), false, guard).is_err());
        }
        assert!(std::fs::read(&path).unwrap() == old);
        takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,hello,1,,x,".into()]).unwrap();
        tak_core::edit::save::save_progress(&path, None, Some(4), None, None).unwrap();
        let original = std::fs::read(&path).unwrap();
        let list: Vec<Value> = serde_json::from_slice(rows).unwrap();
        // Check each intermediate decision too, before a later undo or pin can hide it.
        for end in 1..=list.len() {
            let prefix = serde_json::to_vec(&list[..end]).unwrap();
            let preview = run(&prefix, true, None).unwrap();
            let saved = run(&prefix, false, guard).unwrap();
            assert_eq!(saved["state"], preview["state"]);
            assert_eq!(saved["actions"], preview["actions"]);
            assert_eq!(saved["output_ms"], preview["output_ms"]);
            let player = super::super::Player::new(&Default::default(), Recording::load(&path, None).unwrap());
            let mut state: Value = serde_json::from_slice(&player.studio.encode().unwrap()).unwrap();
            for key in ["targets", "zooms", "zoom"] { state.as_object_mut().unwrap().remove(key); }
            assert_eq!(state, preview["state"], "row {end}");
            assert_eq!(player.studio.output_len(), preview["output_ms"].as_f64().unwrap());
            if end == list.len() {
                assert_eq!(saved["saved"], true);
                assert!(player.studio.hidden(0));
            } else {
                drop(player);
                std::fs::write(&path, &original).unwrap();
            }
        }
        assert_eq!(takm::read_comments(&path).unwrap().events.len(), 1);
        assert_eq!(takm::read_take(&path).unwrap().meta("Progress"), Some("4"));
    }

    #[test]
    fn ordered_recording_edits_commit_once() {
        let dir = TempDir::new("recording_batch");
        let src = dir.join("synthetic.tak");
        std::fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
        let path = takm::convert(&src, None).unwrap().out;
        takm::actions::Recording::open(&path).unwrap().finish(0, 3000, LOG).unwrap();
        let current = execute(&path, Some("1"), BTreeMap::new(), None, false, None).unwrap();
        let run = |rows: Option<&[u8]>, dry| execute(&path, Some("1"), BTreeMap::new(), rows, dry, current["token"].as_str());
        let old = std::fs::read(&path).unwrap();
        let rows = br#"[{"cut":1000},{"speed":[1,2]},"undo","redo"]"#;
        assert_eq!(run(Some(rows), true).unwrap()["output_ms"], 2000.0);
        assert!(run(Some(br#"[{"cut":1000},{"speed":[99,2]}]"#), false).unwrap_err().contains("2번째"));
        assert_eq!(old, std::fs::read(&path).unwrap());
        let done = run(Some(rows), false).unwrap();
        assert_eq!(done["saved"], true);
        let after = std::fs::read(&path).unwrap();
        let mut stale = 0;
        let mut token = current["token"].as_str().unwrap().to_owned();
        let error = commit(&path, done["id"].as_str().unwrap(), b"stale", &mut stale, &mut token).unwrap_err();
        assert!(error.contains(done["token"].as_str().unwrap()) && error.contains("남아 있어요"));
        assert!(after == std::fs::read(&path).unwrap());
        assert_eq!(run(None, false).unwrap()["state"], done["state"]);
        assert!(execute(&path, Some("1"), BTreeMap::new(), Some(br#"["undo"]"#), false,
            done["token"].as_str()).unwrap_err().contains("1번째"));
    }
}
