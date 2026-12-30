//! Embedded recording storage. Call on a worker with already redacted JSON Lines.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{collections::BTreeMap, io::Read};
use crate::tak::fast_read::{open_local, read_count};

mod edits;
mod in_use;
pub(crate) mod remove;
pub(crate) use remove::BEHIND as MARK;
pub use remove::notice_removed;
#[cfg(feature = "test-support")]
pub use remove::notices;
pub use in_use::{InUse, Use, blocked, playing};
pub const RECORDING_RUNNING: &str = "녹화 중이라 편집을 저장하지 못했어요. 녹화가 끝난 뒤 녹화를 다시 열고 다시 편집해 주세요.";
pub const RECORDING_UNKNOWN: &str = "녹화 상태 폴더를 읽을 수 없어 편집을 저장하지 못했어요.";
pub const RECORDING_RECENT: &str = "녹화가 방금 끊겨 편집을 저장하지 못했어요. 30초 뒤에 다시 시도해 주세요.";
#[cfg(test)]
pub(crate) use in_use::used;
pub use edits::{EditBlock, OTHER_WINDOW, RECORDING_CHANGED, read_edits, read_edits_at, write_edits, write_edits_after};
pub use edits::{command_reader, read_edits_checked, write_edits_checked, can_write_edits};

const PART: usize = 1 << 20;
const PACKED: usize = 120 << 10; // Fits Python's default CSV field limit.
pub const TOTAL: usize = 256 << 20;
const RESERVE: usize = 4 << 20;
pub const FULL: &str = "녹화 공간이 가득 찼어요. 메모를 쓸 공간은 남겨 두었어요.";

fn space(used: u64, bytes: usize, archive: bool) -> Result<()> {
    let used = used.saturating_add(RESERVE as u64);
    if archive {
        v2_write::check_append_size(used, bytes).map_err(|_| TakError(FULL.into()))
    } else if used.saturating_add(bytes as u64) > v2_write::MAX_JOURNAL as u64 {
        err(FULL)
    } else {
        Ok(())
    }
}

#[test]
fn action_store_reserves_comment_space() {
    let limit = (v2_write::MAX_JOURNAL - RESERVE) as u64;
    for archive in [false, true] {
        space(limit - 4096, 128, archive).unwrap();
        assert_eq!(space(limit, 128, archive).unwrap_err().to_string(), FULL);
    }
    assert!(space(limit - 128, 128, true).is_err());
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// Place in the file, the oldest is 1. Never changes and is never given again.
    pub number: usize,
    pub id: String,
    pub start_ms: u64,
    pub elapsed_ms: u64,
    pub parts: u64,
    pub complete: bool,
}

struct Row<'a> {
    line: &'a str,
    id: &'a str,
    part: u64,
    elapsed: u64,
    end: bool,
    size: usize,
    hash: &'a str,
    payload: &'a str,
}

fn row(line: &str) -> Option<Row<'_>> {
    if line.len() > PACKED + 256 { return None; }
    let mut f = line.strip_prefix("@AR1,action,")?.split(',');
    let id = f.next()?;
    let part = f.next()?.parse().ok()?;
    let elapsed = f.next()?.parse().ok()?;
    let end = match f.next()? { "end" => true, "part" => false, _ => return None };
    if f.next()? != "zstd" { return None; }
    let size = f.next()?.parse().ok()?;
    let hash = f.next()?;
    let payload = f.next()?;
    let hex = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex(id, 48) || !hex(hash, 64) || size > PART || payload.is_empty()
        || payload.len() > PACKED || payload.len() % 4 != 0 || payload.contains('"')
        || f.next()? != "" || f.next()? != "" || f.next().is_some() { return None; }
    Some(Row { line, id, part, elapsed, end, size, hash, payload })
}

pub(crate) fn is_row(line: &str) -> bool { row(line).is_some() || edits::is_edit(line) }

fn visit<'a>(text: &'a str, mut accept: impl FnMut(Row<'a>)) {
    comments::scan_records(text, |line| {
        if let Some(r) = row(line) { accept(r); true } else { edits::is_edit(line) }
    });
}

/// Newest first. Rows are only ever added behind the others, so the order of the first rows is
/// the number. The start time is not: a clock can go back, and of two windows the later one can
/// write first.
pub fn list(path: &Path) -> Result<Vec<Info>> {
    Ok(entries(&read_tail_text(path)?))
}

/// One recording while its rows are counted. The id can have a damaged character.
struct Seen { id: Vec<char>, number: usize, info: Option<Info>, valid: bool }

fn entries(text: &str) -> Vec<Info> {
    let mut seen: Vec<Seen> = Vec::new();
    let mut exact = BTreeMap::new();
    let mut used = 0;
    comments::scan_records(text, |line| {
        let mut known = edits::is_edit(line);
        for piece in joined(line) {
            if !edits::is_edit(piece) { known |= count(piece, &mut seen, &mut exact, &mut used); }
            for (number, _) in remove::marks(text, piece) { used = used.max(number); known = true; }
        }
        known
    });
    let mut found: Vec<_> = seen.into_iter().filter_map(|s| s.info).collect();
    found.sort_by_key(|info| std::cmp::Reverse(info.number));
    found
}

/// Put one action row to its recording. False when it is none.
fn count<'a>(line: &'a str, seen: &mut Vec<Seen>, exact: &mut BTreeMap<&'a str, usize>, used: &mut usize) -> bool {
    let whole = row(line);
    let Some(id) = whole.as_ref().map(|r| r.id.chars().collect()).or_else(|| damaged(line)) else { return false };
    let place = whole.as_ref().and_then(|r| exact.get(r.id).copied()).unwrap_or_else(|| {
        // Only the first row takes a number. A later row, or a damaged one, belongs to the
        // recording with the same id but for one character.
        let first = whole.as_ref().is_some_and(|r| r.part == 0);
        seen.iter().position(|s| (!first || s.info.is_none()) && near(&s.id, &id)).unwrap_or_else(|| {
            *used += 1;
            seen.push(Seen { id, number: *used, info: None, valid: true });
            seen.len() - 1
        })
    });
    let entry = &mut seen[place];
    let Some(r) = whole else { return true };
    exact.insert(r.id, place);
    let info = entry.info.get_or_insert_with(|| Info {
        number: entry.number, id: r.id.into(), start_ms: r.start_ms(),
        elapsed_ms: 0, parts: 0, complete: false,
    });
    if info.id != r.id {
        entry.valid = false;
        info.complete = false;
        return true;
    }
    entry.valid &= !info.complete && r.part == info.parts && r.elapsed >= info.elapsed_ms;
    info.parts += 1;
    info.elapsed_ms = r.elapsed;
    info.complete = entry.valid && r.end;
    true
}

const HEAD: &str = "@AR1,action,";

impl Row<'_> {
    fn start_ms(&self) -> u64 { u64::from_str_radix(&self.id[..16], 16).unwrap() }
}

/// The rows of a line. More than one when the line break between them is damaged.
fn joined(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(line);
    std::iter::from_fn(move || {
        let line = rest.take()?;
        let next = line.char_indices().nth(1).and_then(|(at, _)| Some(at + line[at..].find(HEAD)?));
        rest = next.map(|at| &line[at..]);
        Some(&line[..next.unwrap_or(line.len())])
    })
}

/// Equal but for one character, also when one of them was cut.
fn near(a: &[char], b: &[char]) -> bool {
    a.iter().zip(b).filter(|(a, b)| a != b).nth(1).is_none()
}

/// The id of an action row that no longer reads, with at most one damaged character up to its end.
/// A row cut while it was written never had a number.
fn damaged(line: &str) -> Option<Vec<char>> {
    const ID: std::ops::Range<usize> = 12..60;
    let end: Vec<char> = line.chars().rev().take(comments::INCOMPLETE_SUFFIX.len()).collect();
    let cut: Vec<char> = comments::INCOMPLETE_SUFFIX.chars().rev().collect();
    if end.len() == cut.len() && near(&end, &cut) { return None; }
    let head: Vec<char> = line.chars().take(ID.end + 1).collect();
    // A line break in the id leaves less. The first 24 digits still tell recordings apart.
    if head.len() < ID.start + 24 { return None; }
    let bad = head.iter().zip(HEAD.chars().map(Some).chain(std::iter::repeat(None))).enumerate()
        .filter(|&(at, (&c, want))| match want {
            Some(want) => c != want,
            None if at < ID.end => !c.is_ascii_hexdigit(),
            None => c != ',',
        }).count();
    (bad + usize::from(head.len() <= ID.end) <= 1).then(|| head[ID.start..head.len().min(ID.end)].to_vec())
}

/// Any one byte of any row, in its head or at its line break. The other recordings keep their numbers.
#[test]
fn numbers_stay_after_any_damaged_byte() {
    let id = |n: u32| format!("{:x}", Sha256::digest(n.to_le_bytes()))[..32].to_owned();
    let id = |n: u32| format!("{:016x}{}", 1_798_382_546_513u64 + n as u64, id(n));
    let line = |n: u32, part: u32, end: &str| format!("@AR1,action,{},{part},{},{end},zstd,3,{:064x},AAAA,,\r\n", id(n), part * 5000, 7);
    let rows = [(1, line(1, 0, "part")), (1, line(1, 1, "part")), (2, line(2, 0, "end")), (1, line(1, 2, "end")),
        (3, line(3, 0, "part")), (4, line(4, 0, "end")), (3, line(3, 1, "end")), (5, line(5, 0, "end"))];
    let numbers = |text: &str| entries(text).into_iter().map(|i| (i.id, i.number)).collect::<BTreeMap<_, _>>();
    let whole: String = rows.iter().map(|r| r.1.as_str()).collect();
    let want = numbers(&whole);
    assert_eq!(want, (1..=5).map(|n| (id(n), n as usize)).collect());
    let mut missed = Vec::new();
    let mut at = 0;
    for (n, row) in &rows {
        for byte in 0..row.len() {
            for new in [b'x', b'0', b'7', b'e', b',', b'"', b'\n', b'\r', b' ', 0, 0xff] {
                // A line break this early leaves nothing that tells whose row it was.
                if new == b'\n' && byte < 36 { continue; }
                let mut bytes = whole.clone().into_bytes();
                bytes[at + byte] = new;
                let got = numbers(&String::from_utf8_lossy(&bytes));
                if want.iter().any(|(other, number)| got.get(other).map_or(*other != id(*n), |g| g != number)) {
                    missed.push((*n, byte, new as char));
                }
            }
        }
        at += row.len();
    }
    assert!(missed.is_empty(), "{} {:?}", missed.len(), &missed[..missed.len().min(40)]);
}

fn validate(raw: &[u8]) -> Result<()> {
    if raw.len() > PART || (!raw.is_empty() && !raw.ends_with(b"\n"))
        || raw.split_inclusive(|&b| b == b'\n').any(|line|
            !matches!(serde_json::from_slice::<Value>(line), Ok(Value::Object(_)))) {
        return err("녹화 조각 크기나 줄 형식이 맞지 않아요.");
    }
    Ok(())
}

pub fn read(path: &Path, id: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader(path, id)?.read_to_end(&mut out)?;
    Ok(out)
}

/// Keep only the selected packed parts and one expanded part while scanning.
pub fn reader(path: &Path, id: &str) -> Result<impl Read + use<>> {
    let text = read_tail_text(path)?;
    parts(selected(&text, id))
}

fn selected<'a>(text: &'a str, id: &str) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    visit(text, |r| if r.id == id { rows.push(r) });
    rows
}

fn parts(rows: Vec<Row<'_>>) -> Result<Parts> {
    if rows.is_empty() { return err("녹화를 찾을 수 없어요."); }
    let mut parts = Vec::new();
    let (mut elapsed, mut ended, mut total) = (0, false, 0usize);
    for (n, r) in rows.into_iter().enumerate() {
        if ended || r.part != n as u64 || r.elapsed < elapsed || total + r.size > TOTAL {
            return err("녹화 순서나 크기가 맞지 않아요.");
        }
        elapsed = r.elapsed;
        ended = r.end;
        let packed = STANDARD.decode(r.payload).map_err(|_| TakError("녹화 글자가 손상됐어요.".into()))?;
        if format!("{:x}", Sha256::digest(&packed)) != r.hash {
            return err("녹화 내용이 손상됐어요.");
        }
        total += r.size;
        parts.push((r.size, packed));
    }
    Ok(Parts { remaining: parts.into_iter(), current: io::Cursor::new(Vec::new()) })
}

struct Parts {
    remaining: std::vec::IntoIter<(usize, Vec<u8>)>,
    current: io::Cursor<Vec<u8>>,
}

impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() { return Ok(0); }
        loop {
            let n = self.current.read(buf)?;
            if n != 0 { return Ok(n); }
            let Some((size, packed)) = self.remaining.next() else { return Ok(0) };
            let mut decoder = zstd::stream::read::Decoder::new(&packed[..])?;
            decoder.window_log_max(20)?;
            let raw = self.current.get_mut();
            raw.clear();
            decoder.take(size as u64 + 1).read_to_end(raw)?;
            if raw.len() != size {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "녹화 내용이 손상됐어요."));
            }
            validate(raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            self.current.set_position(0);
        }
    }
}

// Keep the old seal, file number and exact journal prefix with the stamp used by
// views and Progress rows. A cache miss can never authorize a changed file.
type Key = (PathBuf, file_stamp::FileStamp);
type Prefix = ((u64, u64), u64, [u8; 32]);
static OBSERVED: std::sync::Mutex<BTreeMap<Key, Prefix>> = std::sync::Mutex::new(BTreeMap::new());

fn prefix(file: &File, size: u64, verify: bool) -> Result<Prefix> {
    let len = file.metadata()?.len();
    let (fixed, _) = if verify { verify_open_seal(file)? } else { read_seal(file)? };
    let mut end = size;
    // Each tar append replaces the two zero terminator blocks.
    if v2::is_archive(file, len)? {
        let mut footer = [0; v2::BLOCK * 2];
        end = size.checked_sub(footer.len() as u64).ok_or_else(|| TakError(FULL.into()))?;
        if !verify {
            read_exact_at(file, &mut footer, end)?;
            if footer.iter().any(|&b| b != 0) { return err("TAKM2 footer"); }
        }
    }
    prefix_from(file, end, fixed)
}

fn prefix_from(file: &File, end: u64, fixed: u64) -> Result<Prefix> {
    if end < fixed || end - fixed > (v2_write::MAX_JOURNAL + 4096) as u64 { return err(FULL); }
    let mut hash = Sha256::new();
    read_file_chunks(file, fixed, end, &mut [0; 16384], |bytes| hash.update(bytes))?;
    Ok((file_stamp::number(file)?, fixed, hash.finalize().into()))
}

/// Prefix digest of an open packed archive: the footer is checked and the bytes before it are
/// hashed from the open handle. The two zero terminator blocks stay out of the digest.
fn prefix_opened(file: &File, size: u64, fixed: u64) -> Result<Prefix> {
    let mut footer = [0; v2::BLOCK * 2];
    let end = size.checked_sub(footer.len() as u64).ok_or_else(|| TakError(FULL.into()))?;
    read_exact_at(file, &mut footer, end)?;
    if footer.iter().any(|&b| b != 0) { return err("TAKM2 footer"); }
    prefix_from(file, end, fixed)
}

fn remember(path: &Path, stamp: file_stamp::FileStamp, value: Prefix) {
    let mut known = OBSERVED.lock().unwrap();
    if known.len() >= 16384 { known.pop_first(); }
    known.entry((path.to_owned(), stamp)).or_insert(value);
}

pub fn observe(path: &Path, stamp: file_stamp::FileStamp) {
    read_count::scope(read_count::Tag::Observe, || {
        if !is_takm_path(path) { return; }
        let Ok(file) = open_local(path) else { return };
        let Ok(value) = prefix(&file, stamp.0, false) else { return };
        if file.metadata().ok().map(|m| file_stamp::of(&m)) != Some(stamp) { return; }
        remember(path, stamp, value);
    });
}

/// Observe an already-open packed archive; the footer and prefix digest are read from `file`.
pub fn observe_opened(path: &Path, stamp: file_stamp::FileStamp, file: &File, archive: &v2::Archive<'_>) {
    read_count::scope(read_count::Tag::Observe, || {
        if !is_takm_path(path) { return; }
        let Ok(value) = prefix_opened(file, stamp.0, archive.fixed_len()) else { return; };
        if file.metadata().ok().map(|m| file_stamp::of(&m)) != Some(stamp) { return; }
        remember(path, stamp, value);
    });
}

/// Check the original identity and bytes as well as the new rows under the writer lock.
pub fn recording_growth(path: &Path, stamp: file_stamp::FileStamp) -> bool {
    let old = OBSERVED.lock().unwrap().get(&(path.to_owned(), stamp)).copied();
    let Some(old) = old else { return false };
    only_rows_added(path, stamp.0).unwrap_or(false)
        && File::open(path).ok().and_then(|file| prefix(&file, stamp.0, true).ok()) == Some(old)
}

/// Check the suffix only. Call recording_growth to verify the old bytes too.
pub(crate) fn only_rows_added(path: &Path, size: u64) -> Result<bool> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len <= size || len - size > v2_write::MAX_JOURNAL as u64 { return Ok(false); }
    let added = if v2::is_archive(&file, len)? {
        match v2::Archive::open(&file, len)?.added_since(size)? { Some(bytes) => bytes, None => return Ok(false) }
    } else {
        if size < read_index(&file, len)?.tail_start() { return Ok(false); }
        let mut bytes = vec![0; usize::try_from(len - size).map_err(|_| TakError(FULL.into()))?];
        read_exact_at(&file, &mut bytes, size)?;
        bytes
    };
    let Ok(text) = std::str::from_utf8(&added) else { return Ok(false) };
    Ok(text.ends_with('\n') && text.lines().all(|line| {
        let Some(r) = row(line) else { return edits::complete(line) };
        let Ok(packed) = STANDARD.decode(r.payload) else { return false };
        if format!("{:x}", Sha256::digest(&packed)) != r.hash { return false; }
        zstd::bulk::decompress(&packed, r.size).is_ok_and(|raw| raw.len() == r.size && validate(&raw).is_ok())
    }))
}

#[derive(PartialEq)]
struct Stamp {
    number: (u64, u64),
    time: file_stamp::FileStamp,
    seal: (u64, [u8; 32]),
}

fn stamp(file: &File) -> Result<Stamp> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.permissions().readonly() || file_stamp::link_count(file)? != 1 {
        return err("쓰기 가능한 단일 TAKM 파일에만 녹화할 수 있어요.");
    }
    Ok(Stamp { number: file_stamp::number(file)?, time: file_stamp::of(&meta), seal: read_seal(file)? })
}

pub(crate) fn checked_source(file: &File) -> Result<Source> {
    let len = file.metadata()?.len();
    if v2::is_archive(file, len)? {
        let archive = v2::Archive::open(file, len)?;
        archive.verify_append_body()?;
        if let Some((source, _)) = archive.motion_info()? { return Ok(source); }
        Ok(v2::legacy_index(&archive.restore_logical()?)?.source)
    } else {
        verify_open_seal(file)?;
        Ok(read_index(file, len)?.source)
    }
}

struct Pending {
    part: u64,
    elapsed: u64,
    end: bool,
    raw: Vec<u8>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static DISK_FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub struct Recording {
    path: PathBuf,
    id: String,
    source: Source,
    checked: Stamp,
    previous: Option<file_stamp::FileStamp>,
    // After our own successful write, the next new part needs no journal scan.
    position: Option<(u64, u64, u64, bool)>,
    next: u64,
    elapsed: u64,
    total: usize,
    ended: bool,
    pending: Option<Pending>,
    reason: Option<String>,
    _in_use: Option<InUse>,
}

impl Recording {
    pub fn open(path: &Path) -> Result<Self> {
        if !is_takm_path(path) { return err("TAKM 파일에서만 녹화할 수 있어요."); }
        check_tail(path).map_err(TakError)?;
        let path = canonical_target(path)?;
        if !is_takm_path(&path) { return err("TAKM 파일에서만 녹화할 수 있어요."); }
        let _lock = lock_path(&path)?;
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        let checked = stamp(&file)?;
        let source = checked_source(&file)?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| TakError("녹화 번호를 만들지 못했어요.".into()))?;
        let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
        let id = format!("{ms:016x}{:032x}", u128::from_be_bytes(random));
        let _in_use = in_use::making(&path, &id);
        Ok(Self { _in_use, path, id, source, checked, position: None, next: 0, elapsed: 0, total: 0, ended: false,
            pending: None, reason: None, previous: None })
    }

    pub fn id(&self) -> &str { &self.id }
    /// Resolved like the path a view gets from a marker save.
    pub fn path(&self) -> &Path { &self.path }
    /// Both stamps come from the same sealed file under the append lock.
    pub fn last_append(&self) -> Option<(&Path, file_stamp::FileStamp, file_stamp::FileStamp)> {
        Some((&self.path, self.previous?, self.checked.time))
    }
    pub fn failure(&self) -> Option<&str> { self.reason.as_deref() }

    pub fn append(&mut self, part: u64, elapsed: u64, raw: &[u8]) -> Result<()> {
        self.submit(part, elapsed, false, raw)
    }

    pub fn finish(&mut self, part: u64, elapsed: u64, raw: &[u8]) -> Result<()> {
        self.submit(part, elapsed, true, raw)
    }

    fn submit(&mut self, part: u64, elapsed: u64, end: bool, raw: &[u8]) -> Result<()> {
        if let Some(p) = &self.pending {
            if (part, elapsed, end, raw) != (p.part, p.elapsed, p.end, &p.raw[..]) {
                return err("먼저 저장하지 못한 녹화 조각을 다시 저장해 주세요.");
            }
        } else {
            if part > self.next || (part == self.next && (self.ended || elapsed < self.elapsed)) {
                return err("녹화 순서가 맞지 않아요.");
            }
            validate(raw)?;
            self.pending = Some(Pending { part, elapsed, end, raw: raw.into() });
        }
        self.retry()
    }

    pub fn retry(&mut self) -> Result<()> {
        let Some(p) = self.pending.take() else { return Ok(()); };
        if let Err(e) = self.write(&p) {
            self.pending = Some(p);
            self.reason = Some(e.to_string());
            return Err(e);
        }
        self.reason = None;
        if p.part == self.next {
            self.next += 1;
            self.total += p.raw.len();
            self.elapsed = p.elapsed;
            self.ended = p.end;
            if p.end { self._in_use = None; }
        }
        Ok(())
    }

    /// Preflight the entire split event under one lock. Include headers and tar padding.
    pub fn append_split(&mut self, elapsed: u64, pieces: &[Vec<u8>]) -> Result<()> {
        if self.pending.is_some() || self.ended || elapsed < self.elapsed { return err("녹화 순서가 맞지 않아요."); }
        let mut needed = 4096usize;
        let mut total = self.total;
        for bytes in pieces {
            validate(bytes)?;
            total += bytes.len();
            let encoded = zstd::bulk::compress(bytes, 3)?.len().div_ceil(3) * 4;
            if encoded > PACKED || total > TOTAL { return err(FULL); }
            needed += encoded + 1536;
        }
        let _lock = lock_path(&self.path)?;
        let before = stamp(&File::open(&self.path)?)?;
        space(before.time.0.saturating_sub(before.seal.0 + SEAL_LEN), needed, false)?;
        for bytes in pieces {
            let p = Pending { part: self.next, elapsed, end: false, raw: bytes.clone() };
            self.write_locked(&p)?;
            self.next += 1;
            self.total += bytes.len();
            self.elapsed = elapsed;
        }
        Ok(())
    }

    /// FULL occurs before commit. Replace only that pending part with a stop.
    pub fn finish_limit(&mut self, elapsed: u64, stop: &[u8]) -> Result<()> {
        if self.failure() == Some(FULL) { self.pending = None; }
        self.finish(self.next, elapsed, stop)
    }

    fn write(&mut self, p: &Pending) -> Result<()> {
        let _lock = lock_path(&self.path)?;
        self.write_locked(p)
    }

    fn write_locked(&mut self, p: &Pending) -> Result<()> {
        let packed = zstd::bulk::compress(&p.raw, 3)?;
        let hash = format!("{:x}", Sha256::digest(&packed));
        let payload = STANDARD.encode(packed);
        if payload.len() > PACKED { return err("녹화 조각이 너무 커요. 더 짧게 나눠 주세요."); }
        let kind = if p.end { "end" } else { "part" };
        let line = format!("@AR1,action,{},{},{},{kind},zstd,{},{hash},{payload},,\r\n",
            self.id, p.part, p.elapsed, p.raw.len());
        check_tail(&self.path).map_err(TakError)?;
        let file = File::open(&self.path)?;
        let before = stamp(&file)?;
        let changed = before != self.checked || before.time.1.is_none();
        if changed && checked_source(&file)? != self.source {
            return err("다른 촬영 파일로 바뀌어 녹화를 저장하지 않았어요.");
        }
        let reuse = !changed && self.next > 0 && p.part == self.next;
        let mut writer = if reuse {
            let file = OpenOptions::new().read(true).write(true)
                .append(self.position.is_none()).open(&self.path)?;
            CommentAppend { file, tail: Vec::new(), v2: self.position }
        } else {
            CommentAppend::open_checked(&self.path, true)?
        };
        if stamp(&writer.file)? != before {
            return err("저장하는 동안 파일이 바뀌었어요. 다시 시도해 주세요.");
        }
        let text = String::from_utf8_lossy(&writer.tail);
        let mut seen = if reuse { self.next } else { 0 };
        let mut sequence = true;
        let mut duplicate = false;
        visit(&text, |r| {
            if r.id == self.id {
                sequence &= r.part == seen && (!r.end || r.part == p.part || self.ended);
                seen += 1;
                duplicate |= r.part == p.part && r.elapsed == p.elapsed && r.end == p.end && r.payload == payload
                    && r.size == p.raw.len() && r.hash == hash;
            }
        });
        let mut bytes = Vec::new();
        if !sequence || seen != self.next + u64::from(duplicate && p.part == self.next) {
            return err("이전 녹화 조각이 달라졌어요.");
        }
        if !duplicate {
            if p.part != self.next { return err("이전 녹화 조각이 달라졌어요."); }
            if self.total + p.raw.len() > TOTAL { return err(FULL); }
            if !reuse && (!text.ends_with('\n') || comments::ends_in_quote(&text)) {
                if comments::ends_in_quote(&text) { bytes.push(b'"'); }
                bytes.extend_from_slice(comments::INCOMPLETE_SUFFIX.as_bytes());
                bytes.extend_from_slice(EOL.as_bytes());
            }
            bytes.extend_from_slice(line.as_bytes());
            let reserved = if p.end { 0 } else { 4096 };
            if let Some((start, at, ..)) = writer.v2 {
                space(at - start + reserved, bytes.len(), true)?;
            } else {
                space(before.time.0 - before.seal.0 - SEAL_LEN + reserved, bytes.len(), false)?;
            }
        }
        #[cfg(test)]
        if DISK_FULL.replace(false) { return Err(io::Error::from(io::ErrorKind::StorageFull).into()); }
        writer.commit(&bytes)?;
        if writer.v2.is_none() || duplicate { writer.file.sync_data()?; }
        let after = stamp(&writer.file)?;
        if after.seal != before.seal || file_stamp::number(&File::open(&self.path)?)? != before.number {
            return err("녹화를 저장하는 동안 파일이 바뀌었어요.");
        }
        self.position = writer.v2.map(|(start, _, ordinal, _)| {
            (start, after.time.0 - v2_write::END.len() as u64,
                ordinal + u64::from(!bytes.is_empty()), false)
        });
        // Publish the proof before another window can append a cut.
        observe(&self.path, after.time);
        self.previous = Some(before.time);
        self.checked = after;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hybrid_v2(dir: &crate::test_support::TempDir, name: &str) -> PathBuf {
        let path = dir.join(name);
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, &crate::sample_tak::reversed_plate_take(false), "fixture.tak", "test").unwrap();
        let mut packed = Vec::new();
        crate::takm::write_v2_from_v1(&mut packed, &legacy).unwrap();
        std::fs::write(&path, packed).unwrap();
        path
    }

    fn compact_v2(dir: &crate::test_support::TempDir) -> PathBuf {
        let path = dir.join("sample.takm");
        std::fs::write(&path, v2::compact_pair_archive(30)).unwrap();
        std::fs::write(dir.join("sample.tak"), v2::compact_pair_take(30)).unwrap();
        path
    }

    #[test]
    fn recording_appends_only_tail_on_compact_archive() {
        let dir = crate::test_support::TempDir::new("compact_actions");
        let path = compact_v2(&dir);
        crate::takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,hello,1,,x,".into()]).unwrap();
        let before = std::fs::read(&path).unwrap();
        let fixed_end = {
            let file = File::open(&path).unwrap();
            v2::Archive::open(&file, before.len() as u64).unwrap().journal().unwrap().append_offset as usize
        };
        let events = crate::takm::read_comments(&path).unwrap().events;
        assert!(!events.is_empty());
        let mut recording = Recording::open(&path).unwrap();
        let id = recording.id().to_owned();
        recording.append(0, 100, b"{\"kind\":\"a\"}\n").unwrap();
        recording.append_split(200, &[b"{\"kind\":\"b\"}\n".to_vec(), b"{\"kind\":\"c\"}\n".to_vec()]).unwrap();
        recording.finish(3, 300, b"{\"kind\":\"stop\"}\n").unwrap();
        drop(recording);
        let after = std::fs::read(&path).unwrap();
        assert_eq!(&before[..fixed_end], &after[..fixed_end], "fixed bytes and existing tail prefix");
        assert!(after.len() > before.len());
        let list = list(&path).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        assert_eq!((list[0].parts, list[0].complete, list[0].elapsed_ms), (4, true, 300));
        assert_eq!(read(&path, &id).unwrap(), b"{\"kind\":\"a\"}\n{\"kind\":\"b\"}\n{\"kind\":\"c\"}\n{\"kind\":\"stop\"}\n");
        assert_eq!(crate::takm::read_comments(&path).unwrap().events, events);
        crate::takm::verify_fixed(&path).unwrap();
        let source = dir.join("sample.tak");
        assert_eq!(crate::takm::verify::verify(&path, Some(&source)).verdict, crate::takm::verify::Verdict::Identical);
        assert_eq!(crate::takm::read_take(&path).unwrap().trajectories.len(), 2);
    }

    #[test]
    fn observe_opened_matches_observe_and_keeps_footer_check() {
        let dir = crate::test_support::TempDir::new("observe_opened");
        let path = hybrid_v2(&dir, "observe.takm");
        let file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = v2::Archive::open(&file, len).unwrap();
        let stamp = file_stamp::of(&file.metadata().unwrap());
        observe_opened(&path, stamp, &file, &archive);
        let expected = prefix(&file, stamp.0, false).unwrap();
        assert_eq!(OBSERVED.lock().unwrap().get(&(path.clone(), stamp)).copied(), Some(expected));
        // A recording append keeps the observed prefix and the growth check valid.
        let mut recording = Recording::open(&path).unwrap();
        recording.append(0, 100, b"{}\n").unwrap();
        recording.finish(1, 200, b"").unwrap();
        assert!(recording_growth(&path, stamp));
        // Non-zero footer bytes are refused by both the opened and the path prefix checks.
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] = b'!';
        let bad = dir.join("bad_footer.takm");
        std::fs::write(&bad, &bytes).unwrap();
        let bad_file = File::open(&bad).unwrap();
        let bad_archive = v2::Archive::open(&bad_file, bytes.len() as u64).unwrap();
        let bad_stamp = file_stamp::of(&bad_file.metadata().unwrap());
        assert_eq!(
            prefix_opened(&bad_file, bad_stamp.0, bad_archive.fixed_len()).unwrap_err().to_string(),
            "TAKM2 footer"
        );
        assert_eq!(prefix(&bad_file, bad_stamp.0, false).unwrap_err().to_string(), "TAKM2 footer");
        observe_opened(&bad, bad_stamp, &bad_file, &bad_archive);
        assert!(OBSERVED.lock().unwrap().get(&(bad, bad_stamp)).is_none());
    }
}
