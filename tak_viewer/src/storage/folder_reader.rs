//! What the export window knows about folders. Everything here that touches a disk runs on a
//! worker, one thread per question, so a slow or lost network folder never holds up the drawing
//! thread or another folder. A question nobody waits for any more is told to stop.

use crate::storage::workspace::{folder_name, read_entries, RawEntry};
use eframe::egui;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
pub(crate) mod tests;

/// A search ends at the first of these three, so it never walks a whole network drive.
pub const SEARCH_FOLDERS: usize = 5_000;
pub const SEARCH_HITS: usize = 2_000;
pub const SEARCH_TIME: Duration = Duration::from_secs(10);

/// A folder or a `.c3d` file, with its words ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// `2026-12-22 09:12`
    pub date: String,
    /// `1.2 MB`, empty for a folder.
    pub size_text: String,
    /// The name of the folder it is in, for search hits.
    pub inside: String,
    lower: String,
}

/// One folder level, or the hits of a search. Folders first, each part in name order.
#[derive(Debug, Default, PartialEq)]
pub struct Folder {
    pub entries: Vec<Entry>,
    /// A search that ended at a limit.
    pub cut: bool,
}

impl Folder {
    pub fn dirs(&self) -> impl Iterator<Item = &Entry> { self.entries.iter().take_while(|entry| entry.is_dir) }

    pub fn new(mut entries: Vec<Entry>, cut: bool) -> Self {
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.lower.cmp(&b.lower)));
        Folder { entries, cut }
    }

    /// Rows in the wanted order. Folders stay above files.
    pub fn order(&self, sort: Sort) -> Vec<u32> {
        let mut rows: Vec<u32> = (0..self.entries.len() as u32).collect();
        if sort == Sort::default() { return rows; }
        rows.sort_by(|&a, &b| {
            let (a, b) = (&self.entries[a as usize], &self.entries[b as usize]);
            let order = match sort.column {
                Column::Name => a.lower.cmp(&b.lower),
                Column::Date => a.modified.cmp(&b.modified),
                Column::Size => a.size.cmp(&b.size),
            };
            b.is_dir.cmp(&a.is_dir).then(if sort.down { order.reverse() } else { order }).then_with(|| a.lower.cmp(&b.lower))
        });
        rows
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column { #[default] Name, Date, Size }

/// `down` = Z first, newest first, largest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort { pub column: Column, pub down: bool }

/// The disk, or a stand-in for it in a test or a picture.
pub trait Disk: Send + Sync {
    fn read(&self, dir: &Path, stop: &AtomicBool) -> Result<Folder, String>;
    /// Folders and files below `dir` too whose name holds `needle` (small letters).
    fn search(&self, dir: &Path, needle: &str, stop: &AtomicBool) -> Result<Folder, String>;
    /// Why no file can be written there.
    fn refuses(&self, dir: &Path) -> Option<String>;
    /// The names the files will get in `dir`: taken ones are numbered.
    fn free_names(&self, dir: &Path, wanted: &[String]) -> Vec<String>;
    /// Desktop, drives and the like, with their shown names.
    fn this_pc(&self) -> Vec<(PathBuf, String)>;
}

pub struct LocalDisk {
    /// Local time minus UTC.
    pub utc_offset_minutes: i32,
}

impl LocalDisk {
    fn entry(&self, dir: &Path, raw: RawEntry) -> Entry {
        let date = raw.modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(String::new(), |since| {
            let [y, mo, d, h, mi, _] = tak_core::comments::civil_from_unix(since.as_secs() as i64 + i64::from(self.utc_offset_minutes) * 60);
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
        });
        Entry::new(dir, raw, date)
    }
}

impl Entry {
    pub fn new(dir: &Path, raw: RawEntry, date: String) -> Self {
        Entry {
            path: dir.join(&raw.name), lower: raw.name.to_lowercase(), is_dir: raw.is_dir, size: raw.size, modified: raw.modified, date,
            size_text: if raw.is_dir { String::new() } else { size_text(raw.size) }, inside: folder_name(dir), name: raw.name,
        }
    }
}

fn size_text(bytes: u64) -> String {
    use tak_core::take_paths::{file_size_mb, BYTES_PER_MB as MB};
    match bytes as f64 {
        size if size >= 1024.0 * MB => format!("{:.1} GB", size / (1024.0 * MB)),
        size if size >= 0.1 * MB => file_size_mb(bytes),
        size => format!("{:.0} KB", (size / 1024.0).ceil()),
    }
}

/// The list shows folders and C3D files only.
fn listed(name: &str) -> bool { tak_core::c3d::command::is_c3d(Path::new(name)) }

/// Folders that programs keep for themselves.
fn hidden(name: &str) -> bool { name.starts_with(['.', '$']) || name == "System Volume Information" }

const OTHER_FOLDER: &str = "다른 폴더를 골라 주세요.";

fn read_problem(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => format!("이 폴더를 찾을 수 없어요. {OTHER_FOLDER}"),
        _ => format!("이 폴더를 읽을 수 없어요. {OTHER_FOLDER}"),
    }
}

impl Disk for LocalDisk {
    fn read(&self, dir: &Path, stop: &AtomicBool) -> Result<Folder, String> {
        let entries = read_entries(dir, listed, true, || stop.load(Ordering::Relaxed)).map_err(|error| read_problem(&error))?;
        Ok(Folder::new(entries.into_iter().filter(|raw| !raw.is_dir || !hidden(&raw.name)).map(|raw| self.entry(dir, raw)).collect(), false))
    }

    fn search(&self, dir: &Path, needle: &str, stop: &AtomicBool) -> Result<Folder, String> {
        search_below(dir, needle, stop, Instant::now() + SEARCH_TIME, |dir| self.read(dir, stop))
    }

    fn refuses(&self, dir: &Path) -> Option<String> {
        if tak_core::takm::in_input(&dir.join("x.c3d")) { return Some(format!("원본 폴더(input)에는 저장하지 않아요. {OTHER_FOLDER}")); }
        let error = can_add_file(dir).err()?;
        Some(match error.kind() {
            std::io::ErrorKind::NotFound => read_problem(&error),
            _ => format!("이 폴더에는 파일을 쓸 권한이 없어요. {OTHER_FOLDER}"),
        })
    }

    fn free_names(&self, dir: &Path, wanted: &[String]) -> Vec<String> { tak_core::c3d::free_names(dir, wanted) }

    fn this_pc(&self) -> Vec<(PathBuf, String)> { crate::platform::places::this_pc() }
}

/// Nearest folders first. One unreadable folder below is passed over.
pub fn search_below(dir: &Path, needle: &str, stop: &AtomicBool, end: Instant, read: impl Fn(&Path) -> Result<Folder, String>) -> Result<Folder, String> {
    let (mut hits, mut waiting, mut cut) = (Vec::new(), VecDeque::from([dir.to_path_buf()]), false);
    let mut folders = 0;
    while let Some(next) = waiting.pop_front() {
        if stop.load(Ordering::Relaxed) { break; }
        if folders == SEARCH_FOLDERS || hits.len() >= SEARCH_HITS || Instant::now() >= end { cut = true; break; }
        folders += 1;
        let folder = match read(&next) {
            Err(why) if next == dir => return Err(why),
            Err(_) => continue,
            Ok(folder) => folder,
        };
        for entry in folder.entries {
            if entry.is_dir { waiting.push_back(entry.path.clone()); }
            if entry.lower.contains(needle) { hits.push(entry); }
        }
    }
    cut |= hits.len() > SEARCH_HITS;
    hits.truncate(SEARCH_HITS);
    Ok(Folder::new(hits, cut))
}

/// Asks the system without making a file.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn can_add_file(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: `path` is a C string that lives through the call.
    if unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Opens the folder itself with the right to add a file, and makes none.
#[cfg(windows)]
fn can_add_file(dir: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_ADD_FILE: u32 = 0x0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new().access_mode(FILE_ADD_FILE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(dir).map(|_| ())
}

pub enum Answer {
    Folder(PathBuf, Result<Arc<Folder>, String>),
    /// What a folder says about new files: why it takes none, and the names they get.
    Target { serial: u64, refused: Option<String>, names: Vec<String> },
    Found { dir: PathBuf, needle: String, result: Result<Arc<Folder>, String> },
    Order(Arc<Folder>, Sort, Vec<u32>),
    ThisPc(Vec<(PathBuf, String)>),
}

/// Asks the disk from workers and collects the answers for the drawing thread.
pub struct Reader {
    disk: Arc<dyn Disk>,
    wake: egui::Context,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    /// Folders being read. One thread per folder, also for one that hangs.
    reading: HashMap<PathBuf, Reading>,
    /// The newest search of each folder that still has a thread, with its stop sign.
    searching: HashMap<PathBuf, Arc<AtomicBool>>,
}

struct Reading { stop: Arc<AtomicBool>, wanted: bool }

enum Message { Answer(Answer), ReadStopped(PathBuf), SearchEnded(PathBuf, Option<Answer>) }

impl Reader {
    pub fn new(disk: Arc<dyn Disk>, wake: egui::Context) -> Self {
        let (tx, rx) = channel();
        Reader { disk, wake, tx, rx, reading: HashMap::new(), searching: HashMap::new() }
    }

    fn ask(&self, question: impl FnOnce(&dyn Disk) -> Message + Send + 'static) {
        let (disk, tx, wake) = (self.disk.clone(), self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(question(&*disk));
            wake.request_repaint();
        });
    }

    /// An answer on its way is enough. For the tree, which asks every time it is built.
    pub fn read(&mut self, dir: &Path) {
        if let Some(reading) = self.reading.get_mut(dir) {
            // Told to stop before: `poll` starts it again.
            reading.wanted = true;
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.reading.insert(dir.to_path_buf(), Reading { stop: stop.clone(), wanted: true });
        let dir = dir.to_path_buf();
        self.ask(move |disk| {
            let result = disk.read(&dir, &stop);
            if stop.load(Ordering::Relaxed) { return Message::ReadStopped(dir); }
            Message::Answer(Answer::Folder(dir, result.map(Arc::new)))
        });
    }

    /// What is in the folder from now on: an answer on its way may be older than a new folder in
    /// it, so it does not count and `poll` reads once more.
    pub fn read_again(&mut self, dir: &Path) {
        if let Some(reading) = self.reading.get(dir) { reading.stop.store(true, Ordering::Relaxed); }
        self.read(dir);
    }

    /// Stop reading every folder that is not `needed` any more.
    pub fn keep_only(&mut self, needed: impl Fn(&Path) -> bool) {
        for (dir, reading) in &mut self.reading {
            if !needed(dir) {
                reading.stop.store(true, Ordering::Relaxed);
                reading.wanted = false;
            }
        }
    }

    #[cfg(test)]
    pub fn is_reading(&self, dir: &Path) -> bool { self.reading.get(dir).is_some_and(|reading| reading.wanted) }

    pub fn check(&self, serial: u64, dir: PathBuf, wanted: Vec<String>) {
        self.ask(move |disk| {
            let (refused, names) = (disk.refuses(&dir), disk.free_names(&dir, &wanted));
            Message::Answer(Answer::Target { serial, refused, names })
        });
    }

    /// `false` = an older search of this folder has not stopped yet. Ask again after `poll`.
    pub fn search(&mut self, dir: &Path, needle: &str) -> bool {
        self.stop_search();
        if self.searching.contains_key(dir) { return false; }
        let stop = Arc::new(AtomicBool::new(false));
        self.searching.insert(dir.to_path_buf(), stop.clone());
        let (dir, needle) = (dir.to_path_buf(), needle.to_owned());
        self.ask(move |disk| {
            let result = disk.search(&dir, &needle, &stop);
            let found = (!stop.load(Ordering::Relaxed)).then(|| Answer::Found { dir: dir.clone(), needle, result: result.map(Arc::new) });
            Message::SearchEnded(dir, found)
        });
        true
    }

    pub fn stop_search(&self) {
        for stop in self.searching.values() { stop.store(true, Ordering::Relaxed); }
    }

    pub fn order(&self, folder: Arc<Folder>, sort: Sort) {
        self.ask(move |_| {
            let rows = folder.order(sort);
            Message::Answer(Answer::Order(folder, sort, rows))
        });
    }

    pub fn this_pc(&self) { self.ask(|disk| Message::Answer(Answer::ThisPc(disk.this_pc()))); }

    fn read_stopped(&mut self, dir: &Path) {
        if self.reading.remove(dir).is_some_and(|reading| reading.wanted) { self.read(dir); }
    }

    /// The next finished answer. Never waits.
    pub fn poll(&mut self) -> Option<Answer> {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                // Also an answer that was sent before its read was told to stop.
                Message::Answer(Answer::Folder(dir, _)) if self.reading.get(&dir).is_some_and(|reading| reading.stop.load(Ordering::Relaxed)) => self.read_stopped(&dir),
                Message::Answer(answer) => {
                    if let Answer::Folder(dir, _) = &answer { self.reading.remove(dir); }
                    return Some(answer);
                }
                Message::ReadStopped(dir) => self.read_stopped(&dir),
                Message::SearchEnded(dir, found) => {
                    self.searching.remove(&dir);
                    if found.is_some() { return found; }
                }
            }
        }
        None
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.keep_only(|_| false);
        self.stop_search();
    }
}
