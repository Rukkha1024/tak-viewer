//! Launch the release binary with a private settings root.
use serde_json::{Value, json};
use std::{fs, process::Command};
use tak_core::test_support::TempDir;

#[test]
fn isolated_personal_settings() {
    let dir = TempDir::new("cli_personal");
    let call = |args: &str, row: Value, code: i32| {
        fs::write(dir.join("row.json"), row.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_tak_viewer"))
            .current_dir(&*dir).env("TAK_VIEWER_DATA_DIR", &*dir)
            .arg("--settings").args(args.split_whitespace()).output().unwrap();
        println!("{row}\ntak_viewer --settings {args}\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(), Some(code));
        if code == 0 { serde_json::from_slice::<Value>(&out.stdout).unwrap() } else { Value::Null }
    };
    let path = dir.join("app.ron");
    let row = json!({"key":"extra","value":["B","A"]});
    assert_eq!(call("set order --from row.json --dry-run", row.clone(), 0)["saved"], false);
    assert!(!path.exists());
    assert_eq!(call("set order --from row.json", row, 0)["saved"], true);
    let old = fs::read(&path).unwrap();
    call("set order --from row.json", json!({"key":"extra","value":["A","a"]}), 2);
    assert_eq!(fs::read(&path).unwrap(), old);
    let key = json!({"key":"extra"});
    assert_eq!(call("get order --from row.json", key.clone(), 0)["result"], json!(["B","A"]));
    assert_eq!(call("remove order --from row.json", key, 0)["result"]["old"], json!(["B","A"]));
    let signature = json!({"name":"demo","channels":[{"name":"1","kind":"analog","dim":1,"slots":10,"rate_millihz":1000000}]});
    for (group, key, value) in [
        ("folder", json!(dir.display().to_string()), json!("demo")),
        ("channel", json!(["demo",0]), json!("TA")),
        ("emg", json!([signature,null]), json!([{"channel":0,"structure_id":"tibialis_anterior_r"}])),
        ("layout", json!("pair"), json!({"name":"pair","rows":1,"cols":2,"cells":["Combined","Tracks"],"chosen":true})),
        ("hotkey", json!("Range OK"), json!("F9")),
        ("server", json!("demo"), json!({"platform":"linux","python":"python3"})),
    ] {
        let row = json!({"key":key, "value":value});
        let result = call(&format!("set {group} --from row.json"), row, 0);
        assert_eq!(result["result"]["value"], value);
        assert_eq!(call(&format!("get {group} --from row.json"), json!({"key":key}), 0)["result"], value);
    }
    call("set start --from row.json", json!({"key":"graph","value":"pair"}), 0);
    assert_eq!(call("get start --from row.json", json!({"key":"graph"}), 0)["result"]["name"], "pair");
    call("set hotkey --from row.json", json!({"key":"Range bad","value":"F9"}), 2);
    call("set hotkey --from row.json", json!({"key":"Range OK","value":""}), 0);
    call("remove hotkey --from row.json", json!({"key":"Range OK"}), 0);
    #[cfg(windows)]
    {
        call("set hotkey --from row.json", json!({"key":"Range OK","value":"Shift+Insert"}), 2);
        call("set server --from row.json", json!({"key":"demo","value":{"platform":"windows","python":"py -3"}}), 0);
    }
}

#[cfg(windows)]
#[test]
fn windows_personal_settings_replace_existing() {
    isolated_personal_settings();
}
