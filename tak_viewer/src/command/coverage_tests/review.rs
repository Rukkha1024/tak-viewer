#[test]
fn planted_untyped_actions_and_reasons() {
    let mut inv = Inventory::default();
    inv.scan("tak_core::edit", "enum Action { Process }".parse().unwrap(),false,false);
    let errors = check_help(&inv,"id,action,command,class,reason,sources","");
    assert!(errors.iter().any(|e| e.contains("tak_core::edit.Process")));
    assert!(!allowed("new","gap","not built yet"));
    assert!(!allowed("new","gap","pending: later"));

    inv.viewer.extend(["--send","--frame"].map(String::from));
    let bad = "id,action,command,class,reason,sources\nX,Seek,tak_viewer --send PID --frame bad,full,,manual";
    assert!(check_help(&inv,bad,"tak_viewer --send PID --frame N").iter()
        .any(|e| e.contains("invalid example")));
}

use super::*;

#[test]
fn copied_channel_command() {
    let settings = entry("--settings");
    let ch = &settings["groups"]["channel"];
    assert_eq!(ch["source"], "--summary FILE --json");
    assert_eq!(ch["selector"], "[0].devices.analog[].channels");
    assert_eq!(ch["device_source"], "--dump-device-signal FILE DEVICE CHANNEL raw OUT.json");
    assert_eq!(ch["device_field"], "device");
    assert_eq!(ch["confirm"], "--settings get channel --from row.json");
    assert_eq!(ch["field"], "result");
}

#[test]
fn positional_outputs() {
    for (cmd,index) in [("--dump",2),("--dump-fast",2),("--dump-device-signal",5),("--screenshot",1)] {
        let item = entry(cmd);
        let path = &item["destination"];
        assert_eq!(path["position"],index,"{cmd}");
        for key in ["writes_path","creates","replaces"] { assert_eq!(path[key],true,"{cmd}"); }
    }
}

// Walk every field. Syntax and help are grammar, not runnable examples.
#[test]
fn copied_commands_have_expected_destinations() {
    use serde_json::Value;
    fn collect<'a>(node:&'a Value, lines:&mut Vec<&'a str>) {
        match node {
            Value::Object(map) => for (key,v) in map {
                if !matches!(key.as_str(),"help"|"syntax"|"requires_example") { collect(v,lines); }
            },
            Value::Array(items) => for v in items { collect(v,lines); },
            Value::String(s) if s.starts_with("tak_viewer ") ||
                (s.starts_with("--") && s.contains(' ')) => lines.push(s),
            _ => {}
        }
    }
    let list = super::super::catalogue::list(&crate::usage());
    let entries = list["commands"].as_array().unwrap();
    let mut lines = vec![];
    collect(&list,&mut lines);
    assert!(lines.len()>=entries.len()+2);
    for line in lines {
        let args = line.strip_prefix("tak_viewer ").unwrap_or(line);
        commands::parse_example(&format!("tak_viewer {args}")).unwrap_or_else(|e|panic!("{line}: {e}"));
        let words = args.strip_prefix("--headless ").unwrap_or(args).split_whitespace().collect::<Vec<_>>();
        let name = if words[0].starts_with("--") {words[0]} else {"open"};
        let entry = entries.iter().find(|e| e["name"]==name).unwrap();
        let mut paths = vec![];
        if let Some(i) = entry["destination"]["position"].as_u64() {
            if let Some(path) = words.get(i as usize) { paths.push(*path); }
            else { assert_eq!(entry["destination"]["value_optional"],true,"{line}"); }
        }
        for option in entry["options"].as_array().unwrap() {
            if option["writes_path"]!=true { continue; }
            for pair in words.windows(2) {
                if option["name"]==pair[0] && !pair[1].starts_with("--") { paths.push(pair[1]); }
            }
        }
        // Independent expected operands. An accidental suffix after --json must fail.
        let expected: &[&str] = match name {
            "--dump"|"--dump-fast"|"--dump-device-signal"|"--biomech" => &["OUT.json"],
            "--action-log-demo" => &["OUT_DIR"],
            "--anatomy-probe" => &["probe"],
            "--anatomy-window" => &["OUT"],
            "--activity-numbers" => &["OUT.jsonl"],
            "--body-numbers" => &["stretch.jsonl"],
            "--overlay-numbers" => &["distances.jsonl"],
            "--capture"|"--check"|"--export-c3d-batch"|"--to-takm" => &["output"],
            "--edit" => &["NEW.takm"],
            "--reconstruct" => &["NEW.takm"],
            "--export-c3d"|"--save-c3d" => &["OUT.c3d"],
            "--screenshot" => &["shot.png"],
            "--send" if words.contains(&"--picture") => &["OUT.png"],
            "--ssh-open"|"--ssh-workspace" => &["OUT.png"],
            _ => &[],
        };
        assert_eq!(paths,expected,"{line}");
    }
}

#[test]
fn batch_folder() {
    assert_eq!(entry("--export-c3d-batch")["destination"]["folder_must_exist"],true);
    let send = entry("--send");
    assert!(send["options"].as_array().unwrap().iter().any(|o|o["name"]=="--export-c3d-batch" && o["folder_must_exist"]==true));
}

#[test]
fn shot_prerequisites() {
    for cmd in ["--screenshot","--bench"] {
        let item = entry(cmd);
        let option = |flag:&str| item["options"].as_array().unwrap().iter().find(|o|o["name"]==flag).unwrap();
        assert_eq!(option("--device-grid")["allowed"],serde_json::json!(["1x1","2x2","3x3","4x4"]));
        assert!(option("--graph-enlarge")["condition"].as_str().unwrap().contains("--graph-cells"));
        if cmd=="--screenshot" { assert!(option("--shot-marker-menu")["condition"].as_str().unwrap().contains("--select")); }
    }
}

#[test]
fn working_endpoints() {
    for cmd in ["--export-c3d","--export-c3d-batch","--send"] {
        let item = entry(cmd);
        let opt = item["options"].as_array().unwrap().iter().find(|o|o["name"]=="--frames").unwrap();
        assert!(opt["condition"].as_str().unwrap().contains("--working-range"),"{cmd}");
    }
}


#[test]
fn reviewer_mutations() {
    let mut inv = Inventory::default();
    inv.scan("tak_core", "pub fn review_new_processing() {}".parse().unwrap(),false,false);
    assert!(inv.actions.is_empty(), "helper names alone are outside the inventory");
    let header = "id,action,command,class,reason,sources";
    let unrelated = format!("{header}\nB85,Version,tak_viewer --version,full,,Fn.tak_core.review_new_processing");
    assert!(check(&inv,&unrelated).iter().any(|s| s.contains("stale action Fn.")));
    let broken = TABLE.replace("B21,Read warnings,tak_viewer --summary FILE --json",
        "B21,Read warnings,tak_viewer --summary FILE --frames nonsense --json");
    assert_ne!(broken,TABLE);
    assert!(check(&inv,&broken).iter().any(|s| s.contains("B21: invalid example")));
    inv.actions.insert("Key.Undo".into());
    inv.actions.insert("Key.New".into());
    let extra = format!("{header}\nA15,Undo,tak_viewer --send PID --undo,partial,pending: later,Key.Undo|Key.New");
    assert!(check(&inv,&extra).iter().any(|s|s.contains("new pending source")));
    let done = extra.replace("partial,pending: later","full,");
    inv.viewer.extend(["--send","--undo"].map(String::from));
    assert!(check_help(&inv,&done,"tak_viewer --send PID --undo").is_empty());
}

#[test]
fn every_write_is_visible() {
    let catalogue = super::super::catalogue::list(&crate::usage());
    for item in catalogue["commands"].as_array().unwrap() {
        if item["effects"].as_array().unwrap().iter().any(|e| e=="write") { continue; }
        assert!(item["options"].as_array().unwrap().iter().all(|o| o.get("writes_path").is_none()));
        assert!(matches!(item["name"].as_str().unwrap(), "--version"|"--help"|"--commands"|
            "--list-windows"|"--list-takes"|"--numbers"|"--read-actions"|"--bench-load"|"--bench-progress"));
    }
    for name in ["--only","--read-actions"] {
        assert_eq!(entry(name)["codes"], serde_json::json!([0,1,2]));
    }
}

fn entry(name: &str) -> serde_json::Value {
    super::super::catalogue::list(&crate::usage())["commands"].as_array().unwrap()
        .iter().find(|v| v["name"] == name).unwrap().clone()
}

#[test]
fn output_path_contract() {
    for (name, optional, replace) in [("--verify-takm",false,false),("--list-comments",false,true),
        ("--list-comment-types",true,true),("--summary",true,true),("--biomech",true,true)] {
        let item = entry(name);
        assert!(item["effects"].as_array().unwrap().iter().any(|v| v=="write"), "{name}");
        let opt = item["options"].as_array().unwrap().iter().find(|v| v["name"]=="--json").unwrap();
        assert_eq!(opt["type"],"path");
        assert_eq!(opt.get("value_optional"), optional.then_some(&serde_json::Value::Bool(true)));
        assert_eq!(opt["creates"],true);
        assert_eq!(opt.get("replaces"),replace.then_some(&serde_json::Value::Bool(true)));
    }
}

#[test]
fn reject_nonsense_frames() {
    assert!(commands::parse_example(
        "tak_viewer --summary FILE --frames nonsense --json").is_err());
}

#[test]
fn gesture_and_summary_domains() {
    for name in ["--bench-pan","--bench-paging","--bench-value-zoom","--bench-time-zoom"] {
        let item = entry(name);
        let options = item["options"].as_array().unwrap();
        for key in ["--bench-size","--bench-overlay","--bench-play","--bench-window"] {
            assert!(options.iter().any(|o|o["name"]==key),"{name} {key}");
        }
        assert_eq!(options.iter().find(|o| o["name"]=="--graph-layout").unwrap()["allowed"],
            serde_json::json!(["channels","combined"]));
        for layout in ["channels","combined"] {
            commands::parse_example(&format!("tak_viewer {name} 8 FILE --graph-layout {layout} --bench-overlay FILE2 --bench-size 800x600 --bench-play 2 --bench-window 10")).unwrap();
        }
        assert!(commands::parse_example(&format!("tak_viewer {name} 8 FILE --graph-layout tracks")).is_err());
    }
    assert!(entry("--summary")["options"].as_array().unwrap().iter()
        .any(|o| o["name"]=="--frames" && o["condition"].as_str().unwrap_or("").contains("--xyz")));
}

#[test]
fn settings_requests() {
    let settings = entry("--settings");
    assert_eq!(settings["groups"].as_object().unwrap().len(),8);
    assert_eq!(settings["dry_run"],serde_json::json!(["set","remove"]));
    assert_eq!(settings["groups"]["channel"]["example"]["key"][1],0);
    let root = tak_core::test_support::TempDir::new("catalogue_settings");
    let request = root.join("request.json");
    for (group, spec) in settings["groups"].as_object().unwrap() {
        std::fs::write(&request,spec["example"].to_string()).unwrap();
        let args = [spec["operation"].as_str().unwrap().into(),group.clone(),"--from".into(),
            request.display().to_string()];
        crate::command::settings::execute(&root,&args).unwrap_or_else(|e| panic!("{group}: {e:?}"));
    }
    std::fs::write(&request, settings["groups"]["channel"]["set"].to_string()).unwrap();
    let args = ["set".into(),"channel".into(),"--from".into(),request.display().to_string(),"--dry-run".into()];
    crate::command::settings::execute(&root,&args).unwrap();
    assert!(!root.join("app.ron").exists());
}

#[test]
fn examples_reach_expanded_and_scrolled_views() {
    for (id, required) in [
        ("B73", &["--anatomy-panel", "--anatomy-expand GROUP"][..]),
        ("B83", &["--shot-help-bottom"][..]),
        ("D05", &["--ssh-workspace-expand"][..]),
        ("A43", &["--install-update --dry-run"][..]),
    ] {
        let row = TABLE.lines().map(cells).find(|row| row[0] == id).unwrap();
        for flag in required {
            assert!(row[2].contains(*flag), "{id} needs {flag}");
        }
    }
}

#[test]
fn action_log_example_reads_counts_from_a_log() {
    let row = TABLE.lines().map(cells).find(|row| row[0] == "B79").unwrap();
    assert_eq!(row[2], "tak_viewer --send PID --start-recording");
    assert_eq!(row[3], "full");
    let counts = TABLE.lines().map(cells).find(|row| row[0] == "B79k").unwrap();
    assert_eq!(counts[2], "tak_viewer --read-actions LOG --counts");
    let mut inv = Inventory::default();
    inv.scan("main", include_str!("../../main.rs").parse().unwrap(), false, false);
    inv.scan("reader", include_str!("../read_actions.rs").parse().unwrap(), false, false);
    inv.scan("sender", include_str!("../send.rs").parse().unwrap(), false, false);
    let usage = crate::usage();
    let mut help = commands::Help::new(&usage);
    let mut errors = Vec::new();
    help.example(&inv, "B79", &row[2], &mut errors);
    help.example(&inv, "B79k", &counts[2], &mut errors);
    assert!(errors.is_empty(), "{errors:?}");
    help.example(&inv, "B79", "tak_viewer --read-actions --counts", &mut errors);
    assert!(errors.iter().any(|e| e.contains("invalid example")));
}

#[test]
fn selected_fit_names_markers() {
    assert!(TABLE.lines().find(|s| s.starts_with("B40,")).unwrap().contains("--select "));
}

#[test]
fn examples_include_operands() {
    for id in ["B53", "B54", "B55", "B56", "B80", "B88"] {
        assert!(TABLE.lines().find(|s| s.starts_with(id)).unwrap().contains(" FILE"), "{id}");
    }
}

#[test]
fn direct_and_generated_controls() {
    for source in [
        r#"response.context_menu(|ui| {for (label,enabled,command) in [("Probe key",true,RowAction::Edit)] {ui.add_enabled(enabled,egui::Button::new(label));}});"#,
        r#"ready(ui, true, "New channels", &|| Some(Edit::Load(Layout::channels())));"#,
        r#"if ctx.input(|input| input.key_pressed(Key::F6)) {run();}"#,
        r#"match event { egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } if !busy => close(), _ => () }"#,
        r#"match event { Event::Key { key: Key::V, pressed: false, .. } => paste(), _ => () }"#,
    ] {
        let mut inv = Inventory::default();
        inv.scan("mod",source.parse().unwrap(),false,false);
        assert!(!inv.actions.is_empty(), "{source}");
    }
}

#[test]
fn iterator_flag() {
    let mut inv = Inventory::default();
    inv.scan("takes", r#"args.next_if_eq(&"--find");"#.parse().unwrap(), false, false);
    assert!(inv.viewer.contains("--find"));
    inv.scan("takes", r#"if arg == "--list-takes" {}"#.parse().unwrap(), false, false);
    let usage = "tak_viewer --list-takes DIR [--find TEXT]";
    let table = "id,action,command,class,reason,sources\n1,Find,tak_viewer --list-takes DIR --find TEXT,full,,manual";
    assert!(check_help(&inv, table, usage).is_empty());
    assert!(check_help(&inv, &table.replace(" --find TEXT", ""), usage).is_empty());
    assert!(check_help(&inv, table, &format!("{usage}\ntak_viewer --new FILE"))[0].contains("--new"));
}

#[test]
fn reject_only() {
    let mut inv = Inventory::default();
    inv.scan("mod", r#"if arg == "--reject-only" {return Err("bad");}"#.parse().unwrap(),false,false);
    let table = "id,action,command,class,reason,sources\n1,X,tak_viewer --reject-only,full,,manual";
    assert!(check(&inv, table).iter().any(|s| s.contains("unknown flag --reject-only")));
}

#[test]
fn missing_command() {
    assert!(check(&Inventory::default(), "id,action,command,class,reason,sources")
        .iter().any(|s| s.contains("--version")));
}

#[test]
fn broken_examples() {
    let mut inv = Inventory::default();
    inv.viewer.extend(["--screenshot","--capture","--fit","--bench-pan","--size","--crop-panel"].map(String::from));
    let usage = "tak_viewer --screenshot OUT [--size WxH] [--crop-panel NAME]\ntak_viewer --bench-pan N FILE\ntak_viewer --capture FILE --fit selected";
    for (bad, reason) in [
        ("--capture FILE --fit selected", "needs --select"),
        ("--screenshot OUT", "missing FILE"),
        ("--screenshot OUT --size --crop-panel NAME FILE", "missing value for --size"),
        ("--screenshot OUT FILE --crop-panel", "missing value for --crop-panel"),
        ("--bench-pan FILE", "missing FILE"),
    ] {
        let mut errors = Vec::new();
        commands::Help::new(usage).example(&inv, "X", &format!("tak_viewer {bad}"), &mut errors);
        assert!(errors.iter().any(|e| e.contains(reason) || e.contains("invalid example")), "{errors:?}");
    }
}

#[test]
fn distinct_modules() {
    let mut inv = Inventory::default();
    for path in ["ui::a::panel", "ui::b::panel"] {
        inv.scan(path, "enum Action { Show }".parse().unwrap(),false,false);
    }
    assert_eq!(inv.actions.len(), 2);
    let diagnostic = check_help(&inv, "id,action,command,class,reason,sources", "");
    assert!(diagnostic[0].contains("docs/cli-coverage.csv"));
    assert!(diagnostic[0].contains("ui::a::panel:1"));
    assert!(diagnostic[0].contains("|ui::a::panel.Show"));
}

#[test]
fn sampled_declarations() {
    for id in ["A11","A12","A13","A14","A25","A34","A38","A39","A40","B08","B09","B50","B52","B53","B54"] {
        assert!(!TABLE.lines().find(|s| s.starts_with(id)).unwrap().ends_with(",manual"), "{id}");
    }
}

/// Commands, settings and JSON blocks of the guide that no longer work.
fn guide_errors(guide: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let help: std::collections::BTreeSet<_> = super::super::catalogue::flags(&crate::usage()).map(str::to_owned).collect();
    for flag in super::super::catalogue::flags(guide).filter(|flag| !help.contains(*flag)) {
        errors.push(format!("missing flag {flag}"));
    }
    for line in guide.lines().flat_map(|line| line.split('`')).filter(|part| part.starts_with("tak_viewer ")) {
        // Parsing reads the manifest and looks for the files of its example.
        let line = line.replace("tabs.json", "TABS.json");
        if let Err(why) = commands::parse_example(&line) { errors.push(format!("{line}: {why}")); }
    }
    let controls = crate::app::layout::control_catalog();
    for setting in guide.split("--set ").skip(1).filter_map(|rest| rest.split(['`', ' ', '\n']).next()) {
        let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
        let switch = controls["on_off"].as_array().unwrap().iter().any(|known| known == name);
        if !(switch && matches!(value, "on" | "off") || controls["values"][name].is_string() && !value.is_empty()) {
            errors.push(format!("missing setting {setting}"));
        }
    }
    let dir = tak_core::test_support::TempDir::new("agent_window_guide");
    let blocks: Vec<_> = guide.split("```json\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
    if blocks.is_empty() { errors.push("no tabs example".into()); }
    for block in blocks {
        let file = dir.join("tabs.json");
        std::fs::write(&file, block).unwrap();
        let args = ["--only", "--from", file.to_str().unwrap()].map(str::to_owned);
        if let Err(why) = crate::command::window::parse(&args) { errors.push(format!("tabs example: {why}")); }
    }
    errors
}

#[test]
fn the_window_guide_names_only_what_works() {
    let guide = super::super::catalogue::WINDOW_GUIDE;
    assert_eq!(guide_errors(guide), Vec::<String>::new());
    assert_eq!(entry("--only")["guide"], guide, "printed by --commands only");
    for word in ["--span", "--list-windows --wait", "\"span\"", "\"overlays\"", "`all`", "Yellow", "Green", "Comments"] {
        assert!(guide.contains(word), "{word}");
    }
    for (from, to, expected) in [
        ("--timeout 120", "--time-out 120", "missing flag --time-out"),
        ("names=on", "name=on", "missing setting name=on"),
        ("names=on", "names=yes", "missing setting names=yes"),
        ("\"span\": \"1200-1250\",", "", "tabs example"),
        ("\"span\": \"600-640\"", "\"span\": \"640-600\"", "tabs example"),
        ("\"select\": \"LKNE\"", "\"marker\": \"LKNE\"", "tabs example"),
        ("--only --span 600-640 --select", "--only --select", "tak_viewer --only --select"),
    ] {
        let errors = guide_errors(&guide.replacen(from, to, 1));
        assert!(errors.iter().any(|error| error.contains(expected)), "{from} → {to}: {errors:?}");
    }
}
