use super::{Inventory, Names};
use std::collections::BTreeMap;

impl Inventory {
    pub(super) fn flag(&mut self, module: &str, flag: &str) {
        if module != "tak_core::bin::tak_ssh" { self.viewer.insert(flag.to_owned()); }
    }
}

pub(super) struct Help<'a> {
    flags: Names,
    commands: Names,
    required: BTreeMap<&'a str, usize>,
}

impl<'a> Help<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        let flags = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .filter(|s| s.starts_with("--")).map(str::to_owned).collect();
        let mut required = BTreeMap::new();
        for (line, s) in text.lines().enumerate() {
            let Some((_, args)) = s.split_once("tak_viewer ") else { continue };
            let mut words = args.split_whitespace().map(|s| s.trim_matches(['[', ']']));
            if let Some(flag) = words.find(|s| *s != "--headless").filter(|s| s.starts_with("--")) {
                required.insert(flag, line + 1);
            }
        }
        let commands = required.keys().map(|s| s.to_string()).collect();
        Self { flags, commands, required }
    }

    pub(super) fn missing(self, errors: &mut Vec<String>) {
        for (flag, line) in self.required {
            errors.push(format!("missing command {flag} in --help line {line}. Add ID,Action,tak_viewer {flag} ARGS,full,,manual"));
        }
    }

    pub(super) fn example(&mut self, inv: &Inventory, id: &str, cmd: &str, errors: &mut Vec<String>) {
        let args: Vec<_> = cmd.split_whitespace().collect();
        let viewer = match args[0] {
            "tak_viewer" => true,
            "tak_ssh" => false,
            _ => { errors.push(format!("{id}: unknown executable")); return; }
        };
        if cmd.contains(['[', ']', '|', '…']) || cmd.contains("...") {
            errors.push(format!("{id}: supply one complete invocation"));
        }
        if viewer {
            if let Some(flag) = args.iter().find(|flag| self.commands.contains(**flag)) {
                self.required.remove(*flag);
            }
            for flag in args.iter().filter(|s| s.starts_with("--")) {
                let flag = flag.split('=').next().unwrap();
                if !inv.viewer.contains(flag) || !self.flags.contains(flag) {
                    errors.push(format!("{id}: unknown flag {flag} (check parser and --help)"));
                }
            }
        }
        if let Err(e) = parse_example(cmd) { errors.push(format!("{id}: invalid example {e}")); }
        if args.windows(2).any(|p| p == ["--fit", "selected"]) && !args.contains(&"--select") {
            errors.push(format!("{id}: selected fit needs --select NAME"));
        }
        if args.contains(&"--ssh-open") && !args.windows(2).any(|p| p == ["--ssh-path", "FILE"]) {
            errors.push(format!("{id}: remote open needs --ssh-path FILE"));
        }
    }
}

// Resolve only template operands. No viewer, network or take reader is started.
pub(super) fn parse_example(command: &str) -> Result<(),String> {
    use crate::command::*;
    use std::fs;
    let dir = tak_core::test_support::TempDir::new("catalogue_args");
    let fixture = |name: &str, data: &str| {
        let path = dir.join(name);
        fs::write(&path,data).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let mut words = command.split_whitespace();
    let exe = words.next().ok_or("missing executable")?;
    let remote_conversion = command.contains("--to-takm --ssh-open");
    let args: Vec<String> = words.map(|s| match s {
        "FILE" if remote_conversion => "sample.tak".into(),
        "FILE" | "example.takm" | "FILE.takm" => fixture("sample.takm",""),
        "FILE2" | "FILE3" | "FILE4" => fixture(&format!("{s}.takm"),""),
        "MAP" => fixture("map.json","[]"),
        "COPY.ron" => fixture("copy.ron",&format!(r#"{{"{0}":"()"}}"#,eframe::APP_KEY)),
        "TABS.json" => fixture("tabs.json",r#"[{"files":["sample.takm"],"span":"10-20"}]"#),
        "REQUESTS.json" => fixture("requests.json",r#"[{"frame":1}]"#),
        "EDITS.json" => fixture("edits.json",r#"[{"op":"delete","tracks":["LKNE"],"range":[4,6]}]"#),
        "A" if command.contains("--range ") => "1".into(),
        "B" if command.contains("--range ") => "2".into(),
        "KG" => "70".into(), "M" => "1.7".into(), "ROLE=NAME" => "LKNE=LKNE".into(),
        "PID" | "F" | "N" => "1".into(), "FRAMES" => "300".into(),
        "A-B" => "1-10".into(), "SECONDS" => "30".into(),
        "DEVICE" | "CHANNEL" => "0".into(), "CHAIN" => "raw".into(),
        "IDS" => "external_oblique".into(), "PLATFORM" => "linux".into(),
        "FOLDER" => "/tak_viewer_agent_test_example".into(), "STATIC" => "static.takm".into(), "NAME" => "LKNE".into(),
        "DIR" | "output" => dir.to_str().unwrap().into(),
        other => other.into(),
    }).collect();
    let require = |ok: bool| if ok { Ok(()) } else { Err(format!("invalid example {command}")) };
    if exe=="tak_ssh" { return require(tak_core::cli_args::ssh_command(&args)); }
    require(exe=="tak_viewer")?;
    let headless = args.first().is_some_and(|s| s=="--headless");
    let all = &args[usize::from(headless)..];
    let (head,a) = all.split_first().ok_or("missing command")?;
    if ssh_edit::matches(all) { return ssh_edit::validate_args(all); }
    match head.as_str() {
        "--version" | "--help" => require(a.is_empty() && !headless),
        "--commands" => {
            require(!headless)?;
            super::super::catalogue::query(&crate::usage(), a).map(|_| ())
        }
        "--summary" => tak_core::summary_command::validate_args(a),
        "--biomech" => tak_core::biomech_command::validate_args(a),
        "--numbers" => tak_core::numbers_command::validate_args(a),
        "--verify-takm" => tak_core::takm::verify::validate_args(a),
        "--to-takm" => tak_core::takm::parse_args(a).map(|_| ()),
        "--convert-folder" => tak_core::takm::convert_folder::parse_folder(a).map(|_|()).map_err(|e|format!("{e:?}")),
        "--list-comments" | "--add-comments" | "--edit-comments" | "--delete-comments" =>
            tak_core::comment_command::validate_args(all),
        "--list-comment-types" => crate::comment_types::parse_list(a).map(|_|()).map_err(|e| e.1),
        "--settings" => settings::parse(a).map(|_|()).map_err(|e|format!("{e:?}")),
        "--comment-types" => types::validate_args(a),
        "--activity-numbers" => activity::validate_args(a),
        "--body-numbers" | "--overlay-numbers" => frames::validate_args(a,head=="--body-numbers"),
        "--check" => check::validate_args(a),
        "--send" => send::parse(a).map(|_|()),
        "--only" | "--list-windows" => require(window::parse(all)?.is_some()),
        "--edit" => edit::validate_args(a),
        "--update-takm" => update_takm::validate_args(a),
        "--reconstruct" => reconstruct::validate_args(a),
        "--read-actions" => read_actions::validate_args(a),
        "--remove-recording" => remove_recording::validate_args(a),
        "--watch-actions" | "--edit-recording" => recording::parse(a,head=="--edit-recording").map(|_|()),
        "--list-takes" => takes::validate_args(a),
        "--check-update" | "--install-update" => require(update::parse(all).is_some_and(|r|r.is_ok())),
        "--export-c3d" | "--export-c3d-batch" if headless =>
            tak_core::c3d::command::path_indices(a,head=="--export-c3d-batch").map(|_|()),
        "--save-c3d" if headless => tak_core::c3d::command::parse_save(a).map(|_|()).map_err(|e|format!("{e:?}")),
        "--ssh-open" | "--ssh-list" => ssh_probe::validate_args(&args),
        "--ssh-workspace" => ssh_probe::parse_workspace(&args).map(|_|()),
        "--ssh-test-progress" if headless => ssh_progress_probe::validate_args(a),
        "--dump" | "--dump-fast" => require(tak_core::dump::parse_args(all).is_some()),
        "--dump-device-signal" => crate::device_filter::dump_paths(a).map(|_|()),
        "--bench-load" => bench_load::parse(all).map(|_|()),
        "--bench-edit" => crate::app::edit_bench::validate_args(a),
        "--bench-progress" => require(crate::take_progress::valid_bench(a)),
        "--bench" if generated() => picture(args,headless,true),
        "--bench" => crate::bench_inputs(all,0).map(|_|()),
        "--action-log-demo" => require(crate::demo_args(a).is_some()),
        "--anatomy-window" => require(crate::anatomy::probe::valid_window(a)),
        "--anatomy-probe" if headless => crate::anatomy::probe::parse_output(a).map(|_|()),
        "--capture" => {
            let mut capture = all.to_vec();
            crate::anatomy::driver::parse_args(&mut capture,false)?;
            if generated() { crate::com_display::take_command(&mut capture)?; }
            require(crate::capture::parse(&capture)?.is_some())
        }
        "--screenshot" => {
            if help_shot::parse(&args)?.is_some() { return Ok(()); }
            if generated() { return picture(args,headless,false); }
            let mut shot = vec!["tak_viewer".to_string()];
            shot.extend(args);
            crate::anatomy::driver::parse_args(&mut shot,false)?;
            shot.retain(|s| s!="--headless");
            crate::ui::graph::tracks::parse_probe(&mut shot,false)?;
            let (request, files) = crate::shot::parse_command(&shot[1..])?;
            require(request.is_some() && !files.is_empty() && files.iter().all(|s|!s.starts_with("--")))
        }
        s if headless::graph_gesture::Gesture::parse(s).is_some() => headless::graph_gesture::validate_args(a),
        s if !s.starts_with('-') => crate::shot::parse_command(all).map(|_|()),
        _ => Err(format!("unknown command {head}")),
    }
}

fn generated() -> bool { std::env::var_os("VIEWER_CATALOGUE_CHILD").is_some() }

// These startup readers install process-wide previews. Only run in the isolated test.
fn picture(args: Vec<String>, headless: bool, bench: bool) -> Result<(),String> {
    let mut a = vec!["tak_viewer".to_owned()];
    a.extend(args);
    crate::desktop_drop::take_preview(&mut a)?;
    crate::graph_cells::take_probe(&mut a)?;
    crate::graph_cells::take_graph_probe(&mut a)?;
    crate::device_filter::take_probe(&mut a)?;
    crate::anatomy::driver::parse_args(&mut a,false)?;
    crate::take_ssh_demo(&mut a)?;
    a.retain(|s|s!="--headless");
    crate::angle_display::take_command(&mut a)?;
    crate::ui::explorer::progress_mark::take_demo(&mut a,headless)?;
    crate::ui::explorer::menu::take_preview(&mut a,headless)?;
    crate::com_display::take_command(&mut a)?;
    crate::ui::graph::tracks::parse_probe(&mut a,false)?;
    crate::pictures::c3d_sample::take(&mut a,headless)?;
    if bench {
        let (overlays,mut args) = crate::shot::take_overlays(&a);
        crate::take_bench_options(&mut args)?;
        if args.iter().any(|s|s.starts_with("--") && !matches!(s.as_str(),"--bench"|"--bench-record-actions")) {
            return Err(format!("unparsed {args:?}"));
        }
        return crate::bench_inputs(&args[1..],overlays.len()).map(|_|());
    }
    crate::app::edit::label_shot::take_probe(&mut a,headless)?;
    crate::app::edit::scene_menu::take_probe(&mut a,headless)?;
    crate::app::layout::tab_shot::TabShot::take(&mut a,headless)?;
    let (shot,files) = crate::shot::parse_command(&a[1..])?;
    if shot.is_none() || files.iter().any(|s|s.starts_with("--")) {
        return Err(format!("unparsed {files:?}"));
    }
    Ok(())
}
