//! Compare the audit with Rust declarations. Read tokens, so comments, formatting,
//! nested fields, platform attributes and help strings don't define commands.
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{collections::BTreeSet, fs, path::Path};

use super::catalogue::{TABLE, cells};
type Names = BTreeSet<String>;
mod review;
mod commands;
mod generated;

#[derive(Default)]
struct Inventory {
    locations: std::collections::BTreeMap<String, String>,
    actions: Names,
    viewer: Names,
}

fn strings(stream: TokenStream) -> Vec<String> {
    let mut result = Vec::new();
    for token in stream {
        match token {
            TokenTree::Literal(s) => result.push(s.to_string().trim_matches('"').to_owned()),
            TokenTree::Group(g) => result.extend(strings(g.stream())),
            _ => {}
        }
    }
    result
}

fn variants(file: &str, name: &str) -> Option<String> {
    match (file, name) {
        ("menu" | "tak_viewer::ui::explorer::menu", "Command") => Some("Explorer".into()),
        ("tak_viewer::model::camera::preset", "Preset") => Some("Camera".into()),
        ("tak_viewer::storage::ssh", "Command") => Some("SshCommand".into()),
        ("tak_viewer::command::window", "Command") => Some("WindowCommand".into()),
        ("tak_core::comment_command", "Command") => Some("CommentCommand".into()),
        ("tak_viewer::ui::graph::cells", "Edit") => Some("GraphEdit".into()),
        ("tak_viewer::ui::graph::cells", "Preset") => Some("GraphPreset".into()),
        (_, "Action") => Some(file.into()),
        (_, "MarkerCommand" | "DefinitionEdit" | "MotionKind") => Some(name.into()),
        (_, key) if key.ends_with("Action") && !matches!(key, "UiAction" | "MarkersOnlyAction") =>
            Some(key.into()),
        _ => None,
    }
}

#[test]
fn declaration_locations_survive_generic_parameters_and_repeated_keys() {
    let mut inv = Inventory::default();
    let file = "tak_core::comment_command";
    inv.scan(file, r#"
        enum Command<'a> { List(&'a str) }
        fn table<'a>() {
            i.key_pressed(Key::F6);
            j.key_pressed(Key::F6);
        }
    "#.parse().unwrap(), false, false);
    for (key, line) in [("CommentCommand.List", 2), ("Direct.table.F6", 4), ("Direct.table.F6#2", 5)] {
        assert_eq!(inv.locations[key], format!("{file}:{line}"));
    }
}

fn menu_label(args: TokenStream) -> Option<String> {
    let labels = strings(args.clone());
    if let Some(label) = labels.iter().find(|s| !s.starts_with('{')) {
        return Some(label.trim().split(" (").next().unwrap().to_owned());
    }
    // Runtime row labels come from the corresponding table or enum.
    args.into_iter().filter_map(|t| match t {
        TokenTree::Ident(id) if id.to_string().chars().all(|c| c.is_uppercase() || c == '_') =>
            Some(id.to_string()),
        _ => None,
    }).next()
}

impl Inventory {
    fn declare(&mut self, file: &str, token: &TokenTree, key: String) {
        self.locations.insert(key.clone(), format!("{file}:{}", token.span().start().line));
        self.actions.insert(key);
    }

    fn scan(&mut self, file: &str, stream: TokenStream, menu: bool, pattern: bool) {
        self.scan_scope(file, stream, menu, "", pattern);
    }

    fn scan_scope(&mut self, file: &str, stream: TokenStream, menu: bool, function: &str, pattern: bool) {
        let tokens: Vec<_> = stream.into_iter().collect();
        let words: Vec<_> = tokens.iter().map(|t| match t {
            TokenTree::Group(_) => String::new(),
            _ => t.to_string(),
        }).collect();
        let mut skip_test = false;
        let mut pending_fn = None;
        let mut pending_enum = None;
        for (i, t) in tokens.iter().enumerate() {
            let prev = |n| i.checked_sub(n).map_or("", |j| words[j].as_str());
            let next = |n| words.get(i + n).map_or("", String::as_str);
            if skip_test {
                if words[i] == ";" || matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace) {
                    skip_test = false;
                }
                continue;
            }
            if let TokenTree::Literal(_) = t {
                let flag = words[i].trim_matches('"').trim_end_matches('=');
                let compared = prev(1) == "=" && matches!(prev(2), "=" | "!");
                let arm = matches!(next(1), "|" | "if") || (next(1) == "=" && next(2) == ">");
                if flag.starts_with("--") && !flag.contains(' ') && (pattern || compared || arm || prev(2)=="flag" && prev(1)==":") {
                    self.flag(file, flag);
                }
            }

            if words[i] == "fn" && !next(1).is_empty() { pending_fn = Some(next(1)); }
            if words[i] == "enum" { pending_enum = Some(next(1)); }
            if words[i] == ";" { pending_fn = None; pending_enum = None; }
            let TokenTree::Group(group) = t else { continue };
            let inner = group.stream();
            if prev(1) == "#" {
                skip_test = matches!(inner.to_string().as_str(), "cfg (test)" | "test");
                continue;
            }
            if group.delimiter() == Delimiter::Brace && pending_enum.is_some() {
                if let Some(prefix) = variants(file, pending_enum.take().unwrap()) {
                    let mut start = true;
                    for token in inner {
                        if start && matches!(token, TokenTree::Ident(_)) {
                            self.declare(file, &token, format!("{prefix}.{token}"));
                            start = false;
                        }
                        if token.to_string() == "," { start = true; }
                    }
                }
                continue;
            }
            // Read the initializer (= [...] or = &[...]), never the slice type.
            let initializer = prev(1) == "=" || (prev(1) == "&" && prev(2) == "=");
            if group.delimiter() == Delimiter::Bracket && initializer {
                let statement = words[..i].rsplit(|w| w == ";").next().unwrap();
                for (name, prefix) in [("CORE", "Key"), ("SIDE_TOGGLES", "Menu")] {
                    if statement.windows(2).any(|w| w == ["const", name]) {
                        for row in inner.clone() {
                            if let TokenTree::Group(tuple) = row {
                                let label = strings(tuple.stream()).into_iter()
                                    .find(|s| s.starts_with(char::is_alphabetic)).expect("binding name");
                                let key = if name == "CORE" { &label } else { label.split(" (").next().unwrap() };
                                self.declare(file, t, format!("{prefix}.{key}"));
                            }
                        }
                    }
                }
            }
            // Context-menu labels and ready layouts can reuse an existing action.
            if menu && prev(1) == "in" && group.delimiter() == Delimiter::Bracket {
                for row in inner.clone() {
                    if let TokenTree::Group(tuple) = &row {
                        let values = tuple.stream().into_iter().collect::<Vec<_>>();
                        if values.iter().any(|v| matches!(v, TokenTree::Ident(id) if id == "RowAction")) {
                            if let Some(TokenTree::Literal(label)) = values.first() {
                                self.declare(file, &row, format!("Menu.{}", label.to_string().trim_matches('"')));
                            }
                        }
                    }
                }
            }
            if prev(1) == "ready" {
                let args = inner.clone().into_iter().collect::<Vec<_>>();
                if let Some([TokenTree::Literal(label)]) = args.split(|v| v.to_string() == ",").nth(2) {
                    self.declare(file, t, format!("Layout.{}", label.to_string().trim_matches('"')));
                }
            }
            // Direct event handlers also dispatch on Key::X in guarded match arms.
            // Ignore synthetic events used to drive captures.
            let event_arm = !pattern && group.delimiter() == Delimiter::Brace
                && prev(4) == "Event" && prev(3) == ":" && prev(2) == ":" && prev(1) == "Key"
                && (next(1) == "if" || (next(1) == "=" && next(2) == ">"));
            if event_arm || matches!(prev(1), "key_pressed" | "key_down" | "key_released" | "consume_key" | "count_and_consume_key" | "loose_key") {
                let args: Vec<_> = inner.clone().into_iter().map(|x| x.to_string()).collect();
                for key in args.windows(4).filter(|w| w[..3] == ["Key", ":", ":"]) {
                    let owner = match function {
                        "show" => format!("{}.show", file.rsplit("::").next().unwrap()),
                        "" => file.into(),
                        name => name.into(),
                    };
                    let base = format!("Direct.{owner}.{}", key[3]);
                    let mut name = base.clone();
                    let mut count = 1;
                    while self.actions.contains(&name) {
                        count += 1;
                        name = format!("{base}#{count}");
                    }
                    self.declare(file, t, name);
                }
            }
            let submenu = prev(1) == "menu_button";
            let button = matches!(prev(1), "button" | "checkbox" | "option")
                || (prev(1) == "new" && prev(4) == "Button");
            if submenu || (menu && button) {
                let args = if submenu {
                    inner.clone().into_iter().take_while(|t| t.to_string() != ",").collect()
                } else { inner.clone() };
                if let Some(label) = menu_label(args) {
                    if !matches!(label.as_str(), "File" | "View" | "Help" | "···") {
                        self.declare(file, t, format!("Menu.{label}"));
                    }
                }
            }
            let menu_fn = group.delimiter() == Delimiter::Brace
                && matches!(prev(2), "draw_scene_marker_menu" | "view_overlay_menu" | "camera_menu");
            let owner = if group.delimiter() == Delimiter::Brace {
                pending_fn.take().unwrap_or(function)
            } else { function };
            let test_flag = matches!(prev(1), "Some" | "strip_prefix" | "next_if_eq")
                || (prev(1) == "!" && prev(2) == "matches");
            self.scan_scope(file, inner, menu || menu_fn || submenu || prev(1) == "context_menu", owner, test_flag);
        }
    }



    fn read(&mut self, dir: &Path) {
        let crate_dir = dir.canonicalize().unwrap();
        let name = crate_dir.parent().unwrap().file_name().unwrap().to_str().unwrap();
        self.read_module(dir, name);
    }

    fn read_module(&mut self, dir: &Path, parent: &str) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let stem = path.file_stem().unwrap().to_str().unwrap();
            if stem == "tests" || stem.ends_with("_tests") { continue; }
            if path.is_dir() {
                self.read_module(&path, &format!("{parent}::{stem}"));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let source = fs::read_to_string(&path).unwrap();
                let tokens = source.parse().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                let module = if matches!(stem, "mod" | "main" | "lib") {
                    parent.to_owned()
                } else { format!("{parent}::{stem}") };
                self.scan(&module, tokens, false, false);
            }
        }
    }
}


fn check(inv: &Inventory, table: &str) -> Vec<String> {
    check_help(inv, table, &crate::usage())
}

// Frozen ceilings. Completing a row only changes the CSV.
const PENDING: &[(&str,&str)] = &[
    ("A15", "Key.Undo"),
    ("A16", "Key.Redo"),
    ("A28", "manual"),
    ("A43", "tak_viewer::platform::update.Build|tak_viewer::platform::update.Decline"),
    ("B19", "Explorer.ShowWorkspace|Explorer.ShowFiles|Explorer.CopyPath|Explorer.CopyName|Key.Copy Path|Key.Show in File Explorer|Menu.Copy WSL Path"),
    ("B80", "tak_viewer::ui::marker_order.GoToLabeling|Key.Toggle Left Panels|Key.Toggle Right Panels|Key.Toggle Bottom Panels|Menu.Left Panels|Menu.Bottom Panels|Menu.Right Panels|Menu.Reset Layout"),
    ("A47", "WsAction.CommitName|Explorer.Cut|Explorer.Copy|Explorer.Paste|Explorer.Rename|Explorer.Delete|Explorer.NewFolder|Key.Copy|Key.Cut|Key.Paste|Direct.clipboard_keys.V"),
    ("C02", "LabelingAction.SetMode|LabelingAction.SetIncrement|LabelingAction.SetLinkTo3d|LabelingAction.SetBackward|LabelingAction.SetForward|LabelingAction.SetFragment|LabelingAction.SetSpikeLimit|LabelingAction.SetGapLimit|LabelingAction.StepLabel|Key.Toggle QuickLabel|Key.Next Label|Key.Previous Label"),
    ("C03", "DeckAction.GotoComment|ListAction.Select|ListAction.MultiSelect|ListAction.Goto|ListAction.Sort|Key.Next Comment Type"),
    ("C06", "SshAction.Notice|SshAction.Failure|SshAction.Menu|Menu.Python Command…|SshCommand.Stop|Direct.path_input.Enter|Direct.ssh.show.Escape|Direct.ssh.show.Enter|Direct.frame.Escape"),
];

fn allowed(id: &str, class: &str, reason: &str) -> bool {
    if class == "full" { return true; }
    let Some((code, detail)) = reason.split_once(": ") else { return false };
    !detail.trim().is_empty() && match code {
        "user" => matches!(id, "A32" | "A33" | "A41" | "A44") && matches!(class,"excluded"|"gap"),
        "pointer" => class=="gesture" && matches!(id,"B07"|"B81"|"C07"),
        "screen" => matches!(class,"gap"|"partial") && matches!(id,"B56"|"B96"|"C01"|"C05"|"C08"),
        "automatic" => id=="C09" && class=="excluded",
        "pending" => PENDING.iter().any(|(name,_)| *name==id),
        _ => false,
    }
}

fn check_help(inv: &Inventory, table: &str, usage: &str) -> Vec<String> {
    let mut commands = commands::Help::new(usage);
    let mut errors = Vec::new();
    let mut sources = Names::new();
    let mut ids = Names::new();
    let mut lines = table.lines();
    assert_eq!(lines.next(), Some("id,action,command,class,reason,sources"));
    for line in lines {
        let row = cells(line);
        let [id, action, command, class, reason, keys] = row.as_slice() else {
            panic!("expected six columns: {line}");
        };
        if id.trim().is_empty() || action.trim().is_empty() || !ids.insert(id.clone()) {
            errors.push(format!("{id}: missing action or invalid ID"));
        }
        let has_command = !command.trim().is_empty();
        let explained = !reason.trim().is_empty();
        let valid = match class.as_str() {
            "full" => has_command,
            "partial" => has_command && explained,
            "excluded" | "gap" | "gesture" => !has_command && explained,
            _ => false,
        };
        if !valid || !allowed(id,class,reason) { errors.push(format!("{id}: check class, command and reason")); }
        if reason.starts_with("pending: ") && !PENDING.iter().any(|&(name, allowed)| {
            name == id && keys.split('|').all(|key| allowed.split('|').any(|s| s==key))
        }) {
            errors.push(format!("{id}: new pending source {keys}"));
        }
        if keys != "manual" {
            for key in keys.split('|') {
                if !inv.actions.contains(key) { errors.push(format!("{id}: stale action {key}")); }
                if !sources.insert(key.to_owned()) { errors.push(format!("{id}: repeated source {key}")); }
            }
        }
        if !has_command { continue; }
        commands.example(inv, id, command, &mut errors);
    }
    commands.missing(&mut errors);

    for missing in inv.actions.difference(&sources) {
        let site = inv.locations.get(missing).map_or("fixture", String::as_str);
        errors.push(format!("missing row for {missing} declared at {site}. Add {missing} to sources or append |{missing}"));
    }
    errors.into_iter().map(|e| format!("docs/cli-coverage.csv: {e}")).collect()
}



#[test]
fn full_examples_use_their_own_command_options() {
    let catalogue = super::catalogue::list(&crate::usage());
    let mut errors = Vec::new();
    // Help::example checks every table row in declarations_match_coverage.
    for entry in catalogue["commands"].as_array().unwrap() {
        let line = entry["example"].as_str().unwrap();
        if let Err(e) = commands::parse_example(line) { errors.push(format!("{line}: {e}")); }
    }
    assert!(errors.is_empty(),"{}",errors.join("\n"));
    for bad in ["--edit FILE --from x", "--summary FILE --orbit x","--summary FILE --undo",
                "--biomech FILE --rate typo","--only --span all --frame typo FILE","--only FILE","--commands extra",
                "--summary FILE --markers A,B --frames 1,2 --json", "--settings list order --dry-run",
                "--bench-pan 8 FILE --graph-layout tracks", "--verify-takm FILE --json",
                "--list-comments FILE --json"] {
        assert!(commands::parse_example(&format!("tak_viewer {bad}")).is_err(),"{bad}");
    }
}

#[test]
fn declarations_match_coverage() {
    let mut inv = Inventory::default();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    inv.read(&root.join("src"));
    inv.read(&root.join("../tak_core/src"));
    let errors = check(&inv, TABLE);
    assert!(errors.is_empty(), "docs/cli-coverage.csv\n{}", errors.join("\n"));
}

#[test]
fn rejects_drift() {
    let mut inv = Inventory::default();
    inv.scan("menu", r#"
        enum Command { Open }
        const CORE: &[(&str, Key)] = &[("Seek", Key::S)];
        fn parse(s: &str) { match s { "--summary" => (), _ => () } }
        fn help() { println!("--typo"); }
    "#.parse().unwrap(), false, false);
    let ok = "id,action,command,class,reason,sources\n1,Open,tak_viewer --summary FILE,full,,Explorer.Open\nC01,Seek,,gap,screen: Window only,Key.Seek";
    let run = |table: &str| check_help(&inv, table, "tak_viewer --summary");
    assert_eq!(run(ok), Vec::<String>::new());
    for (from, to, expected) in [
        ("\nC01,Seek,,gap,screen: Window only,Key.Seek", "", "missing row for Key.Seek"),
        ("Explorer.Open", "manual", "missing row for Explorer.Open"),
        ("--summary", "--summary --typo", "unknown flag --typo"),
        ("Key.Seek", "Key.Seek|Key.Gone", "stale action Key.Gone"),
        ("Window only", "", "check class, command and reason"),
    ] {
        let errors = run(&ok.replace(from, to));
        assert!(errors.iter().any(|e| e.contains(expected)), "{errors:?}");
        println!("{}", errors[0]);
    }
}
