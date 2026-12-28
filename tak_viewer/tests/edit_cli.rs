//! Compare an ordered CLI edit to an independent raw-record filter on all tracks.
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tak_core::edit::{DocumentSnapshot, EditDocument, PreparedInput};
use tak_core::test_support::TempDir;

#[test]
fn g1_headless_previews_saves_and_refuses_replacement() {
    let dir = TempDir::new("export_command");
    tak_core::takm::write(&mut fs::File::create(dir.join("walk.takm")).unwrap(),
        &tak_core::sample_tak::sample_tak_with_devices(), "walk.tak", "").unwrap();
    let call = |dry| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tak_viewer"));
        command.current_dir(dir.as_path()).args(["--headless", "--export-c3d", "walk.c3d"]);
        if dry { command.arg("--dry-run"); }
        let out = command.arg("walk.takm").output().unwrap();
        println!("{:?} {:?} {}{}", command.get_args(), out.status.code(),
            String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        out
    };
    let path = dir.join("walk.c3d");
    let plan = call(true);
    assert!(plan.status.success() && plan.stdout.starts_with(b"planned: ") && !path.exists());
    let saved = call(false);
    assert!(saved.status.success() && saved.stdout.starts_with(b"saved: "));
    let bytes = fs::read(&path).unwrap();
    for dry in [true, false] {
        assert_eq!(call(dry).status.code(), Some(1));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

fn run(dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_tak_viewer"))
        .current_dir(dir).args(args).output().unwrap();
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn snapshot(path: &Path) -> DocumentSnapshot {
    let (input, _) = PreparedInput::read_from_path(path).unwrap();
    let mut doc = EditDocument::unloaded(path.to_owned());
    doc.install_prepared(doc.revision(), input).unwrap();
    doc.snapshot()
}

#[test]
fn bundle_version_probe_skips_graphics_even_with_cpu_override() {
    let temp = TempDir::new("version_only");
    let blocked = temp.join("file");
    fs::write(&blocked, b"untouched").unwrap();
    for option in ["--version", "-V"] {
        let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer"))
            .env("LOCALAPPDATA", &blocked)
            .env("TAK_VIEWER_GRAPHICS", "cpu")
            .arg(option).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), env!("CARGO_PKG_VERSION"));
    }
    assert_eq!(fs::read(blocked).unwrap(), b"untouched");
}

#[test]
fn additional_creates_sets_then_selects_the_second_and_reports_named_points() {
    let temp = TempDir::new("additional_sets_cli");
    let dir = temp.as_path();
    let source = dir.join("source.takm");
    tak_core::takm::write(&mut fs::File::create(&source).unwrap(),
        &tak_core::sample_tak::sample_additional_sets(&[]), "fixture.tak", "").unwrap();
    let original = fs::read(&source).unwrap();
    let rows = json!([
        {"op":"add_additional","source":"Unlabeled 5009","name":"First","range":[0,9]},
        {"op":"add_additional","source":"Unlabeled 5010","name":"Second","new_group":"Review"},
        {"op":"add_additional","source":"Unlabeled 5009","name":"Third","group":2}
    ]);
    fs::write(dir.join("edits.json"), rows.to_string()).unwrap();
    let receipt = run(dir, &["--edit","source.takm","--from","edits.json","--out","result.takm"]);
    assert_eq!(receipt["verified"], true);
    let after = snapshot(&dir.join("result.takm"));
    let groups = after.definition_groups().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, "Additional");
    assert_eq!(groups[1].name, "Review");
    assert_ne!(groups[0].uid, groups[1].uid);
    for (index, (set, slot, name, count)) in [(0,0,"First",10), (1,0,"Second",10), (1,1,"Third",330)].into_iter().enumerate() {
        let definition = &receipt["rows"][index]["definition"];
        assert_eq!(definition["set_created"], index < 2);
        assert_eq!(definition["set_uid"], tak_core::tak::uid_hex(&groups[set].uid));
        let track = after.tracks().find(|t| t.name == name).unwrap();
        assert_eq!(track.samples.len(), count);
        assert_eq!(track.label.unwrap(), tak_core::edit::LabelKey { parent: groups[set].uid, slot });
    }
    let summary = run(dir, &["--summary","result.takm","--xyz","Second","--frames","340:349","--json"]);
    assert_eq!(summary[0]["markers"]["extra"], 3);
    assert_eq!(summary[0]["xyz"]["trajectories"][0]["kind"], "other_parent");
    let check = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir)
        .args(["--check","source.takm","result.takm","--out","review","--no-pictures"]).output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
    let report: Value = serde_json::from_slice(&fs::read(dir.join("review/check.json")).unwrap()).unwrap();
    assert_eq!(report["files"][1]["summary"]["markers"]["extra"], 3);
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn additional_marker_reopens_named_with_every_sample_across_the_gap() {
    let temp = TempDir::new("additional_cli");
    let dir = temp.as_path();
    let source = dir.join("source.takm");
    tak_core::takm::write(&mut fs::File::create(&source).unwrap(),
        &tak_core::sample_tak::sample_tak_for_definitions(), "fixture.tak", "").unwrap();
    let original = fs::read(&source).unwrap();
    let rows = json!([
        {"op":"delete_definition","target":"A"},
        {"op":"add_additional","source":"A","name":"New","group":1,"frame":6,"forward":false}
    ]);
    fs::write(dir.join("edits.json"), rows.to_string()).unwrap();
    let receipt = run(dir, &["--edit","source.takm","--from","edits.json","--out","result.takm"]);
    assert_eq!(receipt["verified"], true);
    assert_eq!(receipt["rows"][1]["changed_frames"], json!([[0,5],[7,12]]));
    assert_eq!(fs::read(&source).unwrap(), original);
    let before = snapshot(&source);
    let after = snapshot(&dir.join("result.takm"));
    let new = after.tracks().find(|t| t.name == "New").unwrap();
    assert_eq!(new.samples, before.track(&[1;16]).unwrap().samples);
    assert_eq!(after.label(&new.label.unwrap()).unwrap().name, "New");
    for (frame, status) in [("5:5", "valid"), ("6:6", "absent")] {
        let numbers = run(dir, &["--numbers", "result.takm", "--markers", "New", "--frames", frame]);
        let marker = &numbers["markers"][0];
        assert_eq!(marker["kind"], "other_parent");
        assert_eq!(marker["sample_status"], status);
        assert_eq!(marker["uid_hex"], tak_core::tak::uid_hex(&new.uid));
    }
}

#[test]
fn ordered_edits_match_every_surviving_sample() {
    let temp = TempDir::new("edit_cli");
    let dir = temp.as_path();
    let source = dir.join("source.takm");
    let fixture = dir.join("source.tak");
    fs::write(&fixture, tak_core::sample_tak::sample_tak()).unwrap();
    tak_core::takm::convert(&fixture, None).unwrap();
    let original = fs::read(&source).unwrap();
    let rows = json!([
        {"op":"delete","tracks":["LKNE"],"range":[4,6]},
        {"op":"delete","tracks":["LKNE"],"range":[4,6]},
        {"op":"delete","tracks":[{"uid":"02020202020202020202020202020202"}],"range":[149,150]}
    ]);
    fs::write(dir.join("edits.json"), serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
    let args = ["--edit", "source.takm", "--from", "edits.json", "--out", "result.takm"];
    let result = dir.join("result.takm");
    let receipt = run(dir, &args);
    assert_eq!(receipt["rows"].as_array().unwrap().len(), 3);
    assert_eq!(receipt["rows"][1]["changed"], false);
    assert_eq!(receipt["rows"][1]["skipped"][0]["range"], json!([4,6]));
    assert_eq!(receipt["verified"], true);
    assert_eq!(receipt["source_unchanged"], true);
    assert_eq!(fs::read(&source).unwrap(), original);
    let verify = run(dir, &["--verify-takm", "result.takm"]);
    assert_eq!(verify["checks"]["fixed_seal"]["pass"], true);
    assert_eq!(verify["verdict"], "no_source");

    let summary = |name| run(dir, &["--summary", name, "--xyz", "LKNE,RKNE,Unl", "--json"]);
    let before = summary("source.takm");
    let after = summary("result.takm");
    assert_eq!(before[0]["file"]["progress"], after[0]["file"]["progress"]);
    assert_eq!(before[0]["takm"]["comment_count"], after[0]["takm"]["comment_count"]);
    let mut changed = vec![];
    for i in 0..3 {
        let a = &before[0]["xyz"]["trajectories"][i];
        let b = &after[0]["xyz"]["trajectories"][i];
        assert_eq!(a["uid_hex"], b["uid_hex"]);
        for track in [a, b] {
            assert_eq!(track["samples"].as_array().unwrap().len(), 300);
        }
        for j in 0..300 {
            if a["samples"][j] != b["samples"][j] {
                assert_eq!(b["samples"][j]["present"], false);
                changed.push(json!([a["name"], j]));
            }
        }
    }
    assert_eq!(json!(changed), json!([["LKNE",4],["LKNE",5],["LKNE",6],["RKNE",149],["RKNE",150]]));
    let old = snapshot(&source);
    let new = snapshot(&result);
    assert_eq!(old.track_order(), new.track_order());
    for t in old.tracks() {
        let retained = t.samples.iter().copied().filter(|s| !matches!(
            (t.name.as_str(), s.frame()), ("LKNE", 4..=6) | ("RKNE", 149..=150)
        )).collect::<Vec<_>>();
        assert_eq!(&*new.track(&t.uid).unwrap().samples, retained.as_slice());
    }
}
