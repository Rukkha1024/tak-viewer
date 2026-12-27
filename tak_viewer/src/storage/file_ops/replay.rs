//! Capture on the file worker. An unreadable identity never authorizes a later move.
use super::{editable_file, trash, Trashed};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tak_core::file_stamp::TimedStamp;
use tak_core::take_paths::resolved;

/// Preserve case on case-sensitive shares. Only the WSL server and distro are aliases.
fn spelling(path: &Path) -> PathBuf {
    use crate::storage::workspace::{plain_unc, wsl_parts};
    if let Some(text) = path.to_str().filter(|s| s.starts_with(r"\\") || s.starts_with("//")) {
        let plain = plain_unc(text.replace('/', r"\"));
        if let Some((_, rest)) = wsl_parts(&plain) {
            if let Some((distro, tail)) = rest.split_once('\\') {
                return PathBuf::from(format!(r"\\wsl$\{}\{}", distro.to_ascii_lowercase(), tail));
            }
        }
        return PathBuf::from(plain);
    }
    path.to_owned()
}

#[derive(Default)]
struct Identities {
    paths: HashSet<PathBuf>,
    numbers: HashSet<(u64, u64)>,
}

impl Identities {
    fn contains(&self, path: &Path, number: Option<(u64, u64)>) -> bool {
        self.paths.contains(path) || number.is_some_and(|id| self.numbers.contains(&id))
    }

    fn insert(&mut self, path: PathBuf, number: Option<(u64, u64)>) {
        self.paths.insert(path);
        self.numbers.extend(number);
    }
}

#[derive(Default)]
struct Claims {
    moving: Identities,
    open: Identities,
}

/// One batch, including the time before its first move and after its last move.
/// Only the two workers take the lock. No filesystem operation holds it.
#[derive(Default)]
pub(crate) struct MoveGuard {
    listed: HashSet<PathBuf>,
    claims: Mutex<Claims>,
}

impl MoveGuard {
    pub(crate) fn new(files: &[PathBuf]) -> Self {
        Self { listed: files.iter().map(|p| spelling(p)).collect(), ..Default::default() }
    }

    pub(crate) fn listed(&self, path: &Path) -> bool { self.listed.contains(&spelling(path)) }

    pub(crate) fn protect_open(&self, path: &Path) {
        let target = resolved(path);
        let number = trash::entry_number(&target).ok();
        self.claims.lock().unwrap().open.insert(spelling(&target), number);
    }

    /// Resolve just the incoming name on the usual path. A different hard link can
    /// have any name. A redirected parent can preserve the last component.
    pub(crate) fn admit(&self, path: &Path) -> Option<PathBuf> {
        let target = resolved(path);
        if self.listed(path) || self.listed(&target) { return None; }
        let number = trash::entry_number(&target).ok();
        // After a rename, canonicalizing a dangling link keeps the link's own
        // name. Its destination is still a reserved name until the batch ends.
        if target == path || number.is_none() {
            if let Ok(link) = target.read_link() {
                let original = resolved(&target.with_file_name(link));
                if self.listed(&original) || self.claims.lock().unwrap().moving.paths.contains(&spelling(&original)) { return None; }
            }
        }
        let key = spelling(&target);
        if self.claims.lock().unwrap().moving.contains(&key, number) { return None; }
        if let Some(id) = number {
            let linked = !matches!(std::fs::File::open(&target).and_then(|f| tak_core::file_stamp::link_count(&f)), Ok(1));
            if self.listed.iter().any(|p| (linked || p.file_name() == target.file_name())
                && trash::entry_number(&resolved(p)).ok() == Some(id)) { return None; }
        }
        // The mover may have claimed this number while we checked a link.
        let mut claims = self.claims.lock().unwrap();
        if claims.moving.contains(&key, number) { return None; }
        claims.open.insert(key, number);
        Some(target)
    }

    /// Keep the source number across a rename and reserve the actual chosen destination
    /// (including a free copy name). A new reader that won the race keeps its file.
    pub(super) fn claim(&self, from: &Path, to: Option<&Path>, number: (u64, u64)) -> Result<(), String> {
        let source = spelling(from);
        let destination = to.map(spelling);
        let mut claims = self.claims.lock().unwrap();
        if claims.open.contains(&source, Some(number)) || destination.as_ref().is_some_and(|p| claims.open.paths.contains(p)) {
            return Err(format!("열려 있는 파일은 닫은 뒤 해 주세요: {}", super::name_of(from)));
        }
        claims.moving.insert(source, Some(number));
        claims.moving.paths.extend(destination);
        Ok(())
    }

    pub(super) fn before_move(&self, from: &Path, to: &Path) -> Result<(), String> {
        let target = resolved(from);
        self.claim(&target, Some(to), trash::checked_entry(&target)?)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct State {
    pub(super) target: PathBuf,
    pub(super) number: (u64, u64),
    stamp: TimedStamp,
}

impl State {
    pub(super) fn read(path: &Path) -> Option<Self> {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() { return None; }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 { return None; }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || path.file_name()?.to_string_lossy().contains(':')
                || tak_core::file_stamp::link_count(&std::fs::File::open(path).ok()?).ok()? != 1 {
                return None;
            }
        }
        let target = path.canonicalize().ok()?;
        if !editable_file(&target) { return None; }
        Some(Self { target, number: trash::checked_entry(path).ok()?, stamp: TimedStamp::of(&meta)? })
    }

    pub(super) fn unchanged(&self, path: &Path) -> bool {
        Self::read(path).as_ref() == Some(self)
    }

    pub(super) fn can_restore(&self, original: &Path, payload: &Path) -> bool {
        !tak_core::takm::in_input(original)
            && original.parent().and_then(|p| p.canonicalize().ok()).as_deref() == self.target.parent()
            && original.file_name() == self.target.file_name()
            && TimedStamp::at(payload) == Some(self.stamp)
    }
}

impl Trashed {
    pub(super) fn payload(&self) -> Option<&Path> {
        match &self.place {
            #[cfg(any(target_os = "linux", windows, test))]
            trash::Place::Home { file, .. } => Some(file),
            #[cfg(windows)]
            trash::Place::System { id, .. } => Some(Path::new(id)),
            #[cfg(target_os = "macos")]
            trash::Place::Mac { file, .. } => file.as_deref(),
        }
    }
}

/// Keep the exact selected spellings for Explorer and the checked destination for replay.
#[derive(Clone, Debug, PartialEq)]
pub struct Present {
    pub path: PathBuf,
    pub(super) state: Option<State>,
}

impl Present {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { state: State::read(&path), path }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Moves {
    pub pairs: Vec<(PathBuf, PathBuf)>,
    checks: Vec<(Option<PathBuf>, Option<State>)>,
}

impl Moves {
    pub(super) fn new(pairs: Vec<(PathBuf, PathBuf)>) -> Self {
        let checks = pairs.iter().map(|(from, to)| {
            (from.parent().and_then(|dir| dir.canonicalize().ok()), State::read(to))
        }).collect();
        Self { pairs, checks }
    }

    pub(super) fn valid(&self, i: usize) -> bool {
        let (from, to) = &self.pairs[i];
        let (folder, state) = &self.checks[i];
        state.as_ref().is_some_and(|s| s.unchanged(to))
            && folder.is_some() && *folder == from.parent().and_then(|dir| dir.canonicalize().ok())
            && !tak_core::takm::in_input(from) && !tak_core::takm::in_input(to)
    }
}
