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
    if !is_takm_path(path) { return err("녹화 편집은 TAKM 파일에서만 열 수 있어요."); }
    let text = read_tail_text(path)?;
    let latest = latest(&text, id)?;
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
    Ok((revision, result))
}

/// Append one snapshot after idle or at close. Return the assigned revision.
pub fn write_edits(path: &Path, id: &str, version: u32, bytes: &[u8]) -> Result<u64> {
    write_edits_after(path, id, version, bytes, None)
}

pub const OTHER_WINDOW: &str = "다른 창에서 이 녹화를 고쳤어요. 그 편집은 그대로 있어요.";

/// `after` is the revision this editor started from or wrote last. A newer one belongs to another
/// window and stays.
pub fn write_edits_after(path: &Path, id: &str, version: u32, bytes: &[u8], after: Option<u64>) -> Result<u64> {
    if !is_takm_path(path) || path.to_string_lossy().starts_with("ssh:") {
        return err("이 컴퓨터에 있는 TAKM 파일에만 녹화 편집을 저장할 수 있어요.");
    }
    check_tail(path).map_err(TakError)?;
    let target = canonical_target(path)?;
    if !is_takm_path(&target) || in_input(&target) { return err("이 파일에는 녹화 편집을 저장할 수 없어요."); }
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
    let current = latest(&text, id)?;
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
    line.push_str(&format!("@AR1,edit,{id},{revision},{version},block,zstd,{},{:x},{payload},,{EOL}",
        bytes.len(), Sha256::digest(&packed)));
    if let Some((start, at, ..)) = writer.v2 {
        space(at - start, line.len(), true)?;
    } else {
        space(writer.tail.len() as u64, line.len(), false)?;
    }
    writer.commit(line.as_bytes())?;
    if writer.v2.is_none() { writer.file.sync_data()?; }
    if file_stamp::number(&File::open(&target)?)? != before.number || read_seal(&writer.file)? != before.seal {
        return err("저장하는 동안 녹화 파일이 바뀌었어요.");
    }
    Ok(revision)
}
