use super::*;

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
    assert!(errors.iter().any(|e| e.contains("missing value for --read-actions")));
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
        assert!(errors.iter().any(|e| e.contains(reason)), "{errors:?}");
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
