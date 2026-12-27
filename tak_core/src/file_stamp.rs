//! "Has this file changed?" by size and modification time, read in one place.
//!
//! The type names the rule for a time the system does not give:
//! - [`FileStamp`]: the time may be missing. Two missing times are equal, then only the size tells.
//! - [`TimedStamp`]: no time, no stamp. Such a file never counts as unchanged.
//!
//! An equal stamp says "not touched", never "same content": a writer can put the old time back.
//! Where a recording is at stake, the caller also checks its content, seal or file number.
//! Asking the path or the open file, growth and folders stay with the caller too.

use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::SystemTime;

/// Native volume and file number. Two copies may have the same size and modification time.
#[cfg(unix)]
pub(crate) fn number(file: &std::fs::File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}
#[cfg(windows)]
pub(crate) fn number(file: &std::fs::File) -> io::Result<(u64, u64)> {
    let info = windows_info(file)?;
    Ok((info[7] as u64, (info[11] as u64) << 32 | info[12] as u64))
}

/// In-place writes change all hard links to the open file.
#[cfg(unix)]
pub fn link_count(file: &std::fs::File) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink())
}

#[cfg(windows)]
pub fn link_count(file: &std::fs::File) -> io::Result<u64> {
    Ok(u64::from(windows_info(file)?[10]))
}

#[cfg(not(any(unix, windows)))]
pub fn link_count(_: &std::fs::File) -> io::Result<u64> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "파일의 연결 수를 확인할 수 없어요."))
}

#[cfg(windows)]
fn windows_info(file: &std::fs::File) -> io::Result<[u32; 13]> {
    use std::os::windows::io::AsRawHandle;
    // std's volume/file-index accessors are unstable. The native structure consists of
    // 13 DWORDs: attributes, 3 FILETIMEs, volume, size high/low, links, index high/low.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut [u32; 13]) -> i32;
    }
    let mut info = [0u32; 13];
    // SAFETY: this open File owns a valid handle; info has exactly the documented layout
    // and remains writable for the duration of this synchronous call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info)
}

/// Size and time, the time as far as the system gives one.
pub type FileStamp = (u64, Option<SystemTime>);

pub fn of(meta: &Metadata) -> FileStamp {
    (meta.len(), meta.modified().ok())
}

/// Follows a link.
pub fn at(path: &Path) -> io::Result<FileStamp> {
    std::fs::metadata(path).map(|meta| of(&meta))
}

/// Size and a known time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedStamp {
    pub size: u64,
    pub modified: SystemTime,
}

impl TimedStamp {
    pub fn known((size, modified): FileStamp) -> Option<Self> {
        modified.map(|modified| Self { size, modified })
    }

    pub fn of(meta: &Metadata) -> Option<Self> {
        Self::known(of(meta))
    }

    /// `None` also for a file that cannot be asked.
    pub fn at(path: &Path) -> Option<Self> {
        Self::known(at(path).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_missing_time_equals_a_missing_time_only_where_it_may_be_missing() {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(9);
        let unknown: FileStamp = (4, None);
        assert_eq!(unknown, (4, None));
        assert_ne!(unknown, (5, None));
        assert_ne!(unknown, (4, Some(time)));
        assert_eq!(TimedStamp::known(unknown), None);
        assert_eq!(TimedStamp::known((4, Some(time))), Some(TimedStamp { size: 4, modified: time }));
    }

    #[test]
    fn a_stamp_tells_another_size_or_time_from_the_path_and_from_the_open_file() {
        let dir = crate::test_support::TempDir::new("file_stamp");
        let path = dir.join("a.tak");
        assert!(at(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
        assert_eq!(TimedStamp::at(&path), None);
        // Before 1970, 100 ns apart, and far ahead: the smallest step of NTFS.
        let start = SystemTime::UNIX_EPOCH - Duration::from_secs(86_400);
        let step = Duration::from_nanos(100);
        let mut seen: Vec<(FileStamp, TimedStamp)> = Vec::new();
        for bytes in [&b"1234"[..], b"12345"] {
            for time in [start, start + step, start + Duration::from_secs(4_000_000_000)] {
                std::fs::write(&path, bytes).unwrap();
                let file = std::fs::File::options().write(true).open(&path).unwrap();
                file.set_modified(time).unwrap();
                let now = (at(&path).unwrap(), TimedStamp::at(&path).unwrap());
                assert_eq!(now.0, (bytes.len() as u64, Some(time)));
                assert_eq!(now, (of(&file.metadata().unwrap()), TimedStamp::of(&file.metadata().unwrap()).unwrap()));
                assert!(seen.iter().all(|old| old.0 != now.0 && old.1 != now.1), "{now:?}");
                seen.push(now);
            }
        }
    }
}
