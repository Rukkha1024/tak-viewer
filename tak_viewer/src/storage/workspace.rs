//! Workspace = up to 10 saved folders shown together as one tree in the Explorer pane
//! (VS Code multi-root workspace). Folders are read lazily, one level at a time: saving a
//! folder reads nothing; a folder is listed only when it is expanded (or on the way to the
//! open file).
//! Listings carry names, folder flags and take sizes/mtimes. The Explorer reads visible
//! take progress separately.
//!
//! Following the disk, as VS Code does: in the real window one watcher thread
//! (`start_watch`, `Watcher`) re-reads, about every `WATCH_EVERY` (0.5 s after the previous round
//! ended), only the folders shown expanded (`ui/explorer.rs` `keep_watch` hands it that set) and
//! checks that each saved folder still exists (no listing of a collapsed one). It compares each
//! new listing with the one it sent last and sends only differences; `poll` swaps them in on the
//! UI thread. It is polling, not change notifications: Windows sends none for `\\wsl.localhost\…`
//! (tested). No rounds while the window is minimized (`set_minimized`).
//! Command runs never start it. A saved folder that is gone is kept and marked (`is_missing`).
//!
//! Also converts WSL-style paths so Linux paths can be pasted on Windows:
//!   /home/user/x      -> \\wsl.localhost\<distro>\home\user\x
//!   /mnt/c/Users/x     -> C:\Users\x
//!   //wsl.localhost/.. -> \\wsl.localhost\..

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
pub(crate) use tak_core::take_paths::{in_trash, visible_entries};

#[derive(Clone, Debug, PartialEq)]
pub struct WsFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Listing {
    Loading,
    Ready { dirs: Vec<PathBuf>, files: Vec<WsFile> },
    Failed(String),
}

/// One directory entry as read from disk (pure input for `split_entries`).
pub struct RawEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// File the viewer opens: `.tak`, `.takm` or `.c3d` (any case; `tak_core::takm`).
pub fn is_take_file(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".tak") || n.ends_with(".takm") || n.ends_with(".c3d")
}

/// VS Code-like listing: folders (except `.git` and trash) and recordings side by side,
/// case-insensitive name order (`a.tak`, `a.takm`, `b.tak`).
pub fn split_entries(dir: &Path, entries: Vec<RawEntry>) -> (Vec<PathBuf>, Vec<WsFile>) {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in entries {
        if e.is_dir {
            if e.name != ".git" {
                dirs.push((e.name.to_lowercase(), dir.join(&e.name)));
            }
        } else if is_take_file(&e.name) {
            files.push(WsFile { path: dir.join(&e.name), name: e.name, size: e.size, modified: e.modified });
        }
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    files.sort_by_key(|f| f.name.to_lowercase());
    (dirs.into_iter().map(|d| d.1).collect(), files)
}

/// Read one folder level (no recursion).
pub(crate) fn list_dir(dir: &Path) -> Listing {
    list_dir_with_names(dir, false)
}

/// Command output must identify a real path even when a lossy Explorer label would collide.
pub(crate) fn list_dir_with_names(dir: &Path, strict: bool) -> Listing {
    if is_remote_root_key(dir) { return Listing::Failed("SSH 폴더는 서버 연결로 읽어요.".into()); }
    match read_entries_inner(dir, is_take_file, false, || false, strict) {
        Err(e) => Listing::Failed(e.to_string()),
        Ok(entries) => {
            let (dirs, files) = split_entries(dir, entries);
            Listing::Ready { dirs, files }
        }
    }
}

/// Folders and the files with a `wanted` name in one folder level, in disk order. Links to files
/// count, broken links and links to folders do not. `folder_dates` = folders with their time too.
/// Ends early once `stop` says so.
pub(crate) fn read_entries(dir: &Path, wanted: impl Fn(&str) -> bool, folder_dates: bool, stop: impl Fn() -> bool) -> std::io::Result<Vec<RawEntry>> {
    read_entries_inner(dir, wanted, folder_dates, stop, false)
}

fn read_entries_inner(dir: &Path, wanted: impl Fn(&str) -> bool, folder_dates: bool, stop: impl Fn() -> bool, strict: bool) -> std::io::Result<Vec<RawEntry>> {
    let mut entries = Vec::new();
    for e in visible_entries(dir)?.flatten() {
        if stop() { break; }
        let Ok(ft) = e.file_type() else { continue };
        let raw = e.file_name();
        let name = raw.to_string_lossy().into_owned();
        let is_wanted = wanted(&name);
        let linked = if is_wanted && ft.is_symlink() {
            std::fs::metadata(e.path()).ok().filter(std::fs::Metadata::is_file)
        } else {
            None
        };
        let is_file = is_wanted && (ft.is_file() || linked.is_some());
        if strict && is_file && raw.to_str().is_none() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
                format!("파일 이름을 글자로 표시할 수 없어요. ({raw:?})")));
        }
        if !(ft.is_dir() || is_file) {
            continue;
        }
        let metadata = if is_file || folder_dates { linked.or_else(|| e.metadata().ok()) } else { None };
        let size = metadata.as_ref().filter(|_| is_file).map_or(0, std::fs::Metadata::len);
        let modified = metadata.and_then(|m| m.modified().ok());
        entries.push(RawEntry { name, is_dir: ft.is_dir(), size, modified });
    }
    Ok(entries)
}

/// A folder's own name on disk (the whole path for a drive root like `L:\`).
pub fn folder_name(dir: &Path) -> String {
    if let Some((root, location)) = remote_address(dir) {
        if root.path == location.path { return root.label(); }
    }
    tak_core::take_paths::file_name_or_path(dir)
}

/// Folders from `root` down to the folder holding `file` (root first), or None if outside.
pub fn ancestors_between(root: &Path, file: &Path) -> Option<Vec<PathBuf>> {
    let rel = file.parent()?.strip_prefix(root).ok()?;
    let mut out = vec![root.to_path_buf()];
    let mut cur = root.to_path_buf();
    for c in rel.components() {
        cur.push(c);
        out.push(cur.clone());
    }
    Some(out)
}

/// Saved workspace folders (VS Code multi-root): at most this many.
pub const MAX_ROOTS: usize = 10;

/// Saved address only. The opaque key participates in the existing folder order, names and
/// undo; it is never a local filesystem path. No connection state is persisted.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteRoot {
    pub alias: String,
    pub path: String,
    pub platform: String,
}

impl RemoteRoot {
    pub fn key(&self) -> PathBuf {
        let bytes = serde_json::to_vec(self).expect("remote folder address");
        PathBuf::from("@ssh-workspace").join(tak_core::tak::container::hex(&bytes))
    }

    pub fn label(&self) -> String { format!("SSH {}:{}", self.alias, self.path) }
}

/// Decode a saved root or a child key; reject traversal and malformed saved settings.
pub fn remote_address(key: &Path) -> Option<(RemoteRoot, crate::storage::ssh::RemoteLocation)> {
    use std::path::Component;
    let mut components = key.components();
    if components.next()?.as_os_str() != "@ssh-workspace" { return None; }
    let encoded = components.next()?.as_os_str().to_str()?;
    if encoded.len() % 2 != 0 || encoded.len() > 262144 { return None; }
    let bytes: Option<Vec<u8>> = encoded.as_bytes().chunks_exact(2).map(|b| {
        let s = std::str::from_utf8(b).ok()?;
        u8::from_str_radix(s, 16).ok()
    }).collect();
    let root: RemoteRoot = serde_json::from_slice(&bytes?).ok()?;
    if root.alias.is_empty() || root.path.is_empty() || !matches!(root.platform.as_str(), "linux" | "windows") { return None; }
    let separator = if root.platform == "windows" { '\\' } else { '/' };
    let mut path = root.path.clone();
    for part in components {
        let Component::Normal(name) = part else { return None; };
        let name = name.to_str()?;
        if name.contains(['/', '\\', '\0']) || name == "." || name == ".." { return None; }
        if !path.ends_with(['/', '\\']) { path.push(separator); }
        path.push_str(name);
    }
    let location = crate::storage::ssh::RemoteLocation { host: root.alias.clone(), path };
    Some((root, location))
}

pub fn is_remote_root_key(key: &Path) -> bool {
    key.components().next().is_some_and(|c| c.as_os_str() == "@ssh-workspace")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddRoot {
    Added,
    AlreadyThere,
    /// Local trash cannot be a saved workspace.
    Hidden,
    /// Already `MAX_ROOTS` folders; nothing changed.
    Full,
}

// ───────────────────────────── Watcher ─────────────────────────────

/// Pause between the end of one watcher round and the start of the next. Short enough to look
/// immediate. Counted from the end of a round, so a slow share never piles rounds up.
pub const WATCH_EVERY: Duration = Duration::from_millis(500);

/// UI thread → watcher thread.
enum Cmd {
    /// What to watch: the folders shown expanded with the listing the screen has for each
    /// (`None` = being read right now: skipped until it arrives), all saved folders, and the
    /// saved folders shown as missing. Replaces the previous set.
    Set { dirs: Vec<(PathBuf, Option<Arc<Listing>>)>, roots: Vec<PathBuf>, missing: HashSet<PathBuf> },
    /// The window was minimized (`true`: no rounds) or shown again (`false`: one round at once).
    Minimized(bool),
    /// Tests: run one round now.
    #[cfg(test)]
    RoundNow,
}

/// Watcher thread → UI thread: only differences.
#[derive(Debug)]
enum Report {
    /// `dir` reads differently now. `gone` = its sub-folders that are no longer there (their
    /// listings, and those below them, are forgotten).
    Listing { dir: PathBuf, listing: Arc<Listing>, gone: Vec<PathBuf> },
    /// A saved folder disappeared (`missing`) or is back.
    Root { root: PathBuf, missing: bool },
}

/// One round's work, kept apart from the thread so tests can run rounds directly.
#[derive(Default)]
struct Watcher {
    /// Folders to list each round (expanded and shown), in tree order (parents first).
    dirs: Vec<PathBuf>,
    /// Last listing known for each of `dirs` (what the screen shows / what was sent last).
    last: HashMap<PathBuf, Arc<Listing>>,
    roots: Vec<PathBuf>,
    missing: HashSet<PathBuf>,
}

impl Watcher {
    fn set(&mut self, dirs: Vec<(PathBuf, Option<Arc<Listing>>)>, roots: Vec<PathBuf>, missing: HashSet<PathBuf>) {
        self.dirs.clear();
        self.last.clear();
        for (d, l) in dirs {
            if let Some(l) = l {
                self.dirs.push(d.clone());
                self.last.insert(d, l);
            }
        }
        self.roots = roots;
        self.missing = missing;
    }

    /// One round: does each saved folder exist (cheap check, no listing), and how does each
    /// watched folder read now? Returns only what differs from last time.
    fn round(&mut self, read: &mut dyn FnMut(&Path) -> Listing, is_dir: &mut dyn FnMut(&Path) -> bool) -> Vec<Report> {
        let mut out = Vec::new();
        for r in &self.roots {
            let gone = !is_dir(r);
            if gone != self.missing.contains(r) {
                if gone {
                    self.missing.insert(r.clone());
                } else {
                    self.missing.remove(r);
                }
                out.push(Report::Root { root: r.clone(), missing: gone });
            }
        }
        for d in &self.dirs {
            if self.missing.iter().any(|m| d.starts_with(m)) {
                continue;
            }
            let new = read(d);
            let Some(old) = self.last.get(d) else { continue };
            if **old == new {
                continue;
            }
            // The folder itself is gone: its parent's new listing (or the saved-folder check)
            // says so; an error row for it would only flash.
            if matches!(new, Listing::Failed(_)) && !is_dir(d) {
                continue;
            }
            let gone = match (&**old, &new) {
                (Listing::Ready { dirs: before, .. }, Listing::Ready { dirs: now, .. }) => {
                    let now: HashSet<&PathBuf> = now.iter().collect();
                    before.iter().filter(|p| !now.contains(p)).cloned().collect()
                }
                _ => Vec::new(),
            };
            let listing = Arc::new(new);
            self.last.insert(d.clone(), listing.clone());
            out.push(Report::Listing { dir: d.clone(), listing, gone });
        }
        out
    }
}

/// The watcher thread: a round, then `every` of rest, again; no rounds while minimized. Ends
/// when the `Workspace` is dropped (its sender closes or its receiver is gone).
fn watch_loop(cmds: Receiver<Cmd>, out: Sender<Report>, ctx: Option<eframe::egui::Context>, every: Duration, counts: Arc<WatchCounts>) {
    let mut w = Watcher::default();
    let mut minimized = false;
    let mut next = Instant::now() + every;
    loop {
        let got = if minimized { cmds.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { cmds.recv_timeout(next.saturating_duration_since(Instant::now())) };
        let now_round = match got {
            Ok(Cmd::Set { dirs, roots, missing }) => {
                w.set(dirs, roots, missing);
                false
            }
            Ok(Cmd::Minimized(m)) => {
                let shown_again = minimized && !m;
                minimized = m;
                shown_again
            }
            #[cfg(test)]
            Ok(Cmd::RoundNow) => true,
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if !now_round || minimized {
            continue;
        }
        let t0 = Instant::now();
        let reports = w.round(&mut |d: &Path| list_dir(d), &mut |d: &Path| d.is_dir());
        let changed = !reports.is_empty();
        for r in reports {
            if out.send(r).is_err() {
                return;
            }
        }
        counts.busy_us.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
        if changed {
            counts.wakes.fetch_add(1, Ordering::Relaxed);
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        }
        counts.rounds.fetch_add(1, Ordering::Relaxed);
        next = Instant::now() + every;
    }
}

/// Counters the watcher thread keeps (tests and the timing check read them).
#[derive(Default)]
struct WatchCounts {
    rounds: AtomicU64,
    /// Rounds that sent something (and asked for a repaint).
    wakes: AtomicU64,
    /// Time spent in rounds, µs.
    busy_us: AtomicU64,
}

/// The running watcher as seen from the UI thread.
struct WatchLink {
    cmds: Sender<Cmd>,
    /// Read by tests and the timing check.
    #[cfg_attr(not(test), allow(dead_code))]
    counts: Arc<WatchCounts>,
    /// Gone once the thread has ended (tests check it).
    #[cfg_attr(not(test), allow(dead_code))]
    alive: Weak<()>,
}

pub struct Workspace {
    /// Saved folders in screen order. Saving one reads nothing; it is listed when expanded.
    roots: Vec<PathBuf>,
    /// User-given display names of saved folders (the folder on disk keeps its name).
    names: HashMap<PathBuf, String>,
    listings: HashMap<PathBuf, Arc<Listing>>,
    tx: Sender<(PathBuf, Listing)>,
    rx: Receiver<(PathBuf, Listing)>,
    ctx: Option<eframe::egui::Context>,
    /// Saved folders the watcher found gone (kept in the list, drawn dim, no children).
    missing: HashSet<PathBuf>,
    /// Goes up whenever listings, saved folders or `missing` change (`ui/explorer.rs`
    /// `keep_watch` hands the watcher a new set only then).
    revision: u64,
    watch: Option<WatchLink>,
    reports_tx: Sender<Report>,
    reports: Receiver<Report>,
    minimized: bool,
    remote_requests: HashSet<PathBuf>,
    remote_started: HashSet<PathBuf>,
    remote_connected: HashSet<String>,
}

impl Workspace {
    /// Empty workspace (no folders, nothing read).
    pub fn new(ctx: eframe::egui::Context) -> Workspace {
        Self::with(vec![], HashMap::new(), Some(ctx))
    }

    fn with(roots: Vec<PathBuf>, listings: HashMap<PathBuf, Arc<Listing>>, ctx: Option<eframe::egui::Context>) -> Workspace {
        let (tx, rx) = channel();
        let (reports_tx, reports) = channel();
        Workspace {
            roots,
            names: HashMap::new(),
            listings,
            tx,
            rx,
            ctx,
            missing: HashSet::new(),
            revision: 0,
            watch: None,
            reports_tx,
            reports,
            minimized: false,
            remote_requests: HashSet::new(),
            remote_started: HashSet::new(),
            remote_connected: HashSet::new(),
        }
    }

    /// Test helper: a workspace with prepared listings and no background reading.
    #[cfg(test)]
    pub fn from_listings(roots: Vec<PathBuf>, listings: HashMap<PathBuf, Listing>) -> Workspace {
        Self::with(roots, listings.into_iter().map(|(k, v)| (k, Arc::new(v))).collect(), None)
    }

    /// Start the watcher thread (the real window only; command runs never call this).
    pub fn start_watch(&mut self) {
        self.start_watch_every(WATCH_EVERY);
    }

    fn start_watch_every(&mut self, every: Duration) {
        if self.watch.is_some() {
            return;
        }
        let (cmds, rx) = channel();
        let counts = Arc::new(WatchCounts::default());
        let token = Arc::new(());
        let alive = Arc::downgrade(&token);
        let (out, ctx, c) = (self.reports_tx.clone(), self.ctx.clone(), counts.clone());
        let started = std::thread::Builder::new().name("folder watch".into()).spawn(move || {
            let _token = token;
            watch_loop(rx, out, ctx, every, c);
        });
        if started.is_ok() {
            self.watch = Some(WatchLink { cmds, counts, alive });
            self.revision += 1;
        }
    }

    /// The watcher runs (the real window).
    pub fn is_watching(&self) -> bool {
        self.watch.is_some()
    }

    /// Changes whenever listings, saved folders or missing marks change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Hand the watcher the folders shown expanded now (tree order). Cheap: one `Arc` per
    /// folder, no copying of listings. Folders being read are skipped until they arrive.
    pub fn watch(&mut self, dirs: &[PathBuf]) {
        let Some(link) = &self.watch else { return };
        let dirs = dirs.iter().filter(|d| !is_remote_root_key(d)).map(|d| (d.clone(), self.listings.get(d).filter(|l| ***l != Listing::Loading).cloned())).collect();
        let roots = self.roots.iter().filter(|r| !is_remote_root_key(r)).cloned().collect();
        let _ = link.cmds.send(Cmd::Set { dirs, roots, missing: self.missing.clone() });
    }

    /// The window is minimized (no rounds) or shown again (one round at once). Sends only on
    /// a change.
    pub fn set_minimized(&mut self, minimized: bool) {
        if minimized == self.minimized {
            return;
        }
        self.minimized = minimized;
        if let Some(link) = &self.watch {
            let _ = link.cmds.send(Cmd::Minimized(minimized));
        }
    }

    /// A saved folder the watcher found gone from disk.
    pub fn is_missing(&self, root: &Path) -> bool {
        self.missing.contains(root)
    }

    /// Tests: a watcher thread that never runs a round by itself (only `round_now`).
    #[cfg(test)]
    pub fn start_test_watch(&mut self) {
        self.start_watch_every(Duration::from_secs(3600));
    }

    /// Tests: run one watcher round on its thread and wait until it has sent its reports.
    #[cfg(test)]
    pub fn round_now(&mut self) {
        let link = self.watch.as_ref().expect("watcher started");
        let before = link.counts.rounds.load(Ordering::SeqCst);
        link.cmds.send(Cmd::RoundNow).unwrap();
        let t0 = Instant::now();
        while link.counts.rounds.load(Ordering::SeqCst) == before {
            assert!(t0.elapsed() < Duration::from_secs(20), "watcher round did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Tests: (rounds run, rounds that asked for a repaint, µs spent in rounds).
    #[cfg(test)]
    pub fn watch_counts(&self) -> (u64, u64, u64) {
        let c = &self.watch.as_ref().expect("watcher started").counts;
        (c.rounds.load(Ordering::SeqCst), c.wakes.load(Ordering::SeqCst), c.busy_us.load(Ordering::SeqCst))
    }

    /// Tests: gone once the watcher thread has ended.
    #[cfg(test)]
    pub fn watch_alive(&self) -> Weak<()> {
        self.watch.as_ref().expect("watcher started").alive.clone()
    }

    /// Give a saved folder a display name. Empty (or the folder's own name) = no name,
    /// so the folder's own name shows again. Nothing on disk changes.
    pub fn set_name(&mut self, root: &Path, name: &str) {
        if !self.roots.iter().any(|r| r == root) {
            return;
        }
        let name = name.trim();
        let before = self.names.get(root).cloned();
        if name.is_empty() || name == folder_name(root) {
            self.names.remove(root);
        } else {
            self.names.insert(root.to_path_buf(), name.to_owned());
        }
        if before.as_ref() != self.names.get(root) {
            self.revision += 1;
        }
    }

    /// Display name the user gave, if any.
    pub fn name_of(&self, root: &Path) -> Option<&str> {
        self.names.get(root).map(String::as_str)
    }

    /// Given names keyed by folder path (for saving the settings).
    pub fn names(&self) -> impl Iterator<Item = (&PathBuf, &String)> {
        self.names.iter()
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Given names (undo compares and puts them back, v0.16.0).
    pub fn name_map(&self) -> &HashMap<PathBuf, String> {
        &self.names
    }

    /// Put back a saved-folder list and its names (undo / redo, v0.16.0). Listings of folders
    /// no saved folder covers any more are forgotten (as when a folder is taken off).
    pub fn restore(&mut self, mut roots: Vec<PathBuf>, mut names: HashMap<PathBuf, String>) {
        roots.retain(|root| !in_trash(root));
        // The action replay names folders without listing them as roots.
        names.retain(|root, _| !in_trash(root));
        self.roots = roots;
        self.names = names;
        let roots = &self.roots;
        self.listings.retain(|d, _| roots.iter().any(|r| d.starts_with(r)));
        self.missing.retain(|m| roots.contains(m));
        self.revision += 1;
    }

    pub fn is_full(&self) -> bool {
        self.roots.len() >= MAX_ROOTS
    }

    /// Save a folder at the end of the list. Reads nothing (listing happens on expand).
    pub fn add_root(&mut self, root: PathBuf) -> AddRoot {
        if in_trash(&root) {
            AddRoot::Hidden
        } else if self.roots.contains(&root) {
            AddRoot::AlreadyThere
        } else if self.is_full() {
            AddRoot::Full
        } else {
            self.roots.push(root);
            self.revision += 1;
            AddRoot::Added
        }
    }

    /// Remove a folder from the list only (nothing on disk changes). Forgets its listings
    /// unless another saved folder still covers them.
    pub fn remove_root(&mut self, root: &Path) -> bool {
        let before = self.roots.len();
        self.roots.retain(|r| r != root);
        if self.roots.len() == before {
            return false;
        }
        self.names.remove(root);
        self.missing.remove(root);
        let roots = &self.roots;
        self.listings.retain(|d, _| !d.starts_with(root) || roots.iter().any(|r| d.starts_with(r)));
        self.revision += 1;
        true
    }

    /// The saved folder that holds `file` (the deepest one when saved folders are nested).
    pub fn root_of(&self, file: &Path) -> Option<&Path> {
        self.roots.iter().filter(|r| file.starts_with(r)).max_by_key(|r| r.components().count()).map(PathBuf::as_path)
    }

    /// List `dir` in the background unless it is already listed or being listed.
    pub fn request(&mut self, dir: &Path) {
        self.request_with(dir, list_dir);
    }

    fn request_with(&mut self, dir: &Path, read: fn(&Path) -> Listing) {
        if self.listings.contains_key(dir) {
            return;
        }
        self.listings.insert(dir.to_path_buf(), Arc::new(Listing::Loading));
        self.revision += 1;
        if is_remote_root_key(dir) {
            self.remote_started.remove(dir);
            self.remote_requests.insert(dir.to_path_buf());
            return;
        }
        let Some(ctx) = &self.ctx else { return };
        let d = dir.to_path_buf();
        crate::platform::work_queue::spawn_into(self.tx.clone(), ctx, move || {
            let listing = crate::platform::work_queue::or_on_crash(
                || read(&d), || Listing::Failed("폴더를 읽는 작업이 중간에 끝났어요.".into()),
            );
            (d, listing)
        });
    }

    /// List `dir` again if it is listed (a file was made there, "`.takm`으로 저장").
    pub fn relist(&mut self, dir: &Path) {
        if self.listings.remove(dir).is_some() {
            self.request(dir);
        }
    }

    /// Take finished listings and the watcher's differences. Returns true when something
    /// changed. A changed listing replaces the old one in place (no "loading" row, expanded
    /// folders stay expanded); a sub-folder that vanished is forgotten with everything below.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((d, l)) = self.rx.try_recv() {
            self.listings.insert(d, Arc::new(l));
            changed = true;
        }
        while let Ok(r) = self.reports.try_recv() {
            match r {
                Report::Listing { dir, listing, gone } => {
                    // Forgotten meanwhile (folder taken off, ↻) or being read again: the fresh
                    // read wins.
                    match self.listings.get(&dir) {
                        Some(l) if **l != Listing::Loading => {}
                        _ => continue,
                    }
                    self.listings.insert(dir, listing);
                    if !gone.is_empty() {
                        self.listings.retain(|d, _| !gone.iter().any(|g| d.starts_with(g)));
                    }
                    changed = true;
                }
                Report::Root { root, missing } => {
                    if !self.roots.contains(&root) {
                        continue;
                    }
                    if missing {
                        if self.missing.insert(root.clone()) {
                            self.listings.retain(|d, _| !d.starts_with(&root));
                            changed = true;
                        }
                    } else if self.missing.remove(&root) {
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub fn listing(&self, dir: &Path) -> Option<&Listing> {
        self.listings.get(dir).map(|l| &**l)
    }

    /// Share immutable listings with the Explorer row builder. This copies one handle per
    /// folder and leaves file rows on the worker.
    pub fn explorer_snapshot(&self) -> Self {
        let mut snapshot = Self::with(self.roots.clone(), self.listings.clone(), None);
        snapshot.names = self.names.clone();
        snapshot.missing = self.missing.clone();
        snapshot.revision = self.revision;
        snapshot
    }

    pub fn explorer_needs_worker(&self) -> bool {
        let mut count = self.listings.len();
        for listing in self.listings.values() {
            if let Listing::Ready { dirs, files } = &**listing {
                count += dirs.len() + files.len();
            }
            if count > 512 { return true; }
        }
        false
    }

    pub fn is_loading(&self) -> bool {
        self.listings.values().any(|l| **l == Listing::Loading)
    }

    /// Forget every listing and re-read only `open_dirs` (the folders shown expanded).
    pub fn refresh(&mut self, open_dirs: &[PathBuf]) {
        self.listings.clear();
        self.remote_requests.clear();
        self.remote_started.clear();
        self.revision += 1;
        for p in open_dirs {
            self.request(p);
        }
    }

    pub fn remote_connected(&self, alias: &str) -> bool { self.remote_connected.contains(alias) }

    /// Explicit expand/refresh is the only producer of remote requests. The manager does all
    /// connection and listing work on its worker; the drawing thread copies cached names.
    pub fn poll_remote(&mut self, manager: &mut crate::storage::ssh::SshManager) {
        let connected: HashSet<String> = manager.hosts.iter().filter(|h| h.state == crate::storage::ssh::HostState::Connected).map(|h| h.alias.clone()).collect();
        if self.remote_connected != connected { self.remote_connected = connected; self.revision += 1; }
        let pending: Vec<PathBuf> = self.remote_requests.iter().cloned().collect();
        for key in pending {
            if !self.roots.iter().any(|r| key.starts_with(r)) { self.remote_requests.remove(&key); continue; }
            let Some((root, location)) = remote_address(&key) else {
                self.listings.insert(key.clone(), Arc::new(Listing::Failed("원격 폴더 주소를 확인해 주세요.".into())));
                self.remote_requests.remove(&key);
                continue;
            };
            let first = !self.remote_started.contains(&key);
            match manager.workspace_list(&root, &location, &key, first) {
                Ok(Some(listing)) => {
                    self.listings.insert(key.clone(), Arc::new(listing));
                    self.remote_requests.remove(&key);
                    self.revision += 1;
                }
                Ok(None) => { self.remote_started.insert(key.clone()); }
                Err(message) => {
                    self.listings.insert(key.clone(), Arc::new(Listing::Failed(message)));
                    self.remote_requests.remove(&key);
                    self.revision += 1;
                }
            }
        }
    }

    /// Find the opaque child key for highlighting an open remote file.
    pub fn key_for_remote(&self, location: &crate::storage::ssh::RemoteLocation) -> Option<PathBuf> {
        self.roots.iter().filter_map(|key| {
            let (root, _) = remote_address(key)?;
            if root.alias != location.host { return None; }
            let prefix = root.path.trim_end_matches(['/', '\\']);
            let tail = location.path.strip_prefix(prefix)?;
            if !tail.starts_with(['/', '\\']) { return None; }
            let mut child = key.clone();
            for part in tail.split(['/', '\\']).filter(|p| !p.is_empty()) { child.push(part); }
            Some((prefix.len(), child))
        }).max_by_key(|(depth, _)| *depth).map(|(_, child)| child)
    }

    /// `.tak` / `.takm` files next to `file` (same folder), if that folder is listed.
    pub fn siblings(&self, file: &Path) -> Option<&[WsFile]> {
        match self.listing(file.parent()?) {
            Some(Listing::Ready { files, .. }) => Some(files),
            _ => None,
        }
    }

    /// All listed `.tak` / `.takm` files (for the search box: only folders opened so far).
    pub fn loaded_files(&self) -> Vec<&WsFile> {
        let mut v: Vec<&WsFile> = self
            .listings
            .values()
            .filter_map(|l| match &**l {
                Listing::Ready { files, .. } => Some(files.iter()),
                _ => None,
            })
            .flatten()
            .collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        v
    }
}

// ───────────────────────────── Paths ─────────────────────────────

/// Pure string conversion of a pasted path. `distro` is used for Linux absolute paths.
pub fn convert_path(input: &str, distro: &str) -> String {
    let s = input.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    convert_literal_path(s, distro)
}

/// Shell arguments are already unquoted. Never probe another WSL distribution.
pub(crate) fn literal_path(input: &str) -> PathBuf {
    if cfg!(windows) { PathBuf::from(convert_literal_path(input, "Ubuntu")) }
    else { PathBuf::from(input) }
}

pub(crate) fn convert_literal_path(s: &str, distro: &str) -> String {
    if s.starts_with("//") || s.starts_with(r"\\") {
        return s.replace('/', r"\");
    }
    if let Some(rest) = s.strip_prefix("/mnt/") {
        let mut parts = rest.splitn(2, '/');
        let drive = parts.next().unwrap_or("");
        if drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic()) {
            let tail = parts.next().unwrap_or("").replace('/', r"\");
            return format!(r"{}:\{}", drive.to_ascii_uppercase(), tail);
        }
    }
    if s.starts_with('/') {
        return format!(r"\\wsl.localhost\{}{}", distro, s.replace('/', r"\"));
    }
    s.to_owned()
}

/// Installed WSL distributions (Windows only; empty elsewhere).
pub fn wsl_distros() -> Vec<String> {
    if !cfg!(windows) {
        return vec![];
    }
    let mut out: Vec<String> = std::fs::read_dir(r"\\wsl.localhost\")
        .map(|it| it.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// Resolve a pasted path to something this OS can open. On Windows, Linux absolute paths
/// are tried against each WSL distro ("Ubuntu" first) and the first existing one wins.
pub fn resolve_path(input: &str) -> PathBuf {
    let trimmed = input.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if !cfg!(windows) {
        return PathBuf::from(trimmed);
    }
    if trimmed.starts_with('/') && !trimmed.starts_with("//") && !trimmed.starts_with("/mnt/") {
        let mut distros = wsl_distros();
        distros.sort_by_key(|d| if d == "Ubuntu" { 0 } else { 1 });
        if distros.is_empty() {
            distros.push("Ubuntu".to_owned());
        }
        for d in &distros {
            let p = PathBuf::from(convert_path(trimmed, d));
            if p.exists() {
                return p;
            }
        }
        return PathBuf::from(convert_path(trimmed, &distros[0]));
    }
    PathBuf::from(convert_path(trimmed, "Ubuntu"))
}

/// The two halves of a WSL path as Windows writes it, with `\` between the parts:
/// `\\wsl.localhost\` or `\\wsl$\` in any letters, then `<distro>\…`.
pub(crate) fn wsl_parts(path: &str) -> Option<(&str, &str)> {
    [r"\\wsl.localhost\", r"\\wsl$\"].into_iter()
        .find(|host| path.get(..host.len()).is_some_and(|start| start.eq_ignore_ascii_case(host)))
        .map(|host| path.split_at(host.len()))
}

/// A network path without the long form's prefix: `\\?\UNC\host\…` → `\\host\…`.
pub(crate) fn plain_unc(path: String) -> String {
    path.strip_prefix(r"\\?\UNC\").map(|rest| format!(r"\\{rest}")).unwrap_or(path)
}

/// Linux-side spelling of a Windows path, for display/copy (inverse of `convert_path`).
pub fn to_wsl_path(p: &Path) -> Option<String> {
    let s = plain_unc(p.to_string_lossy().replace('/', r"\"));
    let s = s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s);
    if let Some((_, rest)) = wsl_parts(&s) {
        let tail = rest.split_once('\\').map(|(_, t)| t).unwrap_or("");
        return Some(format!("/{}", tail.replace('\\', "/")));
    }
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let tail = s[2..].trim_start_matches('\\').replace('\\', "/");
        return Some(format!("/mnt/{}/{}", (b[0] as char).to_ascii_lowercase(), tail));
    }
    None
}

#[cfg(test)]
mod tests;
