//! `--update-takm`: rewrite ordinary layout 1 or layout 2 TAKM files to the compact form.

use crate::storage::workspace;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tak_core::cli_args::{self, CommandError};
use tak_core::takm::{self, UpdateOutcome, UpdateRefusal};

pub(crate) const USAGE: &str = "\
tak_viewer --update-takm FILE... [--dry-run]
Update ordinary TAKM files to the compact form in place. Print one result line per file.
Dry run checks sizes without writing. Exit 1 if any file is refused.";

struct Options {
    files: Vec<PathBuf>,
    dry_run: bool,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn resolve_arg(value: &str) -> PathBuf {
    let server = value.contains("://") || value.starts_with("ssh:") || value.starts_with("@ssh");
    if server { PathBuf::from(value) } else { workspace::resolve_path(value) }
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut files = Vec::new();
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" if !dry_run => dry_run = true,
            "--dry-run" => return Err("--dry-run는 한 번만 쓸 수 있어요.".into()),
            flag if flag.starts_with("--") => return Err(format!("알 수 없는 옵션이에요. ({flag})")),
            value => files.push(resolve_arg(value)),
        }
    }
    if files.is_empty() {
        return Err("TAKM 파일이 없어요".into());
    }
    Ok(Options { files, dry_run })
}

fn result_line(path: &Path, outcome: UpdateOutcome, dry_run: bool) -> (String, bool) {
    let name = path.display();
    match outcome {
        UpdateOutcome::Updated { before, after } => {
            let status = if dry_run { "would-update" } else { "updated" };
            (format!("{status}: {name} ({before} -> {after} bytes)"), false)
        }
        UpdateOutcome::AlreadyCurrent => (format!("already-current: {name}"), false),
        UpdateOutcome::WouldGrow { before, after } => (format!("would-grow: {name} ({before} -> {after} bytes)"), false),
        UpdateOutcome::Refused(reason) => (format!("refused: {name}: {reason}"), true),
    }
}

fn execute(options: &Options) -> (i32, Vec<String>) {
    let cancelled = AtomicBool::new(false);
    let mut lines = Vec::with_capacity(options.files.len());
    let mut refused = false;
    for path in &options.files {
        let outcome = takm::update_form(path, options.dry_run, &cancelled, None);
        let (line, bad) = result_line(path, outcome, options.dry_run);
        refused |= bad;
        lines.push(line);
    }
    (if refused { 1 } else { 0 }, lines)
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let options = parse(args).map_err(CommandError::Argument)?;
        let (code, lines) = execute(&options);
        for line in lines { println!("{line}"); }
        Ok(code)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tak_core::sample_tak::{sample_full_body_tak, sample_tak_for_label_assignments, standing_marker};
    use tak_core::test_support::{args, TempDir};

    fn layout1(dir: &TempDir, name: &str, tak: &[u8]) -> PathBuf {
        let path = dir.join(name);
        takm::write(&mut fs::File::create(&path).unwrap(), tak, "sample.tak", "test").unwrap();
        path
    }

    fn full_body(frames: u32) -> Vec<u8> {
        sample_full_body_tak(frames, |name, _| Some(standing_marker(name, 0.0)))
    }

    #[test]
    fn parses_files_and_dry_run() {
        let options = parse(&args(&["a.takm", "b.takm", "--dry-run"])).unwrap();
        assert_eq!(options.files, [PathBuf::from("a.takm"), PathBuf::from("b.takm")]);
        assert!(options.dry_run);
        let options = parse(&args(&["--dry-run", "a.takm"])).unwrap();
        assert_eq!(options.files, [PathBuf::from("a.takm")]);
        assert!(options.dry_run);
        let options = parse(&args(&["a.takm"])).unwrap();
        assert!(!options.dry_run);
        for bad in ["", "--dry-run", "--unknown a.takm", "a.takm --dry-run --dry-run"] {
            assert!(parse(&args(&bad.split_whitespace().collect::<Vec<_>>())).is_err(), "{bad}");
        }
    }

    #[test]
    fn dry_run_writes_nothing_then_updates_and_reports_already_current() {
        let dir = TempDir::new("update_takm_cli");
        let path = layout1(&dir, "walk.takm", &full_body(120));
        let before = fs::read(&path).unwrap();
        let options = |dry_run| Options { files: vec![path.clone()], dry_run };
        let (code, lines) = execute(&options(true));
        assert_eq!(code, 0);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("would-update: "), "{}", lines[0]);
        assert!(lines[0].ends_with(" bytes)"), "{}", lines[0]);
        assert_eq!(fs::read(&path).unwrap(), before, "dry run writes nothing");
        let (code, lines) = execute(&options(false));
        assert_eq!(code, 0);
        assert!(lines[0].starts_with("updated: "), "{}", lines[0]);
        let after = fs::read(&path).unwrap();
        assert!(after.len() < before.len(), "compact {} ordinary {}", after.len(), before.len());
        assert!(takm::first_points(&path, &AtomicBool::new(false)).unwrap().is_some());
        let (code, lines) = execute(&options(false));
        assert_eq!(code, 0);
        assert!(lines[0].starts_with("already-current: "), "{}", lines[0]);
        assert_eq!(fs::read(&path).unwrap(), after);
    }

    #[test]
    fn growing_file_reports_would_grow_without_writing() {
        let dir = TempDir::new("update_takm_grow");
        let path = layout1(&dir, "small.takm", &sample_tak_for_label_assignments());
        let before = fs::read(&path).unwrap();
        let (code, lines) = execute(&Options { files: vec![path.clone()], dry_run: false });
        assert_eq!(code, 0);
        assert!(lines[0].starts_with("would-grow: "), "{}", lines[0]);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn refusal_keeps_file_and_other_files_still_process() {
        let dir = TempDir::new("update_takm_refuse");
        let raw = dir.join("raw.tak");
        let bytes = full_body(120);
        fs::write(&raw, &bytes).unwrap();
        let missing = dir.join("missing.takm");
        let good = layout1(&dir, "good.takm", &bytes);
        let (code, lines) = execute(&Options { files: vec![raw.clone(), missing.clone(), good.clone()], dry_run: false });
        assert_eq!(code, 1);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("refused: ") && lines[0].contains(UpdateRefusal::NotTakm.to_string().as_str()), "{}", lines[0]);
        assert!(lines[1].starts_with("refused: ") && lines[1].contains(UpdateRefusal::Missing.to_string().as_str()), "{}", lines[1]);
        assert!(lines[2].starts_with("updated: "), "{}", lines[2]);
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        assert!(!missing.exists());
        assert!(fs::read(&good).unwrap().len() < bytes.len());
    }

    #[test]
    fn run_returns_2_for_bad_arguments() {
        assert_eq!(run(&args(&["--unknown", "a.takm"])), 2);
        assert_eq!(run(&args(&[])), 2);
    }
}