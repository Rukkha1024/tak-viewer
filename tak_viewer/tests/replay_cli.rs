//! Exercise the shipped reader on an actual recording, with isolated Downloads.
#![cfg(unix)]

use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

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
