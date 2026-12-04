//! Verify a prepared native source without reparsing its container or channels.
use super::source::Source;
use crate::tak::fast_read::read_exact_at;
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path};

const BLOCK: usize = 1024 * 1024;

pub(super) type NativeLayout = Vec<(u64, Vec<u8>)>;

struct Block {
    offset: u64,
    length: usize,
    digest: [u8; 32],
}

/// Hashes of the layout and every source byte used by native edit preparation.
/// Only a fresh read can establish that the source still matches these hashes.
pub struct NativeContentCheck {
    length: u64,
    blocks: Vec<Block>,
}

impl NativeContentCheck {
    pub(super) fn new(source: &Source, layout: NativeLayout) -> Option<Self> {
        let mut pieces: Vec<_> = layout.iter().map(|(offset, bytes)| (*offset, bytes.as_slice())).collect();
        for stream in &source.streams {
            if stream.name == crate::takm::CAMERA_STREAM {
                continue;
            }
            let mut first = 0;
            for (stop, next) in stream.deferred.iter().copied()
                .chain(std::iter::once((stream.map.len, stream.map.len)))
            {
                for (offset, n) in stream.map.pieces(first, stop) {
                    let end = first as usize + n;
                    pieces.push((offset, stream.bytes.get(first as usize..end)?));
                    first = end as u64;
                }
                first = next;
            }
        }
        pieces.sort_unstable_by_key(|&(offset, _)| offset);
        if pieces.windows(2).any(|pair| pair[0].0 + pair[0].1.len() as u64 > pair[1].0) {
            // Keep the ordinary version check for layouts with overlapping proof ranges.
            return None;
        }
        let mut blocks = Vec::new();
        let mut start = 0;
        let mut length = 0;
        let mut hash = Sha256::new();
        for (offset, bytes) in pieces {
            if length != 0 && (start + length as u64 != offset || length + bytes.len() > BLOCK) {
                blocks.push(Block { offset: start, length, digest: hash.finalize_reset().into() });
                length = 0;
            }
            if length == 0 {
                start = offset;
            }
            hash.update(bytes);
            length += bytes.len();
        }
        if length != 0 {
            blocks.push(Block { offset: start, length, digest: hash.finalize().into() });
        }
        Some(Self { length: source.len, blocks })
    }

    pub fn matches(&self, path: &Path) -> bool {
        let Ok(file) = File::open(path) else { return false; };
        let Ok(before) = file.metadata() else { return false; };
        if before.len() != self.length {
            return false;
        }
        let scratch = self.blocks.iter().map(|block| block.length).max().unwrap_or(0);
        let mut buffer = vec![0; scratch];
        for block in &self.blocks {
            let bytes = &mut buffer[..block.length];
            if read_exact_at(&file, bytes, block.offset).is_err()
                || Sha256::digest(bytes).as_slice() != block.digest
            {
                return false;
            }
        }
        file.metadata().is_ok_and(|after| {
            after.len() == before.len() && after.modified().ok() == before.modified().ok()
        })
    }
}
