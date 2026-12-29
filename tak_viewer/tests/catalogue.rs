//! Discovery from a standalone binary without a desktop.
use std::{process::Command, time::Instant};
use serde_json::Value;

const VIEWER: &str = env!("CARGO_BIN_EXE_tak_viewer");

fn pictures(args: &str, code: i32) -> (tak_core::test_support::TempDir, String) {
    let dir = tak_core::test_support::TempDir::new("picture_compat");
    for (name, bytes) in [("a", tak_core::sample_tak::sample_tak()),
                          ("b", tak_core::sample_tak::sample_tak_for_definitions()),
                          ("c", tak_core::sample_tak::sample_tak())] {
        tak_core::takm::write(&mut std::fs::File::create(dir.join(format!("{name}.takm"))).unwrap(),
            &bytes, "synthetic.tak", "test").unwrap();
    }
    let output = Command::new(VIEWER).current_dir(&*dir).env("TAK_VIEWER_DATA_DIR", &*dir)
        .args(args.split_whitespace()).output().unwrap();
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    println!("{args} -> {:?} {err}", output.status.code());
    assert_eq!(output.status.code(), Some(code), "{args} {err}");
    (dir, err)
}

fn record(path: std::path::PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn compat_elders_flags() {
    for names in ["LKNE,LASI", "LASI"] {
        let (dir, err) = pictures(&format!("--capture a.takm --headless --frames 10,20 --views persp,side --select {names} --out caps"), 0);
        assert_eq!(dir.join("caps").read_dir().unwrap().count(), 6);
        assert!(dir.join("caps/sheet.png").is_file());
        let doc = record(dir.join("caps/captures.json"));
        assert_eq!(doc["notes"][0], "No marker named LASI");
        assert_eq!(doc["adjustments"]["missing_names"], serde_json::json!(["LASI"]));
        assert_eq!(doc["adjustments"]["list_names"], "--dump FILE OUT.json");
        assert!(err.contains("LASI") && err.contains("--dump") && err.contains("a.takm"));
    }
}

#[test]
fn compat_skill_shots() {
    for (file, args) in [
        ("full.png", "--frame 600 --select LASI a.takm"),
        ("compare.png", "--frame 600 --select LASI a.takm b.takm c.takm"),
        ("full.png", "--size 1400x860 --frame 600 --comments --crop-panel COMMENTS --scale 3 --regions a.takm"),
        ("a.png", "--frame 10 --select LASI a.takm"),
        ("a.png", "--frame 600 a.takm"),
        ("a.png", "--range 10-600 --working-range 1-600 a.takm"),
    ] {
        let (dir, err) = pictures(&format!("--headless --screenshot {file} {args}"), 0);
        assert!(dir.join(file).is_file() && err.contains("a.takm"), "{err}");
        if args.contains("600") { assert!(err.contains("299") && err.contains("600"), "{err}"); }
        if args.contains("LASI") { assert!(err.contains("--dump") && err.contains("LASI")); }
        if args.contains("c.takm") { assert!(err.contains("b.takm") && err.contains("c.takm")); }
    }
}

#[test]
fn compat_space_edge() {
    for frames in ["600", "10,600"] {
        let (dir, err) = pictures(&format!("--capture a.takm --headless --frames {frames} --views persp --fit frame --size 1200x1000 --no-names --no-sheet --out caps"), 0);
        let doc = record(dir.join("caps/captures.json"));
        assert_eq!(doc["shots"].as_array().unwrap().len(), frames.split(',').count());
        assert_eq!(doc["adjustments"]["frames"][0]["used"], 299);
        assert!(err.contains("600") && err.contains("299"));
    }
}

#[test]
fn compat_two_take_check() {
    let (dir, err) = pictures("--check a.takm b.takm --frames 600 --views persp --select LKNE --out check", 1);
    let doc = record(dir.join("check/check.json"));
    for (i, file) in doc["files"].as_array().unwrap().iter().enumerate() {
        assert_eq!(file["pictures"]["complete_shots"], 1);
        let cap = record(dir.join("check").join(file["pictures"]["folder"].as_str().unwrap()).join("captures.json"));
        assert_eq!(file["adjustments"], cap["adjustments"]);
        assert_eq!(file["adjustments"]["frames"][0]["requested"], 600);
        assert_eq!(file["adjustments"]["frames"][0]["used"], 12);
        assert_eq!(file["adjustments"]["allowed"], serde_json::json!([0,12]));
        assert_eq!(file["adjustments"]["missing_names"].as_array().unwrap().len(), i);
    }
    assert!(err.contains("b.takm") && err.contains("LKNE") && err.contains("600"));
}

#[test]
fn compat_numbers_only() {
    let (dir, err) = pictures("--check a.takm --frames 600 --no-pictures --out check", 0);
    assert_eq!(record(dir.join("check/check.json"))["files"][0]["adjustments"]["frames"][0]["used"], 299);
    assert!(err.contains("299"));
}

#[test]
fn compat_summary_text() {
    let list = discover();
    let summary = list["commands"].as_array().unwrap().iter().find(|c| c["name"]=="--summary").unwrap();
    assert_eq!(summary["gap_scope"], "Default lists cover template and extra markers. Unlabeled tracks are omitted unless requested by name.");
    assert!(summary["gap_exclusions"].as_str().unwrap().contains("excluded_by_kind"));
}

fn discover() -> Value {
    let start = Instant::now();
    let out = Command::new(VIEWER).args(["--commands","all"]).env_remove("DISPLAY").output().unwrap();
    println!("discovery_us={} stdout_bytes={}", start.elapsed().as_micros(), out.stdout.len());
    assert!(out.status.success());
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["schema"],1);
    assert!(value["commands"].as_array().unwrap().len() > 40);
    value
}

#[test]
fn short_index_matches_full_catalogue() {
    let out = Command::new(VIEWER).arg("--commands").env_remove("DISPLAY").output().unwrap();
    assert!(out.status.success());
    println!("index_bytes={}", out.stdout.len());
    assert!(out.stdout.len() <= 15_000);
    let index: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(index["defaults"].is_string());
    let full = discover();
    let rows = index["commands"].as_array().unwrap();
    println!("{}", rows[0]);
    assert_eq!(rows.len(), full["commands"].as_array().unwrap().len());
    for (row, detail) in rows.iter().zip(full["commands"].as_array().unwrap()) {
        let name = row["name"].as_str().unwrap();
        assert_eq!(row["name"], detail["name"]);
        assert_eq!(row["effects"], detail["effects"]);
        assert_eq!(row["needs_window"] == true, name == "--send");
        if name == "--send" {
            assert!(row["purpose"].as_str().unwrap().contains("--list-settings"));
        }
        assert_eq!(row["details"], format!("tak_viewer --commands {name}"));
        assert_eq!(row["purpose"].as_str().unwrap().lines().count(), 1);
        assert!(row.get("options").is_none());
        for field in detail["options"].as_array().unwrap().iter().chain(detail.get("destination")) {
            assert!(field.as_object().unwrap().values().all(|v| v != false && v != ""));
        }
    }
    let mut query = Command::new(VIEWER);
    query.env_remove("DISPLAY").arg("--commands");
    for row in rows {
        query.arg(row["name"].as_str().unwrap().trim_start_matches("--"));
    }
    let selected = query.output().unwrap();
    assert!(selected.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&selected.stdout).unwrap()["commands"], full["commands"]);
}

#[test]
fn named_details_and_typos() {
    let run = |args: &[&str]| Command::new(VIEWER).arg("--commands").args(args)
        .env_remove("DISPLAY").output().unwrap();
    let out = run(&["summary", "--send", "open"]);
    assert!(out.status.success());
    let selected: Value = serde_json::from_slice(&out.stdout).unwrap();
    let full = discover();
    let entries = full["commands"].as_array().unwrap();
    assert_eq!(selected["commands"].as_array().unwrap().len(), 3);
    for (i, name) in ["--summary", "--send", "open"].iter().enumerate() {
        assert_eq!(&selected["commands"][i], entries.iter().find(|e| e["name"] == *name).unwrap());
    }
    assert_eq!(selected["controls"], full["controls"]);
    assert!(selected.get("help").is_none());
    let bad = run(&["summary", "--snde"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
    let msg = String::from_utf8_lossy(&bad.stderr);
    assert!(msg.contains("--snde") && msg.contains("--send"), "{msg}");
    assert_eq!(run(&["all", "summary"]).status.code(), Some(2));
}

#[test]
fn discovery_without_display() {
    discover();
    let bad = Command::new(VIEWER).args(["--commands","extra"]).output().unwrap();
    assert_eq!(bad.status.code(),Some(2));
}

#[test]
fn json_destinations_match_discovery() {
    let dir = tak_core::test_support::TempDir::new("catalogue_json");
    let mut data = Vec::new();
    tak_core::takm::write(&mut data,&tak_core::sample_tak::sample_tak_with_devices(),
        "synthetic.tak","2026-12-28").unwrap();
    std::fs::write(dir.join("example.takm"), data).unwrap();
    let out = dir.join("result.json");
    let catalogue = discover();
    let entries = catalogue["commands"].as_array().unwrap();
    let channel = &entries.iter().find(|c|c["name"]=="--settings").unwrap()["groups"]["channel"];
    let sentinel = dir.join("devices.analog[].channels");
    std::fs::write(&sentinel,b"keep").unwrap();
    std::fs::write(dir.join("row.json"), channel["set"].to_string()).unwrap();
    trial(&dir, "--settings set channel --from row.json", true);
    std::fs::write(dir.join("row.json"), channel["confirm_request"].to_string()).unwrap();
    let got = trial(&dir, channel["confirm"].as_str().unwrap(), true);
    assert_eq!(got[channel["field"].as_str().unwrap()],channel["set"]["value"]);
    for key in ["source","device_source"] {
        let mut cmd = Command::new(VIEWER);
        cmd.current_dir(&*dir).env("TAK_VIEWER_DATA_DIR",&*dir);
        for word in channel[key].as_str().unwrap().split_whitespace() {
            cmd.arg(match word { "FILE"=>"example.takm","DEVICE"|"CHANNEL"=>"0",s=>s });
        }
        let run = cmd.output().unwrap();
        assert!(run.status.success(),"{run:?}");
        assert_eq!(std::fs::read(&sentinel).unwrap(),b"keep");
        if key=="source" {
            let rows:Value = serde_json::from_slice(&run.stdout).unwrap();
            assert!(rows[0]["devices"]["analog"][0]["channels"].is_array());
            assert!(!dir.join("OUT.json").exists());
        } else {
            let result:Value = serde_json::from_slice(&std::fs::read(dir.join("OUT.json")).unwrap()).unwrap();
            assert!(result[channel["device_field"].as_str().unwrap()].is_string());
        }
    }
    for (cmd,args) in [
        ("--dump","example.takm result.json"),("--dump-fast","example.takm result.json"),
        ("--dump-device-signal","example.takm 0 0 raw result.json"),("--list-comments","example.takm result.json")
    ] {
        let dest = &entries.iter().find(|c|c["name"]==cmd).unwrap()["destination"];
        assert_eq!(dest["position"],args.split_whitespace().count());
        assert_eq!(dest["replaces"],true);
        std::fs::write(&out,b"preserve").unwrap();
        let run = Command::new(VIEWER).current_dir(&*dir).env("TAK_VIEWER_DATA_DIR",&*dir)
            .arg(cmd).args(args.split_whitespace()).output().unwrap();
        assert!(run.status.success(),"{run:?}");
        serde_json::from_slice::<Value>(&std::fs::read(&out).unwrap()).unwrap();
    }
    let batch = || Command::new(VIEWER).current_dir(&*dir).env("TAK_VIEWER_DATA_DIR",&*dir)
        .args(["--headless","--export-c3d-batch","batch","--dry-run","example.takm"]).output().unwrap();
    assert_eq!(batch().status.code(),Some(2));
    std::fs::create_dir(dir.join("batch")).unwrap();
    assert!(batch().status.success());
    for (name, replace) in [("--verify-takm",false),("--list-comment-types",true),
        ("--list-comments",true),("--summary",true)] {
        let entry = catalogue["commands"].as_array().unwrap().iter().find(|c|c["name"]==name).unwrap();
        let option = entry["options"].as_array().unwrap().iter().find(|o|o["name"]=="--json").unwrap();
        assert_eq!(option.get("replaces"),replace.then_some(&Value::Bool(true)));
        std::fs::write(&out,b"preserve").unwrap();
        let mut cmd = Command::new(VIEWER);
        cmd.current_dir(&*dir).env("TAK_VIEWER_DATA_DIR",&*dir).arg(name);
        if name!="--list-comment-types" { cmd.arg("example.takm"); }
        let run = cmd.args(["--json","result.json"]).output().unwrap();
        assert_eq!(run.status.success(),replace,"{name} {run:?}");
        let bytes = std::fs::read(&out).unwrap();
        if replace { serde_json::from_slice::<Value>(&bytes).unwrap(); }
        else { assert_eq!(bytes,b"preserve"); }
    }
}

fn trial(dir: &std::path::Path, args: &str, ok: bool) -> Value {
    let out = Command::new(VIEWER).current_dir(dir).env("TAK_VIEWER_DATA_DIR", dir)
        .args(args.split_whitespace()).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    println!("{args} {} {err}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(out.status.success(), ok, "{args} {err}");
    if ok { serde_json::from_slice(&out.stdout).unwrap() } else { Value::String(err.into_owned()) }
}

#[test]
fn trial_layout_roundtrip() {
    use serde_json::json;
    let dir = tak_core::test_support::TempDir::new("trial_layout");
    let call = |args: &str, row: Value, ok| {
        std::fs::write(dir.join("row.json"), row.to_string()).unwrap();
        trial(&dir, &format!("--settings {args} --from row.json"), ok)
    };
    let mut layout = call("get start", json!({"key":"graph"}), true)["result"].clone();
    for name in ["pair","copy"] {
        layout["name"] = json!(name);
        assert_eq!(call("set layout",json!({"key":name,"value":layout}),true)["saved"],true);
        layout["chosen"] = json!(true);
        assert_eq!(call("get layout",json!({"key":name}),true)["result"], layout);
    }
    layout["extra"] = json!(true);
    assert!(call("set layout",json!({"key":"copy","value":layout}),false).to_string().contains("extra"));
    let invalid = json!({"key":"bad","value":{"name":"bad","rows":1,"cols":1,"cells":[{"Selected":{"axes":0}}]}});
    assert!(call("set layout",invalid,false).to_string().contains("value.cells[0].Selected.axes"));
    let marker = json!({"Marker":{"name":"LKNE","axes":7,"group":"Unlabeled"}});
    let mut unbound = marker.clone();
    unbound["Marker"]["binding"] = Value::Null;
    let mut bound = marker.clone();
    bound["Marker"]["binding"] = json!({"file":vec![1;32],
        "point":{"Native":{"uid":vec![1;16],"parent":vec![0;16],"slot":0}}});
    for (i,cells) in [json!([null]),json!([marker]),json!([unbound]),json!([bound]),
                      json!([{"Selected":{"axes":7}},null,null,null])].into_iter().enumerate() {
        let name = format!("layout{i}");
        let n = if i == 4 { 2 } else { 1 };
        let value = json!({"name":name,"rows":n,"cols":n,"cells":cells});
        let result = call("set layout",json!({"key":name,"value":value}),true);
        assert_eq!(result["saved"],true);
        assert_eq!(call("get layout",json!({"key":name}),true)["result"], result["result"]["value"]);
    }
    for cells in [json!([]),json!([{}]),json!(["LKNE"]),json!([[]])] {
        let value = json!({"name":"bad","rows":1,"cols":1,"cells":cells});
        assert!(call("set layout",json!({"key":"bad","value":value}),false).to_string().contains("cells"));
    }
}

#[test]
fn trial_guidance() {
    let list = discover();
    let entry = |name: &str| list["commands"].as_array().unwrap().iter().find(|e| e["name"]==name).unwrap();
    let dir = tak_core::test_support::TempDir::new("trial_gaps");
    tak_core::takm::write(&mut std::fs::File::create(dir.join("FILE.takm")).unwrap(),
        &tak_core::sample_tak::sample_tak(), "synthetic.tak", "test").unwrap();
    let summary = trial(&dir,"--summary FILE.takm --json",true);
    for group in ["template","extra","other"] { assert_eq!(summary[0]["gaps"][group],serde_json::json!([])); }
    assert_eq!(summary[0]["gaps"]["all_gaps"], entry("--summary")["all_gaps"]);
    assert_eq!(summary[0]["gaps"]["excluded_by_kind"].as_object().unwrap().values()
        .map(|n| n.as_u64().unwrap()).sum::<u64>(), 3);
    let command = entry("--summary")["all_gaps"]["command"].as_str().unwrap().replace("FILE","FILE.takm");
    let run = Command::new(VIEWER).current_dir(&*dir).env("TAK_VIEWER_DATA_DIR", &*dir)
        .args(command.split_whitespace()).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    let dump: Value = serde_json::from_slice(&std::fs::read(dir.join("OUT.json")).unwrap()).unwrap();
    assert_eq!(dump["trajectories"][1]["gaps"],serde_json::json!([[100,139]]));
    assert_eq!(dump["trajectories"][2]["gaps"],serde_json::json!([[0,49],[60,299]]));
    std::fs::write(dir.join("delete.json"),list["edit_example"].to_string()).unwrap();
    trial(&dir,"--edit FILE.takm --from delete.json --out copy.takm",true);
    let saved = tak_core::tak::read_take(&dir.join("copy.takm")).unwrap();
    assert!(!saved.trajectories[0].frames.contains(&5));
    assert_eq!(entry("--settings")["groups"]["channel"]["confirm"], "--settings get channel --from row.json");
    assert_eq!(entry("--summary")["all_gaps"]["field"], "trajectories[].gaps");
    assert!(entry("--action-log-demo")["requires"].as_str().unwrap().contains("label"));
    assert!(entry("--edit-recording")["retry"].as_str().unwrap().contains("--dry-run"));
}

#[test]
fn trial_refusals() {
    let dir = tak_core::test_support::TempDir::new("trial_errors");
    tak_core::takm::write(&mut std::fs::File::create(dir.join("a.takm")).unwrap(),
        &tak_core::sample_tak::sample_tak(), "synthetic.tak", "test").unwrap();
    std::fs::write(dir.join("bad.json"), "{}").unwrap();
    std::fs::write(dir.join("wrong.json"), r#"[{"op":"delete","tracks":["Wrong"],"range":[4,6]}]"#).unwrap();
    for (args, hint) in [
        ("--summary missing.takm --json","경로"),
        ("--numbers a.takm --markers BAD","--dump"),
        ("--summary a.takm --markers BAD","--dump"),
        ("--summary a.takm --xyz BAD","--dump"),
        ("--numbers a.takm --frames 999:999","0~299"),
        ("--edit a.takm --from bad.json --out a.takm","다른 이름"),
        ("--edit a.takm --from wrong.json --out new.takm","--dump"),
        ("--edit a.takm --from bad.json --out new.takm","--commands edit"),
        ("--settings set layout --from bad.json","--commands settings"),
        ("--edit-recording a.takm","--start-recording"),
    ] { assert!(trial(&dir,args,false).to_string().contains(hint),"{args} {hint}"); }
}

#[test]
fn trial_printed_requests() {
    use std::fs;
    use tak_core::{sample_tak, takm, tak};
    let list = discover();
    let mut tested = std::collections::BTreeSet::new();
    for entry in list["commands"].as_array().unwrap() {
        let Some(examples) = entry["request_examples"].as_array() else { continue };
        for example in examples {
            let dir = tak_core::test_support::TempDir::new("trial_requests");
            let kind = example["task"].as_str().unwrap();
            assert!(tested.insert(kind));
            let command = example["command"].as_str().unwrap();
            let request = &example["request"];
            let file = command.split_once("--from ").unwrap().1.split_whitespace().next().unwrap();
            fs::write(dir.join(file), request.to_string()).unwrap();
            let src = dir.join("example.takm");
            let raw = match kind {
                "rename" => sample_tak::sample_tak_for_definitions(),
                "fill" => sample_tak::sample_tak(),
                _ => sample_tak::sample_tak_for_edit_list(),
            };
            takm::write(&mut fs::File::create(&src).unwrap(), &raw, "synthetic.tak", "test").unwrap();
            if matches!(kind, "recording" | "extract") {
                let shown = if kind == "extract" { 2000. } else { 1300. };
                let log = br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"stop","seq":2,"elapsed_ms":3000,"details":{}}
"#;
                takm::actions::Recording::open(&src).unwrap().finish(0,3000,log).unwrap();
                let preview = trial(&dir, command, true);
                assert_eq!(preview["output_ms"],shown);
                let save = command.replace("--dry-run", &format!("--if-edit {}",preview["token"].as_str().unwrap()));
                assert_eq!(trial(&dir,&save,true)["saved"],true);
                let got = trial(&dir,"--edit-recording example.takm --recording 1",true);
                assert_eq!(got["output_ms"],shown);
                assert_eq!(got["state"]["clips"],preview["state"]["clips"]);
            } else if matches!(kind, "channel" | "emg") {
                let answer = trial(&dir, command, true);
                assert_eq!(answer["saved"], true);
                assert_eq!(answer["device_checked"], false);
                assert_eq!(answer["device_source"], "--summary FILE --json");
                assert_eq!(answer["title_source"], "--dump-device-signal FILE DEVICE CHANNEL raw OUT.json");
                assert_eq!(answer["title_field"], "device");
            } else if kind == "layout" {
                assert_eq!(trial(&dir,command,true)["saved"],true);
                fs::write(dir.join(file),serde_json::json!({"key":request["key"]}).to_string()).unwrap();
                assert_eq!(trial(&dir,"--settings get layout --from row.json",true)["result"],request["value"]);
            } else {
                let result = trial(&dir,command,true);
                assert_eq!(result["verified"],true);
                assert!(result["rows"].as_array().unwrap().iter().all(|r| r["changed"]==true));
                let saved = tak::read_take(&dir.join("NEW.takm")).unwrap();
                let track = |name: &str| saved.trajectories.iter().find(|t| t.name==name).unwrap();
                match kind {
                    "delete" => assert!(!track("LSHO").frames.contains(&101)),
                    "fill" => assert!((100..140).all(|f| track("RKNE").frames.contains(&f))),
                    "rename" => assert_eq!(track("Knee").uid,[1;16]),
                    "assign" => assert!(!track("LSHO").frames.contains(&401) && track("STRN").frames.contains(&401)),
                    "merge" => assert!(!track("LSHO").frames.contains(&421) && track("STRN").frames.contains(&421)),
                    "smooth" => assert_ne!(track("LSHO").xyz[320], tak::read_take(&src).unwrap()
                        .trajectories.iter().find(|t| t.name=="LSHO").unwrap().xyz[320]),
                    _ => panic!("{kind}"),
                }
            }
        }
    }
    assert_eq!(tested, ["assign","channel","delete","emg","extract","fill","layout","merge","recording","rename","smooth"].into());
}
