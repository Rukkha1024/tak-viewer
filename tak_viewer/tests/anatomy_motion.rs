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
    let status = Command::new(env!("CARGO_BIN_EXE_tak_viewer"))
        .args(["--headless", "--anatomy-probe"]).arg(output.join("full")).arg("paired").args(&files)
        .status().unwrap();
    assert!(status.success());
    let file = output.join("full/1600-1-solid-play-4.json");
    let row: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(row["pairs"].as_array().unwrap().len(), 16);
}
