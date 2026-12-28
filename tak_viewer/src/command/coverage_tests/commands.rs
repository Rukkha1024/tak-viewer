use super::{Inventory, Names};
use std::collections::BTreeMap;

impl Inventory {
    pub(super) fn flag(&mut self, module: &str, flag: &str) {
        let set = if module == "tak_core::bin::tak_ssh" { &mut self.ssh } else { &mut self.viewer };
        set.insert(flag.to_owned());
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
        let mut file = false;
        let mut skip = 0;
        let mut primary = None;
        for (i, &word) in args.iter().enumerate().skip(1) {
            if !word.starts_with("--") {
                if i >= skip && matches!(word, "FILE" | "FILE.takm" | "FILE.tak") { file = true; }
                continue;
            }
            let flag = word.split('=').next().unwrap();
            if viewer && self.commands.contains(flag) {
                // SSH commands use --screenshot as an output option.
                if primary.is_none() {
                    primary = Some(flag);
                    self.required.remove(flag);
                }
            }
            let valid = if viewer { inv.viewer.contains(flag) && self.flags.contains(flag) }
                else { inv.ssh.contains(flag) };
            if !valid {
                errors.push(format!("{id}: unknown flag {flag} (check parser and --help)"));
                continue;
            }
            let count = match flag {
                "--range" if primary == Some("--send") => 2,
                "--tab" if primary == Some("--send") => 1,
                "--send" => 1,
                "--read-actions" | "--watch-actions" | "--edit-recording" => 1,
                "--relink" => 2,
                "--start-recording" | "--stop-recording" if primary == Some("--send") => 0,
                "--remove-recording" => 2,
                "--counts" | "--all" if primary == Some("--read-actions") => 0,
                "--undo" | "--redo" | "--save" | "--next" | "--previous" | "--close" | "--exit"
                    if primary == Some("--send") => 0,
                "--open" | "--edit" | "--save-as" | "--discard" if primary == Some("--send") => 1,
                "--state" | "--clear-range" | "--save" => 0,
                "--bench-value-zoom" | "--bench-pan" | "--bench-time-zoom" | "--bench-paging"
                | "--bench" | "--bench-edit" | "--screenshot" | "--export-c3d"
                | "--anatomy-probe" | "--ssh-list" | "--ssh-open" | "--ssh-workspace"
                | "--list-takes" | "--convert-folder" | "--export-c3d-batch" => 1,
                "--anatomy-window" => 3,
                "--ssh-test-progress" => 2,
                "--headless" | "--json" | "--verify" | "--tab" | "--envelope" | "--no-pictures"
                | "--reverse-playing" | "--select-visible" | "--scene-follow" | "--no-names"
                | "--com" | "--com-auto-dir" | "--internal" | "--anatomy" | "--anatomy-xray"
                | "--anatomy-stretch" | "--anatomy-panel" | "--anatomy-about" | "--comments"
                | "--joint-bars" | "--emg-colors"
                | "--regions" | "--bench-record-actions" | "--shot-help" | "--shot-comment-types"
                | "--shot-help-bottom" | "--ssh-workspace-expand"
                | "--display-com" | "--ssh-save" | "--dry-run" => 0,
                _ if !viewer || self.commands.contains(flag) => 0,
                _ => 1,
            };
            if let Some((_, value)) = word.split_once('=') {
                if value.is_empty() { errors.push(format!("{id}: missing value for {flag}")); }
            } else if count > 0 {
                skip = i + 1 + count;
                if args.len() < skip || args[i+1..skip].iter().any(|s| s.starts_with("--")) {
                    errors.push(format!("{id}: missing value for {flag}"));
                }
            }
        }
        if viewer && !file && !args.iter().any(|s| matches!(*s,
            "--help" | "--version" | "--read-actions" | "--watch-actions" | "--edit-recording" | "--remove-recording" | "--list-comment-types" | "--list-windows" | "--shot-help"
            | "--settings" | "--comment-types" | "--check-update" | "--install-update"
            | "--shot-comment-types" | "--anatomy-window" | "--ssh-list" | "--ssh-workspace"
            | "--ssh-open" | "--ssh-test-progress" | "--convert-folder" | "--list-takes" | "--send")) && args != ["tak_viewer", "FOLDER"] {
            errors.push(format!("{id}: missing FILE"));
        }
        if args.windows(2).any(|p| p == ["--fit", "selected"]) && !args.contains(&"--select") {
            errors.push(format!("{id}: selected fit needs --select NAME"));
        }
        if args.contains(&"--ssh-open") && !args.windows(2).any(|p| p == ["--ssh-path", "FILE"]) {
            errors.push(format!("{id}: remote open needs --ssh-path FILE"));
        }
    }
}
