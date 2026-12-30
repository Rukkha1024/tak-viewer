//! Server-side writes. All callers run on the SSH worker; no local paths or caches.
use super::{CancelToken, RemoteSession, RemoteSource, Result, source_identity};
use crate::{comments, edit, tak};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};

#[derive(Clone, Debug)]
pub struct RemoteEditStreams {
    pub nodes: Arc<[u8]>,
    pub channels: Arc<[u8]>,
    pub metadata: Arc<[u8]>,
}
impl RemoteEditStreams {
    pub fn prepare(&self, path: &Path, file_size: usize) -> Result<(edit::PreparedInput, tak::Take)> {
        self.prepare_parts(path, file_size, &self.nodes, &self.channels)
    }
    fn prepare_parts(&self, path: &Path, file_size: usize, nodes: &[u8], channels: &[u8])
        -> Result<(edit::PreparedInput, tak::Take)>
    {
        let streams = ["Nodes.dat", "Channels.dat", "MetaData.dat"].into_iter().enumerate()
            .map(|(index, name)| edit::StreamRef { index, name: name.into() }).collect();
        edit::PreparedInput::read_from_streams(path, file_size, nodes, channels, &self.metadata, streams)
            .map_err(|e| e.to_string())
    }
    pub fn serialize(&self, snapshot: &edit::DocumentSnapshot) -> Result<(Vec<u8>, Vec<u8>)> {
        let (nodes, channels) = edit::save::serialize_markers(snapshot, &self.nodes, &self.channels)
            .map_err(|e| e.to_string())?;
        if snapshot.definition_prefix().is_some() || nodes.get(..5) != self.nodes.get(..5) {
            let size = nodes.len() + channels.len() + self.metadata.len();
            let (parsed, _) = self.prepare_parts(Path::new("remote.takm"), size, &nodes, &channels)?;
            parsed.verify_saved_markers(snapshot).map_err(|e| e.to_string())?;
        }
        Ok((nodes, channels))
    }
}

pub struct RemoteEditTarget {
    pub source: RemoteSource,
    pub destination: String,
    pub existing: bool,
    pub imported: Option<(Vec<u8>, u64)>,
}

/// A write that the server checked. One it did not check is an error.
#[derive(Clone, Debug)]
pub struct RemoteWriteOutcome {
    pub source: RemoteSource,
    pub path: String,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub fixed_len: u64,
    pub existing: bool,
    pub imported_comments: u64,
}
#[derive(Clone, Debug)]
pub struct RemoteProgress {
    pub source: RemoteSource,
    pub value: Option<i64>,
}

impl RemoteSession {
    pub fn progress_batch(&mut self, paths: &[String], cancel: &CancelToken) -> Result<Vec<Option<RemoteProgress>>> {
        if !(1..=16).contains(&paths.len()) || paths.iter().any(|path| path.len() > 32768) {
            return Err("Invalid progress batch".into());
        }
        let (header, blocks) = self.transport.request(json!({"op":"progress_batch", "paths":paths}), cancel)?;
        let rows = header["rows"].as_array().filter(|r| r.len() == paths.len() && blocks.is_empty())
            .ok_or("Invalid progress batch response")?;
        rows.iter().zip(paths).map(|(row, path)| {
            if row.is_null() { return Ok(None); }
            let value = match row.get("value") {
                Some(Value::Null) => None,
                Some(n) => Some(n.as_i64().ok_or("Invalid progress value")?),
                None => return Err("Missing progress value".into()),
            };
            let compact = row["compact"] == true;
            let source = RemoteSource { host: self.host.clone(), path: path.clone(), identity: source_identity(row)?, compact: compact.then(|| Arc::new(super::compact::CompactContext::flag_only())) };
            Ok(Some(RemoteProgress { source, value }))
        }).collect()
    }

    pub fn write_progress(&mut self, source: &RemoteSource, before: Option<i64>, after: Option<i64>,
                          cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        self.check_write_host(source)?;
        if !crate::takm::is_takm_path(Path::new(&source.path)) {
            return Err("진행 상태는 TAKM에서만 바꿀 수 있어요.".into());
        }
        if source.is_compact() {
            return self.compact_progress(source, before, after, cancel);
        }
        let outcome = self.request_write(json!({"op":"takm_progress", "path":source.path,
            "expected_identity":source.identity, "before":before, "after":after,
            "max_bytes":self.config.maximum_payload_bytes}), cancel)?;
        if outcome.existing || outcome.source_bytes != source.file_size() {
            return Err("Invalid progress write response".into());
        }
        Ok(outcome)
    }
    /// The helper owns directory traversal, sibling naming and legacy CSV filtering.
    pub fn edit_target(&mut self, path: &str, listing: bool, adding: bool, cancel: &CancelToken) -> Result<RemoteEditTarget> {
        let (header, mut blocks) = self.transport.request(json!({"op":"edit_target", "path":path,
            "listing":listing, "import_comments":adding, "max_bytes":self.config.maximum_payload_bytes}), cancel)?;
        let field = |key: &str| header[key].as_str().filter(|s| !s.is_empty())
            .map(str::to_owned).ok_or_else(|| format!("Invalid remote {key}"));
        let compact = header["compact"] == true;
        let source = RemoteSource { host:self.host.clone(), path:field("path")?, identity:source_identity(&header)?, compact: compact.then(|| Arc::new(super::compact::CompactContext::flag_only())) };
        let destination = field("destination")?;
        let existing = header["existing"].as_bool().ok_or("Missing sibling status")?;
        let imported = if adding && !existing && destination != source.path {
            let floor = header["next_comment_id"].as_u64().filter(|n| *n > 0).ok_or("Invalid Comment ID floor")?;
            Some((blocks.pop().ok_or("Missing imported Comments")?, floor))
        } else { None };
        if !blocks.is_empty() { return Err("Unexpected server preview data".into()); }
        Ok(RemoteEditTarget { source, destination, existing, imported })
    }

    pub fn stat(&mut self, path: &str, cancel: &CancelToken) -> Result<RemoteSource> {
        let (header, blocks) = self.transport.request(json!({"op":"stat", "path":path,"max_bytes":self.config.maximum_payload_bytes}), cancel)?;
        if !blocks.is_empty() { return Err("Invalid remote stat response".into()); }
        Ok(RemoteSource { host:self.host.clone(), path:path.into(), identity:source_identity(&header)?, compact: None })
    }
    /// Request after publishing markers. Legacy Comment sidecar scanning must never
    /// delay the initial marker response; keep Comment creation gated until this returns.
    pub fn comment_id_floor(&mut self, source: &RemoteSource, cancel: &CancelToken) -> Result<u64> {
        self.check_write_host(source)?;
        let (header, blocks) = self.transport.request(json!({"op":"comment_ids", "path":source.path,"expected_identity":source.identity,
            "max_bytes":self.config.maximum_payload_bytes}), cancel)?;
        if !blocks.is_empty() || source_identity(&header)? != source.identity { return Err("Invalid remote Comment ID response".into()); }
        header["next_comment_id"].as_u64().filter(|n| *n > 0).ok_or_else(|| "Invalid remote Comment ID floor".into())
    }
    pub fn convert(&mut self, source: &RemoteSource, cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        self.finish_write("takm_convert", source, cancel)
    }
    pub fn append(&mut self, source: &RemoteSource, events: &[comments::Event], cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        self.send_patch(source, None, events, false, cancel)?
    }
    pub fn save_patch(&mut self, source: &RemoteSource, snapshot: &edit::DocumentSnapshot, streams: &RemoteEditStreams,
        events: &[comments::Event], cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        if source.is_compact() {
            let _ = streams;
            return self.compact_save_patch(source, Some(snapshot), None, events, None, false, cancel)?;
        }
        let (nodes, channels) = streams.serialize(snapshot)?;
        self.save_patch_parts(source, &nodes, &channels, events, cancel)
    }
    pub fn save_patch_parts(&mut self, source: &RemoteSource, nodes: &[u8], channels: &[u8], events: &[comments::Event], cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        if source.is_compact() {
            return self.compact_save_patch(source, None, Some((nodes, channels)), events, None, false, cancel)?;
        }
        self.send_patch(source, Some((nodes, channels)), events, false, cancel)?
    }
    /// Save a compact server file under another name in the same folder.
    pub fn save_patch_as(&mut self, source: &RemoteSource, snapshot: &edit::DocumentSnapshot,
        streams: &RemoteEditStreams, events: &[comments::Event], destination: &str, cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        if !source.is_compact() {
            return Err("이 파일은 다른 이름으로 서버에 저장할 수 없어요.".into());
        }
        let _ = streams;
        self.compact_save_patch(source, Some(snapshot), None, events, Some(destination), false, cancel)?
    }
    /// Outer error: upload stopped before publication was requested. Inner result:
    /// the final reply may be lost after replacement. None selects journal append.
    pub fn submit_patch(&mut self, source: &RemoteSource, streams: Option<(&[u8], &[u8])>,
        events: &[comments::Event], cancel: &CancelToken) -> Result<Result<RemoteWriteOutcome>> {
        if source.is_compact() {
            return self.compact_save_patch(source, None, streams, events, None, true, cancel);
        }
        self.send_patch(source, streams, events, true, cancel)
    }
    fn send_patch(&mut self, source: &RemoteSource, streams: Option<(&[u8], &[u8])>,
        events: &[comments::Event], command: bool, cancel: &CancelToken) -> Result<Result<RemoteWriteOutcome>> {
        let (nodes, channels) = streams.unwrap_or_default();
        let events = events.iter().map(comments::encode).collect::<String>().into_bytes();
        self.upload_patch(source, &[nodes, channels, &events], cancel)?;
        let op = if streams.is_some() { "takm_save_patch" } else { "takm_append" };
        Ok(self.publish(op, source, command, cancel))
    }
    fn upload_patch(&mut self, source: &RemoteSource, parts: &[&[u8]; 3], cancel: &CancelToken) -> Result<()> {
        self.check_write_host(source)?;
        let maximum = self.config.maximum_payload_bytes;
        if parts.iter().try_fold(0usize, |n,p| n.checked_add(p.len())).is_none_or(|n| n > maximum) {
            return Err("payload_too_large: SSH edit patch exceeds payload limit".into());
        }
        self.transport.request(json!({"op":"patch_begin", "path":source.path,"expected_identity":source.identity,"max_bytes":maximum,
            "part_lengths":parts.map(|p|p.len())}), cancel)?;
        const CHUNK: usize = 128 << 10;
        for (part, bytes) in parts.iter().enumerate() {
            for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
                let mut hex = String::with_capacity(chunk.len()*2);
                const DIGITS: &[u8] = b"0123456789abcdef";
                for byte in chunk { hex.push(DIGITS[(byte >> 4) as usize] as char); hex.push(DIGITS[(byte & 15) as usize] as char); }
                self.transport.request(json!({"op":"patch_chunk", "path":source.path,"expected_identity":source.identity,"max_bytes":maximum,
                    "part":part,"offset":i*CHUNK,"hex":hex}), cancel)?;
            }
        }
        Ok(())
    }
    fn check_write_host(&self, source: &RemoteSource) -> Result<()> {
        if source.host != self.host { return Err("Remote source belongs to another SSH host".into()); }
        Ok(())
    }
    fn finish_write(&mut self, operation: &str, source: &RemoteSource, cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        self.publish(operation, source, false, cancel)
    }
    fn publish(&mut self, operation: &str, source: &RemoteSource, command: bool, cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        self.check_write_host(source)?;
        let mut request = json!({"op":operation,"path":source.path,"expected_identity":source.identity,
            "max_bytes":self.config.maximum_payload_bytes, "takm_layout":if self.archive_writes { 2 } else { 1 }});
        if command { request["verify_published"] = json!(true); }
        self.request_write(request, cancel)
    }
    fn request_write(&mut self, request: Value, cancel: &CancelToken) -> Result<RemoteWriteOutcome> {
        let (header, blocks) = self.transport.request(request, cancel)?;
        if !blocks.is_empty() || header["verified"] != true { return Err("Remote write was not verified".into()); }
        let number = |key: &str| header[key].as_u64().ok_or_else(||format!("Invalid remote write {key}"));
        let path = header["path"].as_str().ok_or("Invalid remote write path")?.to_owned();
        let compact = header["compact"] == true;
        let remote_source = RemoteSource { host:self.host.clone(), path:path.clone(), identity:source_identity(&header)?, compact: compact.then(|| Arc::new(super::compact::CompactContext::flag_only())) };
        Ok(RemoteWriteOutcome { source:remote_source, path, source_bytes:number("source_bytes")?,output_bytes:number("output_bytes")?,fixed_len:number("fixed_len")?,
            existing:header["existing"].as_bool().ok_or("Invalid remote existing status")?,imported_comments:header["imported_comments"].as_u64().unwrap_or(0) })
    }
}

impl RemoteSource {
    pub fn file_size(&self) -> u64 { self.identity[2].as_u64().unwrap_or(0) }
    pub fn identity(&self) -> &Value { &self.identity }
}
