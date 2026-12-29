//! Exercise the shipped reader on an actual recording, with isolated Downloads.
#![cfg(unix)]

use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

#[test]
fn trial_demo_unlabeled() {
    let dir = tak_core::test_support::TempDir::new("trial_demo");
    fs::create_dir(dir.join("Downloads")).unwrap();
    let path = dir.join("file.takm");
    tak_core::takm::write(&mut fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak(), "synthetic.tak", "test").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(&*dir)
        .env("TAK_VIEWER_DATA_DIR",&*dir).env("HOME",&*dir).env("XDG_DOWNLOAD_DIR",dir.join("Downloads"))
        .arg("--action-log-demo").arg(path).arg(dir.join("demo")).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("라벨") && err.contains("--start-recording"),"{err}");
}

#[test]
fn recording_save_guard() {
    use tak_core::takm;
    let dir = tak_core::test_support::TempDir::new("recording_guard");
    let src = dir.join("guard.tak");
    fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
    let path = takm::convert(&src, None).unwrap().out;
    let log = br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"stop","seq":2,"elapsed_ms":3000,"details":{}}
"#;
    let add = || takm::actions::Recording::open(&path).unwrap().finish(0, 3000, log).unwrap();
    add();
    let call = |flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir.as_path())
            .arg("--edit-recording").arg(&path).args(flags).output().unwrap();
        println!("{flags:?} {} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        out
    };
    let token = |flags: &[&str]| serde_json::from_slice::<Value>(&call(flags).stdout).unwrap()["token"].as_str().unwrap().to_owned();
    let first = token(&[]);
    fs::write(dir.join("bad"), r#"[{"speed":2}]"#).unwrap();
    let bad = call(&["--from","bad","--dry-run"]);
    assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("--commands edit-recording"));
    let link = dir.join("alias.takm");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let alias = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir.as_path())
        .args(["--edit-recording", "./alias.takm"]).output().unwrap();
    assert!(alias.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&alias.stdout).unwrap()["token"], first);
    fs::write(dir.join("rows"), r#"[{"cut":1500}]"#).unwrap();
    let copy = dir.join("copy.takm");
    fs::copy(&path, &copy).unwrap();
    let before = fs::read(&copy).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir.as_path())
        .args(["--edit-recording", "copy.takm", "--from", "rows", "--recording", "1", "--if-edit", &first])
        .output().unwrap();
    println!("copy guard: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.status.code(), Some(1));
    assert!(before == fs::read(&copy).unwrap());
    let refuse = |flags: &[&str], current: &str| {
        let old = fs::read(&path).unwrap();
        let out = call(flags);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains(current));
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(message.contains("--edit-recording") && message.contains("--dry-run") && message.contains("저장"));
        assert!(old == fs::read(&path).unwrap());
    };
    refuse(&["--from","rows","--recording","1"], &first);
    refuse(&["--from","rows","--if-edit",&first], &first);
    let save = |t: &str| token(&["--from","rows","--recording","1","--if-edit",t]);
    let second = save(&first);
    fs::write(dir.join("rows"), r#"[{"remove":1}]"#).unwrap();
    assert_eq!(token(&["--from","rows","--dry-run"]), second);
    fs::write(dir.join("rows"), r#"[{"cut":700}]"#).unwrap();
    let third = save(&second);
    fs::write(dir.join("rows"), r#"[{"remove":1}]"#).unwrap();
    refuse(&["--from","rows","--recording","1","--if-edit",&second], &third);
    add();
    refuse(&["--from","rows","--recording","2","--if-edit",&first], &token(&[]));
}

#[test]
fn replay_command_synthetic() {
    let dir = tak_core::test_support::TempDir::new("command_replay");
    let log = r#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"views":[{"file":{"path":"old.takm"}}]}}}
{"kind":"stop","seq":2,"elapsed_ms":3000,"details":{}}
"#;
    fs::write(dir.join("demo.jsonl"), log).unwrap();
    fs::write(dir.join("edits.json"), r#"[{"cut":1000},{"speed":[1,2]},"undo","redo",{"extract":[200,400]},{"restore":1},{"join":1}]"#).unwrap();
    let src = dir.join("new.tak");
    fs::write(&src, tak_core::sample_tak::sample_tak()).unwrap();
    let moved = tak_core::takm::convert(&src, None).unwrap().out;
    let call = |flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir.as_path())
            .args(["--edit-recording", "demo.jsonl", "--from", "edits.json"]).args(flags).output().unwrap();
        println!("tak_viewer --edit-recording demo.jsonl --from edits.json {}\n{}{}exit {}",
            flags.join(" "), String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr), out.status);
        out
    };
    let preview = call(&["--dry-run", "--relink", "old.takm", moved.to_str().unwrap()]);
    assert!(preview.status.success());
    let result: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(result["output_ms"], 2000.0);
    assert_eq!(result["state"]["clips"].as_array().unwrap().len(), 2);
    assert!(result["state"].get("zooms").is_none());
    assert_eq!(result["files"]["old.takm"], moved.to_str().unwrap());
    assert_eq!(call(&[]).status.code(), Some(1));
    assert_eq!(fs::read_to_string(dir.join("demo.jsonl")).unwrap(), log);
}

#[test]
#[ignore = "pass a TAKM copy and an absolute new evidence directory as extra test filters"]
fn replay_cli() {
    let args = || std::env::args_os().map(PathBuf::from);
    let dir = args().find(|p| p.is_absolute() && p.ends_with("evidence")).unwrap();
    let take = args().find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("Downloads")).unwrap();
    let viewer = env!("CARGO_BIN_EXE_tak_viewer");
    let demo = Command::new(viewer)
        .env("HOME", &dir)
        .env("XDG_DOWNLOAD_DIR", dir.join("Downloads"))
        .arg("--action-log-demo")
        .arg(take)
        .arg(dir.join("demo"))
        .output()
        .unwrap();
    assert!(demo.status.success(), "{}", String::from_utf8_lossy(&demo.stderr));
    let log = dir.join("demo.jsonl");
    fs::copy(String::from_utf8(demo.stdout).unwrap().trim(), &log).unwrap();
    let read = |flags: &[&str], name: &str| {
        let out = Command::new(viewer).arg("--read-actions").arg(&log).args(flags).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        fs::write(dir.join(name), &out.stdout).unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let rows = read(&[], "demo.txt");
    read(&["--counts"], "demo-counts.txt");
    let counts: Value = serde_json::from_str(&read(&["--counts", "--json"], "demo-counts.json")).unwrap();
    assert!(counts["cut_line"].is_null());
    let items = counts["items"].as_array().unwrap();
    let sum = |column: &str| items.iter().map(|item| item[column].as_u64().unwrap()).sum::<u64>();
    let total = ["shortcut", "mouse", "keyboard", "agent", "program", "unknown"].map(sum).iter().sum::<u64>();
    assert_eq!(total, rows.lines().count() as u64);
    assert!(total >= 10);
    assert!(items.iter().any(|item| item["function"] == "camera" && item["mouse"] == 1));
    assert!(items.iter().any(|item| item["function"] == "step" && item["shortcut"].as_u64().unwrap() >= 3));
}
