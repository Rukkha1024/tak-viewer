//! Disk takes in command order. Plan free names like the window, claim each at save.

use super::{cli_args, parse_inputs, tak, takm, CommandError, Source, Taken};
use crate::c3d::free_names;
use crate::cli_json::Envelope;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::PathBuf;

pub const BATCH_USAGE: &str = "Usage: tak_viewer --headless --export-c3d-batch DIR [OPTIONS] [--dry-run] FILE...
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
    let command = parse_inputs(args, true)?;
    let dir = resolve(command.output);
    if !dir.is_dir() {
        return Err(CommandError::Argument(format!("저장할 폴더를 찾을 수 없어요. ({})", dir.display())));
    }
    let real = dir.canonicalize().map_err(|e| CommandError::Failure(format!("{}: {e}", dir.display())))?;
    if [&dir, &real].iter().any(|path| tak::repo_root(path).is_some_and(|root| tak::in_repo_input(path, &root))) {
        return Err(CommandError::Argument("input/ 폴더에는 저장하지 않아요. 다른 폴더를 골라 주세요.".into()));
    }
    // Keep both name selection and writes on the checked folder if an alias moves.
    let dir = real;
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
    for (source, name) in files.into_iter().zip(free_names(&dir, &wanted)) {
        let output = dir.join(name);
        let result = Source::read(&source).and_then(|take| {
            let options = command.bounds.resolve(&command.options, take.take())?;
            if command.dry_run {
                take.write(&options, &mut io::sink()).map(|report| (output.clone(), report))
            } else {
                take.save(&options, &output, Taken::Number)
            }
        });
        items.push(match result {
            Ok((path, report)) => json!({
                "source": source.to_string_lossy(), "output": path.to_string_lossy(),
                "status": if command.dry_run { "planned" } else { "saved" },
                "frames": report.frames, "markers": report.markers,
                "plates": report.plates, "analog_channels": report.analog_channels,
            }),
            Err(error) => {
                code = 1;
                json!({"source": source.to_string_lossy(), "output": output.to_string_lossy(),
                    "status": "failed", "error": error.to_string()})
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
