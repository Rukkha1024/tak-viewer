//! Update an ordinary layout 1 or layout 2 `.takm` to the compact form.
use super::*;
use crate::file_stamp::{self, FileStamp};
use crate::tak::fast_read::read_exact_at;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static UPDATE_SEQUENCE: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
thread_local! { static UPDATE_FAILURE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
fn injected(stage: u8) -> bool { UPDATE_FAILURE.get() == stage }

/// Why `update_form` left the file unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateRefusal {
    Server,
    NotTakm,
    InputFolder,
    Missing,
    ReadOnly,
    FolderReadOnly,
    TwoNames,
    Changed,
    C3d,
    ZeroMarker,
    Opaque,
    Cancelled,
    DiskFull,
    InUse,
    Damaged(String),
    Other(String),
}

impl std::fmt::Display for UpdateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Server => f.write_str("서버에 있는 파일은 이 컴퓨터에서 바꿀 수 없어요. 이 컴퓨터로 복사한 파일에서 해 주세요."),
            Self::NotTakm => f.write_str("TAKM 파일만 새 형식으로 바꿀 수 있어요."),
            Self::InputFolder => f.write_str("원본 폴더(input)의 파일은 바꾸지 않아요. 다른 폴더에 복사해서 바꿔 주세요."),
            Self::Missing => f.write_str("파일이 없어요. 위치를 확인해 주세요."),
            Self::ReadOnly => f.write_str("읽기 전용 파일이에요."),
            Self::FolderReadOnly => f.write_str("이 폴더에는 쓸 수 없어요. 폴더의 쓰기 권한을 확인해 주세요."),
            Self::TwoNames => f.write_str("같은 파일이 여러 이름으로 연결돼 있어요. 다른 이름의 파일을 지운 뒤 다시 해 주세요."),
            Self::Changed => f.write_str("그사이 파일이 바뀌었어요. 다시 해 주세요."),
            Self::C3d => f.write_str("C3D를 담은 TAKM은 새 형식으로 바꿀 수 없어요."),
            Self::ZeroMarker => f.write_str("마커 고유번호가 0인 마커가 있어 새 형식으로 바꿀 수 없어요."),
            Self::Opaque => f.write_str("이 파일은 새 형식으로 나눌 수 없어요."),
            Self::Cancelled => f.write_str("취소했어요."),
            Self::DiskFull => f.write_str("디스크에 남은 공간이 없어요. 파일은 그대로예요."),
            Self::InUse => f.write_str("다른 프로그램이 이 파일을 쓰고 있어요. 그 프로그램을 닫고 다시 해 주세요."),
            Self::Damaged(why) => write!(f, "파일이 손상돼서 건드리지 않았어요. ({why})"),
            Self::Other(why) => write!(f, "파일은 그대로예요. ({why})"),
        }
    }
}

/// What `update_form` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    Updated { before: u64, after: u64 },
    AlreadyCurrent,
    WouldGrow { before: u64, after: u64 },
    Refused(UpdateRefusal),
}

fn refused(reason: UpdateRefusal) -> UpdateOutcome { UpdateOutcome::Refused(reason) }

fn io_reason(e: &io::Error) -> UpdateRefusal {
    use io::ErrorKind::*;
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) { return UpdateRefusal::InUse; }
    match e.kind() {
        NotFound => UpdateRefusal::Missing,
        PermissionDenied | ReadOnlyFilesystem => UpdateRefusal::ReadOnly,
        StorageFull | QuotaExceeded | FileTooLarge => UpdateRefusal::DiskFull,
        _ => UpdateRefusal::Other(e.to_string()),
    }
}

fn damaged(e: impl std::fmt::Display) -> UpdateRefusal { UpdateRefusal::Damaged(e.to_string()) }

fn checked_target(path: &Path) -> std::result::Result<PathBuf, UpdateRefusal> {
    let text = path.to_string_lossy();
    if text.contains("://") || text.starts_with("ssh:") || path.components().next().is_some_and(|c| c.as_os_str() == "@ssh") {
        return Err(UpdateRefusal::Server);
    }
    if !is_takm_path(path) { return Err(UpdateRefusal::NotTakm); }
    let target = crate::take_paths::live_address(path).map_err(|e| io_reason(&e))?;
    if !is_takm_path(&target) { return Err(UpdateRefusal::NotTakm); }
    if in_input(path) || in_input(&target) { return Err(UpdateRefusal::InputFolder); }
    Ok(target)
}

fn open_single(target: &Path) -> std::result::Result<File, UpdateRefusal> {
    let file = OpenOptions::new().read(true).write(true).open(target).map_err(|e| io_reason(&e))?;
    if file.metadata().map_err(|e| io_reason(&e))?.permissions().readonly() { return Err(UpdateRefusal::ReadOnly); }
    if file_stamp::link_count(&file).map_err(|e| io_reason(&e))? != 1 { return Err(UpdateRefusal::TwoNames); }
    Ok(file)
}

fn next_temp(target: &Path, suffix: &str) -> io::Result<(PathBuf, File)> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    loop {
        let id = UPDATE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = target.with_file_name(format!(".{name}.{}.{id}{suffix}", std::process::id()));
        match OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); }
}

fn backup_target(target: &Path) -> io::Result<Cleanup> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    for _ in 0..1000 {
        let id = UPDATE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = target.with_file_name(format!(".{name}.{}.{id}.backup", std::process::id()));
        match std::fs::hard_link(target, &path) {
            Ok(()) => return Ok(Cleanup(path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                let mut source = File::open(target)?;
                match OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(mut copy) => {
                        let guard = Cleanup(path);
                        std::io::copy(&mut source, &mut copy).and_then(|_| copy.sync_all())?;
                        drop(copy);
                        return Ok(guard);
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Err(io::Error::other("could not create backup"))
}

fn read_old_tail(source: &File, tail_start: u64, len: u64) -> std::result::Result<Vec<u8>, UpdateRefusal> {
    let size = usize::try_from(len.checked_sub(tail_start).ok_or_else(|| damaged("TAKM tail is shorter than its fixed part"))?)
        .map_err(|_| damaged("TAKM tail is too large"))?;
    let mut bytes = vec![0u8; size];
    read_exact_at(source, &mut bytes, tail_start).map_err(damaged)?;
    Ok(bytes)
}

struct SourceForm {
    fixed: Vec<u8>,
    /// Physical tail to store in the compact archive.
    tail: Vec<u8>,
    /// Logical journal bytes to compare after reading the new file back.
    journal: Vec<u8>,
}

enum Ordinary {
    Current,
    Source(SourceForm),
}

fn read_ordinary(source: &File, len: u64) -> std::result::Result<Ordinary, UpdateRefusal> {
    if v2::is_archive(source, len).map_err(damaged)? {
        let archive = v2::Archive::open(source, len).map_err(damaged)?;
        if v2::is_compact_catalog(archive.catalog_bytes()) {
            archive.verify_append_body().map_err(damaged)?;
            archive.journal().map_err(damaged)?;
            return Ok(Ordinary::Current);
        }
        if archive.motion_info().map_err(damaged)?.is_some() { return Err(UpdateRefusal::C3d); }
        if v2::is_opaque(archive.catalog_bytes()).map_err(damaged)? { return Err(UpdateRefusal::Opaque); }
        let fixed = archive.restore().map_err(damaged)?;
        let (journal, raw_tail) = archive.read_journal_raw(|_| {}).map_err(damaged)?;
        return Ok(Ordinary::Source(SourceForm {
            fixed,
            tail: raw_tail,
            journal: journal.bytes,
        }));
    }
    let (fixed_len, _) = verify_open_seal(source).map_err(damaged)?;
    let fixed_size = usize::try_from(fixed_len.checked_add(SEAL_LEN).ok_or_else(|| damaged("TAKM fixed length overflow"))?)
        .map_err(|_| damaged("TAKM fixed length too large"))?;
    let mut fixed = vec![0u8; fixed_size];
    read_exact_at(source, &mut fixed, 0).map_err(damaged)?;
    let raw_tail = read_old_tail(source, fixed_len + SEAL_LEN, len)?;
    let tail = v2_write::compact_tail(&raw_tail).map_err(damaged)?;
    Ok(Ordinary::Source(SourceForm { fixed, tail, journal: raw_tail }))
}

fn validate_written(tmp: &Path, fixed: &[u8], tail: &[u8], journal_bytes: &[u8]) -> std::result::Result<(), UpdateRefusal> {
    let tmp_file = File::open(tmp).map_err(|e| io_reason(&e))?;
    let tmp_len = tmp_file.metadata().map_err(|e| io_reason(&e))?.len();
    let archive = v2::Archive::open(&tmp_file, tmp_len).map_err(damaged)?;
    let got_fixed = archive.restore().map_err(damaged)?;
    let (got_journal, got_tail) = archive.read_journal_raw(|_| {}).map_err(damaged)?;
    if got_fixed != fixed || got_journal.bytes != journal_bytes || got_tail != tail {
        return Err(UpdateRefusal::Other("새로 쓴 파일이 원래 내용과 달라요.".into()));
    }
    validate_v2_write(&tmp_file, tmp_len, fixed, journal_bytes).map_err(damaged)?;
    validate_compact_conversion(&tmp_file, tmp_len, fixed).map_err(damaged)?;
    Ok(())
}

/// Update an ordinary layout 1 or layout 2 `.takm` to `hybrid-compact-fp-v1`.
/// `expected` is the stamp the caller saw; a different stamp refuses as changed.
/// `dry_run` writes nothing and returns the exact sizes.
pub fn update_form(
    path: &Path,
    dry_run: bool,
    cancelled: &AtomicBool,
    expected: Option<FileStamp>,
) -> UpdateOutcome {
    if cancelled.load(Ordering::Acquire) { return refused(UpdateRefusal::Cancelled); }
    let target = match checked_target(path) { Ok(target) => target, Err(reason) => return refused(reason) };
    if let Err(e) = comments::drain_shared_writers(&[&target]) { return refused(UpdateRefusal::Other(e.to_string())); }
    let _lock = match lock_path(&target) { Ok(lock) => lock, Err(e) => return refused(io_reason(&e)) };
    let source = match open_single(&target) { Ok(file) => file, Err(reason) => return refused(reason) };
    let number = match file_stamp::number(&source) { Ok(number) => number, Err(e) => return refused(io_reason(&e)) };
    let meta = match source.metadata() { Ok(meta) => meta, Err(e) => return refused(io_reason(&e)) };
    let before = file_stamp::of(&meta);
    if expected.is_some_and(|want| want != before) { return refused(UpdateRefusal::Changed); }
    let form = match read_ordinary(&source, before.0) {
        Ok(Ordinary::Current) => return UpdateOutcome::AlreadyCurrent,
        Ok(Ordinary::Source(form)) => form,
        Err(reason) => return refused(reason),
    };
    let SourceForm { fixed, tail, journal } = form;
    if cancelled.load(Ordering::Acquire) { return refused(UpdateRefusal::Cancelled); }
    let parts = match v2_write::compact_parts(&fixed) {
        Ok(parts) => parts,
        Err(_) => return refused(UpdateRefusal::Opaque),
    };
    let layout = match parts.layout() {
        Ok(layout) => layout,
        Err(_) => return refused(UpdateRefusal::Opaque),
    };
    if layout.storage_only() { return refused(UpdateRefusal::ZeroMarker); }
    let present = match parts.present() {
        Ok(present) => present,
        Err(_) => return refused(UpdateRefusal::Opaque),
    };
    let doc = compact::Document {
        manifest: parts.manifest,
        presence: parts.presence,
        recovery: parts.recovery,
        channels: parts.channels,
        tail,
        first: present,
        origin: compact::Origin::Imported,
    };
    let encoded = match compact::encode_with(&doc, &compact::Reuse::default()) {
        Ok(encoded) => encoded,
        Err(_) => return refused(UpdateRefusal::Opaque),
    };
    let after = encoded.bytes.len() as u64;
    if after > before.0 { return UpdateOutcome::WouldGrow { before: before.0, after }; }
    if dry_run { return UpdateOutcome::Updated { before: before.0, after }; }
    if cancelled.load(Ordering::Acquire) { return refused(UpdateRefusal::Cancelled); }
    drop(source); // Windows WSL drive cannot replace a file still open here.

    let (tmp, mut file) = match next_temp(&target, ".update") {
        Ok(pair) => pair,
        Err(e) => return refused(match io_reason(&e) {
            UpdateRefusal::ReadOnly => UpdateRefusal::FolderReadOnly,
            other => other,
        }),
    };
    let tmp = Cleanup(tmp);
    if let Err(e) = file.set_permissions(meta.permissions()) { return refused(io_reason(&e)); }
    #[cfg(test)]
    if injected(1) { return refused(UpdateRefusal::DiskFull); }
    #[cfg(test)]
    if injected(2) {
        let _ = file.write_all(&encoded.bytes[..encoded.bytes.len() / 2]);
        return refused(UpdateRefusal::DiskFull);
    }
    if let Err(e) = file.write_all(&encoded.bytes) { return refused(io_reason(&e)); }
    #[cfg(test)]
    if injected(3) { return refused(UpdateRefusal::DiskFull); }
    if let Err(e) = file.sync_all() { return refused(io_reason(&e)); }
    drop(file);
    #[cfg(test)]
    if injected(4) { return refused(UpdateRefusal::DiskFull); }

    if let Err(reason) = validate_written(&tmp.0, &fixed, &doc.tail, &journal) { return refused(reason); }
    if cancelled.load(Ordering::Acquire) { return refused(UpdateRefusal::Cancelled); }

    let now = match open_single(&target) { Ok(file) => file, Err(_) => return refused(UpdateRefusal::Changed) };
    let now_meta = match now.metadata() { Ok(meta) => meta, Err(_) => return refused(UpdateRefusal::Changed) };
    let unchanged = checked_target(path).ok().as_ref() == Some(&target)
        && file_stamp::number(&now).ok() == Some(number)
        && file_stamp::of(&now_meta) == before;
    drop(now);
    if !unchanged { return refused(UpdateRefusal::Changed); }

    let backup = match backup_target(&target) {
        Ok(backup) => backup,
        Err(e) => return refused(match io_reason(&e) {
            UpdateRefusal::ReadOnly => UpdateRefusal::FolderReadOnly,
            other => other,
        }),
    };
    #[cfg(test)]
    if injected(5) { return refused(UpdateRefusal::DiskFull); }
    if cancelled.load(Ordering::Acquire) { return refused(UpdateRefusal::Cancelled); }
    if let Err(e) = std::fs::rename(&tmp.0, &target) {
        return refused(match e.kind() {
            io::ErrorKind::PermissionDenied => UpdateRefusal::InUse,
            _ => io_reason(&e),
        });
    }
    std::mem::forget(tmp);
    #[cfg(unix)]
    let synced = (|| -> io::Result<()> {
        #[cfg(test)]
        if injected(6) { return Err(io::Error::from(io::ErrorKind::StorageFull)); }
        File::open(target.parent().unwrap_or_else(|| Path::new("."))).and_then(|dir| dir.sync_all())
    })();
    #[cfg(not(unix))]
    let synced: io::Result<()> = {
        #[cfg(test)]
        if injected(6) { Err(io::Error::from(io::ErrorKind::StorageFull)) } else { Ok(()) }
        #[cfg(not(test))]
        { Ok(()) }
    };
    if let Err(e) = synced {
        let restored = std::fs::rename(&backup.0, &target);
        if let Err(restore) = restored {
            let old = backup.0.display().to_string();
            std::mem::forget(backup);
            return refused(UpdateRefusal::Other(format!("저장 후 복구 실패: {e}; {restore}; 이전 파일: {old}")));
        }
        return refused(UpdateRefusal::Other(format!("저장 후 폴더를 기록하지 못했어요: {e}")));
    }
    let stamp = file_stamp::at(&target).unwrap_or(before);
    actions::observe(&target, stamp);
    UpdateOutcome::Updated { before: before.0, after }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comments;
    use crate::edit::save::save_progress;
    use crate::takm;
    use crate::takm::actions;
    use crate::test_support::TempDir;
    use sha2::{Digest, Sha256};

    fn cancel() -> AtomicBool { AtomicBool::new(false) }

    fn event(id: u64, text: &str) -> comments::Event {
        comments::Event {
            time: "2026-01-01T00:00:00+00:00".into(), kind: comments::Kind::Add, id,
            markers: vec!["LKNE".into()], start: 1, end: 2, comment_type: "Jitter".into(),
            text: text.into(), shown_a: "1".into(), shown_b: String::new(),
            file_a: "sample.takm|1".into(), file_b: String::new(), shown_c: String::new(),
            file_c: String::new(), operation: None, expected: None,
        }
    }

    fn layout1(tak: &[u8]) -> Vec<u8> {
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, tak, "sample.tak", "test").unwrap();
        legacy
    }

    fn layout2(tak: &[u8]) -> Vec<u8> {
        let legacy = layout1(tak);
        let mut packed = Vec::new();
        crate::takm::write_v2_from_v1(&mut packed, &legacy).unwrap();
        packed
    }

    fn logical(path: &Path) -> (Vec<u8>, Vec<u8>) {
        let file = File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        if v2::is_archive(&file, len).unwrap() {
            let archive = v2::Archive::open(&file, len).unwrap();
            return (archive.restore().unwrap(), archive.journal().unwrap().bytes);
        }
        let (fixed_len, _) = verify_open_seal(&file).unwrap();
        let fixed = usize::try_from(fixed_len + SEAL_LEN).unwrap();
        let mut body = vec![0u8; fixed];
        read_exact_at(&file, &mut body, 0).unwrap();
        let mut tail = vec![0u8; usize::try_from(len - fixed as u64).unwrap()];
        read_exact_at(&file, &mut tail, fixed as u64).unwrap();
        (body, tail)
    }

    fn populated(path: &Path) {
        takm::append_events(path, &[event(1, "first"), event(2, "둘째")]).unwrap();
        let mut recording = actions::Recording::open(path).unwrap();
        recording.append(0, 100, b"{\"kind\":\"a\"}\n").unwrap();
        recording.finish(1, 200, b"{\"kind\":\"stop\"}\n").unwrap();
        let id = recording.id().to_owned();
        drop(recording);
        actions::write_edits(path, &id, 1, b"edit-one").unwrap();
        save_progress(path, Some(7), Some(4), None, None).unwrap();
    }

    #[test]
    fn update_layout1_and_layout2_keep_content_and_stay_compact() {
        let dir = TempDir::new("update_forms");
        let tak = v2::compact_pair_take(120);
        for layout in [1, 2] {
            let path = dir.join(format!("v{layout}.takm"));
            std::fs::write(&path, if layout == 1 { layout1(&tak) } else { layout2(&tak) }).unwrap();
            populated(&path);
            let (fixed_before, journal_before) = logical(&path);
            let take_before = crate::tak::read_take(&path).unwrap();
            let comments_before = takm::read_comments(&path).unwrap().events;
            let actions_before = actions::list(&path).unwrap();
            let before = std::fs::metadata(&path).unwrap().len();
            let outcome = update_form(&path, false, &cancel(), None);
            let UpdateOutcome::Updated { before: seen, after } = outcome else { panic!("layout {layout}: {outcome:?}") };
            assert_eq!((seen, after), (before, std::fs::metadata(&path).unwrap().len()));
            assert!(after < before, "layout {layout}: compact {after} ordinary {before}");
            let file = File::open(&path).unwrap();
            let len = file.metadata().unwrap().len();
            let archive = v2::Archive::open(&file, len).unwrap();
            assert!(v2::is_compact_catalog(archive.catalog_bytes()), "layout {layout}");
            archive.verify_append_body().unwrap();
            let (fixed_after, journal_after) = logical(&path);
            assert_eq!(fixed_after, fixed_before, "layout {layout}: logical body and Progress");
            assert_eq!(journal_after, journal_before, "layout {layout}: journal, Comments and recordings");
            let take_after = crate::tak::read_take(&path).unwrap();
            assert_eq!(take_after.meta("Progress"), Some("4"));
            assert_eq!(take_after.trajectories.len(), take_before.trajectories.len());
            assert_eq!(takm::read_comments(&path).unwrap().events, comments_before);
            assert_eq!(actions::list(&path).unwrap(), actions_before);
            let (input, origin) = takm::first_points(&path, &cancel()).unwrap().unwrap();
            assert_eq!(origin, FirstPointsOrigin::Imported);
            assert_eq!(input.tracks.len(), take_after.trajectories.len());
            assert_eq!(take_after.meta("Progress"), Some("4"));
            assert_eq!(update_form(&path, false, &cancel(), None), UpdateOutcome::AlreadyCurrent);
            let settled = std::fs::read(&path).unwrap();
            assert_eq!(update_form(&path, false, &cancel(), None), UpdateOutcome::AlreadyCurrent);
            assert_eq!(std::fs::read(&path).unwrap(), settled);
        }
    }

    #[test]
    fn update_dry_run_writes_nothing_and_reports_exact_sizes() {
        let dir = TempDir::new("update_dry");
        let tak = v2::compact_pair_take(120);
        let path = dir.join("dry.takm");
        std::fs::write(&path, layout1(&tak)).unwrap();
        populated(&path);
        let before = std::fs::read(&path).unwrap();
        let UpdateOutcome::Updated { before: seen, after } = update_form(&path, true, &cancel(), None) else { panic!("dry run") };
        assert_eq!(seen, before.len() as u64);
        assert_eq!(std::fs::read(&path).unwrap(), before, "dry run writes nothing");
        let UpdateOutcome::Updated { before: seen2, after: after2 } = update_form(&path, false, &cancel(), None) else { panic!("update") };
        assert_eq!((seen2, after2), (seen, after), "dry run sizes match");
        assert_eq!(after2, std::fs::metadata(&path).unwrap().len());
    }

    #[test]
    fn update_refuses_a_growing_file_and_leaves_it_unchanged() {
        let dir = TempDir::new("update_grow");
        let tak = v2::compact_pair_take(30);
        let path = dir.join("grow.takm");
        std::fs::write(&path, layout1(&tak)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let outcome = update_form(&path, false, &cancel(), None);
        let UpdateOutcome::WouldGrow { before: seen, after } = outcome else { panic!("{outcome:?}") };
        assert_eq!(seen, before.len() as u64);
        assert!(after > seen, "compact {after} ordinary {seen}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(update_form(&path, true, &cancel(), None), UpdateOutcome::WouldGrow { before: seen, after });
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn update_keeps_a_cut_tail_on_layout2_and_layout1() {
        let dir = TempDir::new("update_cut");
        let tak = v2::compact_pair_take(120);
        let l2 = dir.join("cut2.takm");
        std::fs::write(&l2, layout2(&tak)).unwrap();
        let mut bytes = std::fs::read(&l2).unwrap();
        bytes.extend_from_slice(b"2026-01-01T00:00:00+00:00,add,9,M,1,2,,cut,");
        std::fs::write(&l2, &bytes).unwrap();
        let tail_before = takm::read_tail_text(&l2).unwrap();
        let UpdateOutcome::Updated { .. } = update_form(&l2, false, &cancel(), None) else { panic!("l2") };
        assert_eq!(takm::read_tail_text(&l2).unwrap(), tail_before);
        let l1 = dir.join("cut1.takm");
        let mut bytes = layout1(&tak);
        bytes.extend_from_slice(b"2026-01-01T00:00:00+00:00,add,9,M,1,2,,cut,");
        std::fs::write(&l1, &bytes).unwrap();
        let tail_before = takm::read_tail_text(&l1).unwrap();
        let UpdateOutcome::Updated { .. } = update_form(&l1, false, &cancel(), None) else { panic!("l1") };
        assert_eq!(takm::read_tail_text(&l1).unwrap(), tail_before);
    }

    fn opaque_legacy(tak: &[u8]) -> Vec<u8> {
        let mut legacy = layout1(tak);
        let table_off = u64::from_le_bytes(legacy[16..24].try_into().unwrap()) as usize;
        let table_len = u64::from_le_bytes(legacy[24..32].try_into().unwrap()) as usize;
        let fixed = u64::from_le_bytes(legacy[32..40].try_into().unwrap()) as usize;
        let table: serde_json::Value = serde_json::from_slice(&legacy[table_off..table_off + table_len]).unwrap();
        let off = table["streams"].as_array().unwrap().iter()
            .find(|s| s["name"] == "Channels.dat").unwrap()["offset"].as_u64().unwrap() as usize;
        legacy[off] ^= 0xff;
        let seal = Sha256::digest(&legacy[..fixed]);
        legacy[fixed..fixed + 32].copy_from_slice(&seal);
        legacy
    }

    #[test]
    fn update_refuses_c3d_opaque_readonly_two_names_server_input_and_changes() {
        let dir = TempDir::new("update_refusals");
        let tak = v2::compact_pair_take(30);
        // C3D inside.
        let c3d = dir.join("motion.takm");
        let source = crate::takm::Source { name: "sample.c3d".into(), size: 3, sha256: crate::tak::container::sha256_hex(b"abc") };
        let motion = crate::takm::Motion { source, progress: None, image: b"abc".to_vec(), tail: Vec::new() };
        let mut bytes = Vec::new();
        motion.encode(&mut bytes).unwrap();
        std::fs::write(&c3d, &bytes).unwrap();
        assert_eq!(update_form(&c3d, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::C3d));
        assert_eq!(std::fs::read(&c3d).unwrap(), bytes);
        // Opaque layout 1 and layout 2.
        let legacy = opaque_legacy(&tak);
        let opaque1 = dir.join("opaque1.takm");
        std::fs::write(&opaque1, &legacy).unwrap();
        assert_eq!(update_form(&opaque1, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::Opaque));
        assert_eq!(std::fs::read(&opaque1).unwrap(), legacy);
        let mut opaque2_bytes = Vec::new();
        crate::takm::write_v2_from_v1(&mut opaque2_bytes, &legacy).unwrap();
        let opaque2 = dir.join("opaque2.takm");
        std::fs::write(&opaque2, &opaque2_bytes).unwrap();
        assert_eq!(update_form(&opaque2, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::Opaque));
        assert_eq!(std::fs::read(&opaque2).unwrap(), opaque2_bytes);
        // Read only.
        let readonly = dir.join("readonly.takm");
        std::fs::write(&readonly, layout1(&tak)).unwrap();
        let mut permissions = std::fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&readonly, permissions).unwrap();
        assert_eq!(update_form(&readonly, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::ReadOnly));
        let mut permissions = std::fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(false);
        std::fs::set_permissions(&readonly, permissions).unwrap();
        // Two names.
        let one = dir.join("one.takm");
        std::fs::write(&one, layout1(&tak)).unwrap();
        let two = dir.join("two.takm");
        std::fs::hard_link(&one, &two).unwrap();
        assert_eq!(update_form(&one, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::TwoNames));
        std::fs::remove_file(&two).unwrap();
        // Server path and a .tak path.
        assert_eq!(update_form(Path::new("ssh://host/a.takm"), false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::Server));
        assert_eq!(update_form(Path::new("@ssh/host/a.takm"), false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::Server));
        let raw_tak = dir.join("raw.tak");
        std::fs::write(&raw_tak, &tak).unwrap();
        let before = std::fs::read(&raw_tak).unwrap();
        assert_eq!(update_form(&raw_tak, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::NotTakm));
        assert_eq!(std::fs::read(&raw_tak).unwrap(), before);
        // input/ folder.
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("apps")).unwrap();
        std::fs::create_dir_all(repo.join("input")).unwrap();
        std::fs::write(repo.join("AGENTS.md"), "").unwrap();
        std::fs::write(repo.join("apps").join("AGENTS.md"), "").unwrap();
        let inside = repo.join("input").join("inside.takm");
        std::fs::write(&inside, layout1(&tak)).unwrap();
        assert_eq!(update_form(&inside, false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::InputFolder));
        // Changed since the caller looked.
        let changed = dir.join("changed.takm");
        std::fs::write(&changed, layout1(&tak)).unwrap();
        let stamp = file_stamp::at(&changed).unwrap();
        takm::append_events(&changed, &[event(3, "new")]).unwrap();
        assert_eq!(update_form(&changed, false, &cancel(), Some(stamp)), UpdateOutcome::Refused(UpdateRefusal::Changed));
        // Cancelled.
        let cancelled = dir.join("cancelled.takm");
        std::fs::write(&cancelled, layout1(&tak)).unwrap();
        let before = std::fs::read(&cancelled).unwrap();
        assert_eq!(update_form(&cancelled, false, &AtomicBool::new(true), None), UpdateOutcome::Refused(UpdateRefusal::Cancelled));
        assert_eq!(std::fs::read(&cancelled).unwrap(), before);
        // Missing.
        assert_eq!(update_form(&dir.join("missing.takm"), false, &cancel(), None), UpdateOutcome::Refused(UpdateRefusal::Missing));
    }

    #[test]
    fn update_keeps_the_old_file_whole_on_a_failed_write() {
        let dir = TempDir::new("update_fail");
        let tak = v2::compact_pair_take(120);
        for stage in 1..=6 {
            let path = dir.join(format!("fail{stage}.takm"));
            std::fs::write(&path, layout1(&tak)).unwrap();
            let before = std::fs::read(&path).unwrap();
            super::UPDATE_FAILURE.set(stage);
            let outcome = update_form(&path, false, &cancel(), None);
            super::UPDATE_FAILURE.set(0);
            assert!(matches!(outcome, UpdateOutcome::Refused(_)), "stage {stage}: {outcome:?}");
            assert_eq!(std::fs::read(&path).unwrap(), before, "stage {stage}: old file whole");
            let names: Vec<_> = std::fs::read_dir(dir.to_path_buf()).unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with(".fail")) .collect();
            assert!(names.is_empty(), "stage {stage}: no temporary files left: {names:?}");
        }
    }

    #[test]
    fn update_form_preserves_a_layout2_cut_tail_bytes() {
        let dir = TempDir::new("update_cut_bytes");
        let tak = v2::compact_pair_take(120);
        let path = dir.join("cut2.takm");
        let mut bytes = layout2(&tak);
        bytes.extend_from_slice(b"2026-01-01T00:00:00+00:00,add,9,M,1,2,,cut,");
        std::fs::write(&path, &bytes).unwrap();
        let raw_tail = |p: &Path| {
            let data = std::fs::read(p).unwrap();
            let file = File::open(p).unwrap();
            let len = data.len() as u64;
            let archive = v2::Archive::open(&file, len).unwrap();
            let start = v2_write::comment_header(archive.fixed_len()) as usize;
            data[start..].to_vec()
        };
        let before = raw_tail(&path);
        let UpdateOutcome::Updated { .. } = update_form(&path, false, &cancel(), None) else { panic!("update") };
        assert_eq!(raw_tail(&path), before, "raw Comment tail including the cut bytes stays");
    }
}
