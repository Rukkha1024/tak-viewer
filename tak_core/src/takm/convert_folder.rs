//! Disk equivalent of Explorer's Save All TAK as .takm.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cli_args::{self, CommandError, ValuePolicy};
use crate::{cli_json, comments, tak};
use serde_json::{json, Value};

pub const USAGE: &str = "Usage: tak_viewer --convert-folder DIR|FILE.c3d [--dry-run]";

pub fn parse_folder(args: &[String]) -> Result<(&str, bool), CommandError> {
    let mut args = args.iter().map(String::as_str).peekable();
    let dir = cli_args::next_value(&mut args, "--convert-folder", ValuePolicy::NonEmpty)
        .map_err(CommandError::Argument)?;
    let dry_run = args.next_if_eq(&"--dry-run").is_some();
    if let Some(extra) = args.next() {
        return Err(CommandError::Argument(format!("이 값은 쓸 수 없어요. ({extra})")));
    }
    Ok((dir, dry_run))
}

pub fn run(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let (dir, dry_run) = parse_folder(args)?;
        let (report, code) = batch(&resolve(dir), dry_run)?;
        println!("{report}");
        Ok(code)
    })
}

fn batch(dir: &Path, dry_run: bool) -> Result<(Value, i32), CommandError> {
    let listing_error = |e| CommandError::Failure(format!("폴더를 읽지 못했어요. {} ({e})", dir.display()));
    let mut sources = Vec::new();
    let mut code = 0;
    if crate::c3d::command::is_c3d(dir) && !dir.is_dir() {
        sources.push(dir.to_owned());
    } else {
        for entry in crate::take_paths::visible_entries(dir).map_err(listing_error)? {
            match entry {
                Ok(entry) if tak::is_take_path(&entry.path()) => sources.push(entry.path()),
                Ok(_) => {}
                Err(e) => {
                    eprintln!("폴더에서 파일 이름을 읽지 못했어요. {} ({e})", dir.display());
                    code = 1;
                }
            }
        }
    }
    sources.sort();
    let mut items = Vec::new();
    // On a case-sensitive volume a.tak and a.TAK have the same destination.
    let mut planned = HashSet::new();
    for source in sources {
        if source.to_str().is_none() {
            code = 1;
            items.push(json!({
                "source": format!("{source:?}"), "output": null, "status": "failed",
                "imported": 0, "dropped": 0,
                "error": "파일 이름을 UTF-8로 읽을 수 없어 변환하지 않았어요.",
            }));
            continue;
        }
        let output = super::path_for(&source, None);
        let result = match source.metadata() {
            Ok(meta) if !meta.is_file() => continue,
            Err(e) => Err(format!("파일을 확인하지 못했어요. {e}")),
            Ok(_) if output.is_file() && crate::c3d::command::is_c3d(&source) => {
                match super::matches_source(&output, &source) {
                    Ok(true) => Ok(("skipped", 0, 0)),
                    _ => Err("같은 이름의 TAKM이 이 C3D에서 만들어졌는지 확인할 수 없어요.".into()),
                }
            }
            Ok(_) if output.is_file() || planned.contains(&output) => Ok(("skipped", 0, 0)),
            Ok(_) => std::panic::catch_unwind(|| {
                if dry_run {
                    preview(&source, &output).map(|(n, lost)| ("would_convert", n, lost))
                } else {
                    super::convert(&source, None).map(|c| ("converted", c.imported, c.import_skipped))
                }
            }).unwrap_or_else(|_| Err("TAKM으로 바꾸지 못했어요.".into())),
        };
        let (status, imported, dropped, error) = match result {
            Ok((status, imported, dropped)) => {
                if status == "would_convert" {
                    planned.insert(output.clone());
                }
                if dropped > 0 {
                    code = 1;
                }
                (status, imported, dropped, None)
            }
            // A second converter may have claimed the destination under lock.
            Err(_) if output.is_file() && !crate::c3d::command::is_c3d(&source) => ("skipped", 0, 0, None),
            Err(e) => {
                code = 1;
                ("failed", 0, 0, Some(e))
            }
        };
        items.push(json!({
            "source": source.to_string_lossy(), "output": output.to_string_lossy(),
            "status": status, "error": error, "imported": imported, "dropped": dropped,
        }));
    }
    Ok((json!({"producer": cli_json::PRODUCER, "schema": 1, "dry_run": dry_run, "items": items}), code))
}

/// No writer locks or scratch files. Inspect the same stream maps used by convert.
fn preview(source: &Path, output: &Path) -> Result<(usize, usize), String> {
    super::check_out(output, source)?;
    if crate::c3d::command::is_c3d(source) {
        crate::c3d::open(source).map_err(|e| e.to_string())?;
        return Ok((0, 0));
    }
    let old = comments::read(&comments::path_for(source))
        .map_err(|e| format!("옆의 Comment 파일을 읽지 못했어요. {e}"))?;
    let input = fs::File::open(source).map_err(|e| format!("TAK를 열지 못했어요. {e}"))?;
    let len = input.metadata().map_err(|e| format!("크기를 읽지 못했어요. {e}"))?.len();
    tak::container::Container::file_streams(&input, len)
        .map_err(|e| format!("TAK를 읽지 못했어요. {e}"))?;
    Ok(old.map_or((0, 0), |p| (p.events.len(), p.skipped + usize::from(p.cut))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample_tak::sample_tak;
    use crate::test_support::{args, TempDir};

    #[test]
    fn c3d_archive_only_when_named() {
        let dir = TempDir::new("named_motion");
        let seed = dir.join("seed.bin");
        fs::write(&seed, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
        let path = dir.join("walk.C3D");
        crate::c3d::Source::read(&seed).unwrap().save(&Default::default(), &path, crate::c3d::Taken::Refuse).unwrap();
        assert_eq!(batch(path.parent().unwrap(), false).unwrap().0["items"], json!([]));
        assert_eq!(batch(&path, true).unwrap().0["items"][0]["status"], "would_convert");
        assert_eq!(batch(&path, false).unwrap().0["items"][0]["status"], "converted");
        assert_eq!(batch(&path, false).unwrap().0["items"][0]["status"], "skipped");
        let other = dir.join("other.c3d");
        fs::copy(&path, &other).unwrap();
        let archive = path.with_extension("takm");
        assert!(!super::super::matches_source(&archive, &other).unwrap());
        let mut changed = fs::read(&path).unwrap();
        changed[0] ^= 1;
        fs::write(&path, &changed).unwrap();
        assert_eq!(batch(&path, false).unwrap().0["items"][0]["status"], "failed");
        changed.pop();
        fs::write(&path, changed).unwrap();
        assert!(!super::super::matches_source(&archive, &path).unwrap());
    }

    #[test]
    fn s7_check_convert_folder_keeps_similar_names() {
        let dir = TempDir::new("s7_check_convert");
        for name in [".Trash-notes", "x.Trash-1000", ".Trash-1000", ".Trash"] {
            let folder = dir.join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("walk.tak"), sample_tak()).unwrap();
            let (report, code) = batch(&folder, true).unwrap();
            assert_eq!(code, 0);
            if matches!(name, ".Trash" | ".Trash-1000") {
                assert_eq!(report["items"], json!([]));
            } else {
                assert_eq!(report["items"][0]["status"], "would_convert", "{name}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn s7_check_convert_folder_reports_broken_links() {
        let dir = TempDir::new("s7_check_convert_links");
        let link = dir.join("gone.tak");
        std::os::unix::fs::symlink("missing", &link).unwrap();
        let (report, code) = batch(&dir, true).unwrap();
        assert_eq!(code, 1);
        assert_eq!(report["items"][0]["source"], link.display().to_string());
        assert_eq!(report["items"][0]["status"], "failed");
    }

    #[test]
    fn d5_folder_reports_imported_and_dropped_in_preview_and_conversion() {
        let dir = TempDir::new("folder_counts");
        fs::write(dir.join("walk.tak"), sample_tak()).unwrap();
        let csv = comments::header_line() + "t,add,1,,1,1,,a,1,,f,\r\nt,add,2,,2,2,,b,1,,f,\r\nt,add,3";
        fs::write(dir.join("walk.comments.csv"), &csv).unwrap();
        for dry in [true, false] {
            let (report, code) = batch(&dir, dry).unwrap();
            let item = &report["items"][0];
            assert_eq!(code, 1);
            assert_eq!(item["imported"], 2);
            assert_eq!(item["dropped"], 1);
            assert_eq!(item["status"], if dry { "would_convert" } else { "converted" });
            assert_eq!(dir.join("walk.takm").exists(), !dry);
            assert_eq!(fs::read_to_string(dir.join("walk.comments.csv")).unwrap(), csv);
        }
        assert_eq!(super::super::read_comments(&dir.join("walk.takm")).unwrap().events.len(), 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn d5_folder_rejects_non_utf8_names_without_guessing() {
        use std::os::unix::ffi::OsStrExt;
        let dir = TempDir::new("folder_encoding");
        for bytes in [b"x\xff.tak", b"x\xfe.tak"] {
            fs::write(dir.join(std::ffi::OsStr::from_bytes(bytes)), sample_tak()).unwrap();
        }
        for dry in [true, false] {
            let (report, code) = batch(&dir, dry).unwrap();
            assert_eq!(code, 1);
            let rows = report["items"].as_array().unwrap();
            assert_eq!(rows.len(), 2);
            assert_ne!(rows[0]["source"], rows[1]["source"]);
            assert!(rows.iter().all(|r| r["status"] == "failed" && r["output"].is_null()));
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        }
    }

    #[test]
    fn skip_existing_continue_after_failure_and_leave_subfolders_alone() {
        let dir = TempDir::new("convert_folder");
        let sample = sample_tak();
        fs::write(dir.join("a.tak"), b"broken").unwrap();
        fs::write(dir.join("b.tak"), b"should not read").unwrap();
        fs::write(dir.join("b.takm"), b"keep").unwrap();
        fs::write(dir.join("c.TAK"), &sample).unwrap();
        fs::create_dir(dir.join("nested.tak")).unwrap();
        fs::write(dir.join("nested.tak/d.tak"), &sample).unwrap();
        let check = |dry_run, expected| {
            let (report, code) = batch(&dir, dry_run).unwrap();
            assert_eq!(code, 1);
            assert_eq!(report["producer"]["name"], "tak_viewer");
            assert_eq!(report["schema"], 1);
            assert_eq!(report["dry_run"], dry_run);
            let rows = report["items"].as_array().unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0]["status"], "failed");
            assert!(rows[0]["error"].is_string());
            assert_eq!(rows[1]["status"], "skipped");
            assert_eq!(rows[2]["status"], expected);
            assert_eq!(fs::read(dir.join("b.takm")).unwrap(), b"keep");
            assert_eq!(fs::read(dir.join("c.TAK")).unwrap(), sample);
            assert!(!dir.join("nested.tak/d.takm").exists());
        };
        check(true, "would_convert");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
        check(false, "converted");
        super::super::verify_fixed(&dir.join("c.takm")).unwrap();
        check(false, "skipped");
    }

    #[test]
    fn arguments_and_folder_errors_have_distinct_exits() {
        let resolve = |s: &str| PathBuf::from(s);
        assert_eq!(run(&[], resolve), 2);
        assert_eq!(run(&args(&["--dry-run"]), resolve), 2);
        assert_eq!(run(&args(&[".", "--unknown"]), resolve), 2);
        assert_eq!(run(&args(&[".", "--dry-run", "--dry-run"]), resolve), 2);
        let dir = TempDir::new("folder_args");
        assert_eq!(run(&args(&[dir.to_str().unwrap()]), resolve), 0);
        assert_eq!(run(&args(&[dir.join("missing").to_str().unwrap()]), resolve), 1);
    }
}
