//! A removed recording leaves one mark where its first row was, so every number stays.
//! The mark is an edit row, revision 1, of a recording that started at time zero, with the number as
//! its random half. Viewers since 0.134.0 pass over it.
use super::*;
use std::ops::Range;

/// The recording that a mark names: a start at time zero, then the number.
const HEAD: &str = "@AR1,edit,0000000000000000000000000000000000000000";
/// Behind the number. A damaged mark still has this or `HEAD` whole.
pub(crate) const BEHIND: &str = ",1,0,block,zstd,8,";
const DIGITS: usize = 8;

/// The number stands in the row twice, and a checksum tells which one is right after damage.
fn mark(number: usize) -> String {
    // One raw zstd block, written out so that every version makes the same bytes.
    let packed = [&[0x28, 0xb5, 0x2f, 0xfd, 0x20, DIGITS as u8, 0x41, 0, 0], format!("{number:08x}").as_bytes()].concat();
    format!("{HEAD}{number:08x}{BEHIND}{:x},{},,{EOL}", Sha256::digest(&packed), STANDARD.encode(&packed))
}

/// Numbers of removed recordings in `line`, with their places in `text`. One damaged character
/// changes nothing, also when it breaks the line or takes a line break away.
pub(super) fn marks(text: &str, line: &str) -> Vec<(usize, Range<usize>)> {
    let base = line.as_ptr() as usize - text.as_ptr() as usize;
    let before = |at: usize| text[..at].char_indices().rev().nth(HEAD.len() + DIGITS - 1).map(|(at, _)| at);
    let mut starts: Vec<_> = line.match_indices(HEAD).map(|(at, _)| base + at)
        .chain(line.match_indices(BEHIND).filter_map(|(at, _)| before(base + at))).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut found: Vec<_> = starts.into_iter().filter_map(|start| read_mark(&text[start..]).map(|(n, len)| (n, start..start + len))).collect();
    // The first form had no second number.
    if found.is_empty() && edits::complete(line) {
        let number = line.strip_prefix(HEAD).and_then(|s| u32::from_str_radix(s.get(..DIGITS)?, 16).ok()).filter(|&n| n > 0);
        found.extend(number.map(|n| (n as usize, base..end_of_line(text, base + line.len()))));
    }
    found
}

/// Nothing but a mark, damaged or not.
pub(crate) fn is_mark(text: &str, line: &str) -> bool {
    let start = line.as_ptr() as usize - text.as_ptr() as usize;
    marks(text, line).iter().any(|(_, at)| at.end >= start + line.len())
}

fn read_mark(text: &str) -> Option<(usize, usize)> {
    let len = mark(1).len() - EOL.len();
    let window: Vec<char> = text.chars().take(len).collect();
    if window.len() < len { return None; }
    let part = |from: usize, len: usize| window[from..from + len].iter().collect::<String>();
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().map(|n| n as usize);
    let second = STANDARD.decode(part(HEAD.len() + DIGITS + BEHIND.len() + 65, 24)).ok()
        .and_then(|b| hex(std::str::from_utf8(b.get(9..)?).ok()?));
    let number = [hex(&part(HEAD.len(), DIGITS)), second].into_iter().flatten()
        .find(|&n| n > 0 && near(&mark(n).chars().take(len).collect::<Vec<_>>(), &window))?;
    Some((number, end_of_line(text, window.iter().map(|c| c.len_utf8()).sum())))
}

/// Also over one damaged character of the line break, up to the next row.
fn end_of_line(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    let near = |found: Option<usize>| found.filter(|&n| rest[..n].chars().count() < 3);
    at + near(rest.find('\n').map(|n| n + 1)).or(near(rest.find("@AR1,"))).unwrap_or(0)
}

/// A journal with other rows. The bytes before `from` are as they were.
pub(crate) struct Changed {
    pub tail: Vec<u8>,
    pub from: usize,
}

/// All rows of one removed recording, in their order.
#[derive(Clone, Debug)]
pub(crate) struct Taken { number: usize, rows: Vec<u8> }

/// One letter per byte, so places also fit where a crash cut a letter in half.
fn letters(raw: &[u8]) -> String {
    raw.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect()
}

/// Rows of every kind, also of kinds that only a later viewer knows, rows with one damaged character
/// and pieces that a crash left.
fn belongs(line: &str, id: &str) -> bool {
    let wanted: Vec<_> = id.chars().collect();
    let head = |piece: &str| piece.as_bytes()[..piece.len().min(66)].windows(id.len())
        .any(|w| w.iter().zip(id.as_bytes()).filter(|(a, b)| a != b).nth(1).is_none());
    joined(line).any(|piece| head(piece) || damaged(piece).is_some_and(|found| near(&found, &wanted)))
        || line.strip_prefix("@AR1,").and_then(|s| s.split_once(',')).and_then(|(_, s)| s.split(',').next())
            // A shorter field can be a number of a kind that only a later viewer knows.
            .is_some_and(|part| part.len() >= 8 && id.starts_with(part))
        // Two pieces in one line, after two crashes in a row.
        || !is_row(line) && line.starts_with("@AR1,") && line.contains(id)
}

/// Each complete line that can hold recording rows, with its place including the line end.
fn lines<'a>(text: &'a str, mut each: impl FnMut(Range<usize>, &'a str)) {
    comments::scan_records(text, |line| {
        let start = line.as_ptr() as usize - text.as_ptr() as usize;
        let end = text[start..].find('\n').map_or(text.len(), |n| start + n + 1);
        each(start..end, line);
        is_row(line)
    });
}

/// Put other bytes in the place of some ranges.
fn splice(raw: &[u8], mut parts: Vec<(Range<usize>, Vec<u8>)>) -> Changed {
    parts.sort_unstable_by_key(|(at, _)| at.start);
    let mut tail = Vec::with_capacity(raw.len());
    let mut done = 0;
    for (at, new) in &parts {
        tail.extend_from_slice(&raw[done..at.start]);
        tail.extend_from_slice(new);
        done = at.end;
    }
    tail.extend_from_slice(&raw[done..]);
    Changed { tail, from: parts.first().map_or(raw.len(), |(at, _)| at.start) }
}

pub(crate) fn without(raw: &[u8], gone: &[Info]) -> Result<(Changed, Vec<Taken>)> {
    let (changed, taken, all) = cut(raw, gone);
    let kept: Vec<_> = list_text(raw).into_iter().filter(|r| !gone.contains(r)).collect();
    if !all || !same_comments(raw, &changed.tail) || list_text(&changed.tail) != kept {
        return err("녹화 줄이 손상돼서 이 녹화만 떼어 낼 수 없어요.");
    }
    Ok((changed, taken))
}

/// Every line that has to do with `gone` leaves, and what damage glued to it. True when each of them
/// had a row that counts.
pub(crate) fn cut(raw: &[u8], gone: &[Info]) -> (Changed, Vec<Taken>, bool) {
    let text = letters(raw);
    let mut taken: Vec<_> = gone.iter().map(|r| Taken { number: r.number, rows: Vec::new() }).collect();
    let mut seen = vec![false; gone.len()];
    let mut parts = Vec::new();
    lines(&text, |at, line| {
        let Some(n) = gone.iter().position(|r| belongs(line, &r.id)) else { return };
        // Glued pieces of two recordings hold nothing readable and could come back in a wrong order.
        if joined(line).count() == 1 { taken[n].rows.extend_from_slice(&raw[at.clone()]); }
        // The rows that `entries` counts.
        let id: Vec<_> = gone[n].id.chars().collect();
        let numbered = row(line).is_some() || joined(line).filter_map(damaged).any(|found| near(&found, &id));
        let first = numbered && !std::mem::replace(&mut seen[n], true);
        parts.push((at, if first { mark(gone[n].number).into_bytes() } else { Vec::new() }));
    });
    // A crash can leave the last line without its end.
    let last = text.rfind('\n').map_or(0, |n| n + 1);
    if gone.iter().any(|r| belongs(&text[last..], &r.id)) && !comments::ends_in_quote(&text[..last]) {
        parts.push((last..raw.len(), Vec::new()));
    }
    (splice(raw, parts), taken, !seen.contains(&false))
}

/// Back in the places that the marks kept. None when a mark is not there.
pub(crate) fn with(raw: &[u8], taken: &[Taken]) -> Option<Changed> {
    let text = letters(raw);
    let mut parts = Vec::new();
    lines(&text, |_, line| {
        for (n, at) in marks(&text, line) {
            let Some(t) = taken.iter().find(|t| t.number == n) else { continue };
            // A mark that a break cut in two is met twice.
            if !parts.iter().any(|(other, _): &(Range<usize>, _)| *other == at) { parts.push((at, t.rows.clone())); }
        }
    });
    if parts.len() != taken.len() { return None; }
    let changed = splice(raw, parts);
    same_comments(raw, &changed.tail).then_some(changed)
}

pub(crate) fn list_text(raw: &[u8]) -> Vec<Info> { entries(&String::from_utf8_lossy(raw)) }

fn same_comments(a: &[u8], b: &[u8]) -> bool {
    let read = |raw| comments::parse(&String::from_utf8_lossy(raw)).events;
    read(a) == read(b)
}

/// Recordings of `tail`, as a window keeps it, that were removed from its file since.
pub(crate) fn gone_in(tail: &[u8], file: &[u8]) -> Vec<Info> {
    let there = list_text(file);
    let gone = numbers(file);
    list_text(tail).into_iter().filter(|r| gone.contains(&r.number) && !there.iter().any(|t| t.id == r.id)).collect()
}

/// Numbers of the removed recordings.
fn numbers(raw: &[u8]) -> Vec<usize> {
    let mut gone = Vec::new();
    let text = letters(raw);
    lines(&text, |_, line| gone.extend(marks(&text, line).into_iter().map(|(n, _)| n)));
    gone
}

/// Recordings that left a file, noticed while it was still there. With the real path: a copy of the
/// same take has the same IDs and keeps its own.
static NOTICED: std::sync::Mutex<Vec<(std::path::PathBuf, Source, String)>> = std::sync::Mutex::new(Vec::new());

/// Compare two reads of one file by this window. `before`: number and ID of its recordings at the
/// read before this one, `now`: at this one. Its removed ones stay away from a save from memory when the file is gone.
pub fn notice_removed(path: &Path, before: &[(usize, String)], now: &[(usize, String)]) -> Result<()> {
    #[cfg(feature = "test-support")]
    let _done = Compared(path);
    let there = |id: &str| now.iter().any(|(_, known)| known == id);
    let lock = || NOTICED.lock().unwrap_or_else(|e| e.into_inner());
    let real = crate::takm::canonical_target(path)?;
    lock().retain(|(file, _, id)| *file != real || !there(id));
    let mut missing: Vec<_> = before.iter().filter(|(_, id)| !there(id)).collect();
    if missing.is_empty() { return Ok(()); }
    let gone = numbers(read_tail_text(path)?.as_bytes());
    // Another file under this name has no number row for them.
    missing.retain(|(number, _)| gone.contains(number));
    if missing.is_empty() { return Ok(()); }
    let source = checked_source(&File::open(path)?)?;
    let mut noticed = lock();
    for (_, id) in missing {
        let row = (real.clone(), source.clone(), id.clone());
        if !noticed.contains(&row) { noticed.push(row); }
    }
    Ok(())
}

#[cfg(feature = "test-support")]
static COMPARED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
#[cfg(feature = "test-support")]
struct Compared<'a>(&'a Path);
#[cfg(feature = "test-support")]
impl Drop for Compared<'_> { fn drop(&mut self) { if let Ok(real) = crate::takm::canonical_target(self.0) { COMPARED.lock().unwrap().push(real); } } }

/// For tests that wait for it: how often two reads of this file were compared, and what is noted.
#[cfg(feature = "test-support")]
pub fn notices(path: &Path) -> (usize, Vec<String>) {
    let Ok(real) = crate::takm::canonical_target(path) else { return Default::default() };
    let noted = NOTICED.lock().unwrap().iter().filter(|(file, ..)| *file == real).map(|(.., id)| id.clone()).collect();
    (COMPARED.lock().unwrap().iter().filter(|p| **p == real).count(), noted)
}

/// Recordings of `tail` that were seen leaving this file of this take.
pub(crate) fn noticed(tail: &[u8], path: &Path, take: &Source) -> Vec<Info> {
    let noticed = NOTICED.lock().unwrap_or_else(|e| e.into_inner());
    if noticed.is_empty() { return Vec::new(); }
    list_text(tail).into_iter().filter(|r| noticed.iter().any(|(file, source, id)| file == path && source == take && *id == r.id)).collect()
}

/// Any one byte of a mark or of the line breaks around it. Every number stays, and what was taken
/// out finds its place again.
#[test]
fn a_damaged_mark_keeps_every_number() {
    let id = |n: u32| format!("{:016x}{}", 1_798_382_546_513u64 + n as u64, &format!("{:x}", Sha256::digest(n.to_le_bytes()))[..32]);
    let line = |n: u32, part: u32, end: &str| format!("@AR1,action,{},{part},{},{end},zstd,3,{:064x},AAAA,,\r\n", id(n), part * 5000, 7);
    let comment = "2026-01-01T00:00:00+00:00,add,5,M,1,2,,\"a, b\",1,,x,\r\n";
    let raw = [line(1, 0, "end"), line(2, 0, "part"), line(3, 0, "end"), line(2, 1, "end"), comment.into(), line(4, 0, "end")].concat();
    let gone: Vec<_> = list_text(raw.as_bytes()).into_iter().filter(|r| [2, 4].contains(&r.number)).collect();
    let (changed, taken) = without(raw.as_bytes(), &gone).unwrap();
    let whole = [&changed.tail[..], line(5, 0, "end").as_bytes(), line(6, 0, "end").as_bytes()].concat();
    let want: Vec<_> = [6, 5, 3, 1].map(|n| (n as usize, id(n))).into();
    let numbers = |raw: &[u8]| list_text(raw).into_iter().map(|r| (r.number, r.id)).collect::<Vec<_>>();
    assert_eq!(numbers(&whole), want);
    let text = letters(&whole);
    let (mut wrong, mut lost, mut tried) = (Vec::new(), Vec::new(), 0);
    for (start, _) in text.match_indices(HEAD) {
        // The break before it and its own.
        for at in start - 2..start + mark(1).len() {
            for new in 0..=255u8 {
                if new == whole[at] { continue; }
                // Opens a quoted field of the Comment before it, as anywhere behind a Comment.
                if at < start && new == b'"' && text[..start].ends_with("x,\r\n") { continue; }
                tried += 1;
                let mut bytes = whole.clone();
                bytes[at] = new;
                let found = numbers(&bytes);
                // A row that lost its line break cannot be read, but takes no other number.
                if want.iter().any(|w| found.iter().any(|f| f.1 == w.1 && f != w)) || found.iter().any(|f| !want.contains(f)) || found.len() + 1 < want.len() {
                    wrong.push((at - start, new));
                }
                // Without its line break the Comment before is damaged too. Undo then leaves the file alone.
                let glued = at + 1 == start && text[..start].ends_with("x,\r\n");
                if found == want && !glued && !with(&bytes, &taken).is_some_and(|c| numbers(&c.tail).len() == 6) { lost.push((at - start, new)); }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {tried}: {:?}", wrong.len(), &wrong[..wrong.len().min(30)]);
    assert!(lost.is_empty(), "{} of {tried}: {:?}", lost.len(), &lost[..lost.len().min(30)]);
}
