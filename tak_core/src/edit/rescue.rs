//! What an open document needs to be saved in full when its source is renamed, moved, deleted or
//! rewritten. Built from the streams that edit preparation reads anyway. Device samples (and a
//! TAK's provenance hashes) are not in there: `fill` reads them once, after the first edit.
use super::label::CreationStreams;
use super::save::FileVersion;
use super::source::{Source, SAVE_READ_LIMIT};
use super::EditError;
use crate::file_stamp::{self, FileStamp};
use crate::{comments, tak, takm};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

fn error(e: impl std::fmt::Display) -> EditError { EditError::Other(e.to_string()) }
/// Device samples kept in memory. A larger recording can still be saved from its file.
const MAX_SAMPLES: u64 = 256 * 1024 * 1024;

pub(super) struct Filled {
    /// The deferred ranges of Channels.dat, in order.
    pub samples: Vec<Vec<u8>>,
    /// TAK only: SHA-256 of the whole file and of each camera stream.
    pub source_sha: Option<String>,
    pub dropped: Vec<(String, usize, u64, String)>,
}

pub struct Rescue {
    /// Nodes.dat and Channels.dat bytes are in `creation`.
    pub(super) source: Source,
    pub(super) creation: Arc<CreationStreams>,
    pub(super) tail: Vec<u8>,
    pub(super) name: String,
    pub(super) filled: OnceLock<Filled>,
    version: FileVersion,
    stamp: FileStamp,
    filling: AtomicBool,
    reading: Mutex<()>,
}

impl std::fmt::Debug for Rescue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Rescue({})", self.name) }
}

/// Where a Save As can take the other records from.
#[derive(Debug, PartialEq)]
pub enum SourceState {
    /// The opened file, untouched.
    Same,
    /// The opened file under another name in its folder.
    Moved(PathBuf, FileVersion),
    /// Same recording; only Progress or Comments are newer in the file.
    NewerProperties(FileVersion),
    /// Gone, or other content under the name.
    Gone,
    Changed,
}

fn stamp_of(path: &Path) -> Result<FileStamp, EditError> { file_stamp::at(path).map_err(error) }

impl Rescue {
    /// Layout 1 save reads below the limit already include device samples.
    /// Verify them with the stored seal before keeping them for a later Save As.
    /// Return the marker buffers to the selective form used by edit preparation.
    pub(super) fn validated_samples(source: &mut Source) -> Result<Option<Filled>, EditError> {
        if source.archive_digest.is_some() || source.len > SAVE_READ_LIMIT { return Ok(None); }
        source.verify_resident()?;
        let mut samples = Vec::new();
        for stream in &mut source.streams {
            for &(start, end) in &stream.deferred {
                let range = &mut stream.bytes[start as usize..end as usize];
                samples.push(range.to_vec());
                range.fill(0);
            }
        }
        Ok((!samples.is_empty()).then_some(Filled { samples, source_sha: None, dropped: Vec::new() }))
    }

    pub(super) fn with_samples(self, samples: Option<Filled>) -> Self {
        if let Some(samples) = samples { let _ = self.filled.set(samples); }
        self
    }

    /// `source` still holds every stream; its marker streams move into the shared creation bytes.
    pub(super) fn new(path: &Path, mut source: Source, version: FileVersion) -> Result<Self, EditError> {
        let stamp = stamp_of(path)?;
        let tail = source.comment_bytes(path, None)?;
        let mut take = |name| source.streams.iter_mut().find(|s| s.name == name)
            .map(|s| std::mem::take(&mut s.bytes)).ok_or(EditError::UnsupportedLayout);
        let creation = Arc::new(CreationStreams::from_streams(take("Nodes.dat")?, take("Channels.dat")?));
        source.v2_tail = None;
        Ok(Self {
            source, creation, tail, version, stamp,
            name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            filled: OnceLock::new(), filling: AtomicBool::new(false), reading: Mutex::new(()),
        })
    }

    /// After this program saved the file itself.
    pub fn read(path: &Path, version: &FileVersion) -> Result<Self, EditError> {
        let source = Source::read(path)?;
        if FileVersion::from_edit_source(version.path().to_path_buf(), &source)? != *version {
            return Err(EditError::FileChangedOnDisk);
        }
        Self::new(path, source, version.clone())
    }

    /// Worker only. A clean Ctrl+S still drains earlier Comments and verifies
    /// the recording, including samples excluded from a layout 1 edit version.
    pub fn read_checked(path: &Path, version: &FileVersion) -> Result<(Self, comments::Parsed), EditError> {
        let changed = || EditError::FileChangedOnDisk;
        if !takm::is_takm_path(path) || !version.exists()
            || takm::canonical_target(path).ok().as_deref() != Some(version.path()) {
            return Err(changed());
        }
        comments::drain_shared_writers(&[version.path()]).map_err(error)?;
        let _lock = takm::lock_path(version.path()).map_err(error)?;
        let mut source = Source::read_for_save(version.path()).map_err(super::save::source_error)?;
        if FileVersion::from_edit_source(version.path().to_owned(), &source)? != *version {
            return Err(changed());
        }
        let samples = Self::validated_samples(&mut source)?;
        let mut recovery = Self::new(version.path(), source, version.clone()).map_err(|_| changed())?.with_samples(samples);
        let parsed = recovery.refresh_locked(path)?;
        Ok((recovery, parsed))
    }

    /// After publication another writer can append a Comment or replace the file
    /// entirely. Only adopt a journal from the recording that was just saved.
    pub fn refresh_after_save(&mut self) -> Result<comments::Parsed, EditError> {
        let path = self.version.path().to_owned();
        let _lock = takm::lock_path(&path).map_err(error)?;
        self.refresh_locked(&path)
    }

    /// Physical length for Comment labels, independent of journal appends.
    pub fn fixed_len(&self) -> u64 {
        if self.source.archive_digest.is_some() {
            self.source.tail_start - takm::v2_write::comment_header(0)
        } else if self.source.seal.is_some() {
            self.source.tail_start - takm::SEAL_LEN
        } else {
            self.source.len
        }
    }

    fn refresh_locked(&mut self, listed: &Path) -> Result<comments::Parsed, EditError> {
        let changed = || EditError::FileChangedOnDisk;
        let path = self.version.path();
        let file = File::open(path).map_err(|_| changed())?;
        let stamp = file_stamp::of(&file.metadata().map_err(|_| changed())?);
        let expected = self.source.archive_digest.or(self.source.seal).ok_or_else(changed)?;
        let (fixed, seal) = takm::verify_open_seal(&file).map_err(|_| changed())?;
        if seal != expected || fixed != self.fixed_len() { return Err(changed()); }
        let (tail, parsed) = if self.source.archive_digest.is_some() {
            super::save::journal_start(stamp.0, fixed)?;
            let archive = takm::v2::Archive::open(&file, stamp.0).map_err(|_| changed())?;
            if archive.fixed_identity().ok() != Some((fixed, seal)) { return Err(changed()); }
            let journal = archive.journal().map_err(|_| changed())?;
            let parsed = takm::parse_journal_comments(&journal).0;
            (journal.bytes, parsed)
        } else {
            let len = stamp.0.checked_sub(self.source.tail_start).ok_or_else(changed)?;
            let mut tail = Vec::new();
            let len = usize::try_from(len).map_err(error)?;
            tail.try_reserve_exact(len).map_err(error)?;
            tail.resize(len, 0);
            tak::fast_read::read_exact_at(&file, &mut tail, self.source.tail_start).map_err(|_| changed())?;
            let parsed = comments::parse(&String::from_utf8_lossy(&tail));
            (tail, parsed)
        };
        // A rename during a long hash leaves the original handle readable.
        let current = File::open(listed).map_err(|_| changed())?;
        if crate::take_paths::live_address(listed).ok().as_deref() != Some(path)
            || file_stamp::number(&file).map_err(error)? != file_stamp::number(&current).map_err(error)?
            || file_stamp::of(&current.metadata().map_err(error)?) != stamp {
            return Err(changed());
        }
        self.stamp = stamp;
        self.tail = tail;
        Ok(parsed)
    }

    pub fn creation(&self) -> &Arc<CreationStreams> { &self.creation }
    pub fn version(&self) -> &FileVersion { &self.version }

    /// Reassemble the immutable input for marker serialization. The caller
    /// takes the Comment journal from the verified open archive separately.
    pub(super) fn archive_body(&self) -> Result<Source, EditError> {
        let mut body = self.source.clone();
        for (name, bytes) in [("Nodes.dat", self.creation.nodes()), ("Channels.dat", self.creation.channels())] {
            let stream = body.streams.iter_mut().find(|s| s.name == name).ok_or(EditError::UnsupportedLayout)?;
            if !stream.bytes.is_empty() || stream.map.len != bytes.len() as u64 {
                return Err(EditError::UnsupportedLayout);
            }
            stream.bytes.extend_from_slice(bytes);
        }
        Ok(body)
    }

    fn is_tak(&self) -> bool { self.source.table.is_none() }
    pub fn sample_bytes(&self) -> u64 {
        self.source.streams.iter().flat_map(|s| &s.deferred).map(|(a, b)| b - a).sum()
    }
    fn needs_fill(&self) -> bool { self.is_tak() || self.sample_bytes() > 0 }

    /// Why a complete file cannot be written from memory.
    pub fn missing(&self) -> Option<&'static str> {
        if !self.needs_fill() || self.filled.get().is_some() { return None; }
        Some(if self.sample_bytes() > 0 { "EMG·힘판의 측정값" } else { "원본 파일 전체의 확인값" })
    }

    /// True once per document, for the caller that starts `fill` on a worker.
    pub fn start_fill(&self) -> bool {
        self.missing().is_some() && self.sample_bytes() <= MAX_SAMPLES && !self.filling.swap(true, Ordering::AcqRel)
    }

    /// Hold while the opened file is replaced: Windows refuses that while it is being read.
    pub fn pause_fill(&self) -> MutexGuard<'_, ()> {
        self.reading.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// Worker only. Reads the opened file once more; keeps nothing when the file is no longer it.
    pub fn fill(&self) -> Result<(), EditError> {
        let _reading = self.pause_fill();
        let result = self.read_samples();
        match result {
            Ok(filled) => { let _ = self.filled.set(filled); Ok(()) }
            Err(e) => { self.filling.store(false, Ordering::Release); Err(e) }
        }
    }

    fn read_samples(&self) -> Result<Filled, EditError> {
        let path = self.version.path();
        // A TAKM only grows by Comments. Its version holds the seal, not size and time.
        let check = || -> Result<(), EditError> {
            let same = if self.is_tak() { stamp_of(path)? == self.stamp } else { FileVersion::capture(path)? == self.version };
            if same { Ok(()) } else { Err(EditError::FileChangedOnDisk) }
        };
        check()?;
        let file = File::open(path).map_err(error)?;
        let read = |at: u64, len: usize| -> Result<Vec<u8>, EditError> {
            let mut bytes = vec![0; len];
            tak::fast_read::read_exact_at(&file, &mut bytes, at).map_err(error)?;
            Ok(bytes)
        };
        let mut samples = Vec::new();
        for s in &self.source.streams {
            for &(a, b) in &s.deferred {
                let mut bytes = Vec::with_capacity((b - a) as usize);
                for (at, n) in s.map.pieces(a, b) { bytes.extend(read(at, n)?); }
                samples.push(bytes);
            }
        }
        let (mut source_sha, mut dropped) = (None, Vec::new());
        if self.is_tak() {
            const CHUNK: u64 = 1024 * 1024;
            for s in self.source.streams.iter().filter(|s| s.name == takm::CAMERA_STREAM) {
                let mut hash = Sha256::new();
                for (at, n) in s.map.pieces(0, s.map.len) {
                    let mut done = 0;
                    while done < n as u64 {
                        let len = (n as u64 - done).min(CHUNK);
                        hash.update(read(at + done, len as usize)?);
                        done += len;
                    }
                }
                dropped.push((s.name.clone(), s.index, s.map.len, format!("{:x}", hash.finalize())));
            }
            let mut hash = Sha256::new();
            let mut at = 0;
            while at < self.source.len {
                let len = (self.source.len - at).min(CHUNK);
                hash.update(read(at, len as usize)?);
                at += len;
            }
            source_sha = Some(format!("{:x}", hash.finalize()));
        }
        check()?;
        Ok(Filled { samples, source_sha, dropped })
    }

    /// Worker only: what happened to the opened file. `stamp` is its size and time as last known.
    pub fn source_state(&self, stamp: Option<FileStamp>) -> Result<SourceState, EditError> {
        let path = self.version.path();
        let current = FileVersion::capture(path);
        if current.as_ref().is_ok_and(|v| *v == self.version) { return Ok(SourceState::Same); }
        if !path.exists() {
            return Ok(self.find_moved(stamp.unwrap_or(self.stamp)).map_or(SourceState::Gone, |(p, v)| SourceState::Moved(p, v)));
        }
        let (Ok(version), Ok(source)) = (current, Source::read(path)) else { return Ok(SourceState::Changed) };
        let same = self.same_recording(&source, path) && FileVersion::capture(path).ok().as_ref() == Some(&version);
        Ok(if same { SourceState::NewerProperties(version) } else { SourceState::Changed })
    }

    /// A rename keeps size and time, so only such files of the folder are opened and compared.
    fn find_moved(&self, stamp: FileStamp) -> Option<(PathBuf, FileVersion)> {
        let folder = self.version.path().parent()?;
        std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).find_map(|path| {
            if tak::is_take_path(&path) != self.is_tak() || takm::is_takm_path(&path) == self.is_tak() { return None; }
            if stamp_of(&path).ok()? != stamp { return None; }
            let version = FileVersion::capture(&path).ok()?;
            // The older layout's version leaves out device samples. Its seal covers them.
            if self.source.seal.is_some() && self.sample_bytes() > 0 && takm::verify_fixed(&path).is_err() { return None; }
            version.same_content(&self.version).then(|| (version.path().to_path_buf(), version))
        })
    }

    /// Every record equal except the saved Progress. Unread samples count as different.
    fn same_recording(&self, now: &Source, path: &Path) -> bool {
        if now.table.is_some() != self.source.table.is_some() || now.streams.len() != self.source.streams.len() { return false; }
        let samples_equal = || -> Option<bool> {
            let filled = self.filled.get()?;
            let file = File::open(path).ok()?;
            let mut kept = filled.samples.iter();
            for s in &now.streams {
                for &(a, b) in &s.deferred {
                    let mut old = kept.next()?.as_slice();
                    if old.len() as u64 != b - a { return Some(false); }
                    for (at, n) in s.map.pieces(a, b) {
                        let mut bytes = vec![0; n];
                        tak::fast_read::read_exact_at(&file, &mut bytes, at).ok()?;
                        if bytes != old[..n] { return Some(false); }
                        old = &old[n..];
                    }
                }
            }
            Some(kept.next().is_none())
        };
        now.streams.iter().zip(&self.source.streams).all(|(a, b)| {
            let old = match b.name.as_str() {
                "Nodes.dat" => self.creation.nodes(),
                "Channels.dat" => self.creation.channels(),
                _ => &b.bytes,
            };
            (&a.name, a.index, &a.deferred) == (&b.name, b.index, &b.deferred)
                && if a.name == "MetaData.dat" { progress_only(old, &a.bytes) } else { a.map.len == b.map.len && a.bytes == old }
        }) && (self.sample_bytes() == 0 || samples_equal() == Some(true))
    }

    /// `tail` with what `list` (the Comments as shown) adds, edits or deletes in it.
    pub(super) fn comment_tail(&self, mut tail: Vec<u8>, list: &[comments::Comment], time: &str) -> Vec<u8> {
        use comments::Kind::{Add, Delete, Edit};
        if tail.is_empty() { tail = comments::header_line().into_bytes(); }
        let parsed = comments::parse(&String::from_utf8_lossy(&tail));
        let old = parsed.comments();
        if old.list() == list { return tail; }
        if !tail.ends_with(b"\n") { tail.extend_from_slice(b"\r\n"); }
        let label = comments::file_label(self.version.path(), self.fixed_len());
        let mut put = |kind, c: &comments::Comment| tail.extend_from_slice(
            comments::encode(&comments::Event::of(kind, c, time.into(), label.clone())).as_bytes());
        if list.iter().any(|c| old.id_is_ambiguous(c.id)) || old.list().iter().any(|c| old.id_is_ambiguous(c.id)) {
            // Legacy files can repeat a number. Rewrite the shown list instead of guessing.
            for c in old.list() { put(Delete, c); }
            for c in list { put(Add, c); }
            return tail;
        }
        for c in old.list().iter().filter(|c| !list.iter().any(|n| n.id == c.id)) { put(Delete, c); }
        for c in list {
            match old.get(c.id) {
                None => put(Add, c),
                Some(before) if before != c => put(Edit, c),
                Some(_) => {}
            }
        }
        tail
    }
}

fn progress_only(old: &[u8], new: &[u8]) -> bool {
    if old == new { return true; }
    let value = |meta: &[u8]| tak::metadata::parse_properties(meta).ok().map(|all| all.into_iter()
        .find(|(name, _)| name == "Progress").and_then(|(_, value)| tak::progress::number(&value)));
    let (Some(before), Some(after)) = (value(old), value(new)) else { return false };
    tak::metadata::patch_progress(old, before, after).is_ok_and(|patched| patched == new)
        || tak::metadata::patch_progress(new, after, before).is_ok_and(|patched| patched == old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::save::{save_progress, Records, SaveRequest, TakmSave};
    use crate::edit::{DocumentSnapshot, EditDocument, PreparedInput};
    use crate::test_support::TempDir;

    struct Open { dir: TempDir, path: PathBuf, doc: EditDocument, rescue: Rescue }

    /// Every file kind the viewer edits: a TAK, and a `.takm` in the older and the present layout.
    fn opened(kind: &str) -> Open {
        let dir = TempDir::new(&format!("rescue_{kind}"));
        let tak = dir.join("one.tak");
        std::fs::write(&tak, crate::sample_tak::sample_tak_with_devices()).unwrap();
        let path = match kind {
            "tak" => tak,
            "v1" => {
                let out = dir.join("v1.takm");
                takm::write(&mut File::create(&out).unwrap(), &std::fs::read(&tak).unwrap(), "one.tak", "").unwrap();
                out
            }
            _ => {
                let doc = document(&tak).0;
                let out = dir.join("v2.takm");
                save(&doc.snapshot(), &tak, &out, &FileVersion::capture(&tak).unwrap(), &Records::File(&[])).unwrap();
                out
            }
        };
        let (doc, rescue) = document(&path);
        let mut open = Open { dir, path, doc, rescue };
        open.edit(0.5);
        open
    }

    fn document(path: &Path) -> (EditDocument, Rescue) {
        let (input, _, rescue, _) = PreparedInput::read_local_edit_with_check(path, takm::canonical_target(path).unwrap(), false).unwrap();
        let mut doc = EditDocument::unloaded(path.to_path_buf());
        doc.install_prepared(doc.revision(), input).unwrap();
        (doc, rescue)
    }

    impl Open {
        fn edit(&mut self, add: f32) {
            crate::edit::shift_first_sample(&mut self.doc, add);
        }
    }

    fn save(doc: &DocumentSnapshot, source: &Path, out: &Path, expected: &FileVersion, records: &Records<'_>) -> Result<FileVersion, EditError> {
        TakmSave.save_cancellable(SaveRequest {
            snapshot: doc.clone(), source: source.into(), destination: out.into(),
            expected_source: expected.clone(), expected_destination: FileVersion::capture(out).unwrap(),
        }, records, &AtomicBool::new(false)).map(|done| done.version)
    }

    /// All records of a saved file: stream bytes, then where the recording came from.
    fn records(path: &Path) -> (Vec<(String, Vec<u8>)>, serde_json::Value) {
        let source = Source::read(path).unwrap();
        let table = source.table.unwrap();
        (source.streams.into_iter().map(|s| (s.name, s.bytes)).collect(),
            serde_json::json!([table["source"], table["dropped"]]))
    }

    #[test]
    fn a_file_from_memory_holds_every_record_of_a_file_saved_from_its_source() {
        for kind in ["tak", "v1", "v2"] {
            let open = opened(kind);
            let normal = open.dir.join("normal.takm");
            save(&open.doc.snapshot(), &open.path, &normal, open.rescue.version(), &Records::File(&[])).unwrap();
            let memory = open.dir.join("memory.takm");
            assert_eq!(open.rescue.missing().is_some(), kind != "v2", "{kind}");
            if kind != "v2" {
                let refused = save(&open.doc.snapshot(), &open.path, &memory, open.rescue.version(), &Records::Memory(&open.rescue, &[])).unwrap_err();
                assert!(refused.to_string().contains("EMG·힘판"), "{refused}");
                assert!(!memory.exists());
                assert!(open.rescue.start_fill() && !open.rescue.start_fill());
                open.rescue.fill().unwrap();
            }
            std::fs::remove_file(&open.path).unwrap();
            assert_eq!(open.rescue.source_state(None).unwrap(), SourceState::Gone);
            save(&open.doc.snapshot(), &open.path, &memory, open.rescue.version(), &Records::Memory(&open.rescue, &[])).unwrap();
            assert_eq!(records(&memory), records(&normal), "{kind}");
            takm::verify_fixed(&memory).unwrap();
        }
    }

    #[test]
    fn a_renamed_source_is_found_and_other_files_are_not_taken_for_it() {
        for kind in ["tak", "v1", "v2"] {
            let open = opened(kind);
            let before = open.rescue.source_state(None).unwrap();
            assert_eq!(before, SourceState::Same);
            let other = open.path.with_file_name("other").with_extension(open.path.extension().unwrap());
            // Same size and time, other content.
            let time = std::fs::metadata(&open.path).unwrap().modified().unwrap();
            let mut bytes = std::fs::read(&open.path).unwrap();
            let at = bytes.len() / 2;
            bytes[at] ^= 1;
            std::fs::write(&other, bytes).unwrap();
            std::fs::OpenOptions::new().write(true).open(&other).unwrap().set_modified(time).unwrap();
            let gone = open.dir.join("gone");
            std::fs::rename(&open.path, &gone).unwrap();
            if kind != "tak" { assert_eq!(open.rescue.source_state(None).unwrap(), SourceState::Gone, "{kind}"); }
            std::fs::remove_file(&other).unwrap();
            let new = open.path.with_file_name("renamed").with_extension(open.path.extension().unwrap());
            std::fs::rename(&gone, &new).unwrap();
            let SourceState::Moved(path, version) = open.rescue.source_state(None).unwrap() else { panic!("{kind}") };
            assert_eq!(path, takm::canonical_target(&new).unwrap());
            save(&open.doc.snapshot(), &path, &open.dir.join("saved.takm"), &version, &Records::File(&[])).unwrap();
            assert_eq!(open.rescue.source_state(None).unwrap(), SourceState::Moved(path, version));
        }
    }

    #[test]
    fn a_rewritten_source_is_never_used_or_replaced() {
        for kind in ["tak", "v1", "v2"] {
            let mut open = opened(kind);
            let _ = open.rescue.fill();
            // Another program saved other marker data under the same name.
            let (other, _) = document(&open.path);
            let version = open.rescue.version().clone();
            let theirs = if kind == "tak" {
                let mut bytes = std::fs::read(&open.path).unwrap();
                let n = bytes.windows(4).position(|w| w == 1.0f32.to_le_bytes()).unwrap_or(bytes.len() - 1);
                bytes[n] ^= 1;
                std::fs::write(&open.path, &bytes).unwrap();
                bytes
            } else {
                let mut second = Open { dir: TempDir::new("rescue_other"), path: open.path.clone(), doc: other, rescue: document(&open.path).1 };
                second.edit(9.0);
                save(&second.doc.snapshot(), &open.path, &open.path, &version, &Records::File(&[])).unwrap();
                std::fs::read(&open.path).unwrap()
            };
            assert_eq!(open.rescue.source_state(None).unwrap(), SourceState::Changed, "{kind}");
            for records in [Records::File(&[]), Records::Memory(&open.rescue, &[])] {
                assert_eq!(save(&open.doc.snapshot(), &open.path, &if kind == "tak" { open.dir.join("x.takm") } else { open.path.clone() }, &version,
                    &if kind == "tak" { Records::File(&[]) } else { records }).unwrap_err(), EditError::FileChangedOnDisk, "{kind}");
            }
            let out = open.dir.join("mine.takm");
            save(&open.doc.snapshot(), &open.path, &out, &version, &Records::Memory(&open.rescue, &[])).unwrap();
            let (saved, _) = PreparedInput::read_from_path(&out).unwrap();
            let mut doc = EditDocument::unloaded(out.clone());
            doc.install_prepared(doc.revision(), saved).unwrap();
            let (mine, now) = (open.doc.snapshot(), doc.snapshot());
            for uid in mine.track_order() { assert_eq!(mine.track(uid).unwrap().samples, now.track(uid).unwrap().samples); }
            assert_eq!(std::fs::read(&open.path).unwrap(), theirs, "{kind}: their file stays");
            open.edit(0.1);
        }
    }

    #[test]
    fn only_progress_changed_keeps_the_file_as_the_source() {
        for kind in ["v1", "v2"] {
            let open = opened(kind);
            save_progress(&open.path, None, Some(4), None, None).unwrap();
            if kind == "v1" {
                assert_eq!(open.rescue.source_state(None).unwrap(), SourceState::Changed, "unread samples cannot be compared");
                continue;
            }
            let SourceState::NewerProperties(version) = open.rescue.source_state(None).unwrap() else { panic!("{kind}") };
            let out = open.dir.join("mine.takm");
            save(&open.doc.snapshot(), &open.path, &out, &version, &Records::File(&[])).unwrap();
            let file = File::open(&out).unwrap();
            assert_eq!(tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0, Some(4));
        }
    }

    #[test]
    fn comments_from_memory_are_the_shown_list() {
        let open = opened("v2");
        let c = |id, text: &str| comments::Comment { id, markers: vec!["M".into()], start: 1, end: 2, comment_type: String::new(), type_meaning: None, text: text.into() };
        let event = |kind, c: &comments::Comment| comments::Event::of(kind, c, "2026-01-01T00:00:00+00:00".into(), "x".into());
        let mut open = open;
        open.rescue.tail = [comments::header_line(), comments::encode(&event(comments::Kind::Add, &c(1, "one"))), comments::encode(&event(comments::Kind::Add, &c(2, "two")))].concat().into_bytes();
        let action = "@AR1,action,0000019abc1234560123456789abcdef0123456789abcdef,0,5000,end,zstd,3,45ced8db35428120508657ee4f080dbf14bba0f42d0ea27505e56f2bdab22534,KLUv/SADGQAAe30K,,\r\n";
        open.rescue.tail.extend_from_slice(action.as_bytes());
        std::fs::remove_file(&open.path).unwrap();
        let list = [c(1, "changed"), c(3, "new")];
        let out = open.dir.join("mine.takm");
        save(&open.doc.snapshot(), &open.path, &out, open.rescue.version(), &Records::Memory(&open.rescue, &list)).unwrap();
        let saved = takm::read_comments(&out).unwrap();
        assert_eq!(saved.comments().list(), list);
        assert_eq!(saved.skipped, 0);
        assert!(takm::read_tail_text(&out).unwrap().contains(action));
        assert_eq!(saved.events.len(), 5, "the history before stays");
        assert!(saved.events[..2].iter().all(|e| e.file_a == "x"));
        let label = comments::file_label(&open.path, open.rescue.fixed_len());
        assert!(saved.events[2..].iter().all(|e| e.file_a == label));
        assert_eq!(open.rescue.comment_tail(open.rescue.tail.clone(), &[c(1, "one"), c(2, "two")], "t"), open.rescue.tail, "no change, no line");
    }
}
