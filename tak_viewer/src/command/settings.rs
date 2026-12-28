//! Personal settings only. No take, event loop, network or remote discovery.
use crate::{
    app::{Settings, input::hotkeys},
    model::{activity::DeviceSignature, comment_types, graph_cells::Layout, marker_order},
    platform::instances,
    storage::{ssh::{SshManager, host_alias}, workspace::{self, Workspace, AddRoot}},
    ui::{channel_table, graph::cells::Preset},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, collections::BTreeSet};
use tak_core::cli_args::{self, CommandError::{self, Argument, Failure}};

pub(crate) const USAGE: &str = "tak_viewer --settings list|get|set|remove GROUP [--from REQUEST.json] [--dry-run]";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Request {
    key: Value,
    value: Value,
    search: Option<String>,
}

fn examples() -> String {
    let mut text = String::from("tak_viewer --settings get GROUP --from row.json\nUse tak_viewer --settings list hotkey --from row.json to find current names.\nSave the JSON after each group in row.json.");
    for (group, _, _, op, example) in GROUPS {
        text.push_str(&format!("\n{op} {group} {example}"));
    }
    text
}

const WRITE_OPS: [&str; 2] = ["set", "remove"];
const GROUPS: [(&str, &str, &str, &str, &str); 8] = [
    ("order", "extra, set:NAME or labels:NAME", "ordered array of marker names", "get", r#"{"key":"extra"}"#),
    ("folder", "absolute directory", "display name", "get", r#"{"key":"/demo"}"#),
    ("layout", "layout name", "object with matching name, rows, cols and cells", "get", r#"{"key":"pair"}"#),
    ("start", "graph", "saved layout name or layout object", "get", r#"{"key":"graph"}"#),
    ("channel", "[device title, zero-based channel index]", "short name up to 64 characters", "get", r#"{"key":["demo",0]}"#),
    ("emg", "[device signature, person or null]", "array of {channel, structure_id}", "get", r#"{"key":[{"name":"demo","channels":[{"name":"1","kind":"analog","dim":1,"slots":10,"rate_millihz":1000000}]},null]}"#),
    ("hotkey", "Comment type name", "stroke string", "list", r#"{}"#),
    ("server", "host alias", "{platform: linux or windows, python: interpreter path or empty string}", "get", r#"{"key":"demo"}"#),
];

const DEVICE_TITLES: &str = "--dump-device-signal FILE DEVICE CHANNEL raw OUT.json";
const DEVICE_NAMES: &str = "--summary FILE --json";

pub(super) fn describe(entry: &mut Value) {
    entry["dry_run"] = json!(WRITE_OPS);
    entry["requests"] = json!({"list":"no file or hotkey search", "get":"key", "remove":"key", "set":"key and value"});
    for (group, key, value, op, request) in GROUPS {
        let example: Value = serde_json::from_str(request).unwrap();
        entry["groups"][group] = json!({"key":key,"value":value,"operation":op,"example":example});
    }
    let channel = &mut entry["groups"]["channel"];
    channel["source"] = json!(DEVICE_NAMES);
    channel["selector"] = json!("[0].devices.analog[].channels");
    channel["device_source"] = json!(DEVICE_TITLES);
    channel["device_field"] = json!("device");
    channel["confirm"] = json!("--settings get channel --from row.json");
    channel["confirm_request"] = json!({"key":["Analog",0]});
    channel["field"] = json!("result");
    entry["groups"]["channel"]["set"] = json!({"key":["Analog",0],"value":"new"});
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, &format!("{USAGE}\n{}",examples()), || {
        let data = instances::data_dir_override().map_err(Argument)?;
        let root = instances::storage_dir(data.as_deref()).ok_or_else(|| Failure("설정 폴더가 없어요.".into()))?;
        let result = execute(&root, args).map_err(|e| match e {
            Argument(msg) => Argument(format!("{msg} 요청 예시를 보세요. tak_viewer --commands settings")),
            other => other,
        })?;
        println!("{result}");
        Ok(0)
    })
}

pub(super) fn parse(args: &[String]) -> Result<(&String, &String, bool, bool, &[String]), CommandError> {
    let invalid = || Argument("설정 작업과 요청 파일을 확인해 주세요.".into());
    let [op, group, rest @ ..] = args else { return Err(invalid()) };
    let write = WRITE_OPS.contains(&op.as_str());
    let dry = rest.last().is_some_and(|s| s == "--dry-run");
    if dry && !write || !write && !matches!(op.as_str(), "get" | "list") { return Err(invalid()); }
    let input = &rest[..rest.len() - usize::from(dry)];
    if !GROUPS.iter().any(|g| g.0 == group)
        || !(input.is_empty() && op == "list" || matches!(input, [flag,file] if flag=="--from" && !file.starts_with("--"))) {
        return Err(invalid());
    }
    Ok((op,group,write,dry,input))
}

pub(crate) fn execute(root: &Path, args: &[String]) -> Result<Value, CommandError> {
    let invalid = || Argument("설정 작업과 요청 파일을 확인해 주세요.".into());
    let (op,group,write,dry,input) = parse(args)?;
    let mut request: Request = match input {
        [] if op == "list" => Request::default(),
        [flag, file] if flag == "--from" && !file.starts_with("--") => {
            let bytes = std::fs::read(workspace::literal_path(file)).map_err(|e| Failure(format!("{file} 경로를 확인해 주세요. {e}")))?;
            if Settings::request_has_value(&bytes).map_err(Argument)? != (op == "set") { return Err(invalid()); }
            serde_json::from_slice(&bytes).map_err(|e| Argument(format!("요청 파일 {}행 {}열을 확인해 주세요.", e.line(), e.column())))?
        }
        _ => return Err(invalid()),
    };
    if (op == "list") != request.key.is_null()
        || request.search.is_some() && (op != "list" || group != "hotkey") { return Err(invalid()); }
    if op == "set" && matches!(group.as_str(),"layout" | "start") && request.value.is_object() {
        layout_defaults(&mut request.value, group == "layout")?;
    }
    let save = write && !dry;
    let changed: &[&str] = if !write { &[] } else { match group.as_str() {
        "order" => &["marker_orders"],
        "folder" => &["workspace_names", "workspace_roots", "workspace_open"],
        "channel" => &["channel_names"],
        "layout" => &["graph_layouts"],
        "start" => &["graph_start"],
        "hotkey" => &["comment_hotkeys"],
        "emg" => &["emg_bindings"],
        "server" => &["ssh_platforms", "ssh_python"],
        _ => return Err(invalid()),
    }};
    let mut info = json!({});
    let mut replay = false;
    let result = Settings::transaction(&root.join("app.ron"), changed, save,
        |s| {
            if op == "get" || op == "set" {
                let old = access(s, root, "get", group, &request)?;
                if op == "get" {
                    let key = request.key.as_str().unwrap_or_default();
                    info["specified"] = json!(match group.as_str() {
                        "order" => marker_order::saved_scope(&s.marker_orders,key).is_some()
                            || key.eq_ignore_ascii_case(marker_order::CONVENTIONAL) && s.marker_orders.contains_key(marker_order::SIDES[0]),
                        "start" => s.graph_start.is_some(),
                        "folder" => old.as_str().is_some_and(|v| !v.is_empty()),
                        "emg" => {
                            let (d,p): (DeviceSignature,Option<String>) = decode(&request.key)?;
                            p.map_or_else(|| old != json!([]), |who| s.emg_bindings.own(&d,&who).is_some())
                        }
                        "server" => {
                            info["platform_specified"] = json!(s.ssh_platforms.contains_key(key));
                            info["python_specified"] = json!(s.ssh_python.get(key).is_some_and(|p| p.explicit.is_some()));
                            !old.is_null()
                        }
                        _ => !old.is_null(),
                    });
                    return Ok((old,false));
                }
                if old == request.value {
                    replay = true;
                    return Ok((json!({"old":old,"value":old}),true));
                }
            }
            access(s, root, op, group, &request).map(|v| (v,false))
        },
        |s, receipt| {
            let got = access(s, root, "get", group, &request)?;
            let expected = if op == "set" && group == "start" && request.value.is_string() {
                &got["name"]
            } else { &got };
            let mut requested = request.value.clone();
            if op == "set" && matches!(group.as_str(), "channel" | "folder") {
                let n = text(&request.value)?.trim();
                requested = if group == "channel" && n.is_empty() {
                    Value::Null
                } else if group == "folder" && n == workspace::folder_name(Path::new(name(&request.key)?)) {
                    json!("")
                } else { json!(n) };
            }
            if group == "server" && op == "set" && requested.get("withheld").is_none() {
                if let Some(hidden) = receipt["old"].get("withheld") {
                    requested["withheld"] = hidden.clone();
                }
            }
            let equivalent = group == "hotkey" && expected.as_str().zip(requested.as_str())
                .is_some_and(|(a,b)| hotkeys::same_shortcut(a,b));
            if got != receipt["value"] || (op == "set" && expected != &requested && !equivalent) {
                let (before,after) = if got != receipt["value"] { (&receipt["value"], &got) }
                    else { (&requested,expected) };
                let field = changed_field(before,after);
                return Err(format!("다시 읽으면 {group} {} value{field} 값이 달라져요.", request.key));
            }
            Ok(())
        })?;
    let mut response = json!({"producer":tak_core::cli_json::PRODUCER, "schema":1, "saved":save && !replay,
        "group":group, "op":op, "result":result});
    response.as_object_mut().unwrap().append(info.as_object_mut().unwrap());
    if op == "set" && matches!(group.as_str(), "channel" | "emg") {
        response["device_checked"] = json!(false);
        response["device_source"] = json!(DEVICE_NAMES);
        response["device_field"] = json!("[0].devices.analog[].name");
        response["title_source"] = json!(DEVICE_TITLES);
        response["title_field"] = json!("device");
        response["notice"] = json!(format!("촬영 파일과 장치 이름을 대조하지 않았어요. {DEVICE_NAMES}으로 이름을 확인해 주세요. 표시 이름은 {DEVICE_TITLES}의 device에 있어요."));
    }
    Ok(response)
}

fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, String> {
    serde_json::from_value(v.clone()).map_err(|_| "설정 항목의 형식을 확인해 주세요.".into())
}

fn text(v: &Value) -> Result<&str, String> {
    v.as_str().filter(|s| !s.chars().any(char::is_control)).ok_or("한 줄로 적어 주세요.".into())
}

fn name(v: &Value) -> Result<&str, String> {
    let n = text(v)?;
    if n.trim().is_empty() { return Err("이름이 비어 있어요.".into()); }
    Ok(n)
}

fn access(s: &mut Settings, root: &Path, op: &str, group: &str, r: &Request) -> Result<Value, String> {
    let list = op == "list";
    let set = op == "set";
    let remove = op == "remove";
    let key = if list || matches!(group, "channel" | "emg") { "" }
        else if group == "server" { r.key.as_str().ok_or("서버 별명을 확인해 주세요.")? }
        else { name(&r.key)? };
    let value = &r.value;
    let receipt = |before: Value, after: Value| if set || remove {
        json!({"old":before, "value":after})
    } else { before };
    match group {
        "order" => {
            if list { return Ok(json!({"legacy":s.marker_order,"orders":s.marker_orders})); }
            let conventional = key.eq_ignore_ascii_case(marker_order::CONVENTIONAL);
            let order = |s: &Settings| {
                if conventional && s.marker_orders.contains_key(marker_order::SIDES[0]) {
                    json!(marker_order::SIDES.iter().flat_map(|side| s.marker_order_for(side)).collect::<Vec<_>>())
                } else { json!(s.marker_order_for(key)) }
            };
            let old = order(s);
            if set {
                let mut names: Vec<String> = decode(value)?;
                let count = names.len();
                marker_order::clean(&mut names);
                if count != names.len() { return Err("중복되거나 빈 마커 이름이 있어요.".into()); }
                let scope = marker_order::saved_scope(&s.marker_orders, key).cloned().unwrap_or_else(|| key.into());
                if conventional {
                    for side in marker_order::SIDES { s.marker_orders.remove(side); }
                }
                s.marker_orders.insert(scope, names);
                if conventional { marker_order::migrate_columns(s); }
            } else if remove {
                marker_order::reset_scope(&mut s.marker_orders, key, s.marker_order.is_empty());
            }
            Ok(receipt(old, order(s)))
        }
        "folder" => {
            if list { return Ok(json!({"roots":s.workspace_roots,"names":s.workspace_names})); }
            let path = PathBuf::from(key);
            let mut ws = Workspace::new(Default::default());
            ws.restore(s.workspace_roots.iter().map(PathBuf::from).collect(),
                s.workspace_names.iter().map(|(p,n)| (PathBuf::from(p), n.clone())).collect());
            if (set || remove) && (ws.roots().len() != s.workspace_roots.len() || ws.names().count() != s.workspace_names.len()) {
                return Err("다른 폴더 설정이 사라져요. workspace_roots와 workspace_names를 확인해 주세요.".into());
            }
            let shown = |ws: &Workspace| if ws.roots().contains(&path) {
                json!(ws.names().find(|(p,_)| *p == &path).map_or("", |(_,n)| n.as_str()))
            } else { Value::Null };
            let old = shown(&ws);
            if set {
                if old.is_null() && (!path.is_absolute() || !path.is_dir() || !matches!(ws.add_root(path.clone()), AddRoot::Added)) {
                    return Err("추가할 폴더의 전체 경로와 폴더 수를 확인해 주세요.".into());
                }
                ws.set_name(&path, text(value)?);
            } else if remove {
                if !ws.remove_root(&path) { return Err("저장된 폴더가 아니에요.".into()); }
                s.workspace_open.retain(|p| Path::new(p) != path);
            }
            s.workspace_roots = ws.roots().iter().map(|p| p.to_string_lossy().into_owned()).collect();
            s.workspace_names = ws.names().map(|(p,n)| (p.to_string_lossy().into_owned(), n.clone())).collect();
            Ok(receipt(old, shown(&ws)))
        }
        "start" if key == "graph" || list => {
            let old = json!(s.graph_start());
            if set {
                let layout = if value.is_string() {
                    s.graph_layouts().into_iter().find(|l| l.name == value.as_str().unwrap()).ok_or("저장된 배치가 없어요.")?
                } else { checked_layout(value)? };
                s.graph_start = Some(layout);
            } else if remove { s.graph_start = None; }
            Ok(receipt(old, json!(s.graph_start())))
        }
        "layout" => {
            let layouts = s.graph_layouts();
            if list { return Ok(json!(layouts)); }
            let at = layouts.iter().position(|l| l.name == key);
            let old = json!(at.map(|i| &layouts[i]));
            if set {
                let layout = checked_layout(value)?;
                if layout.name != key || key.trim() != key || key.chars().count() > 64 {
                    return Err("배치의 key와 value.name을 같은 이름으로 써 주세요. 앞뒤 공백 없이 64자까지예요.".into());
                }
                s.change_graph_layouts(Preset::Save(layout));
            } else if remove {
                s.change_graph_layouts(Preset::Delete(at.ok_or("저장된 배치가 없어요.")?));
            }
            Ok(receipt(old, json!(s.graph_layouts().iter().find(|l| l.name == key))))
        }
        "channel" => {
            if list { return Ok(json!(s.channel_names)); }
            let (device, ch): (String, usize) = decode(&r.key)?;
            if device.trim().is_empty() { return Err("장치 이름을 확인해 주세요.".into()); }
            let read = |s: &Settings| json!(s.channel_names.get(&device).and_then(|t| t.get(&ch)));
            let old = read(s);
            if set || remove {
                let n = if remove { "" } else { text(value)? };
                if n.chars().count() > 64 { return Err("별명은 64자까지 쓸 수 있어요.".into()); }
                let table = s.channel_names.entry(device.clone()).or_default();
                channel_table::set_short_name(table, ch, n);
                if table.is_empty() { s.channel_names.remove(&device); }
            }
            Ok(receipt(old, read(s)))
        }
        "emg" => {
            if list { return Ok(json!(s.emg_bindings)); }
            let (device, person): (DeviceSignature, Option<String>) = decode(&r.key)?;
            let who = person.as_deref();
            let old = json!(s.emg_bindings.get(&device, who));
            if set { s.emg_bindings.save(device.clone(), who, decode(value)?)?; }
            else if remove {
                if let Some(p) = who { s.emg_bindings.follow(&device, p); }
                else { s.emg_bindings.save(device.clone(), None, vec![])?; }
            }
            Ok(receipt(old, json!(s.emg_bindings.get(&device, who))))
        }
        "hotkey" => {
            let snapshot = comment_types::read(comment_types::path(Some(root)).as_deref());
            if snapshot.is_broken() { return Err("메모 종류를 읽을 수 없어요.".into()); }
            let types = &snapshot.types;
            let keys = &mut s.comment_hotkeys;
            if list { return Ok(hotkeys::shortcuts(types, keys, r.search.as_deref().unwrap_or(""))); }
            if !types.names().any(|n| n == key) { return Err("메모 종류를 확인해 주세요.".into()); }
            let old = json!(keys.get(key));
            if set || remove { hotkeys::set_shortcut(types, keys, key, if set { Some(text(value)?) } else { None })?; }
            Ok(receipt(old, json!(keys.get(key))))
        }
        "server" => {
            if list {
                let aliases: BTreeSet<_> = s.ssh_platforms.keys().chain(s.ssh_python.keys()).collect();
                let mut rows = serde_json::Map::new();
                for key in aliases.into_iter().filter(|k| host_alias(k)) {
                    rows.insert(key.clone(), server(s, key)?);
                }
                return Ok(Value::Object(rows));
            }
            if !host_alias(key) { return Err("서버 별명을 확인해 주세요.".into()); }
            let old = server(s, key)?;
            if set {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Server { platform: String, python: String, #[serde(default)] withheld: Vec<String> }
                let next: Server = decode(value)?;
                if !matches!(next.platform.as_str(), "linux" | "windows") || !executable(&next.python, &next.platform) {
                    return Err("서버 환경과 Python 실행 파일을 확인해 주세요.".into());
                }
                let hidden = old["withheld"].as_array().cloned().unwrap_or_default();
                if !next.withheld.is_empty() && json!(next.withheld) != json!(hidden) {
                    return Err("숨긴 항목이 달라졌어요. 다시 확인해 주세요.".into());
                }
                if hidden.contains(&json!("explicit")) && !next.python.is_empty() {
                    return Err("숨긴 명령을 바꾸려면 먼저 remove로 지워 주세요.".into());
                }
                let mut manager = SshManager::new(&Default::default(), Default::default());
                manager.add_host(key);
                manager.set_platform(key, &next.platform);
                manager.set_python(key, &next.python)?;
                s.ssh_platforms.extend(manager.platform_overrides.drain());
                if !hidden.contains(&json!("explicit")) {
                    let remembered = s.ssh_python.remove(key).and_then(|p| p.remembered);
                    s.ssh_python.extend(manager.python_settings.drain());
                    if remembered.is_some() {
                        s.ssh_python.entry(key.into()).or_default().remembered = remembered;
                    }
                }
            } else if remove {
                s.ssh_platforms.remove(key);
                s.ssh_python.remove(key);
            }
            Ok(receipt(old, server(s, key)?))
        }
        _ => Err("설정 종류를 확인해 주세요.".into()),
    }
}

// Only an interpreter, never arbitrary arguments, credentials or remembered commands.
fn executable(s: &str, platform: &str) -> bool {
    if s.is_empty() { return true; }
    let Ok(tokens) = tak_core::remote::python_tokens(s, platform) else { return false };
    if !tokens[1..].iter().all(|t| matches!(t.as_str(), "-3" | "-u" | "-I" | "-B")) {
        return false;
    }
    let lower = tokens[0].to_ascii_lowercase();
    let path = lower.strip_suffix(".exe").unwrap_or(&lower);
    let leaf = path.rsplit(['/', '\\']).next().unwrap_or("");
    path.chars().all(|c| c.is_alphanumeric() || " /\\:._-".contains(c))
        && (leaf == "py" || leaf.strip_prefix("python").is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.')))
}

fn server(s: &Settings, key: &str) -> Result<Value, String> {
    let python = s.ssh_python.get(key).and_then(|p| p.explicit.as_deref()).unwrap_or("");
    if !s.ssh_platforms.contains_key(key) && !s.ssh_python.contains_key(key) { return Ok(Value::Null); }
    let platform = s.ssh_platforms.get(key).map(String::as_str).unwrap_or("linux");
    if !matches!(platform, "linux" | "windows") { return Err("서버 환경을 확인해 주세요.".into()); }
    let mut withheld = Vec::new();
    let shown = if executable(python, platform) { python } else {
        withheld.push("explicit");
        ""
    };
    if s.ssh_python.get(key).is_some_and(|p| p.remembered.is_some()) {
        withheld.push("remembered");
    }
    let mut row = json!({"platform":platform, "python":shown});
    if !withheld.is_empty() { row["withheld"] = json!(withheld); }
    Ok(row)
}

// Keep unknown fields for the loss check. Only expand defaults written by the window.
fn layout_defaults(value: &mut Value, preset: bool) -> Result<(), CommandError> {
    if preset {
        if value.get("chosen").is_some_and(|v| !v.is_boolean()) {
            return Err(Argument("chosen 값은 true 또는 false예요.".into()));
        }
        value["chosen"] = json!(true);
    }
    for cell in value.get_mut("cells").and_then(Value::as_array_mut).into_iter().flatten() {
        for (variant,field) in [("Marker","binding"), ("Com","front")] {
            if let Some(data) = cell.get_mut(variant).and_then(Value::as_object_mut) {
                data.entry(field).or_insert(Value::Null);
            }
        }
    }
    Ok(())
}

fn changed_field(a: &Value, b: &Value) -> String {
    match (a,b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                if x.get(k) != y.get(k) { return format!(".{k}{}",changed_field(&a[k],&b[k])); }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                if x.get(i) != y.get(i) { return format!("[{i}]{}",changed_field(&a[i],&b[i])); }
            }
        }
        _ => {}
    }
    String::new()
}

fn checked_layout(value: &Value) -> Result<Layout, String> {
    let mut layout: Layout = serde_json::from_value(value.clone())
        .map_err(|e| format!("배치의 name, rows, cols, cells 형식을 확인해 주세요. {e}"))?;
    let original = layout.clone();
    layout.normalize();
    if layout != original {
        let field = changed_field(&json!(original), &json!(layout));
        return Err(format!("배치의 value{field} 값이 달라져요. 행과 열, 칸 수를 확인해 주세요."));
    }
    Ok(layout)
}

#[test]
fn settings_keep_geometry_and_block_two_normal_windows() {
    let root = tak_core::test_support::TempDir::new("settings_guard");
    let path = root.join("app.ron");
    let windows = root.join("windows");
    let first = instances::register(Some(&windows), false).unwrap();
    let second = instances::shared_settings(&root).unwrap();
    let outer = std::collections::BTreeMap::from([(eframe::APP_KEY, "(speed:0.75,)"), ("window", "keep")]);
    std::fs::write(&path, ron::to_string(&outer).unwrap()).unwrap();
    let request = root.join("request.json");
    std::fs::write(&request, r#"{"key":"extra","value":["B","A"]}"#).unwrap();
    let args = ["set".into(), "order".into(), "--from".into(), request.display().to_string()];
    assert!(execute(&root, &args).is_err());
    drop(first);
    assert!(execute(&root, &args).is_err());
    drop(second);
    let guard = instances::shared_settings(&root).unwrap();
    assert!(execute(&root, &args).is_err());
    drop(guard);
    assert_eq!(execute(&root, &args).unwrap()["saved"], true);
    let bytes = std::fs::read(&path).unwrap();
    let saved: std::collections::BTreeMap<String,String> = ron::de::from_bytes(&bytes).unwrap();
    assert_eq!(saved["window"], "keep");
    let decoded = crate::pictures::shot_output::decode_settings(&bytes).unwrap();
    assert_eq!(decoded.speed, 0.75);
    assert_eq!(decoded.marker_order_for("extra"), ["B","A"]);
    let bad = ron::to_string(&std::collections::BTreeMap::from([
        (eframe::APP_KEY, r#"(graph_layouts:Some(["invalid"]),)"#)
    ])).unwrap();
    std::fs::write(&path, &bad).unwrap();
    assert!(execute(&root, &args).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
    std::fs::write(&path, b"broken").unwrap();
    assert!(execute(&root, &args).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"broken");
}

#[test]
fn settings_use_window_conflicts_and_server_checks() {
    let root = tak_core::test_support::TempDir::new("settings_keys");
    let mut s = Settings::default();
    let keys = access(&mut s, &root, "list", "hotkey", &Request::default()).unwrap();
    let rows = keys.as_array().unwrap();
    assert!(rows.iter().any(|r| r["editable"] == false));
    for row in rows { assert_eq!(row["editable"], !row["key"].is_null()); }
    let r = Request { key: keys[0]["key"].clone(), value: json!("Space"), search: None };
    assert!(!r.key.is_null());
    assert!(access(&mut s, &root, "set", "hotkey", &r).is_err());
    assert!(s.comment_hotkeys.is_empty());
    let mut r = Request { key: json!("demo"), value: json!({"platform":"linux","python":"python3 --token x"}), search: None };
    assert!(access(&mut s, &root, "set", "server", &r).is_err());
    assert!(s.ssh_python.is_empty());
    r.value["python"] = json!("python3");
    assert_eq!(access(&mut s, &root, "set", "server", &r).unwrap()["value"], r.value);
}
