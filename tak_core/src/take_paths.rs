//! File paths of recordings: which spellings mean one file, the name to show, and destination
//! checks for dump and picture writers. Recording lists skip on-disk trash.
//!
//! One file, by rule. A hard link counts as another file in all of them.
//! - [`same_target`]: where both lead, also for a file that is not there yet.
//! - [`resolved`]: the same per path, to keep as a key.
//! - [`same_existing`]: both must be there.
//! - [`letters_key`]: by text, letter case ignored. Two real files can share it: only to refuse.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn take_name(path: &Path, windows: bool, c3d_writer: bool) -> bool {
    let is_take = |p: &Path| crate::tak::is_take_path(p) || crate::takm::is_takm_path(p)
        || (!c3d_writer && crate::c3d::command::is_c3d(p));
    if is_take(path) {
        return true;
    }
    if windows {
        if let Some(name) = path.file_name() {
            let name = name.to_string_lossy();
            let base = name.split(':').next().unwrap_or_default().trim_end_matches(['.', ' ']);
            return is_take(Path::new(base));
        }
    }
    false
}

/// Keep path errors separate from a take refusal so commands can retain their diagnostics.
#[derive(Debug)]
pub enum Refused {
    Take,
    Io(io::Error),
}

pub fn check_output(path: &Path) -> Result<PathBuf, Refused> {
    check_destination(path, false)
}

pub(crate) fn protected_c3d_destination(path: &Path) -> bool {
    matches!(check_destination(path, true), Err(Refused::Take))
}

fn check_destination(path: &Path, c3d_writer: bool) -> Result<PathBuf, Refused> {
    let mut target = path.to_owned();
    // canonical_target alone treats a dangling symlink as a new file. Follow the
    // final component explicitly so creating its target leaves the link intact.
    for _ in 0..40 {
        if take_name(&target, cfg!(windows), c3d_writer) {
            return Err(Refused::Take);
        }
        if !target.is_symlink() {
            let resolved = crate::takm::canonical_target(&target).map_err(Refused::Io)?;
            return if take_name(&resolved, cfg!(windows), c3d_writer) {
                Err(Refused::Take)
            } else if [path, &resolved].iter().any(|p| crate::tak::repo_root(p)
                .is_some_and(|root| crate::tak::in_repo_input(p, &root))) {
                Err(Refused::Io(io::Error::new(io::ErrorKind::PermissionDenied, "input/ 폴더에는 저장하지 않아요.")))
            } else {
                Ok(resolved)
            };
        }
        target = target.with_file_name(fs::read_link(&target).map_err(Refused::Io)?);
    }
    Err(Refused::Io(io::Error::other("too many symbolic links")))
}

/// Early argument check. The writer repeats it after reading or rendering.
pub fn is_take_output(path: &Path) -> bool {
    matches!(check_output(path), Err(Refused::Take))
}

pub fn replace_output(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    replace_checked(path, false, write)
}

pub(crate) fn replace_c3d(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    replace_checked(path, true, write)
}

fn replace_checked(path: &Path, c3d_writer: bool, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let target = check_destination(path, c3d_writer).map_err(|error| match error {
        Refused::Take => io::Error::new(io::ErrorKind::InvalidInput, "refusing to write a .tak path"),
        Refused::Io(error) => error,
    })?;
    // Rename needs only directory access. Keep the old file's write-access check
    // without ever opening it for truncation (it may be a hard link to a take).
    match fs::metadata(&target) {
        Ok(meta) if meta.is_file() => {
            fs::OpenOptions::new().write(true).open(&target)?;
        }
        Ok(_) => return Err(io::Error::other("output is not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    crate::cli_json::replace_file_with(&target, write)
}

/// Do both paths lead to one place? Links are followed and missing last parts kept. When the disk
/// gives no answer for one of them, both are compared as typed.
pub fn same_target(a: &Path, b: &Path) -> bool {
    match (crate::takm::canonical_target(a), crate::takm::canonical_target(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Where the path leads, or the path as typed when the disk gives no answer.
pub fn resolved(path: &Path) -> PathBuf {
    crate::takm::canonical_target(path).unwrap_or_else(|_| path.to_path_buf())
}

fn trash_folder(name: &str) -> bool {
    let name = if cfg!(windows) { name.trim_end_matches(['.', ' ']) } else { name };
    // Shared .Trash or private .Trash-<uid>. A folder such as .Trash-notes is ordinary.
    let base = match name.split_once('-') {
        Some((base, uid)) if !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) => base,
        Some(_) => return false,
        None => name,
    };
    if cfg!(any(windows, target_os = "macos")) { base.eq_ignore_ascii_case(".Trash") } else { base == ".Trash" }
}

/// Pure folder check for saved paths and resolved targets. A file's own name is unrestricted.
pub fn in_trash(dir: &Path) -> bool {
    dir.iter().any(|part| trash_folder(&part.to_string_lossy()))
}

/// Read one level on a worker. Keep the original names and per-entry errors for CLI callers.
/// Check the root once and follow only links, so regular recordings need no extra disk reads.
pub fn visible_entries(dir: &Path) -> io::Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    let entries = if in_trash(dir) || in_trash(&fs::canonicalize(dir)?) {
        None
    } else {
        Some(fs::read_dir(dir)?)
    };
    Ok(entries.into_iter().flatten().filter(|item| {
        let Ok(entry) = item else { return true };
        let Ok(kind) = entry.file_type() else { return true };
        if kind.is_dir() {
            return !trash_folder(&entry.file_name().to_string_lossy());
        }
        if !kind.is_symlink() { return true; }
        // Let each caller handle broken links: CLI batches report them, Explorer skips them.
        let path = entry.path();
        let target = fs::canonicalize(&path).or_else(|_| fs::read_link(&path));
        !target.is_ok_and(|target| target.parent().is_some_and(in_trash))
    }))
}

/// The address on the disk of a file that others may replace right now. Windows opens the file and
/// then asks for its name, and a file replaced in between answers with its place among the deleted.
pub fn live_address(path: &Path) -> io::Result<std::path::PathBuf> {
    for _ in 0..200 {
        let found = fs::canonicalize(path)?;
        if !cfg!(windows) || !found.components().any(|c| c.as_os_str() == "$Extend") { return Ok(found); }
        std::thread::yield_now();
    }
    Err(io::ErrorKind::NotFound.into())
}

/// One file that is there, under two spellings. A missing file is nobody's twin.
pub fn same_existing(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The path as text without letter case and slash direction. Never proof of one file.
pub fn letters_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

pub const BYTES_PER_MB: f64 = 1_048_576.0;

/// Match the Windows Explorer unit in lists, transfers and conversion reports.
pub fn file_size_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / BYTES_PER_MB)
}

/// The last part of a path to show. Empty for `/` or `..`.
pub fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The last part of a path to show, or the whole path when it has none.
pub fn file_name_or_path(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// `a.b.takm` → (`a.b`, `.takm`). A leading dot starts no ending: `.takm` → (`.takm`, empty).
pub fn split_ending(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_rule_for_one_file_answers_its_own_question() {
        let dir = crate::test_support::TempDir::new("one_file");
        let there = |name: &str| {
            let path = dir.join(name);
            fs::write(&path, b"same").unwrap();
            path
        };
        let (a, b) = (there("a.takm"), there("b.takm"));
        fs::create_dir(dir.join("sub")).unwrap();
        let a_again = dir.join("sub").join("..").join("a.takm");
        let hard = dir.join("hard.takm");
        fs::hard_link(&a, &hard).unwrap();
        let (gone, gone_again) = (dir.join("gone.takm"), dir.join("sub").join("..").join("gone.takm"));
        let gone_loud = dir.join("GONE.takm");
        let rules = |a: &Path, b: &Path| {
            (same_target(a, b), resolved(a) == resolved(b), same_existing(a, b), letters_key(a) == letters_key(b))
        };
        for (what, one, two, want) in [
            ("same text", &a, &a, (true, true, true, true)),
            ("other spelling", &a, &a_again, (true, true, true, false)),
            ("same bytes", &a, &b, (false, false, false, false)),
            ("hard link", &a, &hard, (false, false, false, false)),
            ("not there", &gone, &gone, (true, true, false, true)),
            ("not there, other spelling", &gone, &gone_again, (true, true, false, false)),
            ("not there, other letters", &gone, &gone_loud, (false, false, false, true)),
            ("one there", &a, &gone, (false, false, false, false)),
        ] {
            assert_eq!(rules(one, two), want, "{what}");
            assert_eq!(rules(two, one), want, "{what}, turned round");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_lead_to_their_file_and_an_unanswered_path_is_taken_as_typed() {
        let dir = crate::test_support::TempDir::new("one_file_links");
        fs::create_dir(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("folder")).unwrap();
        let file = dir.join("real/a.takm");
        fs::write(&file, b"takm").unwrap();
        std::os::unix::fs::symlink(&file, dir.join("alias.takm")).unwrap();
        for other in ["alias.takm", "folder/a.takm"].map(|name| dir.join(name)) {
            assert!(same_target(&file, &other) && same_existing(&file, &other), "{other:?}");
            assert_eq!(resolved(&file), resolved(&other));
        }
        // A link to nothing is not the file it names.
        std::os::unix::fs::symlink(dir.join("gone.takm"), dir.join("dangling.takm")).unwrap();
        assert!(!same_target(&dir.join("gone.takm"), &dir.join("dangling.takm")));
        // Nothing lies below a file, so the disk gives no answer.
        let (below, below_link) = (dir.join("folder/a.takm/x"), dir.join("real/a.takm/x"));
        assert_eq!(resolved(&below), below);
        assert!(same_target(&below, &below) && !same_target(&below, &below_link));
        // As typed, `a.takm/` and `a.takm` are equal. Kept as keys they are two, except on a Mac, which answers for both.
        let (plain, slash) = (dir.join("folder/a.takm"), dir.join("folder/a.takm/"));
        assert!(same_target(&plain, &slash));
        assert_eq!(resolved(&plain) == resolved(&slash), cfg!(target_os = "macos"));
    }

    #[test]
    fn a_name_to_show_falls_back_to_nothing_or_to_the_path() {
        for (path, name, or_path) in [
            ("/data/a.takm", "a.takm", "a.takm"),
            ("a/b/", "b", "b"),
            ("a/.", "a", "a"),
            ("/", "", "/"),
            ("..", "", ".."),
            ("", "", ""),
        ] {
            assert_eq!((file_name(Path::new(path)).as_str(), file_name_or_path(Path::new(path)).as_str()), (name, or_path), "{path}");
        }
        for (name, want) in [("a.b.takm", ("a.b", ".takm")), (".takm", (".takm", "")), ("..takm", (".", ".takm")), ("x.", ("x", ".")),
            ("한글.tak", ("한글", ".tak")), ("plain", ("plain", "")), ("", ("", ""))] {
            assert_eq!(split_ending(name), want, "{name}");
        }
    }

    #[test]
    fn take_names_include_windows_aliases() {
        for (name, unix, windows) in [
            ("a.TaK", true, true),
            ("a.taKM", true, true),
            ("a.C3D", true, true),
            ("a.c3d:stream.png", false, true),
            ("a.tak.", false, true),
            ("a.TAKm. . ", false, true),
            ("a.Tak ", false, true),
            ("a.tak:x", false, true),
            ("a.tak::$DATA", false, true),
            ("a.takm:stream.png", false, true),
            ("a.tak .:stream:$DATA", false, true),
            ("a.tak.png", false, false),
            ("a.takm/result.json", false, false),
            ("out.png", false, false),
        ] {
            assert_eq!(take_name(Path::new(name), false, false), unix, "{name}");
            assert_eq!(take_name(Path::new(name), true, false), windows, "{name}");
        }
    }
}
