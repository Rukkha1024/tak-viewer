//! Opaque replay snapshots. Only the editor knows their contents.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub enum EditBlock {
    None,
    Readable { revision: u64, version: u32, bytes: Vec<u8> },
    Damaged,
    Newer { version: u32 },
}

struct Block<'a> {
    length: usize,
    digest: &'a str,
    payload: &'a str,
}

fn block(data: &str) -> Option<Block<'_>> {
    if data.len() > PACKED + 128 { return None; }
    let mut f = data.split(',');
    f.next()?.parse::<u32>().ok()?;
    if f.next()? != "block" || f.next()? != "zstd" { return None; }
    let length = f.next()?.parse().ok()?;
    let digest = f.next()?;
    let payload = f.next()?;
    if length > PART || digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || payload.is_empty() || payload.len() > PACKED || payload.len() % 4 != 0
        || payload.contains('"') || f.next()? != "" || f.next()? != "" || f.next().is_some() {
        return None;
    }
    Some(Block { length, digest, payload })
}

fn header(line: &str) -> Option<(&str, u64, &str)> {
    let (id, rest) = line.strip_prefix("@AR1,edit,")?.split_once(',')?;
    if id.len() != 48 || !id.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let (revision, data) = rest.split_once(',')?;
    Some((id, revision.parse().ok()?, data))
}

pub(super) fn complete(line: &str) -> bool {
    header(line).is_some_and(|(_, n, data)| n > 0 && block(data).and_then(|b| b.unpack()).is_some())
}

pub(super) fn is_edit(line: &str) -> bool {
    header(line).is_some_and(|(_, revision, data)| revision > 0 && block(data).is_some())
}

#[derive(Default)]
struct Latest<'a> {
    recording: bool,
    line: &'a str,
    revision: u64,
    version: u32,
    block: Option<Block<'a>>,
    damaged: bool,
}

fn latest<'a>(text: &'a str, id: &str) -> Result<Latest<'a>> {
    let mut found = Latest::default();
    comments::scan_records(text, |line| {
        if let Some(action) = row(line) {
            found.recording |= action.id == id;
            return true;
        }
        if line.ends_with(comments::INCOMPLETE_SUFFIX) { return false; }
        if let Some((owner, revision, data)) = header(line) {
            if owner == id && revision >= found.revision {
                found.line = line;
                // A future codec need not have the current payload layout.
                let version = data.split(',').next().and_then(|s|s.parse::<u32>().ok()).unwrap_or_default();
                found.version = if revision == found.revision { found.version.max(version) } else { version };
                found.block = block(data);
                found.damaged = revision == found.revision || found.block.is_none();
                found.revision = revision;
            }
            return !line.contains('"');
        }
        if line.strip_prefix("@AR1,edit,").and_then(|s| s.split(',').next()) == Some(id) {
            found.damaged = true;
        }
        false
    });
    if !found.recording { return err("이 파일에서 녹화를 찾을 수 없어요."); }
    Ok(found)
}

impl Block<'_> {
    fn unpack(&self) -> Option<Vec<u8>> {
        let packed = STANDARD.decode(self.payload).ok()?;
        if format!("{:x}", Sha256::digest(&packed)) != self.digest { return None; }
        let mut decoder = zstd::stream::read::Decoder::new(&packed[..]).ok()?;
        decoder.window_log_max(20).ok()?;
        let mut bytes = Vec::new();
        decoder.take(self.length as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() == self.length).then_some(bytes)
    }
}

/// Read the highest complete revision. Never substitute an older edit on damage.
pub fn read_edits(path: &Path, id: &str, supported_version: u32) -> Result<EditBlock> {
    read_edits_at(path, id, supported_version).map(|(_, block)| block)
}

/// Return the revision and contents from one snapshot, including a damaged latest block.
pub fn read_edits_at(path: &Path, id: &str, supported_version: u32) -> Result<(u64, EditBlock)> {
    read_edits_checked(path, id, supported_version, None)
}

// Hash exactly the rows passed to the decoder, including their payloads. Under
// lock this needs neither decompression nor trust in a stored checksum.
fn snapshot<'a>(target: &Path, text: &'a str, id: &str) -> Result<(Vec<Row<'a>>, Latest<'a>, String)> {
    let rows = selected(text, id);
    let mut hash = Sha256::new();
    let path = target.as_os_str().as_encoded_bytes();
    hash.update((path.len() as u64).to_le_bytes());
    hash.update(path);
    for row in &rows {
        hash.update((row.line.len() as u64).to_le_bytes());
        hash.update(row.line.as_bytes());
    }
    Ok((rows, latest(text, id)?, format!("{:x}", hash.finalize())))
}

pub fn command_reader(path: &Path, id: &str, version: u32) -> Result<(impl Read + use<>, u64, EditBlock, String)> {
    let target = canonical_target(path)?;
    let text = read_tail_text(&target)?;
    let (rows, edit, key) = snapshot(&target, &text, id)?;
    let token = edit_token(&key, id, edit.revision, edit.line, edit.damaged);
    let (revision, block) = restore(edit, version);
    Ok((parts(rows)?, revision, block, token))
}
fn edit_token(key: &str, id: &str, revision: u64, line: &str, damaged: bool) -> String {
    let digest = Sha256::new().chain_update([damaged as u8]).chain_update(line.as_bytes()).finalize();
    format!("{id}.{revision}.{key}.{digest:x}")
}

/// Capture the command token from the very row restored by the player.
pub fn read_edits_checked(path: &Path, id: &str, supported_version: u32, token: Option<&mut String>) -> Result<(u64, EditBlock)> {
    if !is_takm_path(path) { return err("녹화 편집은 TAKM 파일에서만 열 수 있어요."); }
    let target = token.is_some().then(|| canonical_target(path)).transpose()?;
    let path = target.as_deref().unwrap_or(path);
    let text = read_tail_text(path)?;
    let edit = if let Some(token) = token {
        let (_, edit, key) = snapshot(path, &text, id)?;
        *token = edit_token(&key, id, edit.revision, edit.line, edit.damaged);
        edit
    } else { latest(&text, id)? };
    Ok(restore(edit, supported_version))
}

fn restore(latest: Latest<'_>, supported_version: u32) -> (u64, EditBlock) {
    let version = latest.version;
    let revision = latest.revision;
    let result = if version > supported_version { EditBlock::Newer { version } }
        else if latest.damaged { EditBlock::Damaged }
        else if let Some(block) = latest.block {
            match block.unpack() {
                Some(bytes) => EditBlock::Readable { revision, version, bytes },
                None => EditBlock::Damaged,
            }
        } else { EditBlock::None };
    (revision, result)
}

/// Append one snapshot after idle or at close. Return the assigned revision.
pub fn write_edits(path: &Path, id: &str, version: u32, bytes: &[u8]) -> Result<u64> {
    write_edits_after(path, id, version, bytes, None)
}

pub const OTHER_WINDOW: &str = "다른 창에서 이 녹화를 고쳤어요. 그 편집은 그대로 있어요.";
pub const RECORDING_CHANGED: &str = "녹화 내용이 바뀌어 편집을 저장하지 못했어요. 녹화가 끝난 뒤 녹화를 다시 열고 다시 편집해 주세요.";

/// `after` is the revision this editor started from or wrote last. A newer one belongs to another
/// window and stays.
pub fn write_edits_after(path: &Path, id: &str, version: u32, bytes: &[u8], after: Option<u64>) -> Result<u64> {
    write_edits_checked(path, id, version, bytes, after, None)
}

/// The file itself, if it is one that may take edits at all.
fn edit_target(path: &Path) -> Result<std::path::PathBuf> {
    if !is_takm_path(path) || path.to_string_lossy().starts_with("ssh:") {
        return err("이 컴퓨터에 있는 TAKM 파일에만 녹화 편집을 저장할 수 있어요.");
    }
    check_tail(path).map_err(TakError)?;
    let target = canonical_target(path)?;
    if !is_takm_path(&target) || in_input(&target) { return err("이 파일에는 녹화 편집을 저장할 수 없어요."); }
    Ok(target)
}

/// Could edits be saved here? Writes nothing. A file that is only busy counts as yes.
pub fn can_write_edits(path: &Path) -> bool {
    edit_target(path).is_ok_and(|target| {
        !target.metadata().is_ok_and(|m| m.permissions().readonly())
            && !std::fs::OpenOptions::new().append(true).open(&target)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    })
}

/// Check the command token under the append lock and advance it only on success.
pub fn write_edits_checked(path: &Path, id: &str, version: u32, bytes: &[u8], after: Option<u64>,
                           token: Option<&mut String>) -> Result<u64> {
    let target = edit_target(path)?;
    if bytes.len() > PART { return err("녹화 편집 내용이 너무 커요."); }
    let packed = zstd::bulk::compress(bytes, 3)?;
    let payload = STANDARD.encode(&packed);
    if payload.len() > PACKED { return err("압축한 녹화 편집 내용이 너무 커요."); }
    let _lock = if after.is_some() {
        let file = coordination_file(&target)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        loop {
            match file.try_lock() {
                Ok(()) => break file,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline =>
                    std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => return err("다른 창에서 저장 중이에요."),
            }
        }
    } else { lock_path(&target)? };
    let file = File::open(&target).map_err(|e| TakError(format!("녹화 파일을 열 수 없어요. ({e})")))?;
    let before = stamp(&file)?;
    if !v2::is_archive(&file, before.time.0)? { verify_open_seal(&file)?; }
    let mut writer = CommentAppend::open(&target)?;
    if stamp(&writer.file)? != before { return err("녹화 파일이 바뀌었어요."); }
    let text = String::from_utf8_lossy(&writer.tail);
    let (current, key) = if let Some(expected) = token.as_deref() {
        #[cfg(test)]
        let started = std::time::Instant::now();
        let (rows, current, key) = snapshot(&target, &text, id)?;
        if *expected != edit_token(&key, id, current.revision, current.line, current.damaged) {
            // The recording key precedes the edit digest in edit_token.
            if expected.rsplit('.').nth(1) != Some(key.as_str()) {
                return err(RECORDING_CHANGED);
            }
            return err(OTHER_WINDOW);
        }
        let last = rows.last().ok_or_else(|| TakError("녹화를 찾을 수 없어요.".into()))?;
        let last_ms = last.start_ms().saturating_add(last.elapsed);
        if !last.end {
            in_use::check_save(&target, id, last_ms)?;
        }
        #[cfg(test)]
        println!("locked snapshot {} bytes {:?}", text.len(), started.elapsed());
        (current, Some(key))
    } else { (latest(&text, id)?, None) };
    if current.version > version {
        return err("These edits need a newer viewer.");
    }
    if after.is_some_and(|known| known != current.revision) { return err(OTHER_WINDOW); }
    let revision = current.revision.checked_add(1).ok_or_else(|| TakError(FULL.into()))?;
    let mut line = String::new();
    let quoted = comments::ends_in_quote(&text);
    if quoted || !text.ends_with('\n') {
        if quoted { line.push('"'); }
        line.push_str(comments::INCOMPLETE_SUFFIX);
        line.push_str(EOL);
    }
    let start = line.len();
    line.push_str(&format!("@AR1,edit,{id},{revision},{version},block,zstd,{},{:x},{payload},,{EOL}",
        bytes.len(), Sha256::digest(&packed)));
    if let Some((start, at, ..)) = writer.v2 {
        space(at - start, line.len(), true)?;
    } else {
        space(writer.tail.len() as u64, line.len(), false)?;
    }
    writer.commit(line.as_bytes())?;
    if writer.v2.is_none() { writer.file.sync_data()?; }
    #[cfg(test)]
    if EDIT_FAILURE.get() == 3 { return err("last check"); }
    if file_stamp::number(&File::open(&target)?)? != before.number || read_seal(&writer.file)? != before.seal {
        return err("저장하는 동안 녹화 파일이 바뀌었어요.");
    }
    if let (Some(token), Some(key)) = (token, key) {
        *token = edit_token(&key, id, revision, &line[start..line.len() - EOL.len()], false);
    }
    Ok(revision)
}

#[test]
fn recording_snapshot_long() {
    let dir = crate::test_support::TempDir::new("long");
    let mut raw = Vec::new();
    crate::takm::write(&mut raw, &crate::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
    let mut lines = String::from("{\"kind\":\"start\",\"seq\":1,\"elapsed_ms\":0,\"details\":{\"format\":2,\"state\":{}}}\n");
    for i in 2..=10001 {
        lines += &format!("{{\"kind\":\"step\",\"seq\":{i},\"elapsed_ms\":{},\"details\":{{}}}}\n", i*360);
    }
    for archive in [false, true] {
        let path = dir.join(if archive { "two.takm" } else { "one.takm" });
        if archive {
            crate::takm::write_v2_from_v1(&mut File::create(&path).unwrap(), &raw).unwrap();
        } else { std::fs::write(&path, &raw).unwrap(); }
        let mut rec = Recording::open(&path).unwrap();
        rec.append(0, 3600360, lines.as_bytes()).unwrap();
        let stop = b"{\"kind\":\"stop\",\"seq\":10002,\"elapsed_ms\":5400000,\"details\":{}}\n";
        rec.finish(1, 5400000, stop).unwrap();
        // v0.148.0 wire bytes, substituting only this recording's ID.
        let mut expected = String::new();
        for (part, ms, kind, raw) in [(0, 3600360, "part", lines.as_bytes()), (1, 5400000, "end", stop.as_slice())] {
            let packed = zstd::bulk::compress(raw, 3).unwrap();
            expected += &format!("@AR1,action,{},{part},{ms},{kind},zstd,{},{:x},{},,\r\n",
                rec.id(), raw.len(), Sha256::digest(&packed), STANDARD.encode(packed));
        }
        assert!(read_tail_text(&path).unwrap().ends_with(&expected));
        let (_, n, _, mut token) = command_reader(&path, rec.id(), 1).unwrap();
        let now = std::time::Instant::now();
        write_edits_checked(&path, rec.id(), 1, b"{}", Some(n), Some(&mut token)).unwrap();
        println!("archive={archive} total save {:?}", now.elapsed());
        assert_eq!(token, command_reader(&path, rec.id(), 1).unwrap().3);
    }
}

#[test]
fn recording_snapshot_growth() {
    snapshot_change(false);
}

#[cfg(windows)]
#[test]
fn recording_snapshot_case() {
    snapshot_change(true);
}

#[cfg(test)]
fn snapshot_change(case: bool) {
    let dir = crate::test_support::TempDir::new("growth");
    let path = dir.join("A.takm");
    let mut raw = Vec::new();
    crate::takm::write(&mut raw, &crate::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
    std::fs::write(&path, raw).unwrap();
    let mut rec = Recording::open(&path).unwrap();
    rec.append(0, 3000, b"{}\n").unwrap();
    let mut token = String::new();
    read_edits_checked(&path, rec.id(), 1, Some(&mut token)).unwrap();
    let id = rec.id().to_owned();
    let target = if case {
        drop(rec);
        let other = dir.join("a.takm");
        if other.exists() {
            let mut alias = String::new();
            read_edits_checked(&other, &id, 1, Some(&mut alias)).unwrap();
            assert_eq!(token, alias);
        }
        std::fs::rename(&path, dir.join("backup.takm")).unwrap();
        std::fs::copy(dir.join("backup.takm"), &other).unwrap();
        other
    } else {
        rec.finish(1, 9000, b"{}\n").unwrap();
        path
    };
    let before = std::fs::read(&target).unwrap();
    assert!(write_edits_checked(&target, &id, 1, b"old", Some(0), Some(&mut token)).is_err());
    assert!(before == std::fs::read(&target).unwrap());
}

#[test]
fn recording_append_failures() {
    use crate::{takm, test_support::TempDir};
    for archive in [false, true] {
        for failure in 1..=3 {
            let dir = TempDir::new("edit_fault");
            let path = dir.join("test.takm");
            let mut raw = Vec::new();
            takm::write(&mut raw, &crate::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
            if archive {
                takm::write_v2_from_v1(&mut File::create(&path).unwrap(), &raw).unwrap();
            } else { std::fs::write(&path, raw).unwrap(); }
            let markers = || format!("{:?}", takm::read_take(&path).unwrap().trajectories);
            let old = markers();
            takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,hello,1,,x,".into()]).unwrap();
            let comments = || takm::read_comments(&path).unwrap().events;
            let events = comments();
            assert!(!events.is_empty());
            let mut recording = Recording::open(&path).unwrap();
            recording.finish(0, 3000, b"{}\n").unwrap();
            let id = recording.id();
            let save = |n, bytes: &[u8]| write_edits_after(&path, id, 1, bytes, Some(n));
            save(0, b"old").unwrap();
            EDIT_FAILURE.set(failure);
            let error = save(1, b"new").unwrap_err();
            EDIT_FAILURE.set(0);
            assert_eq!(read(&path, id).unwrap(), b"{}\n");
            assert_eq!(comments(), events);
            assert_eq!(markers(), old);
            let (n, edit) = read_edits_at(&path, id, 1).unwrap();
            println!("archive={archive} fault={failure} {error} revision={n} {edit:?}");
            let (expected, bytes) = if failure == 1 { (1, b"old") } else { (2, b"new") };
            assert_eq!(n, expected);
            assert_eq!(edit, EditBlock::Readable { revision:n, version:1, bytes:bytes.to_vec() });
            assert!(takm::read_tail_text(&path).unwrap().contains(&STANDARD.encode(zstd::bulk::compress(b"old", 3).unwrap())));
            assert_eq!(save(n, b"next").unwrap(), n + 1);
        }
    }
}

#[test]
fn edits_append_only_tail_on_compact_archive() {
    let dir = crate::test_support::TempDir::new("compact_edits");
    let path = dir.join("sample.takm");
    std::fs::write(&path, v2::compact_pair_archive(30)).unwrap();
    let source = dir.join("sample.tak");
    std::fs::write(&source, v2::compact_pair_take(30)).unwrap();
    crate::takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,hello,1,,x,".into()]).unwrap();
    let events = crate::takm::read_comments(&path).unwrap().events;
    assert!(!events.is_empty());
    assert!(can_write_edits(&path));
    let mut recording = Recording::open(&path).unwrap();
    recording.finish(0, 3000, b"{}\n").unwrap();
    let id = recording.id().to_owned();
    drop(recording);
    let before = std::fs::read(&path).unwrap();
    let fixed_end = {
        let file = File::open(&path).unwrap();
        v2::Archive::open(&file, before.len() as u64).unwrap().journal().unwrap().append_offset as usize
    };
    let mut token = String::new();
    let (revision, block) = read_edits_checked(&path, &id, 1, Some(&mut token)).unwrap();
    assert_eq!((revision, block), (0, EditBlock::None));
    assert_eq!(write_edits_checked(&path, &id, 1, b"edit-one", Some(0), Some(&mut token)).unwrap(), 1);
    let after = std::fs::read(&path).unwrap();
    assert_eq!(&before[..fixed_end], &after[..fixed_end], "fixed bytes and existing tail prefix");
    assert!(after.len() > before.len());
    let mut reopened = String::new();
    let (revision, block) = read_edits_checked(&path, &id, 1, Some(&mut reopened)).unwrap();
    assert_eq!(revision, 1);
    assert_eq!(block, EditBlock::Readable { revision: 1, version: 1, bytes: b"edit-one".to_vec() });
    assert_eq!(reopened, token);
    assert_eq!(read(&path, &id).unwrap(), b"{}\n");
    assert_eq!(crate::takm::read_comments(&path).unwrap().events, events);
    assert!(can_write_edits(&path));
    crate::takm::verify_fixed(&path).unwrap();
    assert_eq!(crate::takm::verify::verify(&path, Some(&source)).verdict, crate::takm::verify::Verdict::Identical);
}
