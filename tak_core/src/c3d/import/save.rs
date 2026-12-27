use super::super::place::write_error;
use super::*;
use crate::edit::{DocumentSnapshot, RawSample, RawTrack};
mod columns;
mod verify;
#[cfg(test)]
mod faults;
use columns::Extra;
use same_file::Handle;
use std::{
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};

fn changed() -> TakError {
    TakError("C3D 파일이 바뀌었거나 옮겨졌어요. Save As로 새 이름에 저장해 주세요.".into())
}
fn unchanged(path: &Path, expected: &[u8]) -> Result<()> {
    let bytes = fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => changed(),
        _ => write_error(e),
    })?;
    if path.is_symlink() || bytes != expected {
        return Err(changed());
    }
    Ok(())
}
fn protect(path: &Path) -> Result<()> {
    if crate::takm::is_takm_path(path) {
        let resolved = crate::takm::canonical_target(path).map_err(write_error)?;
        if !crate::takm::is_takm_path(&resolved) || crate::takm::in_input(path)
            || crate::takm::in_input(&resolved) || path.is_symlink()
            || path.file_name().is_some_and(|n| n.to_string_lossy().contains(':')) {
            return err("원본 폴더 밖의 TAKM을 골라 주세요.");
        }
        return Ok(());
    }
    if !crate::c3d::command::is_c3d(path)
        || path.file_name().is_some_and(|n| n.to_string_lossy().contains(':'))
        || (path.is_symlink() && !path.exists())
        || crate::take_paths::protected_c3d_destination(path)
        || crate::takm::in_input(path)
        || crate::takm::in_input(&crate::takm::canonical_target(path).map_err(write_error)?)
    {
        return err("원본 폴더나 TAK 파일에는 저장할 수 없어요.");
    }
    Ok(())
}

/// Pin the directory entry at the file picker boundary, before waiting for
/// other work. Only metadata here. The worker reads and decodes the content.
pub struct SaveChoice {
    resolved: PathBuf,
    entry: Option<(Handle, u64, std::time::SystemTime)>,
}

impl SaveChoice {
    pub fn capture(path: &Path) -> Result<Self> {
        let entry = match fs::File::open(path) {
            Ok(file) => {
                let meta = file.metadata().map_err(write_error)?;
                Some((Handle::from_file(file).map_err(write_error)?, meta.len(), meta.modified().map_err(write_error)?))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(write_error(e)),
        };
        Ok(Self { entry, resolved: crate::takm::canonical_target(path).map_err(write_error)? })
    }

    fn check(&self, path: &Path) -> Result<()> {
        let now = Self::capture(path)?;
        if now.resolved != self.resolved || now.entry != self.entry { return Err(changed()); }
        Ok(())
    }
}

/// Capture the target before asking the window to reserve it.
pub struct SaveTarget {
    choice: Option<SaveChoice>,
    path: PathBuf,
    resolved: PathBuf,
    previous: Option<Vec<u8>>,
    current: bool,
}

impl SaveTarget {
    fn new(path: &Path, previous: Option<Vec<u8>>, current: bool) -> Result<Self> {
        let resolved = crate::takm::canonical_target(path).map_err(write_error)?;
        protect(&resolved)?;
        Ok(Self { path: path.to_owned(), resolved, previous, current, choice: None })
    }

    pub fn path(&self) -> &Path { &self.resolved }
}

fn same_entry(path: &Path, owner: &Handle) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && Handle::from_path(path).is_ok_and(|now| &now == owner)
}

fn compare_handle(handle: &mut Handle, expected: &[u8]) -> Result<()> {
    use std::io::{Read, Seek};
    let f = handle.as_file_mut();
    f.rewind().map_err(write_error)?;
    let mut buf = [0u8; 32768];
    for chunk in expected.chunks(buf.len()) {
        if f.read_exact(&mut buf[..chunk.len()]).is_err() || &buf[..chunk.len()] != chunk {
            return Err(changed());
        }
    }
    if f.metadata().map_err(write_error)?.len() != expected.len() as u64 { return Err(changed()); }
    Ok(())
}

struct Temporary(PathBuf, Handle);
impl Drop for Temporary {
    fn drop(&mut self) {
        if same_entry(&self.0, &self.1) { let _ = fs::remove_file(&self.0); }
    }
}

fn writable(path: &Path) -> Result<Handle> {
    let meta = fs::metadata(path).map_err(write_error)?;
    if !meta.is_file() || meta.permissions().readonly() {
        return err("읽기 전용 파일이에요. Save As로 새 이름에 저장해 주세요.");
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Permit the viewer's read handle and the final rename, deny writers.
        options.share_mode(1 | 4);
    }
    let file = options.open(path).map_err(write_error)?;
    file.try_lock().map_err(|_| TakError("다른 프로그램에서 이 파일을 사용하고 있어요.".into()))?;
    Handle::from_file(file).map_err(write_error)
}

impl Opened {
    fn point(&self, s: RawSample, origin: tak::Uid, dest: &mut [u8]) -> Result<()> {
        let frame = s.frame();
        let xyz = s.xyz();
        if let Some(j) = self.take().trajectories.iter().position(|t| {
            t.uid == origin && t.frames
                .binary_search(&frame)
                .is_ok_and(|k| t.xyz[k].map(f32::to_bits) == xyz.map(f32::to_bits))
        }) {
            let from = self.start + (frame - self.take().start_frame as u32) as usize * self.stride + 16 * j;
            dest.copy_from_slice(&self.original[from..from + 16]);
        } else {
            for (chunk, axis) in dest.chunks_exact_mut(4).zip(self.axes) {
                let x = xyz[axis.from] * self.units.per_meter() * if axis.negative { -1. } else { 1. };
                if !x.is_finite() {
                    return Err(bad());
                }
                chunk.copy_from_slice(&x.to_le_bytes())
            }
            dest[12..].fill(0);
        }
        Ok(())
    }

    fn encode(&self, edited: Option<&DocumentSnapshot>, extra: &[Extra]) -> Result<Vec<u8>> {
        // Only an explicit undo snapshot may rewind an already saved edit.
        let Some(snapshot) = edited else { return Ok(self.current().1.to_vec()) };
        let mut bytes = self.original.clone();
        let tracks = &self.take().trajectories;
        let input = snapshot.input().ok_or_else(bad)?;
        if tracks.len() != input.tracks.len() {
            return Err(changed());
        }
        let mut names = vec![];
        for (i, (old, raw)) in tracks.iter().zip(&input.tracks).enumerate() {
            if raw.uid != old.uid
                || raw.name != old.name
                || raw.samples.len() != old.frames.len()
                || raw.samples.iter().enumerate().any(|(j, s)| {
                    s.frame() != old.frames[j] || s.xyz().map(f32::to_bits) != old.xyz[j].map(f32::to_bits)
                })
            {
                return Err(changed());
            }
            let new = snapshot.track(&old.uid).ok_or_else(bad)?;
            let name = if new.label.is_none() && raw.label.is_some() {
                String::new()
            } else {
                new.name.clone()
            };
            if new.label.is_some() && unnamed(&name) {
                return err("이 이름은 이름 없는 마커에 쓰여요.");
            }
            names.push((name != old.name).then_some(name));
            let mut before = raw.samples.iter().peekable();
            let mut after = new.samples.iter().peekable();
            while before.peek().is_some() || after.peek().is_some() {
                let frame = before
                    .peek()
                    .map(|s| s.frame())
                    .unwrap_or(u32::MAX)
                    .min(after.peek().map(|s| s.frame()).unwrap_or(u32::MAX));
                let a = before.next_if(|s| s.frame() == frame);
                let z = after.next_if(|s| s.frame() == frame);
                let origin = snapshot.point_origin(old.uid, frame);
                if a == z && origin == old.uid {
                    continue;
                }
                let offset = self.start
                    + (frame.checked_sub(self.take().start_frame as u32).ok_or_else(bad)? as usize) * self.stride
                    + 16 * i;
                let dest = bytes.get_mut(offset..offset + 16).ok_or_else(bad)?;
                if let Some(s) = z {
                    self.point(*s, origin, dest)?;
                } else {
                    dest.fill(0);
                    dest[12..].copy_from_slice(&(-1f32).to_le_bytes());
                }
            }
        }
        if !extra.is_empty() {
            return self.append_columns(&bytes, &names, extra, snapshot);
        }
        if names.iter().any(Option::is_some) {
            rename(&mut bytes, self.start, &names)?
        }
        Ok(bytes)
    }

    fn current(&self) -> (&Path, &[u8]) {
        match &self.saved {
            Some((path, bytes)) => (path, bytes),
            None => (&self.take().path, &self.original),
        }
    }

    pub fn destination(&self) -> Result<PathBuf> {
        let path = self.current().0;
        protect(path)?;
        Ok(path.to_owned())
    }

    /// Save As may replace a confirmed, readable Motive C3D. Never refresh the
    /// expected bytes of the file being edited from a possibly changed disk copy.
    pub fn window_target(&self, chosen: Option<&Path>) -> Result<SaveTarget> {
        let choice = chosen.map(SaveChoice::capture).transpose()?;
        self.chosen_target(chosen, choice)
    }

    /// A command cannot confirm replacement or report a non-Unicode destination.
    pub fn live_target(&self, chosen: Option<&Path>) -> Result<SaveTarget> {
        let choice = chosen.map(SaveChoice::capture).transpose()?;
        if let Some(path) = chosen { self.check_new(path)?; }
        let target = self.chosen_target(chosen, choice)?;
        if target.path().to_str().is_none() {
            return err("저장 경로를 글자로 표시할 수 없어요.");
        }
        Ok(target)
    }

    pub fn chosen_target(&self, chosen: Option<&Path>, choice: Option<SaveChoice>) -> Result<SaveTarget> {
        let current = self.current().0;
        let path = chosen.unwrap_or(current);
        if chosen.is_some() != choice.is_some() { return Err(changed()); }
        if let Some(c) = &choice { c.check(path)?; }
        if path == current && !path.try_exists().map_err(write_error)? {
            return Err(changed());
        }
        if crate::takm::is_takm_path(current) != crate::takm::is_takm_path(path) {
            return err("열어 둔 파일과 같은 형식으로 저장해 주세요.");
        }
        protect(path)?;
        let same = path == current || crate::takm::path_lock_key(path).map_err(write_error)?
            == crate::takm::path_lock_key(current).map_err(write_error)?;
        let previous = if !same && choice.as_ref().is_some_and(|c| c.entry.is_some()) {
            if crate::takm::is_takm_path(path) { return Err(changed()); }
            Some(open(path)?.original)
        } else { None };
        let mut target = SaveTarget::new(path, previous, same)?;
        if same && self.resolved.as_ref().is_some_and(|old| old != &target.resolved) {
            return Err(changed());
        }
        target.choice = choice;
        Ok(target)
    }

    fn check_new(&self, path: &Path) -> Result<()> {
        if crate::takm::is_takm_path(self.current().0) {
            if !crate::takm::is_takm_path(path) { return err("새 TAKM 파일을 골라 주세요."); }
            protect(path)?;
            if path.try_exists().map_err(write_error)? { return err("같은 이름의 파일이 있어요."); }
            return Ok(());
        }
        Self::check_copy_destination(path)
    }

    pub fn check_copy_destination(path: &Path) -> Result<()> {
        if !crate::c3d::command::is_c3d(path) { return err("새 C3D 파일을 골라 주세요."); }
        protect(path)?;
        if path.try_exists().map_err(write_error)? {
            return err("같은 이름의 C3D 파일이 있어요. 다른 이름을 골라 주세요.");
        }
        Ok(())
    }

    pub fn save(&mut self, edited: Option<&DocumentSnapshot>) -> Result<PathBuf> {
        self.save_to(edited, None)
    }

    pub fn save_to(&mut self, edited: Option<&DocumentSnapshot>, new: Option<&Path>) -> Result<PathBuf> {
        let target = match new {
            Some(path) => {
                self.check_new(path)?;
                SaveTarget::new(path, None, false)?
            }
            None => self.window_target(None)?,
        };
        self.publish(edited, target, |_| Ok(()))
    }

    /// Command output is always fresh, including on a concurrent name collision.
    pub fn save_copy(&mut self, edited: Option<&DocumentSnapshot>, out: &Path) -> Result<PathBuf> {
        Self::check_copy_destination(out)?;
        let target = SaveTarget::new(out, None, false)?;
        let input = self.take().path.clone();
        let digest = self.disk_digest;
        self.publish(edited, target, |stage| {
            if stage == "replace" {
                use sha2::Digest;
                let bytes = fs::read(&input).map_err(|_| changed())?;
                let actual: [u8; 32] = sha2::Sha256::digest(bytes).into();
                if actual != digest { return Err(changed()); }
            }
            Ok(())
        })
    }

    pub fn save_window(&mut self, edited: Option<&DocumentSnapshot>, target: SaveTarget,
        cancelled: &std::sync::atomic::AtomicBool) -> Result<PathBuf> {
        self.publish(edited, target, |_| {
            if cancelled.load(Ordering::Acquire) { return err("저장을 취소했어요."); }
            Ok(())
        })
    }

    pub fn saved_len(&self) -> u64 {
        let (path, bytes) = self.current();
        if crate::takm::is_takm_path(path) {
            return fs::metadata(path).map_or(bytes.len() as u64, |m| m.len());
        }
        bytes.len() as u64
    }

    fn publish(&mut self, edited: Option<&DocumentSnapshot>, target: SaveTarget,
        check: impl FnMut(&str) -> Result<()>) -> Result<PathBuf> {
        let extra = edited.map(columns::new_tracks).transpose()?.unwrap_or_default();
        let bytes = self.encode(edited, &extra)?;
        let path = self.publish_bytes(edited, target, bytes, check)?;
        if edited.is_some() {
            let first = self.take().trajectories.len() + 1;
            self.saved_columns = extra.iter().enumerate().map(|(i, e)| (e.track.uid, first + i)).collect();
        }
        Ok(path)
    }

    fn publish_bytes(&mut self, edited: Option<&DocumentSnapshot>, target: SaveTarget, bytes: Vec<u8>,
        mut check: impl FnMut(&str) -> Result<()>) -> Result<PathBuf> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let SaveTarget { path: display, resolved: path, previous, current, choice } = target;
        let check_target = || {
            if let Some(c) = &choice { c.check(&display)?; }
            protect(&display)?;
            protect(&path)?;
            if crate::takm::canonical_target(&display).map_err(write_error)? != path {
                return Err(changed());
            }
            Ok(())
        };
        check_target()?;
        let embedded = crate::takm::is_takm_path(self.current().0);
        if embedded != crate::takm::is_takm_path(&path) { return Err(changed()); }
        let source = self.current().0.to_owned();
        let mut archive_before = None;
        let mut packed = Vec::new();
        let mut locks = Vec::new();
        if embedded {
            let origin = crate::takm::canonical_target(&source).map_err(write_error)?;
            if self.resolved.as_ref() != Some(&origin) { return Err(changed()); }
            crate::comments::drain_shared_writers(&[&origin, &path]).map_err(write_error)?;
            let mut paths = vec![path.clone()];
            if !crate::takm::in_input(&origin) { paths.push(origin); }
            paths.sort();
            paths.dedup();
            for p in paths { locks.push(crate::takm::lock_path(&p).map_err(write_error)?); }
            let prior = fs::read(&source).map_err(write_error)?;
            let mut motion = crate::takm::Motion::read(&source)?;
            if Some(&motion.source) != self.archive_source.as_ref() || motion.image != self.current().1 {
                return err("열어 둔 TAKM의 원본이나 마커가 바뀌었어요. 다시 열어 주세요.");
            }
            unchanged(&source, &prior)?;
            if current && motion.image == bytes {
                if let Some(snapshot) = edited { self.verify_bytes(&decode(&path, bytes)?, snapshot)?; }
                return Ok(display);
            }
            motion.image.clone_from(&bytes);
            motion.encode(&mut packed)?;
            archive_before = Some(prior);
        }
        let disk_bytes = if embedded { packed.as_slice() } else { &bytes };
        let expected = if current { Some(archive_before.as_deref().unwrap_or(self.current().1)) } else { previous.as_deref() };
        if let Some(old) = expected { unchanged(&path, old)?; }
        if current && expected == Some(bytes.as_slice()) {
            if let Some(snapshot) = edited {
                self.verify_bytes(&decode(&path, bytes)?, snapshot)?;
            }
            return Ok(display);
        }
        if !embedded { locks.push(crate::takm::lock_path(&path).map_err(write_error)?); }
        if expected.is_some() { writable(&path)?; }
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if fs::metadata(parent).map_err(write_error)?.permissions().readonly() {
            return err("읽기 전용 폴더예요. 다른 폴더에 저장해 주세요.");
        }
        let mut tmp = loop {
            let tmp = path.with_file_name(format!(".c3d-{}-{}.part",
                std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match fs::OpenOptions::new().read(true).write(true).create_new(true).open(&tmp) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Ok(file) => match Handle::from_file(file) {
                    Ok(owner) => break Temporary(tmp, owner),
                    Err(e) => { let _ = fs::remove_file(tmp); return Err(write_error(e)); }
                },
                Err(e) => return Err(write_error(e)),
            }
        };
        {
            let file = tmp.1.as_file_mut();
            check("write")?;
            file.write_all(disk_bytes).map_err(write_error)?;
            #[cfg(unix)]
            if expected.is_some() {
                let permissions = fs::metadata(&path).map_err(write_error)?.permissions();
                file.set_permissions(permissions).map_err(write_error)?;
            }
            file.sync_all().map_err(write_error)?;
        }
        let staged = fs::read(&tmp.0).map_err(write_error)?;
        if staged != disk_bytes { return err("저장한 값을 다시 읽으니 달라요."); }
        let image = if embedded { crate::takm::Motion::read(&tmp.0)?.image } else { staged };
        if image != bytes { return err("저장한 C3D가 달라요."); }
        let reopened = decode(&path, image)?;
        if let Some(snapshot) = edited {
            self.verify_bytes(&reopened, snapshot)?;
        } else if reopened.original != self.current().1 {
            return err("저장한 값을 다시 읽으니 달라요.");
        }
        let digest = reopened.disk_digest;
        check("replace")?;
        tmp.1.as_file().try_lock().map_err(|_| changed())?;
        compare_handle(&mut tmp.1, disk_bytes)?;
        if let Some(prior) = &archive_before { unchanged(&source, prior)?; }
        check_target()?;
        // Keep both handles locked across publication. Only name checks remain
        // after the final content comparison. See behavior_writes.md.
        let mut destination = if let Some(old) = expected {
            let mut dest = writable(&path)?;
            if choice.as_ref().and_then(|c| c.entry.as_ref()).is_some_and(|(id, _, _)| id != &dest) {
                return Err(changed());
            }
            compare_handle(&mut dest, old)?;
            Some(dest)
        } else { None };
        if !same_entry(&tmp.0, &tmp.1) { return Err(changed()); }
        if let Some(dest) = destination.as_mut() {
            if !same_entry(&path, dest) { return Err(changed()); }
            fs::rename(&tmp.0, &path).map_err(write_error)?;
        } else {
            crate::takm::place_new(&tmp.0, &path).map_err(write_error)?;
        }
        self.disk_digest = digest;
        self.resolved = Some(path);
        self.saved = Some((display.clone(), bytes));
        Ok(display)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::c3d::{Options, Taken};
    use crate::edit::{DefinitionEdit, EditDocument};

    #[test]
    fn failed_c3d_publication_preserves_last_bytes_and_cleans_stage() {
        let dir = crate::test_support::TempDir::new("c3d_atomic");
        let seed = dir.join("seed.bin");
        let path = dir.join("walk.c3d");
        fs::write(&seed, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
        Source::read(&seed).unwrap().save(&Options::default(), &path, Taken::Refuse).unwrap();
        let before = fs::read(&path).unwrap();
        let mut file = open(&path).unwrap();
        let mut doc = EditDocument::unloaded(path.clone());
        doc.install_prepared(doc.revision(), file.prepare().unwrap().0).unwrap();
        let snap = doc.snapshot();
        let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
        let patch = snap.edit_definition(key, DefinitionEdit::Rename("Test".into()), Default::default()).unwrap();
        doc.apply(&patch, true).unwrap();
        let edited = doc.snapshot();
        let verify = || {
            assert_eq!(fs::read(&path).unwrap(), before);
            assert_eq!(fs::read_dir(&*dir).unwrap().count(), 2);
            assert!(doc.is_dirty());
        };
        for stage in ["write", "replace"] {
            let target = file.window_target(None).unwrap();
            let result = file.publish(Some(&edited), target, |at| {
                if at != stage { return Ok(()); }
                if at == "write" { return Err(write_error(std::io::ErrorKind::StorageFull.into())); }
                err("저장을 취소했어요.")
            });
            assert!(result.is_err());
            verify();
        }
        let held = fs::File::open(&path).unwrap();
        held.lock().unwrap();
        assert!(file.save(Some(&edited)).is_err());
        drop(held);
        verify();
        for item in [path.as_path(), dir.as_path()] {
            let perms = fs::metadata(item).unwrap().permissions();
            let mut restricted = perms.clone();
            restricted.set_readonly(true);
            fs::set_permissions(item, restricted).unwrap();
            let result = file.save(Some(&edited));
            fs::set_permissions(item, perms).unwrap();
            assert!(result.is_err());
            verify();
        }
        #[cfg(unix)]
        {
            let alias = dir.join("link.c3d");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            let mut linked = open(&alias).unwrap();
            assert_eq!(linked.save(Some(&edited)).unwrap(), alias);
            assert!(alias.is_symlink());
            assert_eq!(read(&path).unwrap().trajectories[0].name, "Test");
            linked.save(Some(&snap)).unwrap();
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        let other = dir.join("other.c3d");
        fs::copy(&path, &other).unwrap();
        let plan = file.window_target(Some(&other)).unwrap();
        fs::write(&other, b"external").unwrap();
        assert!(file.publish(Some(&edited), plan, |_| Ok(())).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"external");
        fs::copy(&path, &other).unwrap();
        let plan = file.window_target(Some(&other)).unwrap();
        file.publish(Some(&edited), plan, |_| Ok(())).unwrap();
        assert_eq!(read(&other).unwrap().trajectories[0].name, "Test");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(file.destination().unwrap(), other);
    }
}

fn rename(bytes: &mut Vec<u8>, start: usize, names: &[Option<String>]) -> Result<()> {
    let header = columns::header(&bytes[..start], names, &[])?;
    bytes.splice(..start, header);
    Ok(())
}
