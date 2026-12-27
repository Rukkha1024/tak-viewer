//! Exercise the installed command spelling and JSON receipts in separate processes.
use serde_json::{json, Value};
use std::{fs, process::Command};
use tak_core::{tak::MarkerKind, takm, test_support::TempDir};

#[test]
fn guarded_comment_round_trip() {
    let dir = TempDir::new("comment_round_trip");
    fs::create_dir(dir.join("settings")).unwrap();
    let file = dir.join("walk.takm");
    let source = dir.join("walk.tak");
    fs::write(&source, tak_core::sample_tak::sample_tak_for_legs()).unwrap();
    takm::convert(&source, None).unwrap();
    let take = takm::read_take(&file).unwrap();
    let marker = &take.trajectories.iter().find(|t| matches!(t.kind,
        MarkerKind::Template | MarkerKind::SkeletonExtra | MarkerKind::OtherParent)).unwrap().name;
    let start = take.start_frame;
    let run = |args: &[&str], code: i32| {
        let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(&*dir)
            .env("TAK_VIEWER_DATA_DIR", dir.join("settings")).args(args).output().unwrap();
        println!("tak_viewer {}\n{}{}", args.join(" "), String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(), Some(code));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let write = |flag: &str, row: Value, code: i32| {
        fs::write(dir.join("rows.json"), json!([row]).to_string()).unwrap();
        run(&[flag, "walk.takm", "--from", "rows.json"], code)
    };
    let list = || run(&["--list-comments", "walk.takm"], 0);
    let old = json!({"markers":[], "start":start, "end":start, "type":"", "text":"before"});
    let new = json!({"markers":[marker], "start":start+1, "end":start+2, "type":"Jump", "text":"after"});
    let mut seed = old.clone();
    seed["text"] = json!("keep");
    write("--add-comments", seed, 0);
    let baseline = list();
    let added = write("--add-comments", old.clone(), 0);
    let id = &added["added"][0]["id"];
    assert!(id.is_u64());
    let current = |v: Value| v["comments"].as_array().unwrap().iter().find(|c| c["id"] == *id).unwrap().clone();
    assert_eq!(current(list())["text"], "before");
    let edit = json!({"id":id, "expected":old, "replacement":new});
    fs::write(dir.join("rows.json"), json!([edit]).to_string()).unwrap();
    let bytes = fs::read(&file).unwrap();
    let preview = run(&["--edit-comments", "walk.takm", "--from", "rows.json", "--dry-run"], 0);
    assert_eq!(preview["changes"][0]["new"], new);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let edited = write("--edit-comments", edit, 0);
    assert_eq!(edited["changes"][0]["old"], old);
    let after = list();
    let row = current(after.clone());
    assert_eq!(row["by"], "agent");
    for (key, value) in new.as_object().unwrap() {
        assert_eq!(&row[key], value);
    }
    let bytes = fs::read(&file).unwrap();
    let stale = write("--delete-comments", json!({"id":id,"expected":old}), 1);
    assert_eq!(stale["status"], "not_written");
    assert_eq!(list(), after);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let deleted = write("--delete-comments", json!({"id":id,"expected":new}), 0);
    assert_eq!(deleted["changes"][0]["old"], new);
    assert_eq!(list(), baseline);
    assert!(!dir.join("settings/app.ron").exists());
}
