//! Who has a recording in use: the window that makes it or one that plays it. One small file per
//! use in a folder that all windows share, locked while its owner runs. A crash frees the lock.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use { Making, Playing }

/// Keep it as long as the recording is in use.
#[derive(Debug)]
pub struct InUse { path: PathBuf, file: Option<File> }

/// For a window that plays a recording. None only leaves the recording without this protection.
pub fn playing(take: &Path, id: &str) -> Option<InUse> { claim(take, id, Use::Playing).ok() }
pub(super) fn making(take: &Path, id: &str) -> Option<InUse> { claim(take, id, Use::Making).ok() }

fn folder() -> PathBuf { coordination_root().join("tak_viewer_recordings_v1") }

fn prefix(take: &Path, id: &str, what: Use) -> io::Result<String> {
    Ok(format!("{}.{id}.{what:?}.", path_lock_key(take)?))
}

fn claim(take: &Path, id: &str, what: Use) -> io::Result<InUse> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let own = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = folder().join(prefix(take, id, what)? + &own);
    std::fs::create_dir_all(folder())?;
    let new = folder().join(format!(".new.{own}"));
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&new)?;
    // Lock before the others can see it. They clear away what nobody holds.
    let held = file.try_lock().map_err(io::Error::from).and_then(|()| std::fs::rename(&new, &path));
    if let Err(e) = held {
        drop(file);
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    Ok(InUse { path, file: Some(file) })
}

impl Drop for InUse {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Why a recording must stay for now. Viewers up to 0.136.0 give no sign, but a recorder adds a part
/// every five seconds, so a recording without an end is left alone for half a minute.
pub fn blocked(take: &Path, id: &str, last_ms: u64, complete: bool) -> Option<Use> {
    used(take, id).or_else(|| (!complete && recent(last_ms)).then_some(Use::Making))
}

fn recent(last_ms: u64) -> bool {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    now.abs_diff(last_ms) < 30_000
}

pub(crate) fn used(take: &Path, id: &str) -> Option<Use> {
    [Use::Making, Use::Playing].into_iter().find(|&what| claimed(take, id, what).unwrap_or(false))
}

pub(super) fn check_save(take: &Path, id: &str, last_ms: u64) -> Result<()> {
    match claimed(take, id, Use::Making) {
        Err(_) => err(RECORDING_UNKNOWN),
        Ok(true) => err(RECORDING_RUNNING),
        Ok(false) if recent(last_ms) => err(RECORDING_RECENT),
        Ok(false) => Ok(()),
    }
}

fn claimed(take: &Path, id: &str, what: Use) -> io::Result<bool> {
    let prefix = prefix(take, id, what)?;
    for entry in std::fs::read_dir(folder())? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(&prefix) { continue; }
        let file = File::open(entry.path())?;
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => return Ok(true),
            Err(e) => return Err(e.into()),
            Ok(()) => {
                drop(file);
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(false)
}
