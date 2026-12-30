//! Compact TAKM layout 2 profile `hybrid-compact-fp-v1`: codec and reader primitives.
//! Format: `docs/takm.md`.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), allow(dead_code))]

mod archive;
mod devices;
mod first;
mod logical;
mod plate;
mod spatial;

#[allow(unused_imports)]
pub(crate) use archive::{decode, encode, encode_with, parse_catalog, Catalog, Descriptor, Document, Encoded, Reuse, KEYS, PROFILE};
#[allow(unused_imports)]
pub(crate) use first::{decode as decode_first, fingerprint, rebase_with_first, FullHint, Origin, State, Track};
#[allow(unused_imports)]
pub(crate) use logical::Layout;
#[allow(unused_imports)]
pub(crate) use spatial::{exact_rows, fill_exact_rows, first_rows, output_rows, preview_rows, Plan};
#[allow(unused_imports)]
pub(crate) use devices::decode as decode_devices;

use crate::takm::{err, Result, TakError};
use crate::takm::v2;

const LIMIT: usize = 1 << 30;
const WINDOW_LOG: u8 = 23;

/// Validate one complete checksummed Zstandard frame and return its expanded size.
pub(super) fn zstd_size(raw: &[u8]) -> Result<usize> {
    let [0x28, 0xb5, 0x2f, 0xfd, flags, next, ..] = raw else {
        return err("invalid Zstandard frame");
    };
    if flags & 4 == 0 {
        return err("Zstandard frame lacks a checksum");
    }
    let size = zstd::zstd_safe::get_frame_content_size(raw)
        .map_err(|_| TakError("invalid Zstandard frame".into()))?
        .ok_or_else(|| TakError("Zstandard frame has no content size".into()))?;
    // A single segment uses the content size as its window. Otherwise byte 5
    // holds log2(window) - 10 in the upper bits plus eighths in the low bits.
    let oversized = if flags & 0x20 != 0 {
        size > 1 << WINDOW_LOG
    } else {
        *next > (WINDOW_LOG - 10) << 3
    };
    if oversized || size > LIMIT as u64 {
        return err("Zstandard window or size exceeds limit");
    }
    Ok(size as usize)
}

/// Expand one checked frame through the core helper. `expected` requires an exact size.
pub(super) fn unpack_zstd(raw: &[u8], expected: Option<usize>, max: usize) -> Result<Vec<u8>> {
    let size = zstd_size(raw)?;
    if size > max || expected.is_some_and(|n| n != size) {
        return err("invalid Zstandard expanded size");
    }
    v2::expand_frame(raw, size).map_err(|_| TakError("invalid Zstandard frame".into()))
}

pub(super) fn buffer<T>(capacity: usize) -> Result<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|e| TakError(e.to_string()))?;
    Ok(out)
}

/// Rebuild the sealed layout-1 logical image from decoded channels and recovery bytes.
pub(crate) fn logical_bytes(layout: &Layout, recovery: &[u8], channels: &[Vec<u32>]) -> Result<Vec<u8>> {
    layout.logical(recovery, channels)
}
