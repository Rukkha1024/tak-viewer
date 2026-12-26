//! A finished file gets a name that no other file has.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::tak::TakError;

/// `walk.c3d`, `walk (1).c3d`, `walk (2).c3d`. A name holds 255 letters, so a long one gives up its last ones.
fn numbered(path: &Path, number: u32) -> PathBuf {
    if number == 0 { return path.to_owned(); }
    let part = |text: Option<&std::ffi::OsStr>| text.unwrap_or_default().to_string_lossy().into_owned();
    let (mut stem, end) = (part(path.file_stem()), format!(" ({number}).{}", part(path.extension())));
    let units = |text: &str| if cfg!(windows) { text.encode_utf16().count() } else { text.len() };
    while units(&stem) + units(&end) > 255 { stem.pop(); }
    path.with_file_name(stem + &end)
}

/// Which names files called `wanted` would get in `dir` now, one after the other. Big and small
/// letters count as the same name. Only for showing: `write_new` finds the name again.
pub fn free_names(dir: &Path, wanted: &[String]) -> Vec<String> {
    let mut used = HashSet::new();
    wanted.iter().map(|name| {
        let free = (0..).map(|number| numbered(Path::new(name), number).to_string_lossy().into_owned())
            .find(|name| !used.contains(&name.to_lowercase()) && dir.join(name).symlink_metadata().is_err());
        let free = free.unwrap_or_else(|| name.clone());
        used.insert(free.to_lowercase());
        free
    }).collect()
}

/// Write beside `path`, then give the finished file its name. The system refuses a name that is
/// taken in the same step, so two programs cannot replace each other's file. `number` = then try
/// the next name.
pub(super) fn write_new(path: &Path, number: bool, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (temporary, mut file) = loop {
        let name = path.with_file_name(format!(".tak-c3d-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match OpenOptions::new().write(true).create_new(true).open(&name) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            file => break (name, file?),
        }
    };
    let written = write(&mut file);
    drop(file);
    let placed = written.and_then(|()| {
        (0..).find_map(|n| {
            let name = numbered(path, n);
            match crate::takm::place_new(&temporary, &name) {
                Err(e) if number && e.kind() == io::ErrorKind::AlreadyExists => None,
                done => Some(done.map(|()| name)),
            }
        }).unwrap_or_else(|| Err(io::ErrorKind::AlreadyExists.into()))
    });
    let _ = fs::remove_file(&temporary);
    placed
}

/// Why a file could not be written, in the words of the app.
pub(super) fn write_error(error: io::Error) -> TakError {
    use io::ErrorKind::*;
    let why = match error.kind() {
        AlreadyExists => "같은 이름의 파일이 이미 있어요.",
        PermissionDenied | ReadOnlyFilesystem | ResourceBusy => "이 폴더에 쓸 수 없거나 다른 프로그램이 파일을 쓰고 있어요.",
        StorageFull | QuotaExceeded | FileTooLarge => "저장할 공간이 모자라요.",
        NotFound | NotADirectory => "저장할 폴더를 찾을 수 없어요.",
        _ => "파일을 쓰지 못했어요.",
    };
    TakError(match error.raw_os_error() { Some(code) => format!("{why} (오류 {code})"), None => why.into() })
}
