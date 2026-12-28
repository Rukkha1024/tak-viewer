//! Shared version fields for CLI JSON objects and opt-in array envelopes.

use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Serialize)]
pub struct Producer {
    name: &'static str,
    version: &'static str,
}

pub const PRODUCER: Producer = Producer {
    name: "tak_viewer",
    version: env!("CARGO_PKG_VERSION"),
};

#[derive(Debug, Serialize)]
pub struct Version {
    pub producer: Producer,
    pub schema: u32,
}

impl Version {
    pub const fn new(schema: u32) -> Self {
        Self {
            producer: PRODUCER,
            schema,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Envelope<T> {
    #[serde(flatten)]
    pub version: Version,
    pub items: T,
}

impl<T> Envelope<T> {
    pub fn new(schema: u32, items: T) -> Self {
        Self {
            version: Version::new(schema),
            items,
        }
    }
}

pub(crate) fn pretty_line(value: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    let mut json = serde_json::to_vec_pretty(value)?;
    json.push(b'\n');
    Ok(json)
}

pub fn replace_file(destination: &Path, json: &[u8]) -> io::Result<()> {
    replace_file_with(destination, |file| file.write_all(json))
}

#[cfg(all(test, unix))]
#[test]
fn replacement_keeps_private_mode_and_cleans_failed_parts() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::test_support::TempDir::new("private_json");
    let path = dir.join("existing.json");
    replace_file(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let err = replace_file_with(&path, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::other("interrupted"))
    }).unwrap_err();
    assert_eq!(err.to_string(), "interrupted");
    assert_eq!(fs::read(&path).unwrap(), b"old");
    replace_file(&path, b"new").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

pub(crate) fn replace_file_with(
    destination: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    replace_checked(destination, write, || Ok(()))
}

/// Finish writing before acquiring the caller's guard. Keep it through rename.
pub fn replace_checked<G>(
    destination: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
    check: impl FnOnce() -> io::Result<G>,
) -> io::Result<()> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let temporary = destination.with_file_name(format!(
        ".tak-cli-{}-{}.part",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
    ));
    stage(destination, &temporary, write, check)
}

/// The window registry owns a fixed scratch name under its PID lock.
pub fn replace_via(destination: &Path, temporary: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    stage(destination, temporary, write, || Ok(()))
}

fn stage<G>(destination: &Path, temporary: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>,
    check: impl FnOnce() -> io::Result<G>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(temporary)?;
    let written = (|| {
        #[cfg(unix)]
        match fs::symlink_metadata(destination) {
            Ok(old) if old.is_file() => file.set_permissions(old.permissions())?,
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        write(&mut file)
    })();
    drop(file);
    let result = written.and_then(|()| {
        let _guard = check()?;
        fs::rename(temporary, destination)
    });
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
