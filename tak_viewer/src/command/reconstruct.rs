//! `--reconstruct`: write a new compact TAKM whose markers are the saved first points.

pub(crate) const OUTPUT_PATH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--out", optional: false, replace: false,
};

use crate::storage::workspace;
use same_file::Handle;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tak_core::cli_args::{self, CommandError, ValuePolicy};
use tak_core::edit::label::CreationStreams;
use tak_core::edit::save::{FileVersion, SaveRequest, TakmSave};
use tak_core::edit::{EditDocument, EditSelection, PreparedInput};
use tak_core::takm::{self, UpdateRefusal};
use tak_core::{cli_json, c3d, tak, take_paths};

pub(crate) const USAGE: &str = "\
tak_viewer --reconstruct FILE.takm --out NEW.takm [--dry-run]
Replace every marker with the compact first points of FILE.takm. Remove all names.
Keep Comments and Progress. Print a JSON receipt. Dry run checks without writing.";

struct Options {
    source: PathBuf,
    out: PathBuf,
    dry_run: bool,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn is_server_text(value: &str) -> bool {
    value.contains("://") || value.starts_with("ssh:") || value.starts_with("@ssh")
}

fn is_server_path(path: &Path) -> bool {
    is_server_text(&path.to_string_lossy())
        || path.components().next().is_some_and(|part| part.as_os_str() == "@ssh")
}

fn resolve_arg(value: &str) -> PathBuf {
    if is_server_text(value) { PathBuf::from(value) } else { workspace::resolve_path(value) }
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let source = resolve_arg(cli_args::next_value(&mut args, "--reconstruct", ValuePolicy::NonEmpty)?);
    let mut out = None;
    let mut dry_run = false;
    while let Some(flag) = args.next() {
        match flag {
            key if key == OUTPUT_PATH.flag && out.is_none() => {
                let value = cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty)?;
                out = Some(resolve_arg(value));
            }
            "--dry-run" if !dry_run => dry_run = true,
            "--out" | "--dry-run" => return Err(format!("{flag}는 한 번만 쓸 수 있어요.")),
            _ => return Err(format!("알 수 없는 옵션이에요. ({flag})")),
        }
    }
    let out = out.ok_or("--out 뒤에 새 파일 이름을 써 주세요.")?;
    Ok(Options { source, out, dry_run })
}

fn check_output_path(out: &Path) -> Result<PathBuf, String> {
    if is_server_path(out) {
        return Err(UpdateRefusal::Server.to_string());
    }
    let is_takm_output = |path: &Path| {
        takm::is_takm_path(path) && !tak::is_take_path(path) && !c3d::command::is_c3d(path)
    };
    let non_takm = || format!("새 파일 이름을 .takm으로 지정해 주세요. ({})", out.display());
    let resolved = match take_paths::check_output(out) {
        Ok(resolved) => {
            if !is_takm_output(out) || !is_takm_output(&resolved) { return Err(non_takm()); }
            resolved
        }
        Err(take_paths::Refused::Io(error)) => {
            return Err(format!("{} 경로와 읽기 권한을 확인해 주세요. {error}", out.display()));
        }
        Err(take_paths::Refused::Take) => {
            if !is_takm_output(out) { return Err(non_takm()); }
            let target = takm::canonical_target(out)
                .map_err(|error| format!("{} 경로와 읽기 권한을 확인해 주세요. {error}", out.display()))?;
            if !is_takm_output(&target) { return Err(non_takm()); }
            target
        }
    };
    if takm::in_input(out) || takm::in_input(&resolved) {
        return Err(format!("input/ 밖의 새 TAKM을 지정해 주세요. ({})", out.display()));
    }
    match fs::symlink_metadata(out) {
        Ok(_) => return Err(format!("이미 있는 파일은 덮어쓸 수 없어요. --out 뒤에 다른 이름을 써 주세요. ({})", out.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{} 경로와 읽기 권한을 확인해 주세요. {error}", out.display())),
    }
    Ok(resolved)
}

// Detect the physical suffix too, so a rewritten Comment journal is seen as a change.
#[derive(PartialEq)]
struct Stamp {
    len: u64,
    modified: std::time::SystemTime,
    suffix: Vec<u8>,
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    let mut suffix = Vec::new();
    if takm::is_takm_path(path) {
        let fixed = takm::fixed_len(path).map_err(|e| std::io::Error::other(e.to_string()))?;
        file.seek(SeekFrom::Start(fixed))?;
        file.take(meta.len().saturating_sub(fixed)).read_to_end(&mut suffix)?;
    }
    Ok(Stamp { len: meta.len(), modified: meta.modified()?, suffix })
}

fn rollback(version: &FileVersion, published: &Handle, original: &Stamp) -> Result<(), String> {
    let path = version.path();
    let _lock = takm::lock_path(path).map_err(|e| e.to_string())?;
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        || !FileVersion::capture(path).is_ok_and(|v| &v == version)
        || !stamp(path).is_ok_and(|s| &s == original)
        || !Handle::from_path(path).is_ok_and(|current| &current == published)
    {
        return Err("결과 파일이 그대로인지 확인할 수 없어 지우지 않았어요.".into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}

fn execute(options: &Options) -> Result<Value, String> {
    execute_with(options, || {})
}

fn execute_with(options: &Options, after_save: impl FnOnce()) -> Result<Value, String> {
    let Options { source, out, dry_run } = options;
    if is_server_path(source) {
        return Err(UpdateRefusal::Server.to_string());
    }
    let resolved_out = check_output_path(out)?;
    if !resolved_out.parent().is_some_and(Path::is_dir) {
        return Err(format!("저장할 폴더를 찾을 수 없어요. ({})", out.display()));
    }
    let io_error = |path: &Path, error: std::io::Error| format!("{} 경로와 읽기 권한을 확인해 주세요. {error}", path.display());
    let edit_error = |error: tak_core::edit::EditError| format!("{}: {error}", source.display());
    let cancelled = AtomicBool::new(false);
    let before = stamp(source).map_err(|error| io_error(source, error))?;
    let version = FileVersion::capture(source).map_err(edit_error)?;
    let input = match takm::first_points(source, &cancelled) {
        Ok(Some((input, _origin))) => input,
        Ok(None) => return Err(format!("{}: {}", source.display(), tak_core::edit::ReconstructRefusal::UnsupportedOpen)),
        Err(error) => return Err(format!("{}: {error}", source.display())),
    };
    let (prepared, take) = PreparedInput::read_from_path(source).map_err(edit_error)?;
    drop(take);
    let streams = CreationStreams::read_from_path(source).map_err(edit_error)?;
    let mut doc = EditDocument::unloaded(source.clone());
    doc.install_prepared(doc.revision(), prepared).map_err(edit_error)?;
    let snapshot = doc.snapshot();
    let outcome = tak_core::edit::reconstruct::reconstruct_with_selection(
        &snapshot, &input, &streams, EditSelection::default(), &cancelled,
    ).map_err(|refusal| format!("{}: {refusal}", source.display()))?;
    let changed = outcome.patch.is_some();
    if let Some(patch) = &outcome.patch {
        doc.apply(patch, true).map_err(edit_error)?;
    }
    let snapshot = doc.snapshot();
    let unchanged = || FileVersion::capture(source).is_ok_and(|current| current == version)
        && stamp(source).is_ok_and(|current| current == before);
    let conflict = || format!("원본이 바뀌었거나 다시 확인할 수 없어요. ({})", source.display());
    if !unchanged() { return Err(conflict()); }
    let saved = if *dry_run { false } else {
        let destination = FileVersion::capture(out).map_err(|error| format!("{}: {error}", out.display()))?;
        if destination.exists() {
            return Err(format!("이미 있는 파일은 덮어쓸 수 없어요. --out 뒤에 다른 이름을 써 주세요. ({})", out.display()));
        }
        let saved = TakmSave.save(SaveRequest {
            snapshot,
            source: source.clone(),
            destination: out.clone(),
            expected_source: version.clone(),
            expected_destination: destination,
        }).map_err(|error| format!("{}: {error}", out.display()))?;
        let path = &saved.destination;
        let published = Handle::from_path(path).map_err(|error| io_error(path, error))?;
        let original = stamp(path).map_err(|error| io_error(path, error))?;
        after_save();
        if !unchanged() {
            rollback(&saved.version, &published, &original)
                .map_err(|error| format!("{} {}: {error}", conflict(), path.display()))?;
            return Err(conflict());
        }
        true
    };
    Ok(json!({
        "producer": cli_json::PRODUCER, "schema": 1,
        "source": source, "out": out, "dry_run": dry_run,
        "saved": saved, "verified": saved, "source_unchanged": true,
        "changed": changed, "tracks": outcome.result.tracks,
        "samples": outcome.result.samples, "message": outcome.result.message,
    }))
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let options = parse(args).map_err(CommandError::Argument)?;
        let receipt = execute(&options).map_err(CommandError::Failure)?;
        println!("{receipt}");
        Ok(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    use tak_core::test_support::{args, TempDir};

    fn cancel() -> AtomicBool { AtomicBool::new(false) }

    fn compact_source(dir: &TempDir) -> (PathBuf, i64) {
        let tak_path = dir.join("source.tak");
        let tak = sample_full_body_tak(120, |name, _| Some(standing_marker(name, 0.0)));
        fs::write(&tak_path, &tak).unwrap();
        let source = takm::convert(&tak_path, None).unwrap().out;
        assert!(takm::first_points(&source, &cancel()).unwrap().is_some(), "compact first points");
        let current = tak::read_take(&source).unwrap().meta("Progress").and_then(|v| v.parse::<i64>().ok());
        let next = if current == Some(4) { 5 } else { 4 };
        tak_core::edit::save::save_progress(&source, current, Some(next), None, None).unwrap();
        takm::append_lines(&source, &["2026-01-01T00:00:00+00:00,add,1,M,0,1,,x,1,,a,".into()]).unwrap();
        assert_eq!(takm::read_comments(&source).unwrap().events.len(), 1);
        (source, next)
    }

    fn ordinary_takm(dir: &TempDir) -> PathBuf {
        let path = dir.join("ordinary.takm");
        let tak = sample_full_body_tak(120, |name, _| Some(standing_marker(name, 0.0)));
        takm::write(&mut fs::File::create(&path).unwrap(), &tak, "source.tak", "test").unwrap();
        assert!(takm::first_points(&path, &cancel()).unwrap().is_none());
        path
    }

    #[test]
    fn parses_source_out_and_dry_run() {
        let options = parse(&args(&["a.takm", "--out", "new.takm"])).unwrap();
        assert_eq!(options.source, PathBuf::from("a.takm"));
        assert_eq!(options.out, PathBuf::from("new.takm"));
        assert!(!options.dry_run);
        let options = parse(&args(&["a.takm", "--out", "new.takm", "--dry-run"])).unwrap();
        assert!(options.dry_run);
        for bad in [
            "", "a.takm", "--out new.takm", "a.takm --out", "a.takm --out new.takm --out other.takm",
            "a.takm --out new.takm --dry-run --dry-run", "a.takm --out new.takm --unknown",
            "a.takm b.takm --out new.takm",
        ] {
            assert!(parse(&args(&bad.split_whitespace().collect::<Vec<_>>())).is_err(), "{bad}");
        }
    }

    #[test]
    fn dry_run_writes_nothing_then_saves_reconstructed_markers() {
        let dir = TempDir::new("reconstruct_cli");
        let (source, progress) = compact_source(&dir);
        let out = dir.join("rebuilt.takm");
        let source_before = fs::read(&source).unwrap();
        let tail_before = takm::read_tail_text(&source).unwrap();
        let (first, origin) = takm::first_points(&source, &cancel()).unwrap().unwrap();
        let preview = execute(&Options { source: source.clone(), out: out.clone(), dry_run: true }).unwrap();
        assert_eq!(preview["dry_run"], true);
        assert_eq!(preview["saved"], false);
        assert_eq!(preview["verified"], false);
        assert_eq!(preview["changed"], true);
        assert_eq!(preview["tracks"], first.tracks.len());
        assert!(!out.exists(), "dry run writes nothing");
        assert_eq!(fs::read(&source).unwrap(), source_before);
        let receipt = execute(&Options { source: source.clone(), out: out.clone(), dry_run: false }).unwrap();
        assert_eq!(receipt["dry_run"], false);
        assert_eq!(receipt["saved"], true);
        assert_eq!(receipt["verified"], true);
        assert_eq!(receipt["source_unchanged"], true);
        assert_eq!(receipt["changed"], true);
        assert_eq!(fs::read(&source).unwrap(), source_before, "source stays");
        let take = tak::read_take(&out).unwrap();
        assert_eq!(take.meta("Progress"), Some(progress.to_string().as_str()));
        assert_eq!(takm::read_tail_text(&out).unwrap(), tail_before, "Comments unchanged");
        assert_eq!(takm::read_comments(&out).unwrap().events.len(), 1);
        assert!(take.trajectories.iter().all(|track| track.name.starts_with("Unlabeled ")),
            "all names removed: {:?}", take.trajectories.iter().map(|t| &t.name).collect::<Vec<_>>());
        assert_eq!(take.trajectories.len(), first.tracks.len());
        let mut expected: Vec<_> = first.tracks.iter()
            .map(|track| (track.uid.unwrap(), track.frames.clone(), track.positions.clone())).collect();
        expected.sort_by_key(|track| track.0);
        let mut restored: Vec<_> = take.trajectories.iter()
            .map(|track| (track.uid, track.frames.to_vec(), track.xyz.to_vec())).collect();
        restored.sort_by_key(|track| track.0);
        assert_eq!(restored, expected, "saved first points are kept");
        let (again, again_origin) = takm::first_points(&out, &cancel()).unwrap().unwrap();
        assert_eq!(again_origin, origin, "first-points origin stays");
        assert_eq!(again.tracks.len(), first.tracks.len());
    }

    #[test]
    fn refuses_missing_first_points_existing_out_and_bad_outputs() {
        let dir = TempDir::new("reconstruct_refuse");
        let (source, _) = compact_source(&dir);
        let ordinary = ordinary_takm(&dir);
        let ordinary_before = fs::read(&ordinary).unwrap();
        let out = dir.join("out.takm");
        let missing = execute(&Options { source: ordinary.clone(), out: out.clone(), dry_run: false });
        assert!(missing.unwrap_err().contains(&tak_core::edit::ReconstructRefusal::UnsupportedOpen.to_string()));
        assert!(!out.exists());
        assert_eq!(fs::read(&ordinary).unwrap(), ordinary_before);
        fs::write(&out, b"existing").unwrap();
        let existing = execute(&Options { source: source.clone(), out: out.clone(), dry_run: false });
        assert!(existing.unwrap_err().contains("이미 있는 파일"));
        assert_eq!(fs::read(&out).unwrap(), b"existing");
        for name in ["out.txt", "out.tak", "out.c3d"] {
            let bad = dir.join(name);
            let result = execute(&Options { source: source.clone(), out: bad.clone(), dry_run: true });
            assert!(result.is_err(), "{name}");
            assert!(!bad.exists(), "{name}");
        }
        let server_source = PathBuf::from("ssh://host/walk.takm");
        assert!(execute(&Options { source: server_source, out: dir.join("new.takm"), dry_run: true }).is_err());
        let server_out = PathBuf::from("@ssh/host/new.takm");
        assert!(execute(&Options { source: source.clone(), out: server_out, dry_run: true }).is_err());
        #[cfg(unix)]
        {
            let link = dir.join("link.takm");
            std::os::unix::fs::symlink(dir.join("target.takm"), &link).unwrap();
            let result = execute(&Options { source: source.clone(), out: link.clone(), dry_run: true });
            assert!(result.unwrap_err().contains("이미 있는 파일"));
            assert!(fs::symlink_metadata(&link).is_ok());
        }
    }

    #[test]
    fn refuses_input_folder_and_check_output_io() {
        let dir = TempDir::new("reconstruct_input");
        let repo = dir.join("repo");
        fs::create_dir_all(repo.join("apps")).unwrap();
        fs::create_dir_all(repo.join("input")).unwrap();
        fs::write(repo.join("AGENTS.md"), "").unwrap();
        fs::write(repo.join("apps").join("AGENTS.md"), "").unwrap();
        assert!(matches!(take_paths::check_output(&repo.join("input").join("out.txt")), Err(take_paths::Refused::Io(_))));
        assert!(check_output_path(&repo.join("input").join("out.takm")).unwrap_err().contains("input/"));
        assert!(check_output_path(&repo.join("input").join("out.txt")).is_err());
        assert!(check_output_path(&repo.join("out.takm")).is_ok());
    }

    #[test]
    fn late_source_change_removes_published_output() {
        let dir = TempDir::new("reconstruct_late");
        let (source, _) = compact_source(&dir);
        let out = dir.join("late.takm");
        let hook_source = source.clone();
        let result = execute_with(&Options { source, out: out.clone(), dry_run: false }, move || {
            takm::append_lines(&hook_source, &["2026-01-01T00:00:00+00:00,add,2,M,0,1,,y,1,,a,".into()]).unwrap();
        });
        assert!(result.unwrap_err().contains("원본이 바뀌었"));
        assert!(!out.exists(), "published output removed after late source change");
    }

    #[test]
    fn run_exit_codes_match_results() {
        let dir = TempDir::new("reconstruct_exit");
        let (source, _) = compact_source(&dir);
        let ordinary = ordinary_takm(&dir);
        let out = dir.join("out.takm");
        assert_eq!(run(&args(&[])), 2);
        assert_eq!(run(&args(&[ordinary.to_str().unwrap(), "--out", out.to_str().unwrap()])), 1);
        assert_eq!(run(&args(&[source.to_str().unwrap(), "--out", out.to_str().unwrap(), "--dry-run"])), 0);
        assert!(!out.exists());
    }
}
