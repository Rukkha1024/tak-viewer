//! End-to-end native motion measurements with explicit public TAKM inputs.
#![cfg(any(windows, target_os = "macos"))]
use std::{path::PathBuf, process::Command};
#[test]
#[ignore = "requires the public static and movement TAKMs and a native diagnostic device"]
fn matched_motion_frames() {
    let args = std::env::args_os().map(PathBuf::from).collect::<Vec<_>>();
    let files = args.iter().filter(|p| p.extension().is_some_and(|v| v=="takm")).collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    let output = args.last().unwrap();
    assert!(output.is_absolute());
    for name in ["rule", "full"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tak_viewer"));
        cmd.args(["--headless", "--anatomy-probe"]).arg(output.join(name))
            .arg("paired").args(&files);
        if name == "rule" { cmd.arg(name); }
        assert!(cmd.status().unwrap().success());
    }
    for i in 1..=5 {
        let file = output.join(format!("rule/start{i}/choice-1600-1.json"));
        let row: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(row["cases"].as_array().unwrap().len(),12);
        assert!(row["complete_ms"].as_f64().unwrap() > 0.);
    }
}
