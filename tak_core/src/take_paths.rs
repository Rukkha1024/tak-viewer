//! Destination checks for dump and picture writers. Folder policy stays with the caller.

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

#[cfg(test)]
mod tests {
    use super::*;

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
