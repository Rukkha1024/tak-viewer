//! EXPLORER file operations, backend only (no drawing): new folder, rename, copy / cut and paste,
//! move to trash, find in folder. Disk work: run on a worker thread.
//!
//! - Rename, cut (move) and trash only `.takm` and `.c3d`. `.tak` can be copied, never moved or removed.
//! - Never overwrite: a taken name gets ` copy`, ` copy 2`, … (VS Code).
//! - Nothing inside a repository's `input/` (originals).
//! - Mac Trash, Windows Recycle Bin for drives, same-mount trash for Linux and WSL paths.
//!
//! Every change returns a [`Done`] record. [`undo_guarded`] performs its inverse and returns the record
//! that undoes that again (redo), so the app keeps one record per history step.

use std::path::{Path, PathBuf};

pub use tak_core::take_paths::file_name_or_path as name_of;
use tak_core::take_paths::{same_existing, split_ending};

#[cfg(test)]
mod disk_tests;
mod freedesktop;
mod replay;
pub(crate) use replay::MoveGuard;
use replay::{Moves, Present, State};

/// One requested change.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    NewFolder { parent: PathBuf, name: String },
    Rename { from: PathBuf, name: String },
    /// `cut` = move (`.takm` and `.c3d`); otherwise copy.
    Paste { sources: Vec<PathBuf>, dest: PathBuf, cut: bool },
    Trash { paths: Vec<PathBuf> },
}

/// What a change did, as the record its undo needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    /// A folder made empty (undo removes it while it is still empty).
    Folder(PathBuf),
    /// A folder removed by undo (redo makes it again).
    FolderGone(PathBuf),
    /// Files moved `(from, to)` (undo moves each back).
    Moved(Moves),
    /// Files that now exist: pasted copies or files back from the trash (undo trashes them).
    Present(Vec<Present>),
    /// Files in the trash (undo puts each back).
    Trashed(Vec<Trashed>),
}

/// Result of one run: the record (None = nothing changed) and the reason for each skipped item,
/// in plain Korean.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub done: Option<Done>,
    pub skipped: Vec<String>,
    /// Failed restores still in the bin after a partial undo.
    pub retry: Vec<Trashed>,
}

impl Outcome {
    pub(crate) fn refused(why: impl Into<String>) -> Self {
        Self { skipped: vec![why.into()], ..Self::default() }
    }
}

impl Done {
    /// Short status-bar words, e.g. `Moved 2 to trash`.
    pub fn label(&self) -> String {
        let n = |k: usize, one: &str| if k == 1 { format!("1 {one}") } else { format!("{k} {one}s") };
        match self {
            Done::Folder(p) => format!("New folder {}", name_of(p)),
            Done::FolderGone(p) => format!("Removed folder {}", name_of(p)),
            Done::Moved(Moves { pairs, .. }) if pairs.len() == 1 && pairs[0].0.parent() == pairs[0].1.parent() => {
                format!("Renamed {} to {}", name_of(&pairs[0].0), name_of(&pairs[0].1))
            }
            Done::Moved(m) => format!("Moved {}", n(m.pairs.len(), "file")),
            Done::Present(paths) => format!("Added {}", n(paths.len(), "file")),
            Done::Trashed(items) => format!("Moved {} to trash", items.len()),
        }
    }

    /// Folders whose listing changed (the app re-reads them).
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = match self {
            Done::Folder(p) | Done::FolderGone(p) => p.parent().into_iter().map(Path::to_path_buf).collect(),
            Done::Moved(m) => m.pairs.iter().flat_map(|(a, b)| [a.parent(), b.parent()]).flatten().map(Path::to_path_buf).collect(),
            Done::Present(paths) => paths.iter().filter_map(|p| p.path.parent()).map(Path::to_path_buf).collect(),
            Done::Trashed(items) => items.iter().filter_map(|t| t.original.parent()).map(Path::to_path_buf).collect(),
        };
        out.sort();
        out.dedup();
        out
    }

    /// Files this record will move, trash or restore when undone (the app refuses while any is open).
    pub fn files(&self) -> Vec<PathBuf> {
        match self {
            Done::Folder(_) | Done::FolderGone(_) => vec![],
            Done::Moved(m) => m.pairs.iter().flat_map(|(a, b)| [a.clone(), b.clone()]).collect(),
            Done::Present(paths) => paths.iter().map(|p| p.path.clone()).collect(),
            Done::Trashed(items) => items.iter().flat_map(|t| std::iter::once(t.original.clone())
                .chain(t.payload().map(Path::to_owned))).collect(),
        }
    }
}

impl Op {
    /// Files this change moves, renames or trashes (the app refuses while any is open). Copies
    /// only read their sources.
    pub fn files(&self) -> Vec<PathBuf> {
        match self {
            Op::NewFolder { .. } => vec![],
            Op::Rename { from, .. } => vec![from.clone()],
            Op::Paste { sources, cut, .. } => if *cut { sources.clone() } else { vec![] },
            Op::Trash { paths } => paths.clone(),
        }
    }
}

fn editable_file(p: &Path) -> bool {
    tak_core::takm::is_takm_path(p) || tak_core::c3d::command::is_c3d(p)
}

fn is_take_file(p: &Path) -> bool {
    tak_core::tak::is_take_path(p) || editable_file(p)
}

const INPUT_REFUSED: &str = "원본 폴더(input) 안에서는 할 수 없어요.";
const TAK_REFUSED: &str = "TAK 파일은 옮기거나 이름을 바꾸거나 지울 수 없어요. 복사는 돼요.";

/// A file or folder name typed by a person: no folder separators or Windows-reserved letters.
pub fn check_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err("이름을 적어 주세요.".into());
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Err(format!("이름에 '{c}'는 쓸 수 없어요."));
    }
    if name.ends_with('.') {
        return Err("이름 끝에 점(.)은 쓸 수 없어요.".into());
    }
    if name.len() > 255 {
        return Err("이름이 너무 길어요.".into());
    }
    Ok(name)
}

/// `New Folder`, `New Folder 2`, … the first free one in `parent` (a default for the name box).
pub fn free_folder_name(parent: &Path, base: &str) -> String {
    (1..).map(|k| if k == 1 { base.to_owned() } else { format!("{base} {k}") })
        .find(|n| !parent.join(n).exists()).unwrap()
}

/// `a.takm` → `a copy.takm`, `a copy 2.takm`, … the first free name in `dest`.
pub fn free_copy_name(dest: &Path, name: &str) -> PathBuf {
    let (stem, ext) = split_ending(name);
    if !dest.join(name).exists() {
        return dest.join(name);
    }
    (1..).map(|k| dest.join(if k == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {k}{ext}") }))
        .find(|p| !p.exists()).unwrap()
}

/// Do one change. Disk work: call from a worker thread.
#[cfg(test)]
pub fn run(op: &Op) -> Outcome { run_guarded(op, &MoveGuard::default()) }

pub(crate) fn run_guarded(op: &Op, guard: &MoveGuard) -> Outcome {
    match op {
        Op::NewFolder { parent, name } => new_folder(parent, name),
        Op::Rename { from, name } => rename(from, name, guard),
        Op::Paste { sources, dest, cut } => paste(sources, dest, *cut, guard),
        Op::Trash { paths } => trash_files(paths.iter().map(|p| (p, None)), guard),
    }
}

fn new_folder(parent: &Path, name: &str) -> Outcome {
    let name = match check_name(name) { Ok(n) => n, Err(why) => return Outcome::refused(why) };
    if !parent.is_dir() {
        return Outcome::refused(format!("폴더를 찾을 수 없어요: {}", parent.display()));
    }
    let path = parent.join(name);
    if tak_core::takm::in_input(&path) {
        return Outcome::refused(INPUT_REFUSED);
    }
    if path.exists() {
        return Outcome::refused(format!("같은 이름이 이미 있어요: {name}"));
    }
    match std::fs::create_dir(&path) {
        Ok(()) => Outcome { done: Some(Done::Folder(path)), ..Outcome::default() },
        Err(e) => Outcome::refused(format!("폴더를 만들지 못했어요: {e}")),
    }
}

fn rename(from: &Path, name: &str, guard: &MoveGuard) -> Outcome {
    if !editable_file(from) {
        return Outcome::refused(TAK_REFUSED);
    }
    let name = match check_name(name) { Ok(n) => n, Err(why) => return Outcome::refused(why) };
    let extension = if tak_core::c3d::command::is_c3d(from) { "c3d" } else { "takm" };
    let name = if Path::new(name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case(extension)) {
        name.to_owned()
    } else {
        format!("{name}.{extension}")
    };
    if !from.is_file() {
        return Outcome::refused(format!("파일을 찾을 수 없어요: {}", from.display()));
    }
    if tak_core::takm::in_input(from) {
        return Outcome::refused(INPUT_REFUSED);
    }
    let to = from.with_file_name(&name);
    if to == from {
        return Outcome::default();
    }
    // A rename that only changes letters finds itself on Windows and Mac.
    if to.exists() && !same_existing(from, &to) {
        return Outcome::refused(format!("같은 이름의 파일이 이미 있어요: {name}"));
    }
    if let Err(why) = guard.before_move(from, &to) { return Outcome::refused(why); }
    match std::fs::rename(from, &to) {
        Ok(()) => Outcome { done: Some(Done::Moved(Moves::new(vec![(from.to_path_buf(), to)]))), ..Outcome::default() },
        Err(e) => Outcome::refused(format!("이름을 바꾸지 못했어요: {e}")),
    }
}

/// Copy through a hidden name in the destination folder, then rename: no half-written file ever
/// carries the final name.
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let tmp = to.with_file_name(format!(".{}.tak-viewer-copy", name_of(to)));
    let mut source = std::fs::File::open(from)?;
    let mut stage = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        let n = std::io::copy(&mut source, &mut stage)?;
        let want = source.metadata()?.len();
        if n != want {
            return Err(std::io::Error::other(format!("복사한 크기가 달라요 ({n} / {want} 바이트)")));
        }
        #[cfg(unix)]
        stage.set_permissions(source.metadata()?.permissions())?;
        stage.sync_all()?;
        drop(stage);
        tak_core::takm::place_new(&tmp, to)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Move: a rename, or (another disk) a verified copy and then removal of the source.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.symlink_metadata().is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "같은 이름이 이미 있어요"));
    }
    match trash::home_move(from, to, trash::entry_number(from)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices && from.is_file() => {
            copy_file(from, to)?;
            std::fs::remove_file(from).inspect_err(|_| { let _ = std::fs::remove_file(to); })
        }
        Err(e) => Err(e),
    }
}

fn paste(sources: &[PathBuf], dest: &Path, cut: bool, guard: &MoveGuard) -> Outcome {
    if !dest.is_dir() {
        return Outcome::refused(format!("붙여 넣을 폴더를 찾을 수 없어요: {}", dest.display()));
    }
    if tak_core::takm::in_input(&dest.join("x")) {
        return Outcome::refused(INPUT_REFUSED);
    }
    let mut skipped = vec![];
    let (mut copied, mut moved) = (vec![], vec![]);
    for src in sources {
        let name = name_of(src);
        if !src.is_file() || !is_take_file(src) {
            skipped.push(format!("{name}: TAK·TAKM·C3D 파일만 붙여 넣어요."));
            continue;
        }
        if cut && !editable_file(src) {
            skipped.push(format!("{name}: {TAK_REFUSED}"));
            continue;
        }
        if cut && tak_core::takm::in_input(src) {
            skipped.push(format!("{name}: {INPUT_REFUSED}"));
            continue;
        }
        if cut && src.parent() == Some(dest) {
            continue;
        }
        let to = free_copy_name(dest, &name);
        let result = if cut {
            if let Err(why) = guard.before_move(src, &to) { skipped.push(why); continue; }
            move_file(src, &to)
        } else { copy_file(src, &to) };
        match result {
            Ok(()) if cut => moved.push((src.clone(), to)),
            Ok(()) => copied.push(Present::new(to)),
            Err(e) => skipped.push(format!("{name}: {} 못 했어요 ({e})", if cut { "옮기지" } else { "복사하지" })),
        }
    }
    let done = if cut { (!moved.is_empty()).then(|| Done::Moved(Moves::new(moved))) } else { (!copied.is_empty()).then_some(Done::Present(copied)) };
    Outcome { done, skipped, ..Outcome::default() }
}

fn trash_files<'a>(paths: impl Iterator<Item = (&'a PathBuf, Option<&'a Present>)>, guard: &MoveGuard) -> Outcome {
    let mut skipped = vec![];
    let mut items = vec![];
    let mut batch = freedesktop::Batch::default();
    for (p, expected) in paths {
        let name = name_of(p);
        if !editable_file(p) {
            skipped.push(format!("{name}: {TAK_REFUSED}"));
            continue;
        }
        if !p.is_file() { skipped.push(format!("{name}: 파일을 찾을 수 없어요.")); continue; }
        if tak_core::takm::in_input(p) {
            skipped.push(format!("{name}: {INPUT_REFUSED}"));
            continue;
        }
        match trash::put_checked(p, &mut batch, expected, guard) {
            Ok(t) => items.push(t),
            Err(why) if why == trash::NO_TRASH => skipped.push(why),
            Err(why) => skipped.push(format!("{name}: {why}")),
        }
    }
    Outcome { done: (!items.is_empty()).then_some(Done::Trashed(items)), skipped, ..Outcome::default() }
}

/// Undo `done`: returns the record that undoes this undo (redo). Items that cannot go back are
/// listed in `skipped`; the others still go back.
#[cfg(test)]
pub fn undo(done: &Done) -> Outcome { undo_guarded(done, &MoveGuard::default()) }

pub(crate) fn undo_guarded(done: &Done, guard: &MoveGuard) -> Outcome {
    match done {
        Done::Folder(p) => match std::fs::remove_dir(p) {
            Ok(()) => Outcome { done: Some(Done::FolderGone(p.clone())), ..Outcome::default() },
            Err(_) if p.is_dir() => Outcome::refused(format!("{}: 폴더가 비어 있지 않아 되돌리지 않았어요.", name_of(p))),
            Err(e) => Outcome::refused(format!("{}: {e}", name_of(p))),
        },
        Done::FolderGone(p) => match std::fs::create_dir(p) {
            Ok(()) => Outcome { done: Some(Done::Folder(p.clone())), ..Outcome::default() },
            Err(e) => Outcome::refused(format!("{}: 폴더를 다시 만들지 못했어요 ({e})", name_of(p))),
        },
        Done::Moved(m) => {
            let mut back = vec![];
            let mut skipped = vec![];
            for (i, (from, to)) in m.pairs.iter().enumerate().rev() {
                if !m.valid(i) {
                    skipped.push(format!("{}: 파일이나 폴더가 바뀌었어요.", name_of(to)));
                    continue;
                }
                let case_only = from != to && !from.is_symlink() && same_existing(from, to);
                if let Err(why) = guard.before_move(to, from) { skipped.push(why); continue; }
                let result = if case_only { std::fs::rename(to, from) } else { move_file(to, from) };
                match result {
                    Ok(()) => back.push((to.clone(), from.clone())),
                    Err(e) => skipped.push(format!("{}: 되돌리지 못했어요 ({e})", name_of(to))),
                }
            }
            back.reverse();
            Outcome { done: (!back.is_empty()).then(|| Done::Moved(Moves::new(back))), skipped, ..Outcome::default() }
        }
        Done::Present(paths) => trash_files(paths.iter().map(|p| (&p.path, Some(p))), guard),
        Done::Trashed(items) => {
            let mut back = vec![];
            let mut out = Outcome::default();
            for t in items {
                match t.payload().map_or(Ok(()), |p| guard.before_move(p, &t.original)).and_then(|_| trash::restore(t)) {
                    Ok(()) => back.push(Present { path: t.original.clone(), state: Some(t.state.clone()) }),
                    Err(why) => {
                        out.skipped.push(format!("{}: {why}", name_of(&t.original)));
                        out.retry.push(t.clone());
                    }
                }
            }
            out.done = (!back.is_empty()).then_some(Done::Present(back));
            out
        }
    }
}

/// `.tak` / `.takm` / `.c3d` files under `dir` (all subfolders) whose name holds `needle` (any case).
/// Hidden folders and folder links are skipped. Stops at `cap` results (`true` = cut short).
/// Disk work: call from a worker thread.
pub fn find_in_folder(dir: &Path, needle: &str, cap: usize) -> (Vec<PathBuf>, bool) {
    let needle = needle.trim().to_lowercase();
    let mut found = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = super::workspace::visible_entries(&d) else { continue };
        let mut dirs = vec![];
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                if !name.starts_with('.') {
                    dirs.push(path);
                }
            } else if is_take_file(&path) && (kind.is_file() || path.is_file()) && name.to_lowercase().contains(&needle) {
                found.push(path);
                if found.len() >= cap {
                    found.sort();
                    return (found, true);
                }
            }
        }
        dirs.sort();
        stack.extend(dirs.into_iter().rev());
    }
    found.sort();
    (found, false)
}

/// Open the system file manager at `path` with it selected (Windows `explorer /select`, macOS
/// `open -R`, Linux the folder). Runs off the drawing thread; a failure to start is ignored.
pub fn show_in_files(path: &Path) {
    #[cfg(test)]
    SHOWN.with(|s| s.borrow_mut().push(path.to_path_buf()));
    #[cfg(not(test))]
    {
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            let started = {
                use std::os::windows::process::CommandExt;
                // The quotes must sit after the comma: a raw argument.
                std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
            };
            #[cfg(target_os = "macos")]
            let started = std::process::Command::new("open").arg("-R").arg(&path).spawn();
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let started = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(&path)).spawn();
            drop(started);
        });
    }
}

#[cfg(test)]
thread_local! {
    static SHOWN: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Paths sent to the file manager on this test thread (taken).
#[cfg(test)]
pub fn take_shown() -> Vec<PathBuf> {
    SHOWN.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// `host:path` of a server file or folder (its `Copy Path` text).
pub fn remote_path_text(host: &str, path: &str) -> String {
    format!("{host}:{path}")
}

/// Copy text for several files: one full path per line.
pub fn paths_text(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")
}

/// A file in a trash and how to bring it back.
#[derive(Clone, Debug, PartialEq)]
pub struct Trashed {
    pub original: PathBuf,
    pub place: trash::Place,
    state: State,
}

pub mod trash {
    //! One exclusive rename for both FreeDesktop locations. Same receipt and restore checks.
    use super::{freedesktop, State, Trashed};
    #[cfg(any(target_os = "linux", windows, test))]
    use super::{name_of, split_ending};
    use std::path::{Path, PathBuf};

    #[derive(Clone, Debug, PartialEq)]
    pub enum Place {
        /// FreeDesktop home or mount trash, with its exact info file.
        #[cfg(any(target_os = "linux", windows, test))]
        Home { file: PathBuf, info: PathBuf, receipt: String, number: (u64, u64) },
        /// Exact Shell identifier returned by this deletion and the file's volume and number.
        #[cfg(windows)]
        System { id: std::ffi::OsString, number: (u64, u64) },
        /// Exact location returned by Mac Trash, including any name chosen to avoid a collision.
        #[cfg(target_os = "macos")]
        Mac { file: Option<PathBuf>, number: (u64, u64) },
    }

    pub const NO_TRASH: &str = "휴지통이 없는 위치라 지우지 않았어요.";

    /// Lexical WSL spelling for the S6 probe. Only the worker determines the actual mount.
    #[cfg(test)]
    pub(crate) fn home_of(p: &Path) -> Option<(PathBuf, String)> {
        let (share, linux) = freedesktop::wsl_path(p)?;
        let (user, _) = linux.strip_prefix("/home/")?.split_once('/')?;
        Some((PathBuf::from(format!("{share}\\home\\{user}")), linux))
    }

    #[cfg(any(target_os = "linux", windows, test))]
    fn encode(path: &str) -> String {
        let mut out = String::new();
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    #[cfg(any(target_os = "linux", windows, test))]
    fn now_text() -> String {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let c = tak_core::comments::civil_from_unix(secs);
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", c[0], c[1], c[2], c[3], c[4], c[5])
    }

    #[cfg(unix)]
    pub(super) fn entry_number(p: &Path) -> std::io::Result<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let metadata = p.symlink_metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }

    #[cfg(windows)]
    pub(super) use recycle::number as entry_number;

    pub(super) fn checked_entry(p: &Path) -> Result<(u64, u64), String> {
        entry_number(p).map_err(|e| format!("파일을 확인하지 못했어요 ({e})"))
    }

    #[cfg(test)]
    pub(super) fn put_home(p: &Path, home: &Path, linux: &str) -> Result<Trashed, String> {
        let root = freedesktop::test_home(home).ok_or(NO_TRASH)?;
        put_pair(p, &root, linux, State::read(p).ok_or(NO_TRASH)?, &super::MoveGuard::default())
    }

    #[cfg(any(target_os = "linux", windows, test))]
    fn put_pair(p: &Path, root: &Path, linux: &str, state: State, guard: &super::MoveGuard) -> Result<Trashed, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = state.number;
        let (files, info) = (root.join("files"), root.join("info"));
        if !freedesktop::plain_dirs(&files) || !freedesktop::plain_dirs(&info) {
            return Err(NO_TRASH.into());
        }
        let name = name_of(p);
        let (stem, ext) = split_ending(&name);
        for k in 1..10_000 {
            let suffix = if k == 1 { ext.to_owned() } else { format!(".{k}{ext}") };
            let mut end = stem.len().min(255 - ".trashinfo".len() - suffix.len());
            while !stem.is_char_boundary(end) { end -= 1; }
            let trashed = format!("{}{suffix}", &stem[..end]);
            let info_path = info.join(format!("{trashed}.trashinfo"));
            // Claim the name with the info file first (spec), then move the file.
            let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(&info_path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("휴지통 기록을 쓰지 못했어요 ({e})")),
            };
            // A name and even an inode may be reused as soon as the trash is emptied.
            // Other trash readers ignore extra keys. History lives only in this process.
            let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
            let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\nX-TakViewer-Receipt={}-{ticket}\n",
                encode(linux), now_text(), std::process::id());
            use std::io::Write;
            let written = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
            #[cfg(test)]
            let written = written.and_then(|_| super::disk_tests::record_written(&info_path));
            if let Err(e) = written {
                drop(f);
                let _ = std::fs::remove_file(&info_path);
                return Err(format!("휴지통 기록을 쓰지 못했어요 ({e})"));
            }
            drop(f);
            let file = files.join(&trashed);
            if !freedesktop::matches_receipt(&info_path, &text) { return Err(NO_TRASH.into()); }
            let result = if state.unchanged(p) {
                guard.claim(&state.target, Some(&file), number).map_err(std::io::Error::other)
                    .and_then(|_| home_move(&state.target, &file, number))
            }
                else { Err(std::io::Error::other("파일이 바뀌었어요.")) };
            match result {
                Ok(()) => return Ok(Trashed { original: p.to_path_buf(), state, place: Place::Home {
                    file, info: info_path, receipt: text, number,
                } }),
                Err(e) => {
                    if freedesktop::matches_receipt(&info_path, &text) { let _ = std::fs::remove_file(&info_path); }
                    if e.kind() == std::io::ErrorKind::AlreadyExists { continue; }
                    return Err(format!("휴지통으로 옮기지 못했어요 ({e})"));
                }
            }
        }
        Err("휴지통에 빈 이름이 없어요.".into())
    }

    /// Claim the destination in the rename itself, including a dangling link or a late arrival.
    #[cfg(unix)]
    pub(super) fn home_move(from: &Path, to: &Path, expected: (u64, u64)) -> std::io::Result<()> {
        if entry_number(from)? != expected {
            return Err(std::io::Error::other("파일이 바뀌었어요."));
        }
        move_exclusive(from, to)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn move_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
        use std::os::unix::ffi::OsStrExt;
        let from = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        #[cfg(target_os = "linux")]
        // SAFETY: both NUL-terminated paths stay live throughout this synchronous call.
        let result = unsafe {
            libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE)
        };
        #[cfg(target_os = "macos")]
        // SAFETY: same live C strings. RENAME_EXCL also refuses dangling links.
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        if result == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    #[cfg(windows)]
    pub(super) fn home_move(from: &Path, to: &Path, expected: (u64, u64)) -> std::io::Result<()> {
        recycle::move_entry(from, to, Some(expected))
    }

    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    fn move_exclusive(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    #[cfg(test)]
    pub fn put(p: &Path) -> Result<Trashed, String> {
        put_in(p, &mut freedesktop::Batch::default())
    }

    #[cfg(test)]
    pub(super) fn put_in(p: &Path, batch: &mut freedesktop::Batch) -> Result<Trashed, String> {
        put_checked(p, batch, None, &super::MoveGuard::default())
    }

    pub(super) fn put_checked(p: &Path, batch: &mut freedesktop::Batch, expected: Option<&super::Present>, guard: &super::MoveGuard) -> Result<Trashed, String> {
        let state = State::read(p).ok_or("연결된 파일이거나 파일을 확인하지 못해 지우지 않았어요.")?;
        if expected.is_some_and(|e| e.state.as_ref() != Some(&state)) {
            return Err("파일이 바뀌어 지우지 않았어요.".into());
        }
        #[cfg(any(target_os = "linux", windows))]
        if !cfg!(windows) || !is_drive_path(p) {
            let (root, linux) = batch.location(&state.target).ok_or(NO_TRASH)?;
            return put_pair(p, &root, &linux, state, guard);
        }
        let _ = batch;
        guard.claim(&state.target, None, state.number)?;
        system_put(p, state)
    }

    /// Bring a trashed file back to its old place (never over another file).
    pub fn restore(t: &Trashed) -> Result<(), String> {
        match t.original.symlink_metadata() {
            Ok(_) => return Err("같은 이름의 파일이 이미 있어 꺼내지 않았어요.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("원래 자리를 확인하지 못했어요 ({e})")),
        }
        if !t.payload().is_some_and(|p| t.state.can_restore(&t.original, p)) {
            return Err("파일이나 원래 폴더가 바뀌어 꺼내지 않았어요.".into());
        }
        match &t.place {
            #[cfg(any(target_os = "linux", windows, test))]
            Place::Home { file, info, receipt, number } => {
                if !file.parent().is_some_and(freedesktop::plain_dirs)
                    || !info.parent().is_some_and(freedesktop::plain_dirs)
                    || !freedesktop::matches_receipt(info, receipt) {
                    return Err("휴지통 기록이 없거나 바뀌었어요. 원래 파일을 확인해 주세요.".into());
                }
                home_move(file, &t.state.target, *number).map_err(|e| format!("휴지통에서 꺼내지 못했어요 ({e})"))?;
                if freedesktop::matches_receipt(info, receipt) { let _ = std::fs::remove_file(info); }
                Ok(())
            }
            #[cfg(windows)]
            Place::System { id, number } => recycle::restore(&t.original, id, *number),
            #[cfg(target_os = "macos")]
            Place::Mac { file, number } => {
                let file = file.as_deref().ok_or("맥에서는 휴지통에서 직접 꺼내 주세요.")?;
                home_move(file, &t.original, *number).map_err(|e| format!("휴지통에서 꺼내지 못했어요 ({e})"))
            }
        }
    }

    fn is_drive_path(p: &Path) -> bool {
        let s = p.to_string_lossy();
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    }

    #[cfg(windows)]
    mod recycle {
        use std::cell::RefCell;
        use std::ffi::{OsStr, OsString};
        use std::fs::File;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use std::path::{Path, PathBuf};
        use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_RENAME_INFO, FileRenameInfo, GetFinalPathNameByHandleW, SetFileInformationByHandle};
        use windows::core::{implement, ComObject, HRESULT, PCWSTR, Ref, Result};
        use windows::Win32::Foundation::E_ABORT;
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            CLSCTX_ALL, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{FileOperation, IFileOperation, IFileOperationProgressSink,
            IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
            FOF_ALLOWUNDO, FOF_NO_UI, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE, FOFX_EARLYFAILURE,
            SIGDN_DESKTOPABSOLUTEPARSING, TSF_DELETE_RECYCLE_IF_POSSIBLE};

        // Observe only the entry returned for this exact delete. Never enumerate a user's bin.
        #[implement(IFileOperationProgressSink)]
        struct Receipt {
            item: RefCell<Option<Result<OsString>>>,
        }

        fn read_id(item: &IShellItem) -> Result<OsString> {
            // SAFETY: the callback owns a live item. Copy the Shell string before releasing it.
            unsafe {
                let name = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
                let value = OsString::from_wide(name.as_wide());
                CoTaskMemFree(Some(name.0.cast()));
                Ok(value)
            }
        }

        #[allow(non_snake_case)]
        impl IFileOperationProgressSink_Impl for Receipt_Impl {
            fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
                if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 { return Err(E_ABORT.into()); }
                Ok(())
            }
            fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
                self.item.replace(Some(hr.ok().and_then(|_| new.ok()).and_then(read_id)));
                Ok(())
            }
            fn StartOperations(&self) -> Result<()> { Ok(()) }
            fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
            fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
            fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
            fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Err(E_ABORT.into()) }
            fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
            fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
            fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
            fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
            fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
            fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
            fn ResetTimer(&self) -> Result<()> { Ok(()) }
            fn PauseTimer(&self) -> Result<()> { Ok(()) }
            fn ResumeTimer(&self) -> Result<()> { Ok(()) }
        }

        fn shell_item(name: &OsStr) -> Result<IShellItem> {
            let wide: Vec<_> = name.encode_wide().chain([0]).collect();
            // SAFETY: called in the worker's COM apartment. The input lives through this call.
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
        }

        fn delete(target: &Path) -> Result<OsString> {
            // SAFETY: each worker balances its own COM initialization. The interfaces are
            // dropped before CoUninitialize. No COM object crosses the history channel.
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
                let result = (|| {
                    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
                    let sink = ComObject::new(Receipt { item: RefCell::new(None) });
                    let callback: IFileOperationProgressSink = sink.to_interface();
                    op.SetOperationFlags(FOF_NO_UI | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
                    let source = shell_item(target.as_os_str())?;
                    op.DeleteItem(&source, &callback)?;
                    let performed = op.PerformOperations();
                    if let Some(item) = sink.item.take() { return item; }
                    performed?;
                    Err(E_ABORT.into())
                })();
                CoUninitialize();
                result
            }
        }

        fn entry(path: &Path) -> std::io::Result<File> {
            // Identify the link itself on a linked row. No access to recording contents.
            File::options().access_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)
        }

        pub(in crate::storage::file_ops) fn number(path: &Path) -> std::io::Result<(u64, u64)> {
            tak_core::file_stamp::number(&entry(path)?)
        }

        /// A callback can fail after a successful move. Ask the still-open source itself,
        /// accepting only a bin entry for the same file, never a search by name.
        fn moved_name(source: &File, expected: (u64, u64)) -> Option<OsString> {
            let mut buf = vec![0u16; 32768];
            // SAFETY: live shared handle and a writable buffer of the stated length.
            let len = unsafe {
                GetFinalPathNameByHandleW(source.as_raw_handle() as _, buf.as_mut_ptr(), buf.len() as u32, 0)
            } as usize;
            if len == 0 || len >= buf.len() { return None; }
            let id = OsString::from_wide(&buf[..len]);
            let path = Path::new(&id);
            let bin = path.parent()?.parent()?.file_name()?;
            if !bin.eq_ignore_ascii_case("$Recycle.Bin") || !path.file_name()?.as_encoded_bytes().starts_with(b"$R")
                || number(path).ok()? != expected { return None; }
            Some(id)
        }

        fn shell_parent(path: &Path) -> std::result::Result<OsString, String> {
            let parent = std::fs::canonicalize(path.parent().ok_or(super::NO_TRASH)?)
                .map_err(|e| format!("원래 폴더를 찾지 못했어요 ({e})"))?;
            if !super::is_drive_path(&parent) { return Err(super::NO_TRASH.into()); }
            let wide: Vec<_> = parent.as_os_str().encode_wide().collect();
            let prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
            Ok(OsString::from_wide(wide.strip_prefix(&prefix).unwrap_or(&wide)))
        }

        pub(super) fn put(path: &Path) -> std::result::Result<super::Place, String> {
            let target = PathBuf::from(shell_parent(path)?).join(path.file_name().ok_or(super::NO_TRASH)?);
            let check = |e| format!("파일을 확인하지 못했어요 ({e})");
            let source = entry(path).map_err(check)?;
            let number = tak_core::file_stamp::number(&source).map_err(check)?;
            let id = match delete(&target) {
                Ok(id) => id,
                Err(e) => moved_name(&source, number)
                    .ok_or_else(|| format!("휴지통으로 옮긴 결과를 확인하지 못했어요. 원래 폴더와 휴지통을 확인해 주세요 ({e})"))?,
            };
            #[cfg(test)]
            eprintln!("receipt {path:?} item={:?} number={number:?}", Path::new(&id).file_name());
            Ok(super::Place::System { id, number })
        }

        /// Bind by handle before moving. A stale receipt cannot move a replacement, and a
        /// destination created after the first check still wins. Never copy across volumes.
        pub(super) fn move_entry(from: &Path, to: &Path, expected: Option<(u64, u64)>) -> std::io::Result<()> {
            let file = File::options().access_mode(DELETE).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(from)?;
            if let Some(expected) = expected {
                if tak_core::file_stamp::number(&file)? != expected {
                    return Err(std::io::Error::other("휴지통에 있던 파일이 바뀌었어요."));
                }
            }
            let wide: Vec<_> = to.as_os_str().encode_wide().collect();
            let bytes = std::mem::size_of_val(wide.as_slice());
            let size = std::mem::size_of::<FILE_RENAME_INFO>() + bytes;
            let mut buf = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
            let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            // SAFETY: pointer-aligned, zeroed storage contains the header plus the full UTF-16
            // name. RootDirectory and ReplaceIfExists stay zero. File and buffer live through
            // the synchronous call. The variable-length tail starts at FileName.
            let ok = unsafe {
                (*info).FileNameLength = bytes as u32;
                let tail = std::ptr::addr_of_mut!((*info).FileName).cast::<u16>();
                std::ptr::copy_nonoverlapping(wide.as_ptr(), tail, wide.len());
                SetFileInformationByHandle(file.as_raw_handle() as _, FileRenameInfo, info.cast(), size as u32)
            };
            if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        }

        pub(super) fn restore(path: &Path, id: &OsStr, expected: (u64, u64)) -> std::result::Result<(), String> {
            let file = Path::new(id);
            let key = file.file_name().and_then(OsStr::to_str).and_then(|s| s.strip_prefix("$R"))
                .ok_or("휴지통에서 직접 꺼내 주세요.")?;
            // Windows pairs the exact returned $R payload with one $I record. No search.
            let info = file.with_file_name(format!("$I{key}"));
            move_entry(file, path, Some(expected)).map_err(|e| format!("휴지통에서 꺼내지 못했어요 ({e})"))?;
            verify_restored(path, expected)?;
            let _ = std::fs::remove_file(&info);
            #[cfg(test)]
            assert!(!file.try_exists().unwrap() && !info.try_exists().unwrap(), "stale bin entry {file:?}");
            Ok(())
        }

        fn verify_restored(path: &Path, expected: (u64, u64)) -> std::result::Result<(), String> {
            match number(path) {
                Ok(actual) if actual == expected => Ok(()),
                Ok(_) => Err("원래 자리에 다른 파일이 있어요. 휴지통을 확인해 주세요.".into()),
                Err(_) => Err("원래 폴더에 파일이 돌아오지 않았어요. 휴지통을 확인해 주세요.".into()),
            }
        }

        #[test]
        fn undo_delete_shell_success_still_needs_the_right_file() {
            let dir = tak_core::test_support::TempDir::new("restore_receipt");
            let original = dir.join("exact.takm");
            let elsewhere = dir.join("another.takm");
            std::fs::write(&elsewhere, b"same size").unwrap();
            let expected = number(&elsewhere).unwrap();
            assert!(moved_name(&entry(&elsewhere).unwrap(), expected).is_none());
            assert!(verify_restored(&original, expected).is_err());
            std::fs::write(&original, b"same size").unwrap();
            assert!(verify_restored(&original, expected).is_err());
            assert!(move_entry(&elsewhere, &original, Some(expected)).is_err());
            assert_eq!(number(&elsewhere).unwrap(), expected);
            std::fs::remove_file(&original).unwrap();
            move_entry(&elsewhere, &original, Some(expected)).unwrap();
            verify_restored(&original, expected).unwrap();
        }

        #[test]
        fn undo_delete_can_recover_a_missing_callback_from_the_original_handle() {
            let dir = tak_core::test_support::TempDir::new("restore_handle");
            let path = dir.join("from-handle.takm");
            std::fs::write(&path, b"held").unwrap();
            let source = entry(&path).unwrap();
            let expected = number(&path).unwrap();
            let receipt = super::put(&path).unwrap();
            let recovered = moved_name(&source, expected);
            drop(source);
            super::restore(&receipt).unwrap();
            assert_eq!(std::fs::read(path).unwrap(), b"held");
            assert!(recovered.is_some(), "{receipt:?}");
        }
    }

    #[cfg(target_os = "windows")]
    fn system_put(p: &Path, state: State) -> Result<Trashed, String> {
        if !is_drive_path(p) {
            return Err(NO_TRASH.into());
        }
        Ok(Trashed { original: p.to_path_buf(), place: recycle::put(p)?, state })
    }

    #[cfg(target_os = "macos")]
    fn system_put(p: &Path, state: State) -> Result<Trashed, String> {
        let _ = is_drive_path;
        let number = checked_entry(p)?;
        let file = mac_trash_item(p).map_err(|e| format!("휴지통으로 옮기지 못했어요 ({e})"))?;
        Ok(Trashed { original: p.to_path_buf(), place: Place::Mac { file, number }, state })
    }

    #[cfg(all(target_os = "macos", not(test)))]
    use native_mac_trash as mac_trash_item;

    #[cfg(target_os = "macos")]
    fn native_mac_trash(p: &Path) -> Result<Option<PathBuf>, String> {
        use objc2_foundation::{NSFileManager, NSURL};
        use std::ffi::{CStr, CString, OsStr};
        use std::os::unix::ffi::OsStrExt;
        use std::ptr::NonNull;

        let path = CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: the CString is valid and NUL-terminated through the call.
            let url = unsafe {
                NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
                    NonNull::new(path.as_ptr().cast_mut()).unwrap(), false, None,
                )
            };
            let mut trashed = None;
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, Some(&mut trashed))
                .map_err(|e| e.to_string())?;
            Ok(trashed.map(|url| {
                // SAFETY: a file URL returns a NUL-terminated path, copied while it is alive.
                let path = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) };
                PathBuf::from(OsStr::from_bytes(path.to_bytes()))
            }))
        })
    }

    #[cfg(all(target_os = "macos", test))]
    #[test]
    #[ignore = "Use only the URL returned by FileManager for this synthetic file"]
    fn s6_native_mac_trash() {
        let dir = tak_core::test_support::TempDir::new("native_trash");
        let original = dir.join(format!("{}.takm", name_of(&dir)));
        std::fs::write(&original, b"Mac synthetic").unwrap();
        let number = checked_entry(&original).unwrap();
        let state = State::read(&original).unwrap();
        let file = native_mac_trash(&original).unwrap();
        eprintln!("returned exact URL={} absent={}", file.is_some(), !original.exists());
        let item = Trashed { original, place: Place::Mac { file, number }, state };
        restore(&item).unwrap();
        assert_eq!(std::fs::read(item.original).unwrap(), b"Mac synthetic");
    }

    #[cfg(all(target_os = "macos", test))]
    fn mac_trash_item(p: &Path) -> Result<Option<PathBuf>, std::io::Error> {
        // Keep synthetic files in the test directory, outside the user's Trash.
        for n in 1..10_000 {
            let file = p.with_file_name(format!(".trashed-{n}-{}", name_of(p)));
            match move_exclusive(p, &file) {
                Ok(()) => return Ok(Some(file)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn system_put(p: &Path, _state: State) -> Result<Trashed, String> {
        let _ = (p, is_drive_path);
        Err(NO_TRASH.into())
    }

    #[cfg(test)]
    pub(crate) fn encode_for_test(s: &str) -> String {
        encode(s)
    }

}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Where test folders go: a place with a trash. Linux: under $HOME (the home trash takes
    /// files on the home disk). Windows: the temp folder on a drive (the Recycle Bin).
    pub(crate) fn test_base() -> PathBuf {
        if cfg!(any(windows, target_os = "macos")) { std::env::temp_dir() } else { PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache") }
    }

    /// A test folder, removed after.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let p = test_base().join("tak_viewer_file_ops_tests").join(format!("{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(p: &Path, bytes: &[u8]) {
        std::fs::write(p, bytes).unwrap();
    }

    #[test]
    fn names_are_checked_and_free_names_never_take_an_existing_file() {
        assert!(check_name("a/b").is_err() && check_name(" ").is_err() && check_name("a.").is_err() && check_name("a:b").is_err());
        assert_eq!(check_name(" b.takm "), Ok("b.takm"));
        let d = Dir::new("names");
        write(&d.0.join("a.takm"), b"1");
        write(&d.0.join("a copy.takm"), b"2");
        assert_eq!(free_copy_name(&d.0, "a.takm"), d.0.join("a copy 2.takm"));
        assert_eq!(free_copy_name(&d.0, "b.tak"), d.0.join("b.tak"));
        std::fs::create_dir(d.0.join("New Folder")).unwrap();
        assert_eq!(free_folder_name(&d.0, "New Folder"), "New Folder 2");
    }

    #[test]
    fn new_folder_and_its_undo_redo_and_a_folder_with_files_stays() {
        let d = Dir::new("folder");
        let out = run(&Op::NewFolder { parent: d.0.clone(), name: "x".into() });
        assert_eq!(out.done, Some(Done::Folder(d.0.join("x"))));
        assert!(d.0.join("x").is_dir());
        assert_eq!(run(&Op::NewFolder { parent: d.0.clone(), name: "x".into() }).skipped, vec!["같은 이름이 이미 있어요: x".to_owned()]);
        let gone = undo(out.done.as_ref().unwrap());
        assert_eq!(gone.done, Some(Done::FolderGone(d.0.join("x"))));
        assert!(!d.0.join("x").exists());
        let again = undo(gone.done.as_ref().unwrap());
        assert_eq!(again.done, Some(Done::Folder(d.0.join("x"))));
        write(&d.0.join("x").join("a.takm"), b"1");
        let kept = undo(again.done.as_ref().unwrap());
        assert_eq!((kept.done, kept.skipped.len()), (None, 1), "not empty: stays");
        assert!(d.0.join("x").join("a.takm").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn explorer_copy_never_follows_or_removes_an_existing_stage() {
        let dir = Dir::new("copy_collision");
        let original = dir.0.join("untouched.bin");
        write(&original, b"keep");
        for ext in ["c3d", "takm"] {
            let from = dir.0.join(format!("from.{ext}"));
            let to = dir.0.join(format!("to.{ext}"));
            let tmp = dir.0.join(format!(".to.{ext}.tak-viewer-copy"));
            write(&from, b"copy");
            std::os::unix::fs::symlink(&original, &tmp).unwrap();
            assert!(copy_file(&from, &to).is_err());
            assert!(tmp.is_symlink() && !to.exists());
            assert_eq!(std::fs::read(&original).unwrap(), b"keep");
        }
    }

    #[test]
    fn c3d_rename_and_move_preserve_format_and_history() {
        let d = Dir::new("rename_c3d");
        let a = d.0.join("walk.C3D");
        write(&a, b"one");
        let changed = run(&Op::Rename { from: a.clone(), name: "trial".into() }).done.unwrap();
        let b = d.0.join("trial.c3d");
        assert!(b.is_file());
        let back = undo(&changed).done.unwrap();
        assert!(a.is_file());
        assert!(undo(&back).done.is_some());
        assert_eq!(std::fs::read(&b).unwrap(), b"one");
        let dst = d.0.join("dst");
        std::fs::create_dir(&dst).unwrap();
        let tak = d.0.join("keep.tak");
        write(&tak, b"fixture");
        let moved = run(&Op::Paste { sources: vec![tak.clone(), b.clone()], dest: dst.clone(), cut: true });
        assert!(tak.is_file() && !b.exists() && dst.join("trial.c3d").exists());
        assert!(undo(&moved.done.unwrap()).skipped.is_empty());
        let copy = run(&Op::Paste { sources: vec![b.clone()], dest: dst.clone(), cut: false });
        assert!(copy.skipped.is_empty() && b.exists());
        let trash = run(&Op::Trash { paths: vec![tak.clone(), b.clone()] });
        assert!(tak.is_file() && !b.exists());
        assert!(undo(&trash.done.unwrap()).skipped.is_empty());
        assert_eq!(std::fs::read(b).unwrap(), b"one");
    }

    #[test]
    fn rename_takm_never_over_another_file_and_undo_redo_go_back_and_forth() {
        let d = Dir::new("rename");
        let (a, tak) = (d.0.join("a.takm"), d.0.join("t.tak"));
        write(&a, b"takm");
        write(&tak, b"tak");
        write(&d.0.join("taken.takm"), b"other");
        assert_eq!(run(&Op::Rename { from: tak.clone(), name: "u".into() }).skipped, vec![TAK_REFUSED.to_owned()]);
        assert!(tak.is_file(), "TAK untouched");
        assert_eq!(run(&Op::Rename { from: a.clone(), name: "taken".into() }).skipped, vec!["같은 이름의 파일이 이미 있어요: taken.takm".to_owned()]);
        // `.takm` is added when left out.
        let out = run(&Op::Rename { from: a.clone(), name: "b".into() });
        let b = d.0.join("b.takm");
        assert_eq!(out.done.as_ref().unwrap().files(), [a.clone(), b.clone()]);
        assert_eq!(out.done.as_ref().unwrap().label(), "Renamed a.takm to b.takm");
        assert_eq!(std::fs::read(&b).unwrap(), b"takm");
        let back = undo(out.done.as_ref().unwrap());
        assert_eq!(back.done.as_ref().unwrap().files(), [b.clone(), a.clone()]);
        assert!(a.is_file() && !b.exists());
        let redo = undo(back.done.as_ref().unwrap());
        assert_eq!(redo.done.unwrap().files(), [a.clone(), b.clone()]);
        assert!(b.is_file() && !a.exists());
    }

    #[test]
    fn paste_copies_tak_and_takm_with_free_names_and_cut_moves_takm() {
        let d = Dir::new("paste");
        let (src, dst) = (d.0.join("src"), d.0.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let (tak, takm) = (src.join("a.tak"), src.join("a.takm"));
        write(&tak, b"tak bytes");
        write(&takm, b"takm bytes");
        write(&dst.join("a.takm"), b"already");
        // Copy: both kinds; the taken name becomes `a copy.takm`; nothing overwritten.
        let out = run(&Op::Paste { sources: vec![tak.clone(), takm.clone()], dest: dst.clone(), cut: false });
        assert_eq!(out.done.unwrap().files(), [dst.join("a.tak"), dst.join("a copy.takm")]);
        assert_eq!(std::fs::read(dst.join("a.takm")).unwrap(), b"already");
        assert_eq!(std::fs::read(dst.join("a copy.takm")).unwrap(), b"takm bytes");
        assert!(std::fs::read_dir(&dst).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tak-viewer-copy")), "no half file left");
        // Copy into the same folder: `a copy.tak`.
        let same = run(&Op::Paste { sources: vec![tak.clone()], dest: src.clone(), cut: false });
        assert_eq!(same.done.unwrap().files(), [src.join("a copy.tak")]);
        // Cut: TAK refused (stays), TAKM moved with a free name; undo moves it back.
        let cut = run(&Op::Paste { sources: vec![tak.clone(), takm.clone()], dest: dst.clone(), cut: true });
        assert_eq!(cut.skipped, vec![format!("a.tak: {TAK_REFUSED}")]);
        assert_eq!(cut.done.as_ref().unwrap().files(), [takm.clone(), dst.join("a copy 2.takm")]);
        assert!(tak.is_file() && !takm.exists());
        let back = undo(cut.done.as_ref().unwrap());
        assert!(back.skipped.is_empty() && takm.is_file() && !dst.join("a copy 2.takm").exists());
        // Cut into its own folder: nothing to do.
        assert_eq!(run(&Op::Paste { sources: vec![takm.clone()], dest: src.clone(), cut: true }), Outcome::default());
    }

    #[test]
    fn trash_takes_takm_and_undo_brings_it_back_redo_sends_it_again() {
        let d = Dir::new("trash");
        let (tak, takm) = (d.0.join("a.tak"), d.0.join("한글 a.takm"));
        write(&tak, b"tak");
        write(&takm, b"takm bytes");
        let out = run(&Op::Trash { paths: vec![tak.clone(), takm.clone()] });
        assert_eq!(out.skipped, vec![format!("a.tak: {TAK_REFUSED}")]);
        let Some(Done::Trashed(items)) = &out.done else { panic!("{out:?}") };
        assert!(tak.is_file() && !takm.exists());
        let home_entry = match &items[0].place {
            trash::Place::Home { file, info, .. } => {
                assert_eq!(std::fs::read(file).unwrap(), b"takm bytes");
                let text = std::fs::read_to_string(info).unwrap();
                let linux = std::fs::canonicalize(&d.0).unwrap().join("한글 a.takm");
                assert!(text.starts_with("[Trash Info]\nPath=") && text.contains(&trash::encode_for_test(&linux.to_string_lossy())), "{text}");
                assert!(text.contains("%ED%95%9C"), "Korean letters are percent-encoded: {text}");
                Some((file.clone(), info.clone()))
            }
            #[cfg(windows)]
            trash::Place::System { .. } => None,
            #[cfg(target_os = "macos")]
            trash::Place::Mac { file, .. } => {
                assert_eq!(std::fs::read(file.as_ref().unwrap()).unwrap(), b"takm bytes");
                None
            }
        };
        let back = undo(out.done.as_ref().unwrap());
        assert_eq!(back.done.as_ref().unwrap().files(), [takm.clone()], "{back:?}");
        assert_eq!(std::fs::read(&takm).unwrap(), b"takm bytes");
        if let Some((file, info)) = home_entry {
            assert!(!file.exists() && !info.exists(), "trash entry gone");
        }
        let again = undo(back.done.as_ref().unwrap());
        assert!(matches!(again.done, Some(Done::Trashed(_))) && !takm.exists());
        // Restore never overwrites a new file of the same name.
        write(&takm, b"new");
        let refused = undo(again.done.as_ref().unwrap());
        assert_eq!((refused.done, refused.skipped.len()), (None, 1));
        assert_eq!(std::fs::read(&takm).unwrap(), b"new");
        std::fs::remove_file(&takm).unwrap();
        let retry = undo(again.done.as_ref().unwrap());
        assert!(retry.skipped.is_empty(), "{retry:?}");
        assert_eq!(std::fs::read(&takm).unwrap(), b"takm bytes");
    }

    #[test]
    fn undo_delete_rejects_a_home_slot_reused_after_emptying() {
        let d = Dir::new("home_reused");
        let path = d.0.join("same.takm");
        let put = || trash::put_home(&path, &d.0, "/home/user/same.takm").unwrap();
        write(&path, b"first");
        let old = put();
        match &old.place {
            trash::Place::Home { file, info, .. } => {
                std::fs::remove_file(file).unwrap();
                std::fs::remove_file(info).unwrap();
            }
            #[cfg(any(windows, target_os = "macos"))]
            _ => unreachable!(),
        }
        let record = Done::Trashed(vec![old.clone()]);
        let missing = undo(&record);
        assert_eq!(missing.retry, vec![old.clone()]);
        write(&path, b"other");
        let new = put();
        let stale = undo(&record);
        assert!(stale.done.is_none() && !path.exists(), "old record took a different file: {stale:?}");
        assert_eq!(stale.retry, vec![old]);
        trash::restore(&new).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"other");
    }

    #[test]
    fn undo_delete_keeps_an_occupied_folder_and_a_replaced_payload() {
        let d = Dir::new("changed_payload");
        let path = d.0.join("file.TAKM");
        write(&path, b"first");
        let item = trash::put_home(&path, &d.0, "/home/user/file.TAKM").unwrap();
        let file = match &item.place {
            trash::Place::Home { file, .. } => file,
            #[cfg(any(windows, target_os = "macos"))]
            _ => unreachable!(),
        };
        let saved = d.0.join("saved");
        std::fs::rename(file, &saved).unwrap();
        write(file, b"other");
        assert!(trash::restore(&item).is_err() && !path.exists());
        assert_eq!(std::fs::read(file).unwrap(), b"other");
        std::fs::remove_file(file).unwrap();
        std::fs::rename(&saved, file).unwrap();
        std::fs::create_dir(&path).unwrap();
        write(&path.join("child"), b"keep");
        assert!(run(&Op::Trash { paths: vec![path.clone()] }).done.is_none());
        assert!(trash::restore(&item).is_err());
        assert_eq!(std::fs::read(path.join("child")).unwrap(), b"keep");
        std::fs::remove_file(path.join("child")).unwrap();
        std::fs::remove_dir(&path).unwrap();
        trash::restore(&item).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert!(run(&Op::Trash { paths: vec![d.0.join("file.TAKM.")] }).done.is_none());
        assert!(path.is_file());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn undo_delete_process_killed_before_history_leaves_a_home_pair() {
        use tak_core::test_support::{child_test, ChildGuard};
        if std::env::var_os("S6_DELETE_CHILD").is_some() {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            let path = home.join("s6-child.takm");
            std::fs::File::create_new(&path).unwrap();
            write(&path, b"before history");
            let result = run(&Op::Trash { paths: vec![path] });
            assert!(matches!(result.done, Some(Done::Trashed(_))));
            std::fs::File::create_new(home.join("moved")).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(30));
            return;
        }
        let d = Dir::new("killed");
        let mut child = ChildGuard(child_test(module_path!(), "undo_delete_process_killed_before_history_leaves_a_home_pair")
            .env("HOME", &d.0).env("S6_DELETE_CHILD", "1").spawn().unwrap());
        let start = std::time::Instant::now();
        while !d.0.join("moved").exists() {
            assert!(child.try_wait().unwrap().is_none() && start.elapsed().as_secs() < 15);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let root = d.0.join(".local/share/Trash");
        assert_eq!(std::fs::read(root.join("files/s6-child.takm")).unwrap(), b"before history");
        assert!(std::fs::read_to_string(root.join("info/s6-child.takm.trashinfo")).unwrap()
            .contains("/s6-child.takm\nDeletionDate="));
        assert!(!d.0.join("s6-child.takm").exists());
    }

    #[test]
    fn undo_delete_distinguishes_two_files_trashed_from_the_same_path() {
        let d = Dir::new("two_receipts");
        let p = d.0.join("two.takm");
        write(&p, b"one");
        let first = trash::put(&p).unwrap();
        write(&p, b"two");
        let second = trash::put(&p).unwrap();
        trash::restore(&first).unwrap();
        let one = std::fs::read(&p).unwrap();
        std::fs::rename(&p, d.0.join("returned.takm")).unwrap();
        trash::restore(&second).unwrap();
        assert_ne!(first, second);
        assert_eq!(one, b"one");
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
    }

    #[cfg(unix)]
    #[test]
    fn undo_delete_does_not_replace_a_dangling_link() {
        let d = Dir::new("restore_link");
        let p = d.0.join("linked.takm");
        write(&p, b"original");
        let entry = trash::put_home(&p, &d.0, "/home/user/linked.takm").unwrap();
        std::os::unix::fs::symlink("absent", &p).unwrap();
        let result = trash::restore(&entry);
        assert!(result.is_err() && p.is_symlink(), "{result:?}");
        std::fs::remove_file(&p).unwrap();
        trash::restore(&entry).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"original");
    }

    #[cfg(windows)]
    #[test]
    fn undo_delete_from_a_saved_windows_path_restores_exact_bytes() {
        let d = Dir::new("saved_path");
        let path = d.0.join("saved.takm");
        write(&path, b"saved");
        let long = std::fs::canonicalize(&path).unwrap();
        assert!(long.starts_with(std::fs::canonicalize(&d.0).unwrap()));
        let mut receipt = trash::put(&long).unwrap();
        assert!(!path.try_exists().unwrap());
        let answer = trash::restore(&receipt);
        eprintln!("long before=saved delete=Trashed absent=true undo={answer:?} disk={:?}", std::fs::read(&path));
        if answer.is_err() && !path.try_exists().unwrap() {
            receipt.original = path.clone();
            trash::restore(&receipt).expect("cleanup through plain path");
        }
        answer.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"saved");
    }

    #[test]
    fn trash_shortens_long_names_and_numbers_collisions() {
        let d = Dir::new("trash_record");
        let info = d.0.join(".local/share/Trash/info");
        std::fs::create_dir_all(&info).unwrap();
        write(&info.join("a.takm.trashinfo"), b"of another file");
        let short = d.0.join("a.takm");
        write(&short, b"takm bytes");
        let put = trash::put_home(&short, &d.0, "/home/user/a.takm").unwrap();
        assert!(matches!(&put.place, trash::Place::Home { file, .. } if file.ends_with("files/a.2.takm") && file.is_file()), "{put:?}");
        // The disk takes this name, but not the longer one of its record.
        let long = d.0.join(format!("{}.takm", "a".repeat(245)));
        write(&long, b"takm bytes");
        let long_item = trash::put_home(&long, &d.0, "/home/user/long.takm").unwrap();
        trash::restore(&long_item).unwrap();
        assert_eq!(std::fs::read(&long).unwrap(), b"takm bytes");
        assert_eq!(std::fs::read(info.join("a.takm.trashinfo")).unwrap(), b"of another file");
        trash::restore(&put).unwrap();
    }

    #[test]
    fn a_wsl_path_seen_from_windows_uses_that_users_linux_home_trash() {
        let (home, linux) = trash::home_of(Path::new(r"\\wsl.localhost\Ubuntu\home\user\w\a.takm")).unwrap();
        assert_eq!((home, linux.as_str()), (PathBuf::from(r"\\wsl.localhost\Ubuntu\home\user"), "/home/user/w/a.takm"));
        let (home, _) = trash::home_of(Path::new(r"\\wsl$\Ubuntu\home\x\a.takm")).unwrap();
        assert_eq!(home, PathBuf::from(r"\\wsl$\Ubuntu\home\x"));
        assert_eq!(trash::home_of(Path::new(r"\\wsl.localhost\Ubuntu\mnt\data\a.takm")), None, "outside a home: no trash");
        assert_eq!(trash::home_of(Path::new(r"\\server\share\a.takm")), None);
    }

    #[test]
    fn the_home_trash_is_found_for_the_same_wsl_spellings_and_nothing_outside_a_home() {
        let home = |home: &str, linux: &str| Some((PathBuf::from(home), linux.to_owned()));
        for (path, want) in [
            (r"\\WSL.LocalHost\Ubuntu\home\user\a.takm", home(r"\\WSL.LocalHost\Ubuntu\home\user", "/home/user/a.takm")),
            ("//wsl.localhost/Ubuntu/home/user/w/a.takm", home(r"\\wsl.localhost\Ubuntu\home\user", "/home/user/w/a.takm")),
            (r"\\wsl$\Ubuntu\home\user\한글 a.takm", home(r"\\wsl$\Ubuntu\home\user", "/home/user/한글 a.takm")),
            (r"\\wsl.localhost\Ubuntu\home\1.takm", None),
            (r"\\wsl.localhost\Ubuntu\home\\1.takm", None),
            (r"\\wsl.localhost\Ubuntu\Home\user\a.takm", None),
            (r"\\wsl.localhost\Ubuntu\root\a.takm", None),
            (r"\\wsl.localhost\Ubuntu\home\user\..\..\mnt\a.takm", None),
            (r"\\wsl.localhost\Ubuntu\a.takm", None),
            (r"\\wsl.localhost\", None),
            // The long form names the same place.
            (r"\\?\UNC\wsl.localhost\Ubuntu\home\user\w\a.takm", home(r"\\wsl.localhost\Ubuntu\home\user", "/home/user/w/a.takm")),
            (r"\\?\UNC\wsl$\Ubuntu\home\user\a.takm", home(r"\\wsl$\Ubuntu\home\user", "/home/user/a.takm")),
            (r"\\?\UNC\wsl.localhost\Ubuntu\mnt\data\a.takm", None),
            (r"\\?\UNC\wsl.localhost\Ubuntu\home\1.takm", None),
            (r"\\?\UNC\wsl.localhost\Ubuntu\home\user\..\..\mnt\a.takm", None),
            (r"\\?\UNC\wsl.localhost\Ubuntu\home\..\etc\a.takm", None),
            (r"\\?\UNC\server\share\home\user\a.takm", None),
            (r"\\?\wsl.localhost\Ubuntu\home\user\a.takm", None),
        ] {
            assert_eq!(trash::home_of(Path::new(path)), want, "{path}");
        }
    }

    #[test]
    fn a_rename_that_only_changes_letters_works_and_a_second_name_of_the_file_is_taken() {
        let d = Dir::new("letters");
        let names = || {
            let mut names: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        write(&d.0.join("a.takm"), b"takm");
        let out = run(&Op::Rename { from: d.0.join("a.takm"), name: "A.takm".into() });
        assert_eq!(out.done.as_ref().unwrap().files(), [d.0.join("a.takm"), d.0.join("A.takm")], "{out:?}");
        assert_eq!(names(), ["A.takm"]);
        assert!(undo(out.done.as_ref().unwrap()).skipped.is_empty());
        assert_eq!(names(), ["a.takm"]);
        // A hard link is another name of the same bytes, still never replaced.
        std::fs::hard_link(d.0.join("a.takm"), d.0.join("b.takm")).unwrap();
        let refused = run(&Op::Rename { from: d.0.join("a.takm"), name: "b.takm".into() });
        assert_eq!(refused.skipped, ["같은 이름의 파일이 이미 있어요: b.takm"]);
        assert_eq!(names(), ["a.takm", "b.takm"]);
        #[cfg(unix)]
        {
            // A link to the file itself gives way.
            std::os::unix::fs::symlink(d.0.join("a.takm"), d.0.join("c.takm")).unwrap();
            assert!(run(&Op::Rename { from: d.0.join("a.takm"), name: "c.takm".into() }).skipped.is_empty());
            assert_eq!(names(), ["b.takm", "c.takm"]);
            assert!(!d.0.join("c.takm").is_symlink());
        }
    }

    #[test]
    fn a_copy_keeps_the_last_ending_and_a_leading_dot_is_no_ending() {
        let d = Dir::new("endings");
        for (name, copy) in [("a.b.takm", "a.b copy.takm"), (".takm", ".takm copy"), ("x.", "x copy."), ("plain", "plain copy")] {
            write(&d.0.join(name), b"1");
            assert_eq!(free_copy_name(&d.0, name), d.0.join(copy), "{name}");
        }
    }

    #[test]
    fn find_in_folder_looks_in_every_subfolder_skips_hidden_ones_and_stops_at_the_cap() {
        let d = Dir::new("find");
        std::fs::create_dir_all(d.0.join("s1").join("deep")).unwrap();
        std::fs::create_dir_all(d.0.join(".hidden")).unwrap();
        for p in ["Walk01.tak", "s1/walk02.takm", "s1/deep/WALK03.tak", "s1/run.tak", ".hidden/walk04.tak", "s1/walk.txt"] {
            write(&d.0.join(p), b"x");
        }
        let (found, cut) = find_in_folder(&d.0, "walk", 100);
        assert_eq!(found, vec![d.0.join("Walk01.tak"), d.0.join("s1/deep/WALK03.tak"), d.0.join("s1/walk02.takm")]);
        assert!(!cut);
        let (two, cut) = find_in_folder(&d.0, "walk", 2);
        assert_eq!((two.len(), cut), (2, true));
        assert_eq!(paths_text(&found[..2]), format!("{}\n{}", found[0].display(), found[1].display()));
    }

    #[test]
    fn show_in_files_asks_the_file_manager_and_copy_texts_are_full_paths() {
        take_shown();
        show_in_files(Path::new("/w/a.takm"));
        assert_eq!(take_shown(), vec![PathBuf::from("/w/a.takm")]);
        assert_eq!(remote_path_text("lab", "/data/a.tak"), "lab:/data/a.tak");
        assert_eq!(paths_text(&[PathBuf::from("/w/a.tak"), PathBuf::from("/w/b.takm")]), "/w/a.tak\n/w/b.takm");
    }

    #[test]
    fn nothing_inside_a_repository_input_folder_is_moved_renamed_or_trashed() {
        let d = Dir::new("input");
        std::fs::write(d.0.join("AGENTS.md"), "x").unwrap();
        std::fs::create_dir_all(d.0.join("apps")).unwrap();
        std::fs::write(d.0.join("apps").join("AGENTS.md"), "x").unwrap();
        std::fs::create_dir_all(d.0.join("input")).unwrap();
        let f = d.0.join("input").join("a.takm");
        write(&f, b"orig");
        assert_eq!(run(&Op::Rename { from: f.clone(), name: "b".into() }).skipped, vec![INPUT_REFUSED.to_owned()]);
        assert_eq!(run(&Op::Trash { paths: vec![f.clone()] }).skipped, vec![format!("a.takm: {INPUT_REFUSED}")]);
        // Windows gives a file its long spelling here.
        assert_eq!(run(&Op::Trash { paths: vec![std::fs::canonicalize(&f).unwrap()] }).skipped, vec![format!("a.takm: {INPUT_REFUSED}")]);
        assert_eq!(run(&Op::Paste { sources: vec![f.clone()], dest: d.0.clone(), cut: true }).skipped, vec![format!("a.takm: {INPUT_REFUSED}")]);
        assert_eq!(run(&Op::Paste { sources: vec![f.clone()], dest: d.0.join("input"), cut: false }).skipped, vec![INPUT_REFUSED.to_owned()]);
        assert_eq!(run(&Op::NewFolder { parent: d.0.join("input"), name: "n".into() }).skipped, vec![INPUT_REFUSED.to_owned()]);
        assert_eq!(std::fs::read(&f).unwrap(), b"orig");
        // Copying out of input/ only reads it.
        assert!(matches!(run(&Op::Paste { sources: vec![f.clone()], dest: d.0.clone(), cut: false }).done, Some(Done::Present(_))));
        assert_eq!(std::fs::read(&f).unwrap(), b"orig");
    }
}
