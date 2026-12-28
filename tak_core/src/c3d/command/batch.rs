//! Disk takes in command order. Plan free names like the window, claim each at save.

use super::{cli_args, parse_inputs, tak, takm, CommandError, Source, Taken};
use crate::c3d::free_names;
use crate::cli_json::Envelope;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::PathBuf;

pub const BATCH_USAGE: &str = "Usage: tak_viewer --headless --export-c3d-batch DIR [OPTIONS] [--dry-run] FILE...
  Reads saved files. Use --send PID --export-c3d-batch for unsaved edits.
  Use an existing folder. Number taken names. See --export-c3d --help for format options.";

pub fn run_batch(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, BATCH_USAGE, || {
        let (report, code) = export(args, resolve)?;
        let bytes = crate::cli_json::pretty_line(&report).map_err(|e| CommandError::Failure(e.to_string()))?;
        io::stdout().lock().write_all(&bytes).map_err(|e| CommandError::Failure(e.to_string()))?;
        Ok(code)
    })
}

fn export(args: &[String], resolve: fn(&str) -> PathBuf) -> Result<(Envelope<Vec<Value>>, i32), CommandError> {
    export_with(args, true, false, resolve, |path| {
        (false, Source::read(path).map(|source| (source, false)).map_err(|e| e.to_string()))
    })
}

/// Share validation, ranges, naming and publication with window jobs.
pub fn export_with(
    args: &[String], batch: bool, dry: bool, resolve: fn(&str) -> PathBuf,
    mut load: impl FnMut(&std::path::Path) -> (bool, Result<(Source, bool), String>),
) -> Result<(Envelope<Vec<Value>>, i32), CommandError> {
    let command = parse_inputs(args, batch)?;
    let dry_run = command.dry_run || dry;
    let destination = resolve(command.output);
    let dir = if batch {
        crate::c3d::ExportFolder::new(&destination).map_err(|e| CommandError::Argument(e.to_string()))?.0
    } else {
        Source::destination(&destination, Taken::Refuse).map_err(|e| CommandError::Failure(e.to_string()))?
    };
    let mut files = Vec::new();
    let mut wanted = Vec::new();
    for arg in command.files {
        let source = resolve(arg);
        if !tak::is_take_path(&source) && !takm::is_takm_path(&source) && !super::is_c3d(&source) {
            return Err(CommandError::Argument(format!(".tak, .takm 또는 .c3d 파일을 지정해 주세요. ({arg})")));
        }
        wanted.push(crate::take_paths::file_name(&source.with_extension("c3d")));
        files.push(source);
    }

    let mut items = Vec::new();
    let mut code = 0;
    let outputs = if batch {
        let folder = crate::c3d::ExportFolder(dir);
        free_names(&folder.0, &wanted).into_iter().map(|name|
            folder.destination(std::path::Path::new(&name), Taken::Number)
                .map_err(|e| CommandError::Argument(e.to_string()))).collect::<Result<Vec<_>, _>>()?
    } else { vec![dir] };
    for (source, output) in files.into_iter().zip(outputs) {
        let (open, loaded) = load(&source);
        let origin = if open { "open_document" } else { "disk" };
        let result = loaded.and_then(|(take, dirty)| {
            let options = command.bounds.resolve(&command.options, take.take()).map_err(|e| e.to_string())?;
            if dry_run {
                take.write(&options, &mut io::sink()).map(|report| (output.clone(), report))
            } else {
                take.save_checked(&options, &output, if batch { Taken::Number } else { Taken::Refuse })
            }.map(|(path, report)| (path, report, dirty)).map_err(|e| e.to_string())
        });
        items.push(match result {
            Ok((path, report, dirty)) => json!({
                "origin": origin, "unsaved_edits": dirty,
                "source": source.to_string_lossy(), "output": path.to_string_lossy(),
                "status": if dry_run { "planned" } else { "saved" },
                "frames": report.frames, "markers": report.markers,
                "plates": report.plates, "analog_channels": report.analog_channels,
            }),
            Err(error) => {
                code = 1;
                json!({"source": source.to_string_lossy(), "output": output.to_string_lossy(),
                    "origin": origin, "status": "failed", "error": error.to_string()})
            }
        });
    }
    Ok((Envelope::new(1, items), code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{args, TempDir};
    use std::fs;

    fn resolve(name: &str) -> PathBuf { name.into() }

    #[test]
    fn one_take_platform_names() {
        let dir = TempDir::new("clock");
        for batch in [false, true] {
            let name = dir.join("12:30.c3d");
            let out = if batch { dir.to_path_buf() } else { name };
            let args = vec![out.display().to_string(), dir.join("12:30.takm").display().to_string()];
            let result = export_with(&args, batch, true, resolve, |_| (false, Err("load".into())));
            assert_eq!(result.is_err(), cfg!(windows), "batch={batch}");
        }
    }

    #[test]
    fn g1_disk_full_removes_partial_file() {
        let dir = TempDir::new("disk_error");
        let error = crate::c3d::place::write_new(&dir.join("test.c3d"), true, |file| {
            file.write_all(b"partial")?;
            Err(io::ErrorKind::StorageFull.into())
        }).unwrap_err();
        assert!(crate::c3d::write_error(error).to_string().contains("공간"));
        assert_eq!(fs::read_dir(dir.as_path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn g1_export_refuses_input_alias_in_preview_and_write() {
        let dir = TempDir::new("export_input");
        fs::write(dir.join(".tak-viewer-root"), b"tak-viewer\n").unwrap();
        fs::create_dir(dir.join("input")).unwrap();
        std::os::unix::fs::symlink(dir.join("input"), dir.join("alias")).unwrap();
        let file = dir.join("walk.takm");
        takm::write(&mut fs::File::create(&file).unwrap(), &crate::sample_tak::sample_tak_with_devices(),
            "walk.tak", "").unwrap();
        let out = dir.join("alias/walk.c3d");
        let values = args(&[out.to_str().unwrap(), file.to_str().unwrap()]);
        for dry in [true, false] {
            let result = export_with(&values, false, dry, resolve,
                |p| (false, Source::read(p).map(|s| (s, false)).map_err(|e| e.to_string())));
            assert!(result.is_err() || result.unwrap().1 != 0);
            assert!(!out.exists());
        }
        assert!(crate::take_paths::check_output(&dir.join("alias/test.json")).is_err());
        let source = Source::read(&file).unwrap();
        assert!(source.save(&Default::default(), &out, Taken::Number).is_err());
        assert!(!out.exists());
        let alias = dir.join("alias");
        fs::remove_file(&alias).unwrap();
        fs::create_dir(dir.join("safe")).unwrap();
        std::os::unix::fs::symlink(dir.join("safe"), &alias).unwrap();
        let (_, code) = export_with(&values, false, false, resolve, |_| {
            fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(dir.join("input"), &alias).unwrap();
            (false, Ok((source.clone(), false)))
        }).unwrap();
        assert_eq!(code, 0);
        assert!(dir.join("safe/walk.c3d").exists());
        assert!(!out.exists());
    }

    #[cfg(unix)]
    #[test]
    fn d5_batch_keeps_checked_directory_after_alias_changes() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("c3d_alias");
        for name in ["apps", "input", "out"] {
            fs::create_dir(dir.join(name)).unwrap();
        }
        fs::write(dir.join("AGENTS.md"), b"").unwrap();
        fs::write(dir.join("apps/AGENTS.md"), b"").unwrap();
        let alias = dir.join("link");
        symlink(dir.join("out"), &alias).unwrap();
        let source = dir.join("walk.takm");
        takm::write(&mut fs::File::create(&source).unwrap(), &crate::sample_tak::sample_tak_with_devices(),
            "walk.tak", "2026-11-18T12:00:00+09:00").unwrap();
        let values = args(&[alias.to_str().unwrap(), source.to_str().unwrap(), source.to_str().unwrap()]);
        // Source resolution happens after destination validation and before either save.
        let (_, code) = export(&values, |path| {
            let p = PathBuf::from(path);
            if p.extension().is_some_and(|x| x == "takm") {
                let parent = p.parent().unwrap();
                fs::remove_file(parent.join("link")).unwrap();
                symlink(parent.join("input"), parent.join("link")).unwrap();
            }
            p
        }).unwrap();
        assert_eq!(code, 0);
        assert_eq!(fs::read_dir(dir.join("input")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(dir.join("out")).unwrap().count(), 2);
        assert!(matches!(export(&values, resolve), Err(CommandError::Argument(_))));
    }

    #[test]
    fn c3d_batch_uses_a_new_name_for_a_source_in_the_output_folder() {
        let scratch = TempDir::new("c3d_batch_roundtrip");
        let dir = scratch.canonicalize().unwrap();
        let seed = dir.join("input.takm");
        takm::write(&mut fs::File::create(&seed).unwrap(), &crate::sample_tak::sample_tak_with_devices(),
            "walk.tak", "2026-11-18T12:00:00+09:00").unwrap();
        let path = dir.join("walk.c3d");
        Source::read(&seed).unwrap().save(&Default::default(), &path, Taken::Refuse).unwrap();
        let original = fs::read(&path).unwrap();
        let mut values = args(&[dir.to_str().unwrap(), path.to_str().unwrap(), "--dry-run"]);
        let (plan, code) = export(&values, resolve).unwrap();
        assert_eq!(code, 0);
        let dest = dir.join("walk (1).c3d");
        assert_eq!(plan.items[0]["output"], json!(dest));
        assert!(!dest.exists());
        values.pop();
        assert_eq!(export(&values, resolve).unwrap().1, 0);
        assert!(dest.is_file());
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn batch_numbers_both_collisions_and_continues_after_failure() {
        let scratch = TempDir::new("c3d_batch");
        let dir = scratch.canonicalize().unwrap();
        let file = dir.join("walk.takm");
        let other = dir.join("other");
        fs::create_dir(&other).unwrap();
        let second = other.join("walk.takm");
        takm::write(&mut fs::File::create(&file).unwrap(), &crate::sample_tak::sample_tak_with_devices(),
            "walk.tak", "2026-11-18T12:00:00+09:00").unwrap();
        fs::copy(&file, &second).unwrap();
        fs::write(dir.join("walk.c3d"), b"old").unwrap();
        let mut values = args(&[dir.to_str().unwrap(), "--frames", "1:2", file.to_str().unwrap(),
            dir.join("missing.takm").to_str().unwrap(), second.to_str().unwrap(), "--dry-run"]);
        let (plan, code) = export(&values, resolve).unwrap();
        assert_eq!(code, 1);
        assert_eq!(plan.items[0]["status"], "planned");
        assert_eq!(plan.items[1]["status"], "failed");
        assert_eq!(plan.items[2]["frames"], 2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        values.pop();
        let (saved, code) = export(&values, resolve).unwrap();
        assert_eq!(code, 1);
        for (i, name) in [(0, "walk (1).c3d"), (2, "walk (2).c3d")] {
            assert_eq!(saved.items[i]["status"], "saved");
            assert_eq!(saved.items[i]["output"], plan.items[i]["output"]);
            assert_eq!(saved.items[i]["output"], json!(dir.join(name)));
            assert_eq!(&fs::read(dir.join(name)).unwrap()[..2], &[2, 0x50]);
        }
        assert_eq!(fs::read(dir.join("walk.c3d")).unwrap(), b"old");
    }

    #[test]
    fn batch_validates_arguments_and_blocks_input_folder() {
        let dir = TempDir::new("c3d_batch_args");
        let folder = dir.to_str().unwrap();
        for values in [args(&[folder]), args(&[folder, "a.takm", "b.txt"]),
            args(&[folder, "a.takm", "--unknown"]), args(&[folder, "--scale", "0", "a.tak"])] {
            assert!(matches!(export(&values, resolve), Err(CommandError::Argument(_))));
        }
        fs::create_dir(dir.join("apps")).unwrap();
        fs::write(dir.join("AGENTS.md"), b"").unwrap();
        fs::write(dir.join("apps/AGENTS.md"), b"").unwrap();
        fs::create_dir(dir.join("input")).unwrap();
        let values = args(&[dir.join("input").to_str().unwrap(), "a.takm"]);
        assert!(matches!(export(&values, resolve), Err(CommandError::Argument(_))));
    }
}
