use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tak_core::test_support::TempDir;

fn call(root: &Path, args: &str, row: Value) -> Output {
    fs::write(root.join("row.json"), row.to_string()).unwrap();
    Command::new(env!("CARGO_BIN_EXE_tak_viewer"))
        .current_dir(root)
        .env("TAK_VIEWER_DATA_DIR", root)
        .arg("--settings")
        .args(args.split_whitespace())
        .output()
        .unwrap()
}
fn result(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].clone()
}
fn seed(root: &Path, inner: &str) {
    fs::write(
        root.join("app.ron"),
        ron::to_string(&std::collections::BTreeMap::from([(
            eframe::APP_KEY,
            inner,
        )]))
        .unwrap(),
    )
    .unwrap();
}
fn refused(dir: &Path, value: Value, key: &str) {
    let path = dir.join("app.ron");
    let old = fs::read(&path).unwrap();
    let out = call(
        dir,
        "set order --from row.json",
        json!({"key":"extra","value":value}),
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(key));
    assert_eq!(old, fs::read(path).unwrap());
}
#[test]
fn future_field() {
    let dir = TempDir::new("future_field");
    seed(&dir, "(future_field:42,speed:0.75,)");
    refused(&dir, json!(["A"]), "future_field");
}
#[test]
fn old_order() {
    let dir = TempDir::new("old_order");
    seed(&dir, "(speed:0.75,)");
    refused(
        &dir,
        json!(["LUArm_3", "RUArm_3", "LShin_3", "LFoot_3", "RShin_3", "RFoot_3"]),
        "extra",
    );
}
#[test]
fn readonly() {
    let dir = TempDir::new("readonly");
    seed(&dir, "(speed:0.75,)");
    let path = dir.join("app.ron");
    let old = fs::metadata(&path).unwrap().permissions();
    let mut perm = old.clone();
    perm.set_readonly(true);
    fs::set_permissions(&path, perm).unwrap();
    refused(&dir, json!(["A"]), "app.ron");
    fs::set_permissions(path, old).unwrap();
}
#[test]
fn withheld() {
    let dir = TempDir::new("withheld");
    seed(
        &dir,
        r#"(ssh_python:{"demo":(explicit:Some("private command"),remembered:Some("py -3"))},)"#,
    );
    let get = || {
        result(call(
            &dir,
            "get server --from row.json",
            json!({"key":"demo"}),
        ))
    };
    let v = get();
    for row in [v.clone(), result(call(&dir, "list server", Value::Null))] {
        let s = row.to_string();
        assert!(s.contains("withheld") && s.contains("explicit") && s.contains("remembered"));
        assert!(!s.contains("private") && !s.contains("py -3"));
    }
    result(call(
        &dir,
        "set server --from row.json",
        json!({"key":"demo","value":v}),
    ));
    let raw = fs::read_to_string(dir.join("app.ron")).unwrap();
    assert!(raw.contains("private command") && raw.contains("py -3"));
    result(call(
        &dir,
        "remove server --from row.json",
        json!({"key":"demo"}),
    ));
    assert!(get().is_null());
}
#[test]
fn remembered_only_replay() {
    let dir = TempDir::new("remembered_only");
    seed(&dir, r#"(ssh_python:{"demo":(explicit:None,remembered:Some("py -3"))},)"#);
    let v = result(call(&dir, "get server --from row.json", json!({"key":"demo"})));
    assert_eq!(v, json!({"platform":"linux","python":"","withheld":["remembered"]}));
    for value in [v, json!({"platform":"linux","python":""})] {
        result(call(&dir, "set server --from row.json", json!({"key":"demo","value":value})));
        assert!(fs::read_to_string(dir.join("app.ron")).unwrap().contains("py -3"));
    }
}

#[test]
fn native_personal_settings_keys() {
    let dir = TempDir::new("native_keys");
    let out = call(
        &dir,
        "set hotkey --from row.json",
        json!({"key":"Range OK","value":"Cmd+F9"}),
    );
    assert_eq!(out.status.success(), cfg!(target_os = "macos"));
    if !cfg!(target_os = "macos") {
        assert!(String::from_utf8_lossy(&out.stderr).contains("Cmd"));
    }
}
#[test]
fn help_examples() {
    let dir = TempDir::new("examples");
    let out = call(&dir, "--help", Value::Null);
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let mut groups = std::collections::BTreeSet::new();
    for line in msg.lines().filter(|l| l.starts_with("get ") || l.starts_with("list ")) {
        let (op, line) = line.split_once(' ').unwrap();
        let (group, row) = line.split_once(' ').unwrap();
        let root = TempDir::new("example");
        fs::write(root.join("comment_types.json"), r#"[{"name":"Check","meaning":""}]"#).unwrap();
        result(call(
            &root,
            &format!("{op} {group} --from row.json"),
            serde_json::from_str(row).unwrap(),
        ));
        groups.insert(group);
    }
    assert_eq!(groups.len(), 8);
}

#[test]
fn duplicate_settings_keys() {
    let dir = TempDir::new("duplicate_settings");
    for (raw,key) in [
        (r#"(channel_names:{"test":{0:"first",0:"second"}},)"#, "0"),
        (r#"(ssh_python:{"실험실":(explicit:None),"실험실":(explicit:None)},)"#, "실험실"),
        ("(speed:0.5,speed:0.75,)", "speed"),
        (r#"(graph_layouts:Some(["(name:\"one\",name:\"two\")"]),)"#, "name"),
    ] {
        seed(&dir,raw);
        refused(&dir,json!(["A"]),key);
    }
    fs::write(dir.join("app.ron"),r#"{"window":"a","window":"b","app":"()"}"#).unwrap();
    refused(&dir,json!(["A"]),"window");
}

#[test]
fn old_settings_recovery() {
    let dir = TempDir::new("old_settings");
    seed(&dir,r#"(workspace:Some("old"),)"#);
    refused(&dir,json!(["A"]),"열었다가 닫");
}

#[test]
fn window_name_resets() {
    let dir = TempDir::new("window_names");
    for (group,key,reset,empty) in [
        ("channel",json!(["장치 이름",0]),json!(""),Value::Null),
        ("folder",json!(dir.display().to_string()),json!(dir.file_name().unwrap().to_str().unwrap()),json!("")),
    ] {
        let set = |v| result(call(&dir,&format!("set {group} --from row.json"),json!({"key":key,"value":v})));
        assert_eq!(set(json!("  한 글  "))["value"],"한 글");
        assert_eq!(set(reset)["value"],empty);
    }
}

#[test]
fn equivalent_keys() {
    let dir = TempDir::new("equivalent_keys");
    for (input,expected) in [("f9","F9"),("Shift+Ctrl+F9","Ctrl+Shift+F9")] {
        let row = result(call(&dir,"set hotkey --from row.json",json!({"key":"Range OK","value":input})));
        assert_eq!(row["value"],expected);
    }
}

#[test]
fn settings_keep_unrelated_files() {
    let dir = TempDir::new("keep_other");
    seed(&dir, "(speed:0.75,)");
    let part = dir.join(".tak-viewer-app.ron.part");
    let key = json!({"key":"extra"});
    let row = json!({"key":"extra","value":["A"]});
    for (args, input) in [
        ("list order", Value::Null),
        ("set order --from row.json", row),
        ("get order --from row.json", key.clone()),
        ("remove order --from row.json --dry-run", key.clone()),
        ("remove order --from row.json", key),
    ] {
        fs::write(&part,b"unrelated").unwrap();
        result(call(&dir,args,input));
        assert_eq!(fs::read(&part).ok().as_deref(),Some(&b"unrelated"[..]),"{args}");
    }
}

#[cfg(unix)]
#[test]
fn settings_keep_mode_owner() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = TempDir::new("keep_mode");
    let path = dir.join("app.ron");
    let identity = |path:&Path| {
        let m = fs::metadata(path).unwrap();
        (m.uid(),m.gid(),m.mode())
    };
    for existing in [true, false] {
        seed(&dir, "(speed:0.75,)");
        if existing {
            fs::set_permissions(&path,fs::Permissions::from_mode(0o640)).unwrap();
        }
        let before = identity(&path);
        if !existing { fs::remove_file(&path).unwrap(); }
        result(call(&dir,"set order --from row.json",json!({"key":"extra","value":["A"]})));
        assert_eq!(identity(&path),before);
        fs::remove_file(&path).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn windows_settings_keep_access() {
    // Localized command output is not part of Cargo's UTF-8 test inventory.
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    use std::os::windows::{fs::MetadataExt,io::AsRawHandle};
    use windows_sys::Win32::Security::{
        GetKernelObjectSecurity, OWNER_SECURITY_INFORMATION, DACL_SECURITY_INFORMATION,
    };
    let access = |path:&Path| {
        let file = fs::File::open(path).unwrap();
        let mut buf = [0u32;16384];
        let mut len = 0;
        unsafe {
            assert_ne!(GetKernelObjectSecurity(file.as_raw_handle() as _,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                buf.as_mut_ptr().cast(),std::mem::size_of_val(&buf) as u32,&mut len),0);
        }
        (buf[..len as usize / 4].to_vec(),file.metadata().unwrap().file_attributes())
    };
    for case in ["default","extra","protected","new","account"] {
        let dir = TempDir::new("keep_access");
        seed(&dir, "(speed:0.75,)");
        let path = dir.join("app.ron");
        if case == "account" {
            let user = std::env::var("USERNAME").unwrap();
            run(Command::new("icacls").arg(&path).args(["/inheritance:r","/grant:r",
                &format!("{user}:F"),"*S-1-5-18:F","*S-1-5-32-544:F"]));
        }
        if case == "extra" || case == "protected" {
            run(Command::new("icacls").arg(&path).args(["/grant","*S-1-1-0:(R)"]));
            run(Command::new("attrib").arg("+H").arg(&path));
        }
        if case == "protected" {
            run(Command::new("icacls").arg(&path).arg("/inheritance:d"));
        }
        let before = access(&path);
        if case == "new" { fs::remove_file(&path).unwrap(); }
        result(call(&dir,"set order --from row.json",json!({"key":"extra","value":["한 글"]})));
        assert_eq!(access(&path),before,"{case}");
        assert!(fs::read_to_string(&path).unwrap().contains("한 글"));
    }
}

#[test]
fn private_stage_cleanup() {
    let dir = TempDir::new("stage_cleanup");
    let stage = dir.join(".tak-viewer-app.ron.part");
    let other = dir.join(".tak-cli-123-0.part");
    fs::write(&other,b"other").unwrap();
    // Even a valid settings file with the expected owner is not proof of origin.
    result(call(&dir,"set order --from row.json",json!({"key":"extra","value":["A"]})));
    fs::rename(dir.join("app.ron"),&stage).unwrap();
    let file = fs::File::open(&stage).unwrap();
    file.lock().unwrap();
    let list = || result(call(&dir,"list order",Value::Null));
    list();
    assert!(stage.exists());
    drop(file);
    list();
    assert!(stage.exists());
    fs::remove_file(&stage).unwrap();
    fs::hard_link(&other,&stage).unwrap();
    list();
    assert!(stage.exists() && other.exists());
}

#[test]
fn korean_server_replay() {
    let dir = TempDir::new("korean_server");
    seed(&dir,r#"(ssh_python:{"실험실":(explicit:Some("private command"),remembered:Some("py -3"))},)"#);
    let row = result(call(&dir,"list server",Value::Null));
    assert_eq!(row["실험실"]["withheld"],json!(["explicit","remembered"]));
    let file = dir.join("app.ron");
    let before = fs::read(&file).unwrap();
    let get = call(&dir,"get server --from row.json",json!({"key":"실험실"}));
    let meta: Value = serde_json::from_slice(&get.stdout).unwrap();
    assert_eq!(meta["platform_specified"],false);
    assert_eq!(meta["python_specified"],true);
    result(call(&dir,"set server --from row.json",json!({"key":"실험실","value":row["실험실"]})));
    assert_eq!(fs::read(&file).unwrap(),before);
    result(call(&dir,"remove server --from row.json",json!({"key":"실험실"})));
    assert_eq!(result(call(&dir,"list server",Value::Null)),json!({}));
}

#[test]
fn eight_groups_replay_and_remove() {
    let dir = TempDir::new("eight_replay");
    let name = format!("한 {}", "글".repeat(62));
    let comment = format!("한 {}", "글".repeat(22));
    fs::write(dir.join("comment_types.json"),json!([{"name":comment,"meaning":""}]).to_string()).unwrap();
    let device = json!({"name":name,"channels":[{"name":"근 전도","kind":"analog","dim":1,"slots":10,"rate_millihz":1000000}]});
    let layout = json!({"name":name,"rows":1,"cols":2,"cells":["Combined","Tracks"],"chosen":true});
    let rows = [
        ("order",json!("set:마커 순서"),json!([name])),
        ("folder",json!(dir.display().to_string()),json!(name)),
        ("layout",json!(name),layout.clone()),
        ("start",json!("graph"),layout),
        ("channel",json!([name,0]),json!(name)),
        ("emg",json!([device,name]),json!([{"channel":0,"structure_id":"tibialis_anterior_r"}])),
        ("hotkey",json!(comment),json!("F9")),
        ("server",json!("실험실".repeat(24)),json!({"platform":"windows","python":"py -3"})),
    ];
    let path = dir.join("app.ron");
    for filled in [0,4,8] {
        for (group,key,value) in rows.iter().take(filled) {
            result(call(&dir,&format!("set {group} --from row.json"),json!({"key":key,"value":value})));
        }
        for (i,(group,key,value)) in rows.iter().enumerate() {
            let run = |op:&str,body| call(&dir,&format!("{op} {group} --from row.json"),body);
            if i < filled {
                let list = result(call(&dir,&format!("list {group}"),Value::Null));
                let needle = if *group=="hotkey" { &comment } else if *group=="server" { "실험실" } else { &name };
                assert!(list.to_string().contains(needle),"{group} {list}");
            }
            let before = fs::read(&path).ok();
            let out = run("get",json!({"key":key}));
            let response: Value = serde_json::from_slice(&out.stdout).unwrap();
            let got = result(out);
            if i < filled { assert_eq!(&got,value,"{group}"); }
            let replay = run("set",json!({"key":key,"value":got}));
            assert_eq!(serde_json::from_slice::<Value>(&replay.stdout).unwrap()["saved"],false);
            result(replay);
            assert_eq!(fs::read(&path).ok(),before,"{group}");
            assert_eq!(response["specified"], i < filled,"{group}");
        }
    }
    for (group,key,_) in rows {
        result(call(&dir,&format!("remove {group} --from row.json"),json!({"key":key})));
        let out = call(&dir,&format!("get {group} --from row.json"),json!({"key":key}));
        assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["specified"],false,"{group}");
    }
}
