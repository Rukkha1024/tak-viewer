//! Take recordings out of a TAKM, and put them back. Worker only.
//!
//! The file is written again beside itself and takes its place in one step, as a marker save does. A
//! mark that only hides the rows would leave in the file what a person did.
use super::*;
use crate::file_stamp::FileStamp;
use std::fmt;
use std::io;
use takm::actions::{self, blocked, remove, Info, Use};

/// Why the file stayed as it was. `Display` is the sentence for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    NotTakm,
    /// A file on a server.
    Server,
    InputFolder,
    Missing,
    ReadOnly,
    /// The folder takes no new file, so the file cannot be written again.
    FolderReadOnly,
    /// The same file has a second name, which would keep the recording.
    TwoNames,
    NoSuchRecording,
    /// Only when putting back: it is in the file.
    AlreadyThere,
    /// Being made now, in this window or another. Holds the number.
    BeingMade(usize),
    /// Open in a replay window. Holds the number.
    BeingPlayed(usize),
    /// Another program wrote to the file meanwhile.
    Changed,
    /// Only when putting back: the file holds another take.
    OtherTake,
    Damaged(String),
    DiskFull,
    /// Only when putting back: Comments took the space.
    FileFull,
    /// Another program keeps the file open.
    InUse,
    Other(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotTakm => f.write_str("TAKM 파일의 녹화만 지울 수 있어요."),
            Self::Server => f.write_str("서버에 있는 파일의 녹화는 지울 수 없어요. 이 컴퓨터로 복사한 파일에서 지워 주세요."),
            Self::InputFolder => f.write_str("원본 폴더(input)의 파일은 바꾸지 않아요. 다른 폴더에 복사해서 지워 주세요."),
            Self::Missing => f.write_str("파일이 없어요. 위치를 확인해 주세요."),
            Self::ReadOnly => f.write_str("읽기 전용 파일이에요."),
            Self::FolderReadOnly => f.write_str("이 폴더에는 쓸 수 없어요. 폴더의 쓰기 권한을 확인해 주세요."),
            Self::TwoNames => f.write_str("같은 파일이 여러 이름으로 연결돼 있어요. 다른 이름의 파일을 지운 뒤 다시 해 주세요."),
            Self::NoSuchRecording => f.write_str("이 파일에 그 녹화가 없어요."),
            Self::AlreadyThere => f.write_str("그 녹화가 이미 파일에 있어요."),
            Self::BeingMade(n) => write!(f, "녹화 {n}번은 지금 녹화 중이에요. 녹화를 멈추고 30초 뒤에 다시 해 주세요."),
            Self::BeingPlayed(n) => write!(f, "녹화 {n}번이 재생 창에 열려 있어요. 그 창을 닫고 다시 해 주세요."),
            Self::Changed => f.write_str("그사이 파일이 바뀌었어요. 다시 해 주세요."),
            Self::OtherTake => f.write_str("이 파일은 다른 촬영이에요."),
            Self::Damaged(why) => write!(f, "파일이 손상돼서 건드리지 않았어요. ({why})"),
            Self::DiskFull => f.write_str("디스크에 남은 공간이 없어요. 파일은 그대로예요."),
            Self::FileFull => f.write_str("파일의 녹화 공간이 가득 찼어요."),
            Self::InUse => f.write_str("다른 프로그램이 이 파일을 쓰고 있어요. 그 프로그램을 닫고 다시 해 주세요."),
            Self::Other(why) => write!(f, "파일은 그대로예요. ({why})"),
        }
    }
}

fn io_reason(e: &io::Error) -> Refused {
    use io::ErrorKind::*;
    // Sharing and lock violation.
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) { return Refused::InUse; }
    match e.kind() {
        NotFound => Refused::Missing,
        PermissionDenied | ReadOnlyFilesystem => Refused::ReadOnly,
        StorageFull | QuotaExceeded | FileTooLarge => Refused::DiskFull,
        _ => Refused::Other(e.to_string()),
    }
}
fn damaged(e: impl fmt::Display) -> Refused { Refused::Damaged(e.to_string()) }
fn other(e: impl fmt::Display) -> Refused { Refused::Other(e.to_string()) }

/// What went, and all that is needed to put it back while the window keeps this value.
#[derive(Debug)]
pub struct Removed {
    pub recordings: Vec<Info>,
    pub swap: Swapped,
    taken: Vec<remove::Taken>,
    source: takm::Source,
}

/// The file before and after it was written again.
#[derive(Clone, Debug)]
pub struct Swapped {
    pub before: FileStamp,
    /// `before` is the file of the stamp the window gave, at most with more recording rows. Only then
    /// does the window take `saved` over.
    pub known: bool,
    /// As after a Progress save. For a dry run only the size in `stamp` tells something new.
    pub saved: ProgressSaved,
}

type Step<'a> = &'a mut dyn FnMut(&str) -> io::Result<()>;

/// Remove all of `ids` or nothing. The rows leave the file at once, no later save is needed.
/// `known`: the file as a window has it open. `dry_run` checks everything and builds the new file
/// without writing it.
pub fn remove_recordings(path: &Path, ids: &[String], known: Option<FileStamp>, dry_run: bool) -> Result<Removed, Refused> {
    remove_with(path, ids, known, dry_run, &mut |_| Ok(()))
}

pub(super) fn remove_with(path: &Path, ids: &[String], known: Option<FileStamp>, dry_run: bool, step: Step<'_>) -> Result<Removed, Refused> {
    let mut gone = Vec::new();
    let mut taken = Vec::new();
    let (swap, source) = rewrite(path, known, dry_run, step, |target, tail| {
        let list = remove::list_text(tail);
        gone = list.into_iter().filter(|r| ids.contains(&r.id)).collect();
        if ids.is_empty() || !ids.iter().all(|id| gone.iter().any(|r| r.id == *id)) {
            return Err(Refused::NoSuchRecording);
        }
        for r in &gone {
            match blocked(target, &r.id, r.start_ms.saturating_add(r.elapsed_ms), r.complete) {
                Some(Use::Making) => return Err(Refused::BeingMade(r.number)),
                Some(Use::Playing) => return Err(Refused::BeingPlayed(r.number)),
                None => {}
            }
        }
        let (changed, rows) = remove::without(tail, &gone).map_err(damaged)?;
        taken = rows;
        Ok(changed)
    })?;
    Ok(Removed { recordings: gone, swap, taken, source })
}

/// Put them back in their old places with their old numbers. Also after other changes to the file,
/// and into a copy that Save As made after the removal.
pub fn restore_recordings(path: &Path, removed: &Removed, known: Option<FileStamp>) -> Result<Swapped, Refused> {
    restore_with(path, removed, known, &mut |_| Ok(()))
}

pub(super) fn restore_with(path: &Path, removed: &Removed, known: Option<FileStamp>, step: Step<'_>) -> Result<Swapped, Refused> {
    let (swap, _) = rewrite(path, known, false, step, |target, tail| {
        let list = remove::list_text(tail);
        if removed.recordings.iter().all(|r| list.iter().any(|t| t.id == r.id)) { return Err(Refused::AlreadyThere); }
        let file = File::open(target).map_err(|e| io_reason(&e))?;
        if actions::checked_source(&file).map_err(damaged)? != removed.source { return Err(Refused::OtherTake); }
        let changed = remove::with(tail, &removed.taken).ok_or(Refused::NoSuchRecording)?;
        let (back, others): (Vec<_>, Vec<_>) = remove::list_text(&changed.tail).into_iter().partition(|r| removed.recordings.contains(r));
        if back.len() != removed.recordings.len() || others != list { return Err(Refused::Damaged("다른 녹화의 번호가 바뀌어요.".into())); }
        Ok(changed)
    })?;
    Ok(swap)
}

/// A save from memory must not bring back what was removed from the file it was read from. `list`:
/// the Comments that the window shows.
pub(super) fn follow_file(data: &mut streaming::Data, rescue: &super::super::rescue::Rescue, list: &[comments::Comment]) {
    let source = |table: &Value| serde_json::from_value::<takm::Source>(table["source"].clone()).ok();
    let Some(own) = rescue.source.table.as_ref().and_then(source) else { return };
    let file = File::open(rescue.version().path()).ok().filter(|file| actions::checked_source(file).is_ok_and(|s| s == own))
        .and_then(|file| Some(journal(&file).ok()?.1));
    let gone = match &file {
        Some(file) => remove::gone_in(&data.tail, file),
        // Gone, or another take has its name now.
        None => remove::noticed(&data.tail, rescue.version().path(), &own),
    };
    if gone.is_empty() { return; }
    if let Ok((changed, _)) = remove::without(&data.tail, &gone) { data.tail = changed.tail; return; }
    // Damage in memory glues rows together. The file has the other recordings whole, else only what
    // is glued to the removed ones goes with them. The Comments are those on the screen either way.
    let kept = remove::list_text(&data.tail).into_iter().filter(|r| !gone.contains(r)).map(|r| r.id).collect::<Vec<_>>();
    let whole = file.filter(|file| { let there = remove::list_text(file); kept.iter().all(|id| there.iter().any(|r| r.id == *id)) });
    let base = whole.unwrap_or_else(|| remove::cut(&data.tail, &gone).0.tail);
    data.tail = rescue.comment_tail(base, list, &streaming::now());
}

/// Where the journal starts and all its bytes.
fn journal(file: &File) -> Result<(u64, Vec<u8>), tak::TakError> {
    let len = file.metadata()?.len();
    if takm::v2::is_archive(file, len)? {
        let archive = takm::v2::Archive::open(file, len)?;
        return Ok((takm::v2_write::comment_header(archive.fixed_len()), archive.journal()?.bytes));
    }
    let start = takm::read_index(file, len)?.tail_start();
    let mut tail = vec![0; (len - start) as usize];
    tak::fast_read::read_exact_at(file, &mut tail, start)?;
    Ok((start, tail))
}

/// Counts, and keeps the kind of a failure that the archive writer only passes on as text.
struct Out<'a, 'b> { file: Option<&'a mut File>, size: u64, failed: Option<Refused>, step: &'a mut Step<'b> }
impl Write for Out<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let wrote = (self.step)("write").and_then(|()| match &mut self.file {
            Some(file) => file.write(bytes),
            None => Ok(bytes.len()),
        });
        match &wrote {
            Ok(n) => self.size += *n as u64,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => self.failed = Some(io_reason(e)),
        }
        wrote
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn checked_target(path: &Path) -> Result<PathBuf, Refused> {
    let text = path.to_string_lossy();
    if text.contains("://") || text.starts_with("ssh:") || path.components().next().is_some_and(|c| c.as_os_str() == "@ssh") {
        return Err(Refused::Server);
    }
    if !takm::is_takm_path(path) { return Err(Refused::NotTakm); }
    let target = crate::take_paths::live_address(path).map_err(|e| io_reason(&e))?;
    if !takm::is_takm_path(&target) { return Err(Refused::NotTakm); }
    if takm::in_input(path) || takm::in_input(&target) { return Err(Refused::InputFolder); }
    Ok(target)
}

fn open_single(target: &Path) -> Result<File, Refused> {
    let file = OpenOptions::new().read(true).write(true).open(target).map_err(|e| io_reason(&e))?;
    if file.metadata().map_err(|e| io_reason(&e))?.permissions().readonly() { return Err(Refused::ReadOnly); }
    if file_stamp::link_count(&file).map_err(|e| io_reason(&e))? != 1 { return Err(Refused::TwoNames); }
    Ok(file)
}

/// Give the file another journal. The packed takes, the sealed facts and every row that `change`
/// leaves alone stay byte for byte.
fn rewrite(path: &Path, known: Option<FileStamp>, dry_run: bool, mut step: Step<'_>,
           change: impl FnOnce(&Path, &[u8]) -> Result<remove::Changed, Refused>)
    -> Result<(Swapped, takm::Source), Refused> {
    let target = checked_target(path)?;
    comments::drain_shared_writers(&[&target]).map_err(other)?;
    let _lock = takm::lock_path(&target).map_err(|e| io_reason(&e))?;
    let source = open_single(&target)?;
    let number = file_stamp::number(&source).map_err(|e| io_reason(&e))?;
    let meta = source.metadata().map_err(|e| io_reason(&e))?;
    let before = file_stamp::of(&meta);
    // Checks the whole seal first. A damaged file is never copied into a fresh looking one.
    let take = actions::checked_source(&source).map_err(damaged)?;
    let packed = takm::v2::is_archive(&source, before.0).map_err(damaged)?;
    let archive = if packed { Some(takm::v2::Archive::open(&source, before.0).map_err(damaged)?) } else { None };
    let known = known.is_some_and(|stamp| stamp == before || actions::recording_growth(&target, stamp));
    let (start, tail) = journal(&source).map_err(damaged)?;
    let changed = change(&target, &tail)?;
    step("planned").map_err(|e| io_reason(&e))?;

    let mut temp = if dry_run { None } else {
        let (tmp, _, file) = new_temp(&target, ".recordings").map_err(|e| match io_reason(&e) {
            Refused::ReadOnly => Refused::FolderReadOnly,
            why => why,
        })?;
        file.set_permissions(meta.permissions()).map_err(|e| io_reason(&e))?;
        Some((tmp, file))
    };
    step("created").map_err(|e| io_reason(&e))?;
    let mut out = Out { file: temp.as_mut().map(|(_, file)| file), size: 0, failed: None, step: &mut step };
    let written = match &archive {
        Some(archive) => archive.write_with_journal(&mut out, &changed.tail, changed.from),
        None => (&source).seek(SeekFrom::Start(0))
            .and_then(|_| io::copy(&mut Read::take(&source, start), &mut out))
            .and_then(|_| out.write_all(&changed.tail)).map_err(tak::TakError::from),
    };
    let (size, failed) = (out.size, out.failed.take());
    if let Err(e) = written { return Err(failed.unwrap_or_else(|| other(e))); }
    if size.saturating_sub(start) > takm::v2_write::MAX_JOURNAL as u64 { return Err(Refused::FileFull); }

    let Some((tmp, file)) = temp else {
        let source = ProgressSource::from_file(target.clone(), &source).map_err(|e| io_reason(&e))?;
        let saved = ProgressSaved { path: target, source, stamp: (size, before.1), fixed_len: 0, version: None };
        return Ok((Swapped { before, known, saved }, take));
    };
    step("written").map_err(|e| io_reason(&e))?;
    file.sync_all().map_err(|e| io_reason(&e))?;
    let replacement = ProgressSource::from_file(target.clone(), &file).map_err(|e| io_reason(&e))?;
    drop(file);
    let fixed_len = check_copy(&tmp.0, &source, archive.as_ref(), &changed.tail)?;
    let digest = FileVersion::capture(&tmp.0).map_err(other)?.digest;
    let stamp = file_stamp::at(&tmp.0).map_err(|e| io_reason(&e))?;
    drop(archive);
    drop(source); // A WSL folder under Windows cannot replace a file that is open here.
    step("checked").map_err(|e| io_reason(&e))?;
    let now = open_single(&target)?;
    if checked_target(path)? != target || file_stamp::number(&now).ok() != Some(number)
        || now.metadata().map(|m| file_stamp::of(&m)).ok() != Some(before) { return Err(Refused::Changed); }
    drop(now);
    std::fs::rename(&tmp.0, &target).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => Refused::InUse,
        _ => io_reason(&e),
    })?;
    // No second name for the old file at any moment: a crash would leave the removed recording under
    // it. After a power cut the folder shows the old or the new file, both complete.
    #[cfg(unix)]
    let _ = target.parent().map(File::open).and_then(Result::ok).map(|dir| dir.sync_all());
    let _ = step("replaced");
    actions::observe(&target, stamp);
    let version = Some(FileVersion { path: target.clone(), digest });
    let saved = ProgressSaved { path: target, source: replacement, stamp, fixed_len, version };
    Ok((Swapped { before, known, saved }, take))
}

/// Read the copy again from the disk: whole seal, the same take, exactly the wanted journal.
fn check_copy(tmp: &Path, source: &File, old: Option<&takm::v2::Archive<'_>>, tail: &[u8]) -> Result<u64, Refused> {
    let wrong = || Refused::Other("새로 쓴 파일이 원래 내용과 달라요.".into());
    let file = File::open(tmp).map_err(|e| io_reason(&e))?;
    let len = file.metadata().map_err(|e| io_reason(&e))?.len();
    let Some(old) = old else {
        let seal = takm::verify_open_seal(&file).map_err(other)?;
        let start = seal.0 + takm::SEAL_LEN;
        let mut found = vec![0; len.checked_sub(start).ok_or_else(wrong)? as usize];
        tak::fast_read::read_exact_at(&file, &mut found, start).map_err(other)?;
        return if takm::verify_open_seal(source).ok() == Some(seal) && found == tail { Ok(seal.0) } else { Err(wrong()) };
    };
    let new = takm::v2::Archive::open(&file, len).map_err(other)?;
    new.verify_append_body().map_err(other)?;
    let journal = new.journal().map_err(other)?;
    if !new.same_body(old) || journal.cut || journal.bytes != tail { return Err(wrong()); }
    Ok(new.fixed_len())
}
