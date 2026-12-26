//! One local document, ordered edits, one verified save. No window state.
use crate::storage::workspace;
use same_file::Handle;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tak_core::cli_args::{self, CommandError, ValuePolicy};
use tak_core::edit::label::CreationStreams;
use tak_core::edit::save::{FileVersion, SaveOperation, SaveRequest, TakmSave};
use tak_core::edit::{batch, EditDocument, PreparedInput};
use tak_core::{cli_json, tak, takm};

pub(crate) const USAGE: &str = "\
tak_viewer --edit FILE --from EDITS.json --out NEW.takm [--dry-run]
Read a TAK or TAKM. Apply a JSON array in order. Print a JSON receipt.
Use a new TAKM path. Dry run checks edits without saving.";

struct Options {
    source: PathBuf,
    from: PathBuf,
    out: PathBuf,
    dry_run: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let source = workspace::resolve_path(cli_args::next_value(&mut args, "--edit", ValuePolicy::NonEmpty)?);
    if source.to_string_lossy().contains("://") || (!tak::is_take_path(&source) && !takm::is_takm_path(&source)) {
        return Err(format!("TAK 또는 TAKM 파일을 지정해 주세요. ({})", source.display()));
    }
    let mut from = None;
    let mut out = None;
    let mut dry_run = false;
    while let Some(flag) = args.next() {
        let slot = match flag {
            "--from" if from.is_none() => &mut from,
            "--out" if out.is_none() => &mut out,
            "--dry-run" if !dry_run => {
                dry_run = true;
                continue;
            }
            "--from" | "--out" | "--dry-run" => return Err(format!("{flag}는 한 번만 쓸 수 있어요.")),
            _ => return Err(format!("알 수 없는 옵션이에요. ({flag})")),
        };
        let path = workspace::resolve_path(cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty)?);
        if path.as_os_str().is_empty() || path.to_string_lossy().contains("://") {
            return Err(format!("{flag} 뒤에 로컬 파일 경로를 써 주세요."));
        }
        *slot = Some(path);
    }
    let from = from.ok_or("--from 뒤에 편집 목록 파일을 써 주세요.")?;
    let out = out.ok_or("--out 뒤에 새 TAKM 이름을 써 주세요.")?;
    if !takm::is_takm_path(&out)
        || out.file_name().is_some_and(|name| name.to_string_lossy().contains(':'))
        || takm::in_input(&out)
    {
        return Err(format!("input/ 밖의 새 TAKM을 지정해 주세요. ({})", out.display()));
    }
    Ok(Options { source, from, out, dry_run })
}

// FileVersion deliberately ignores Comment appends. Keep the physical suffix too,
// so even a rewritten journal with unchanged length and mtime is detectable.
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
    // Check the handle last. A newly copied file can even have identical bytes.
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        || !FileVersion::capture(path).is_ok_and(|v| &v == version)
        || !stamp(path).is_ok_and(|s| &s == original)
        || !Handle::from_path(path).is_ok_and(|current| &current == published)
    {
        return Err("결과 파일이 그대로인지 확인할 수 없어 지우지 않았어요.".into());
    }
    fs::remove_file(path).map_err(|e| e.to_string())
}

fn execute(options: Options) -> Result<Value, String> {
    execute_with(options, || {})
}

fn execute_with(options: Options, after_save: impl FnOnce()) -> Result<Value, String> {
    let Options { source, from, out, dry_run } = options;
    let io_error = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let edit_error = |e: tak_core::edit::EditError| format!("{}: {e}", source.display());
    let occupied = || format!("이미 있는 파일은 덮어쓸 수 없어요. ({})", out.display());
    match fs::symlink_metadata(&out) {
        Ok(_) => return Err(occupied()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_error(&out, e)),
    }
    let destination = FileVersion::capture(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    if destination.exists() { return Err(occupied()); }
    if !destination.path().parent().is_some_and(Path::is_dir) {
        return Err(format!("저장할 폴더를 찾을 수 없어요. ({})", out.display()));
    }
    let bytes = fs::read(&from).map_err(|e| io_error(&from, e))?;
    let before = stamp(&source).map_err(|e| io_error(&source, e))?;
    let version = FileVersion::capture(&source).map_err(edit_error)?;
    let (input, take) = PreparedInput::read_from_path(&source).map_err(edit_error)?;
    let scale = batch::unit_scale(&take);
    drop(take);
    let streams = CreationStreams::read_from_path(&source).map_err(edit_error)?;
    let mut doc = EditDocument::unloaded(source.clone());
    doc.install_prepared(doc.revision(), input).map_err(edit_error)?;
    let rows = batch::apply_rows(&mut doc, &bytes, &streams, scale)?;
    let unchanged = || FileVersion::capture(&source).is_ok_and(|current| current == version)
        && stamp(&source).is_ok_and(|current| current == before);
    let conflict = || format!("원본이 바뀌었거나 다시 확인할 수 없어요. ({})", source.display());
    if !unchanged() { return Err(conflict()); }
    if !dry_run {
        // Writer compares the reopened temporary file with the requested snapshot,
        // then publishes with create-if-absent under the destination lock.
        let saved = TakmSave.save(SaveRequest {
            snapshot: doc.snapshot(),
            source: source.clone(),
            destination: out.clone(),
            expected_source: version.clone(),
            expected_destination: destination,
        }).map_err(|e| format!("{}: {e}", out.display()))?;
        let path = &saved.destination;
        let published = Handle::from_path(path).map_err(|e| io_error(path, e))?;
        let original = stamp(path).map_err(|e| io_error(path, e))?;
        after_save();
        if !unchanged() {
            rollback(&saved.version, &published, &original)
                .map_err(|e| format!("{} {}: {e}", conflict(), path.display()))?;
            return Err(conflict());
        }
    }
    Ok(json!({
        "producer": cli_json::PRODUCER, "schema": 1,
        "source": source, "out": out, "dry_run": dry_run, "rows": rows,
        "source_unchanged": true, "saved": !dry_run, "verified": !dry_run,
    }))
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let options = parse(args).map_err(CommandError::Argument)?;
        let receipt = execute(options).map_err(CommandError::Failure)?;
        println!("{receipt}");
        Ok(0)
    })
}

#[cfg(test)]
mod late_save_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tak_core::sample_tak::sample_tak_for_label_assignments;
    use tak_core::test_support::{args, TempDir};

    #[test]
    fn rejects_unsafe_and_ambiguous_arguments() {
        let valid = args(&["source.takm", "--out", "dest.takm", "--dry-run", "--from", "edits.json"]);
        assert!(parse(&valid).unwrap().dry_run);
        for tail in [
            "--from e --out f.tak", "--out f.takm", "--from e", "--from --out f.takm",
            "--from e --out f.takm --dry-run --dry-run", "--from e --out f.takm --unknown",
            "--from e --out f.takm --out g.takm", "--from e --out f.tak:stream.takm",
        ] {
            let text = format!("source.tak {tail}");
            assert!(parse(&args(&text.split_whitespace().collect::<Vec<_>>())).is_err(), "{tail}");
        }
    }

    #[test]
    fn takm_progress_survives_a_saved_exchange() {
        let temp = TempDir::new("edit_progress");
        let source = temp.join("source.takm");
        let from = temp.join("rows.json");
        let out = temp.join("edited.takm");
        takm::write(&mut fs::File::create(&source).unwrap(),
            &sample_tak_for_label_assignments(), "source.tak", "test").unwrap();
        tak_core::edit::save::save_progress(&source, None, Some(4), None, None).unwrap();
        let original = fs::read(&source).unwrap();
        fs::write(&from, br#"[{"op":"exchange","tracks":["A","B"],"range":[4,6]}]"#).unwrap();
        execute(Options { source: source.clone(), from, out: out.clone(), dry_run: false }).unwrap();
        assert_eq!(fs::read(&source).unwrap(), original);
        let (input, take) = PreparedInput::read_from_path(&out).unwrap();
        assert!(take.metadata.iter().any(|(k, v)| k == "Progress" && v == "4"));
        let mut reopened = EditDocument::unloaded(out);
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let (input, _) = PreparedInput::read_from_path(&source).unwrap();
        let mut before = EditDocument::unloaded(source);
        before.install_prepared(before.revision(), input).unwrap();
        let sample = |doc: &EditDocument, id, frame| doc.snapshot().track(&[id;16]).unwrap()
            .samples.iter().find(|p| p.frame() == frame).copied();
        for frame in 0..=12 {
            for id in [1,2] {
                let expected = if (4..=6).contains(&frame) { 3-id } else { id };
                assert_eq!(sample(&reopened, id, frame), sample(&before, expected, frame));
            }
        }
    }

    #[test]
    fn dry_run_failure_and_success_never_modify_source_or_replace_destination() {
        let temp = TempDir::new("marker_edit");
        let source = temp.join("source.tak");
        let from = temp.join("rows.json");
        let out = temp.join("new.takm");
        let options = |dry_run| Options { source: source.clone(), from: from.clone(), out: out.clone(), dry_run };
        let original = sample_tak_for_label_assignments();
        fs::write(&source, &original).unwrap();
        let delete = json!({"op":"delete","tracks":["A"],"range":[1,2]});
        fs::write(&from, json!([delete, {"op":"unknown"}]).to_string()).unwrap();
        assert!(execute(options(false)).unwrap_err().contains('2'));
        assert!(!out.exists());
        fs::write(&from, json!([delete]).to_string()).unwrap();
        let preview = execute(options(true)).unwrap();
        assert_eq!(preview["saved"], false);
        assert!(!out.exists());
        let result = execute(options(false)).unwrap();
        assert_eq!(result["verified"], true);
        assert_eq!(result["rows"], preview["rows"]);
        assert_eq!(result["rows"][0]["changed_frames"], json!([[1,2]]));
        let (input, _) = PreparedInput::read_from_path(&out).unwrap();
        let mut reopened = EditDocument::unloaded(out.clone());
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let snapshot = reopened.snapshot();
        let a = snapshot.track(&[1; 16]).unwrap();
        assert_eq!(a.samples.iter().map(|p| p.frame()).collect::<Vec<_>>(), [0, 3, 4, 5, 7, 8, 9, 10, 11, 12]);
        let saved = fs::read(&out).unwrap();
        assert!(execute(options(false)).is_err());
        assert_eq!(fs::read(&out).unwrap(), saved);
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}
