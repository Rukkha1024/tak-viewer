//! Owner-only socket directory under sticky /tmp. No registry file is trusted.
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

fn endpoint(pid: u32, create: bool) -> io::Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let dir = PathBuf::from(format!("/tmp/tak-viewer-{uid}"));
    if create {
        match DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    let info = dir.symlink_metadata()?;
    if !info.is_dir() || info.uid() != uid || info.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir.join(format!("{pid}.sock")))
}

fn bind(path: &Path) -> io::Result<UnixListener> {
    // Only the process owning this PID can register. A crash leaves the inode behind.
    if let Ok(info) = path.symlink_metadata() {
        if info.file_type().is_socket() && info.uid() == unsafe { libc::geteuid() } {
            fs::remove_file(path)?;
        }
    }
    UnixListener::bind(path)
}

fn configure(stream: UnixStream) -> io::Result<UnixStream> {
    stream.set_read_timeout(Some(super::TIMEOUT))?;
    stream.set_write_timeout(Some(super::TIMEOUT))?;
    Ok(stream)
}

pub(super) fn connect(pid: u32) -> Result<UnixStream, String> {
    endpoint(pid, false)
        .and_then(UnixStream::connect)
        .and_then(configure)
        .map_err(|e| format!("창을 찾을 수 없어요. PID {pid} ({e})"))
}

pub(super) fn listen(pid: u32, handle: impl Fn(UnixStream)) -> Result<(), String> {
    let path = endpoint(pid, true).map_err(|e| e.to_string())?;
    let listener = bind(&path).map_err(|e| e.to_string())?;
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                // A peer may already be gone when we configure the accepted socket.
                if let Ok(stream) = configure(stream) {
                    handle(stream);
                }
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted) => continue,
            // Darwin may return EINVAL if the peer closed before accept completed.
            #[cfg(target_os = "macos")]
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn recover_crashed_socket_but_preserve_regular_files() {
    let path = endpoint(std::process::id(), true).unwrap().with_extension("test");
    drop(bind(&path).unwrap());
    let listener = bind(&path).unwrap();
    drop(UnixStream::connect(&path).unwrap());
    drop(listener);
    fs::remove_file(&path).unwrap();
    fs::File::create_new(&path).unwrap();
    assert!(bind(&path).is_err());
    fs::remove_file(path).unwrap();
}
