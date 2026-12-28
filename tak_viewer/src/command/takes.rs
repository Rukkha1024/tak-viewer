//! List one Explorer folder, or search below it using Find in Folder.

use crate::storage::{file_ops, workspace};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tak_core::cli_args::{next_value, ValuePolicy};
use tak_core::cli_json::Envelope;

pub(crate) const USAGE: &str = "tak_viewer --list-takes DIR [--find TEXT]";

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<(PathBuf, Option<&str>), String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let path = next_value(&mut args, "--list-takes", ValuePolicy::NonEmpty)?;
    let dir = workspace::literal_path(path);
    if dir.as_os_str().is_empty() {
        return Err(format!("폴더 경로를 써 주세요 ({path})."));
    }
    let mut find = None;
    if args.next_if_eq(&"--find").is_some() {
        let text = next_value(&mut args, "--find", ValuePolicy::NonEmpty)?.trim();
        if text.is_empty() {
            return Err("--find 뒤에 찾을 이름을 써 주세요.".into());
        }
        find = Some(text);
    }
    if let Some(extra) = args.next() {
        return Err(format!("--list-takes에서 쓸 수 없는 값이에요 ({extra})."));
    }
    Ok((dir, find))
}

fn paths(dir: &Path, find: Option<&str>) -> Result<Vec<PathBuf>, String> {
    if let Some(text) = find {
        // Explorer skips unreadable branches. A bad root must fail the command.
        drop(workspace::visible_entries(dir).map_err(|e| format!("{}: {e}", dir.display()))?);
        return Ok(file_ops::find_in_folder(dir, text, usize::MAX).0);
    }
    match workspace::list_dir_with_names(dir, true) {
        workspace::Listing::Ready { files, .. } => Ok(files.into_iter().map(|f| f.path).collect()),
        workspace::Listing::Failed(e) => Err(format!("{}: {e}", dir.display())),
        workspace::Listing::Loading => Err(format!("{}: 아직 읽는 중이에요.", dir.display())),
    }
}

fn execute(args: &[String], mut out: impl Write) -> Result<(), (i32, String)> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        return writeln!(out, "{USAGE}").map_err(|e| (1, e.to_string()));
    }
    let (dir, find) = parse(args).map_err(|e| (2, format!("{e}\n{USAGE}")))?;
    let items = paths(&dir, find).map_err(|e| (1, e))?;
    write_items(items, out)
}

fn write_items(items: Vec<PathBuf>, mut out: impl Write) -> Result<(), (i32, String)> {
    if let Some(path) = items.iter().find(|p| p.to_str().is_none()) {
        return Err((1, format!("파일 이름을 글자로 표시할 수 없어요. ({path:?})")));
    }
    serde_json::to_writer(&mut out, &Envelope::new(1, items)).map_err(|e| (1, e.to_string()))?;
    writeln!(out).map_err(|e| (1, e.to_string()))
}

pub(crate) fn run(args: &[String]) -> Result<(), (i32, String)> {
    execute(args, io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tak_core::test_support::{args, touch, TempDir};

    #[test]
    fn c3d_is_listed_and_searchable() {
        let dir = TempDir::new("list_c3d");
        let file = dir.join("walk.C3D");
        touch(&file);
        for find in [None, Some("walk")] {
            assert_eq!(paths(&dir, find).unwrap(), [file.clone()]);
        }
    }

    #[test]
    fn s7_check_takes_lists_and_finds_files_under_similar_names() {
        let dir = TempDir::new("s7_check_takes");
        for name in ["x.Trash-1000", ".Trash-notes", ".Trash-", ".Trash-42old"] {
            let folder = dir.join(name);
            std::fs::create_dir(&folder).unwrap();
            let file = folder.join("walk.c3d");
            touch(&file);
            for find in [None, Some("walk")] {
                assert_eq!(paths(&folder, find).unwrap(), [file.clone()]);
            }
        }
        // Find skips hidden children, even when naming one directly is allowed.
        assert_eq!(paths(&dir, Some("walk")).unwrap(), [dir.join("x.Trash-1000/walk.c3d")]);
    }

    #[test]
    fn literal_folder_and_take_arguments() {
        let dir = TempDir::new("literal_takes");
        let sibling = dir.join("보행");
        let chosen = dir.join("보행'");
        std::fs::create_dir(&sibling).unwrap();
        touch(&sibling.join("wrong.takm"));
        let words = vec![chosen.display().to_string()];
        assert_eq!(execute(&words, io::sink()).unwrap_err().0, 1);
        std::fs::create_dir(&chosen).unwrap();
        let file = chosen.join("'actual.takm");
        touch(&file);
        for search in [false, true] {
            let mut input = words.clone();
            if search { input.extend(args(&["--find", "takm"])); }
            assert_eq!(paths(&parse(&input).unwrap().0, search.then_some("takm")).unwrap(), [file.clone()]);
        }
    }

    #[test]
    fn literal_filename_preserves_leading_quote_and_space() {
        assert_eq!(workspace::convert_literal_path("/mnt/c/보행'", "Ubuntu"), r"C:\보행'");
        assert_eq!(workspace::convert_literal_path("/work/보행'", "Ubuntu"), r"\\wsl.localhost\Ubuntu\work\보행'");
        for name in ["'actual.takm", " actual.takm", "'quoted.takm'"] {
            assert_eq!(parse(&args(&[name])).unwrap().0, PathBuf::from(name));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unrepresentable_take_name_is_an_error_before_json() {
        use std::os::unix::ffi::OsStrExt;
        let dir = TempDir::new("byte_takes");
        let invalid = dir.join(std::ffi::OsStr::from_bytes(b"\xff.takm"));
        let mut out = Vec::new();
        assert_eq!(write_items(vec![dir.join("valid.takm"), invalid.clone()], &mut out).unwrap_err().0, 1);
        assert!(out.is_empty());
        // Some Mac volumes reject this name before the directory reader can see it.
        if let Err(error) = std::fs::write(&invalid, b"x") {
            #[cfg(target_os = "macos")]
            if error.raw_os_error() == Some(libc::EILSEQ) {
                return;
            }
            panic!("Cannot create the non-UTF-8 test file: {error}");
        }
        touch(&dir.join("�.takm"));
        let path = dir.to_str().unwrap();
        for input in [args(&[path]), args(&[path, "--find", "takm"])] {
            let mut out = vec![];
            assert_eq!(execute(&input, &mut out).unwrap_err().0, 1);
            assert!(out.is_empty());
        }
    }

    #[test]
    fn explorer_listing_and_recursive_name_search() {
        let dir = TempDir::new("takes");
        for sub in ["walk", ".hidden"] {
            std::fs::create_dir(dir.join(sub)).unwrap();
            touch(&dir.join(sub).join("step.takm"));
        }
        touch(&dir.join("Step.TAKM"));
        touch(&dir.join("another.takm"));
        touch(&dir.join("step.csv"));
        let list = |extra: &[&str]| {
            let mut words = vec![dir.display().to_string()];
            words.extend(args(extra));
            let mut out = vec![];
            execute(&words, &mut out).unwrap();
            let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(json["schema"], 1);
            assert_eq!(json["producer"]["name"], "tak_viewer");
            serde_json::from_value::<Vec<PathBuf>>(json["items"].clone()).unwrap()
        };
        assert_eq!(list(&[]), [dir.join("another.takm"), dir.join("Step.TAKM")]);
        assert_eq!(list(&["--find", " TEp "]), [dir.join("Step.TAKM"), dir.join("walk/step.takm")]);
        assert!(list(&["--find", "absent"]).is_empty());
    }

    #[test]
    fn invalid_arguments_and_unreadable_roots() {
        for bad in [
            &[][..], &["--bad"], &[".", "--bad"], &[".", "--find"],
            &[".", "--find", " "], &[".", "--find", "x", "--find", "y"],
        ] {
            assert_eq!(execute(&args(bad), io::sink()).unwrap_err().0, 2);
        }
        let dir = TempDir::new("takes_missing");
        let missing = dir.join("missing");
        let path = missing.to_str().unwrap();
        for bad in [&[path][..], &[path, "--find", "a"]] {
            let (code, message) = execute(&args(bad), io::sink()).unwrap_err();
            assert_eq!(code, 1);
            assert!(message.contains(path));
        }
    }
}
