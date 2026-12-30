//! Ordered first points, with optional same-frame or integer-curvature prediction.
//! The recording decision belongs to the caller. Generic decode only checks storage.
use super::spatial;
use super::{buffer, unpack_zstd};
use crate::takm::{err, v2, Result, TakError};
use pco::standalone::simple_compress;
use pco::{ChunkConfig, ModeSpec};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const HEADER: usize = 136;
const SEAL: usize = 32;
const LIMIT: usize = 1 << 30;
const META: usize = 25;
const RESIDUAL: u8 = 3;
const CURVATURE: u8 = 4;
const GROUPED: u8 = 5;

#[derive(Debug, Clone)]
pub(crate) struct State {
    pub start: u32,
    pub stop: u32,
    pub rate: f64,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub(crate) struct Track {
    pub uid: Option<[u8; 16]>,
    pub number: Option<u32>,
    pub frames: Vec<u32>,
    pub xyz: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Origin {
    Recorded = 1,
    Imported = 2,
    Recomputed = 3,
}

fn key(bits: u32) -> u32 {
    if bits >> 31 == 0 {
        bits ^ 0x8000_0000
    } else {
        !bits
    }
}

fn bits(key: u32) -> u32 {
    if key >> 31 == 0 {
        !key
    } else {
        key ^ 0x8000_0000
    }
}

// frames, references and ordered words belong to exactly one first track.
fn curvature(frames: &[u32], refs: &[u32], base: &[[u32; 3]], i: usize) -> [u32; 3] {
    if i == 0
        || i + 1 == frames.len()
        || frames[i + 1] - frames[i - 1] != 2
        || refs[i] == 0
        || refs[i] != refs[i - 1]
        || refs[i] != refs[i + 1]
    {
        return [0; 3];
    }
    std::array::from_fn(|a| {
        base[i - 1][a]
            .wrapping_add(base[i + 1][a])
            .wrapping_sub(base[i][a].wrapping_mul(2))
    })
}

// Contiguous tracks are common. For a track with gaps, check the actual
// frame before using a direct index and fall back to the sorted frame list.
fn sample(track: &Track, frame: u32) -> Option<[f32; 3]> {
    let i = frame.checked_sub(*track.frames.first()?)? as usize;
    if frame > *track.frames.last()? {
        return None;
    }
    if track.frames.get(i) == Some(&frame) {
        return Some(track.xyz[i]);
    }
    track
        .frames
        .binary_search(&frame)
        .ok()
        .map(|j| track.xyz[j])
}

fn check_uids(state: &State) -> Result<()> {
    let mut seen = HashSet::new();
    seen.try_reserve(state.tracks.len())
        .map_err(|e| TakError(e.to_string()))?;
    for uid in state.tracks.iter().filter_map(|track| track.uid) {
        if uid == [0; 16] || !seen.insert(uid) {
            return err("zero or duplicate marker UID");
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Shape {
    start: u32,
    stop: u32,
    rate: f64,
    tracks: usize,
    points: usize,
}

impl Shape {
    fn of(state: &State) -> Result<Self> {
        let points = state.tracks.iter().try_fold(0usize, |n, track| {
            n.checked_add(track.frames.len())
                .ok_or_else(|| TakError("sample count overflow".into()))
        })?;
        Self {
            start: state.start,
            stop: state.stop,
            rate: state.rate,
            tracks: state.tracks.len(),
            points,
        }
        .check()
    }

    fn check(self) -> Result<Self> {
        if self.start > self.stop || !self.rate.is_finite() || self.rate <= 0.0 {
            return err("invalid frame range or frame rate");
        }
        let span = u64::from(self.stop - self.start) + 1;
        if self.tracks > 1_000_000 || self.points as u64 > span * self.tracks as u64 {
            return err("impossible track or sample count");
        }
        if 28 + 29 * self.tracks as u64 + 16 * self.points as u64 > LIMIT as u64 {
            return err("first-point state exceeds 1 GiB");
        }
        Ok(self)
    }

    fn same_clock(self, other: Self) -> bool {
        self.start == other.start && self.stop == other.stop && self.rate == other.rate
    }

    fn prefix(self) -> [u8; 20] {
        let mut out = [0; 20];
        out[..4].copy_from_slice(&self.start.to_le_bytes());
        out[4..8].copy_from_slice(&self.stop.to_le_bytes());
        out[8..16].copy_from_slice(&self.rate.to_le_bytes());
        out[16..].copy_from_slice(&(self.tracks as u32).to_le_bytes());
        out
    }
}

impl Track {
    fn id_bytes(&self) -> [u8; 21] {
        let mut out = [0; 21];
        if let Some(uid) = self.uid {
            out[0] |= 1;
            out[1..17].copy_from_slice(&uid);
        }
        if let Some(number) = self.number {
            out[0] |= 2;
            out[17..].copy_from_slice(&number.to_le_bytes());
        }
        out
    }
}

fn row_key(frame: u32, [x, y, z]: [f32; 3]) -> [u32; 4] {
    [frame, x.to_bits(), y.to_bits(), z.to_bits()]
}

// Retain the digest with the immutable state it describes.
#[derive(Clone, Copy)]
struct Checked {
    shape: Shape,
    hash: [u8; 32],
}

impl Checked {
    fn new(state: &State) -> Result<Self> {
        let shape = Shape::of(state)?;
        let mut h = Sha256::new();
        h.update(b"TAKMPTS1");
        h.update(shape.prefix());
        const BATCH: usize = 512;
        let mut bytes = [[[0u8; 4]; 4]; BATCH];
        for track in &state.tracks {
            if track.frames.len() != track.xyz.len() {
                return err("expected u32 frames and f32 XYZ");
            }
            h.update(track.id_bytes());
            h.update((track.frames.len() as u64).to_le_bytes());
            let mut prev = None;
            for (frames, xyz) in track.frames.chunks(BATCH).zip(track.xyz.chunks(BATCH)) {
                for ((&frame, &point), dst) in frames.iter().zip(xyz).zip(&mut bytes) {
                    if frame < state.start || frame > state.stop || prev >= Some(frame) {
                        return err("invalid marker frame sequence");
                    }
                    prev = Some(frame);
                    let key = row_key(frame, point);
                    if key[1..].iter().any(|b| b & 0x7fff_ffff == 0x7f80_0000) {
                        return err("infinite marker coordinate");
                    }
                    *dst = key.map(u32::to_le_bytes);
                }
                h.update(bytes[..frames.len()].as_flattened().as_flattened());
            }
        }
        Ok(Self {
            shape,
            hash: h.finalize().into(),
        })
    }
}

/// Hash ordered tracks, optional identifiers, frame numbers and exact XYZ bits.
pub(crate) fn fingerprint(state: &State) -> Result<[u8; 32]> {
    Ok(Checked::new(state)?.hash)
}

impl State {
    fn try_copy(&self) -> Result<Self> {
        let mut tracks = buffer(self.tracks.len())?;
        for track in &self.tracks {
            let mut frames = buffer(track.frames.len())?;
            let mut xyz = buffer(track.xyz.len())?;
            frames.extend_from_slice(&track.frames);
            xyz.extend_from_slice(&track.xyz);
            tracks.push(Track {
                frames,
                xyz,
                ..*track
            });
        }
        Ok(Self {
            tracks,
            ..*self
        })
    }
}

mod reader {
    use super::*;

    const INVALID: &str = "invalid first-point member";

    fn take<'a>(src: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
        let (item, rest) = src.split_at_checked(n).ok_or_else(|| TakError(INVALID.into()))?;
        *src = rest;
        Ok(item)
    }

    fn read<const N: usize>(src: &mut &[u8]) -> Result<[u8; N]> {
        take(src, N)?
            .try_into()
            .map_err(|_| TakError(INVALID.into()))
    }

    fn word(src: &mut &[u8]) -> Result<u32> {
        Ok(u32::from_le_bytes(read(src)?))
    }

    fn input_size(src: &mut &[u8]) -> Result<usize> {
        let n = u64::from_le_bytes(read(src)?);
        if n > LIMIT as u64 {
            return err(INVALID);
        }
        Ok(n as usize)
    }

    fn size(data: &[u8], offset: usize) -> Result<usize> {
        let end = offset.checked_add(8).ok_or_else(|| TakError(INVALID.into()))?;
        let raw = data.get(offset..end).ok_or_else(|| TakError(INVALID.into()))?;
        let n = u64::from_le_bytes(raw.try_into().map_err(|_| TakError(INVALID.into()))?);
        if n > LIMIT as u64 {
            return err(INVALID);
        }
        Ok(n as usize)
    }

    struct Member<'a> {
        mode: u8,
        shape: Shape,
        literals: usize,
        first_hash: [u8; 32],
        present_hash: [u8; 32],
        meta: &'a [u8],
        refs: &'a [u8],
        coords: &'a [u8],
    }

    impl<'a> Member<'a> {
        fn parse(bytes: &'a [u8]) -> Result<Self> {
            if !(HEADER + SEAL..=LIMIT).contains(&bytes.len()) {
                return err(INVALID);
            }
            let (body, seal) = bytes.split_at(bytes.len() - SEAL);
            if Sha256::digest(body).as_slice() != seal {
                return err("first-point checksum mismatch");
            }
            let mut input = body;
            if take(&mut input, 8)? != b"TAKMFP1\0" {
                return err("invalid first-point header");
            }
            let [version, mode, origin, reserved] = read(&mut input)?;
            if version != 1 || reserved != 0 {
                return err("invalid first-point header");
            }
            match origin {
                1..=3 => {}
                _ => return err("unknown origin"),
            }
            if mode > 2 {
                return err("unknown mode");
            }
            let shape = Shape {
                start: word(&mut input)?,
                stop: word(&mut input)?,
                rate: f64::from_le_bytes(read(&mut input)?),
                tracks: word(&mut input)? as usize,
                points: input_size(&mut input)?,
            }
            .check()?;
            let literals = input_size(&mut input)?;
            let (m, r, c) = (
                input_size(&mut input)?,
                input_size(&mut input)?,
                input_size(&mut input)?,
            );
            let first_hash = read(&mut input)?;
            let present_hash = read(&mut input)?;
            let meta = take(&mut input, m)?;
            let refs = take(&mut input, r)?;
            let coords = take(&mut input, c)?;
            if !input.is_empty() {
                return err("incorrect chunk lengths");
            }
            if literals > shape.points || (c == 0) != (literals == 0) {
                return err("incorrect literal count");
            }
            match mode {
                0 if first_hash == present_hash && m == 0 && r == 0 && c == 0 => {}
                1 if m > 0 && r == 0 && literals == shape.points => {}
                2 if m > 0 && r > 0 => {}
                _ => return err("invalid first-point chunk combination"),
            }
            Ok(Self {
                mode,
                shape,
                literals,
                first_hash,
                present_hash,
                meta,
                refs,
                coords,
            })
        }
    }

    fn referenced(present: &State, ordinal: u32, frame: u32) -> Result<[f32; 3]> {
        let track = present
            .tracks
            .get(ordinal as usize - 1)
            .ok_or_else(|| TakError("invalid sparse references".into()))?;
        let i = track
            .frames
            .binary_search(&frame)
            .map_err(|_| TakError("missing referenced frame".into()))?;
        track
            .xyz
            .get(i)
            .copied()
            .ok_or_else(|| TakError(INVALID.into()))
    }

    fn read_tracks(member: &Member<'_>) -> Result<Vec<Track>> {
        let shape = member.shape;
        let limit = META
            .checked_mul(shape.tracks)
            .and_then(|n| n.checked_add(8 * shape.points))
            .ok_or_else(|| TakError(INVALID.into()))?;
        let raw = unpack_zstd(member.meta, None, limit)?;
        if raw.len() < META * shape.tracks {
            return err("truncated track metadata");
        }
        let mut input = raw.as_slice();
        let mut remaining = shape.points;
        let mut tracks = buffer(shape.tracks)?;
        for _ in 0..shape.tracks {
            let [flags] = read(&mut input)?;
            let uid = read(&mut input)?;
            let number = word(&mut input)?;
            if flags > 3 || (flags & 1 == 0 && uid != [0; 16]) || (flags & 2 == 0 && number != 0) {
                return err("invalid optional marker fields");
            }
            let count = word(&mut input)? as usize;
            if count > remaining {
                return err("invalid run count");
            }
            let run_bytes = count.checked_mul(8).ok_or_else(|| TakError(INVALID.into()))?;
            let runs = take(&mut input, run_bytes)?;
            let mut lengths = runs;
            let mut end = None;
            let mut n = 0usize;
            for _ in 0..count {
                let start = word(&mut lengths)?;
                let len = word(&mut lengths)?;
                let next = u64::from(start) + u64::from(len);
                if start < shape.start
                    || len == 0
                    || end >= Some(u64::from(start))
                    || next > u64::from(shape.stop) + 1
                {
                    return err("invalid, unordered or adjacent frame runs");
                }
                end = Some(next);
                remaining = remaining
                    .checked_sub(len as usize)
                    .ok_or_else(|| TakError("too many first-point frames".into()))?;
                n = n
                    .checked_add(len as usize)
                    .ok_or_else(|| TakError("too many first-point frames".into()))?;
            }
            let mut frames = buffer(n)?;
            let mut runs = runs;
            for _ in 0..count {
                let start = word(&mut runs)?;
                let len = word(&mut runs)?;
                frames.extend((0..len).map(|offset| start + offset));
            }
            tracks.push(Track {
                uid: (flags & 1 != 0).then_some(uid),
                number: (flags & 2 != 0).then_some(number),
                frames,
                xyz: Vec::new(),
            });
        }
        if remaining != 0 || !input.is_empty() {
            return err("frame count or metadata length mismatch");
        }
        Ok(tracks)
    }

    fn rows_decode(member: &Member<'_>, present: &State) -> Result<State> {
        let shape = member.shape;
        let mut tracks = read_tracks(member)?;
        let mapping = if member.mode == 2 {
            let expected = shape
                .points
                .checked_mul(4)
                .ok_or_else(|| TakError(INVALID.into()))?;
            let raw = unpack_zstd(member.refs, Some(expected), expected)?;
            let mut refs = raw.as_slice();
            let mut zeros = 0;
            for _ in 0..shape.points {
                let k = word(&mut refs)? as usize;
                if k > present.tracks.len() {
                    return err("invalid sparse references");
                }
                zeros += usize::from(k == 0);
            }
            if zeros != member.literals {
                return err("invalid sparse references");
            }
            Some(raw)
        } else {
            None
        };
        let count = member
            .literals
            .checked_mul(3)
            .ok_or_else(|| TakError(INVALID.into()))?;
        let words = if count == 0 {
            if !member.coords.is_empty() {
                return err(INVALID);
            }
            Vec::new()
        } else {
            if member.coords.is_empty() || member.coords.len() > LIMIT {
                return err(INVALID);
            }
            v2::decode_pco::<f32>(member.coords, count)?
        };
        let mut lane = words.as_slice();
        let mut refs = mapping.as_deref();
        for track in &mut tracks {
            let n = track.frames.len();
            let local = if let Some(raw) = refs.as_mut() {
                Some(take(raw, n.checked_mul(4).ok_or_else(|| TakError(INVALID.into()))?)?)
            } else {
                None
            };
            let missing = local.map_or(n, |raw| {
                raw.chunks_exact(4).filter(|&k| k == [0; 4]).count()
            });
            let need = missing
                .checked_mul(3)
                .ok_or_else(|| TakError(INVALID.into()))?;
            let (xyz, rest) = lane
                .split_at_checked(need)
                .ok_or_else(|| TakError("unexpected literal stream length".into()))?;
            lane = rest;
            let mut local = local;
            let mut i = 0;
            track
                .xyz
                .try_reserve_exact(n)
                .map_err(|e| TakError(e.to_string()))?;
            for &frame in &track.frames {
                let k = if let Some(raw) = local.as_mut() {
                    word(raw)?
                } else {
                    0
                };
                let point = if k == 0 {
                    let point = [xyz[i], xyz[missing + i], xyz[2 * missing + i]];
                    i += 1;
                    point
                } else {
                    referenced(present, k, frame)?
                };
                track.xyz.push(point);
            }
        }
        if !lane.is_empty() {
            return err("unexpected literal stream length");
        }
        Ok(State {
            start: shape.start,
            stop: shape.stop,
            rate: shape.rate,
            tracks,
        })
    }

    fn decode_base(data: &[u8], present: &State) -> Result<State> {
        let member = Member::parse(data)?;
        let current = Checked::new(present)?;
        if !member.shape.same_clock(current.shape) || member.present_hash != current.hash {
            return err("different present state");
        }
        if member.mode == 0 {
            if member.shape.tracks != current.shape.tracks
                || member.shape.points != current.shape.points
            {
                return err("incorrect identity counts");
            }
            return present.try_copy();
        }
        let first = rows_decode(&member, present)?;
        if fingerprint(&first)?.as_slice() != member.first_hash.as_slice() {
            return err("wrong restored marker state");
        }
        Ok(first)
    }

    fn residuals(data: &[u8], count: usize) -> Result<Vec<i32>> {
        if count == 0 {
            return if data.is_empty() {
                Ok(Vec::new())
            } else {
                err(INVALID)
            };
        }
        if data.len() > LIMIT {
            return err(INVALID);
        }
        v2::decode_pco::<i32>(data, count)
    }

    fn decode_tracked(data: &[u8], present: &State) -> Result<State> {
        if !(HEADER + SEAL..=LIMIT).contains(&data.len()) {
            return err(INVALID);
        }
        let (body, seal) = data.split_at(data.len() - SEAL);
        if Sha256::digest(body).as_slice() != seal
            || &data[..9] != b"TAKMFP1\0\x01"
            || !(1..=3).contains(&data[10])
            || data[11] != 0
        {
            return err(INVALID);
        }
        let mut clock = &data[12..32];
        let start = word(&mut clock)?;
        let stop = word(&mut clock)?;
        let rate = f64::from_le_bytes(read(&mut clock)?);
        let nt = word(&mut clock)? as usize;
        let n = size(data, 32)?;
        let zeros = size(data, 40)?;
        if (start, stop, rate) != (present.start, present.stop, present.rate)
            || start > stop
            || nt > 1_000_000
            || n as u64 > nt as u64 * (u64::from(stop - start) + 1)
            || 28 + 29 * nt as u64 + 16 * n as u64 > LIMIT as u64
            || zeros >= n
            || fingerprint(present)?.as_slice() != &data[104..136]
        {
            return err(INVALID);
        }
        let m = HEADER
            .checked_add(size(data, 48)?)
            .ok_or_else(|| TakError(INVALID.into()))?;
        let r = m
            .checked_add(size(data, 56)?)
            .ok_or_else(|| TakError(INVALID.into()))?;
        if r.checked_add(size(data, 64)?) != Some(body.len()) {
            return err(INVALID);
        }
        let meta_limit = 25usize
            .checked_mul(nt)
            .and_then(|v| v.checked_add(8usize.checked_mul(n)?))
            .ok_or_else(|| TakError(INVALID.into()))?;
        let metadata = unpack_zstd(&body[HEADER..m], None, meta_limit)?;
        let refs_expected = n.checked_mul(4).ok_or_else(|| TakError(INVALID.into()))?;
        let refs = unpack_zstd(&body[m..r], Some(refs_expected), refs_expected)?;
        let mut coords = &body[r..];
        let gain = if data[9] != RESIDUAL {
            let [gain] = read(&mut coords)?;
            if gain == 0 && data[9] == CURVATURE {
                return err(INVALID);
            }
            u32::from(gain)
        } else {
            0
        };
        let lane_count = n.checked_mul(3).ok_or_else(|| TakError(INVALID.into()))?;
        let lane = if data[9] == GROUPED {
            let [order] = read(&mut coords)?;
            if order > 1 {
                return err(INVALID);
            }
            let mut words = spatial::unpack_grouped(coords, lane_count)?;
            if order == 1 {
                for i in 1..words.len() {
                    words[i] = words[i].wrapping_add(words[i - 1]);
                }
            }
            words
        } else {
            residuals(coords, lane_count)?
        };
        let mut base = Vec::new();
        let mut ordinals = Vec::new();
        let mut meta = metadata.as_slice();
        let mut refs = refs.as_slice();
        let mut tracks = Vec::new();
        tracks
            .try_reserve_exact(nt)
            .map_err(|e| TakError(e.to_string()))?;
        let mut at = 0;
        let mut missing = 0;
        for _ in 0..nt {
            base.clear();
            ordinals.clear();
            let begin_track = at;
            let [flags] = read(&mut meta)?;
            let uid = read(&mut meta)?;
            let number = word(&mut meta)?;
            if flags > 3 || (flags & 1 == 0 && uid != [0; 16]) || (flags & 2 == 0 && number != 0) {
                return err(INVALID);
            }
            let mut frames = Vec::new();
            let mut xyz = Vec::new();
            let mut end = None;
            for _ in 0..word(&mut meta)? {
                let begin = word(&mut meta)?;
                let len = word(&mut meta)?;
                let next = u64::from(begin) + u64::from(len);
                if begin < start
                    || len == 0
                    || len as usize > n - at
                    || end >= Some(u64::from(begin))
                    || next > u64::from(stop) + 1
                {
                    return err(INVALID);
                }
                end = Some(next);
                frames
                    .try_reserve(len as usize)
                    .map_err(|e| TakError(e.to_string()))?;
                base.try_reserve(len as usize)
                    .map_err(|e| TakError(e.to_string()))?;
                ordinals
                    .try_reserve(len as usize)
                    .map_err(|e| TakError(e.to_string()))?;
                for offset in 0..len {
                    let frame = begin + offset;
                    let k = word(&mut refs)?;
                    let point = if k == 0 {
                        missing += 1;
                        [0; 3]
                    } else {
                        let track = present
                            .tracks
                            .get(k as usize - 1)
                            .ok_or_else(|| TakError(INVALID.into()))?;
                        sample(track, frame)
                            .ok_or_else(|| TakError(INVALID.into()))?
                            .map(f32::to_bits)
                    };
                    frames.push(frame);
                    ordinals.push(k);
                    base.push(if gain == 0 { point } else { point.map(key) });
                    at += 1;
                }
            }
            xyz.try_reserve_exact(frames.len())
                .map_err(|e| TakError(e.to_string()))?;
            for i in 0..frames.len() {
                let d2 = if gain == 0 {
                    [0; 3]
                } else {
                    curvature(&frames, &ordinals, &base, i)
                };
                xyz.push(std::array::from_fn(|axis| {
                    let pred = base[i][axis].wrapping_sub(gain.wrapping_mul(d2[axis]));
                    let restored = pred.wrapping_add(lane[axis * n + begin_track + i] as u32);
                    f32::from_bits(if gain == 0 { restored } else { bits(restored) })
                }));
            }
            tracks.push(Track {
                uid: (flags & 1 != 0).then_some(uid),
                number: (flags & 2 != 0).then_some(number),
                frames,
                xyz,
            });
        }
        let first = State {
            start,
            stop,
            rate,
            tracks,
        };
        if at != n
            || missing != zeros
            || !meta.is_empty()
            || fingerprint(&first)?.as_slice() != &data[72..104]
        {
            return err(INVALID);
        }
        Ok(first)
    }

    pub(super) fn decode(data: &[u8], present: &State) -> Result<State> {
        if matches!(data.get(9).copied(), Some(RESIDUAL | CURVATURE | GROUPED)) {
            decode_tracked(data, present)
        } else {
            decode_base(data, present)
        }
    }
}

mod writer {
    use super::*;

    const GAINS: [u32; 13] = [0, 3, 6, 10, 15, 20, 25, 30, 40, 50, 60, 70, 80];
    const SAMPLE: usize = 4096;
    const RADIUS2: f64 = 0.02 * 0.02;
    const BLOCK: usize = 256;
    const MAX_GRID: u64 = 1 << 22;
    const INVALID: &str = "invalid first-point member";

    fn distance(a: [f32; 3], b: [f32; 3]) -> f64 {
        let [x, y, z] = std::array::from_fn(|i| f64::from(a[i]) - f64::from(b[i]));
        x * x + y * y + z * z
    }

    fn nearest(present: &State, frame: u32, point: [f32; 3]) -> Option<(usize, [f32; 3])> {
        let mut best = None;
        let mut threshold = RADIUS2;
        for (i, track) in present.tracks.iter().enumerate() {
            if let Some(base) = sample(track, frame) {
                let d2 = distance(base, point);
                // Strict comparison keeps the first ordinal on ties and skips NaNs.
                if d2 < threshold {
                    best = Some((i, base));
                    threshold = d2;
                }
            }
        }
        best
    }

    fn compress(data: &[u8]) -> Result<Vec<u8>> {
        let mut compressor =
            zstd::bulk::Compressor::new(3).map_err(|_| TakError(INVALID.into()))?;
        compressor
            .include_checksum(true)
            .map_err(|_| TakError(INVALID.into()))?;
        compressor
            .compress(data)
            .map_err(|_| TakError(INVALID.into()))
    }

    // Bound the exact index to 128 frames. Compare all words, retaining the
    // smallest ordinal on ties. Fall back for dense windows and sparse timelines.
    fn exact_refs(
        first: &State,
        present: &State,
        n: usize,
    ) -> Result<Option<(Vec<u32>, usize)>> {
        const WINDOW: u64 = 128;
        const SLOTS: usize = 1 << 14;
        let ticks = (u64::from(first.stop - first.start) + 1).div_ceil(WINDOW);
        if ticks * (first.tracks.len() + present.tracks.len()) as u64 > 4 * n as u64 {
            return Ok(None);
        }
        let mut table = vec![([0u32; 4], 0u32); SLOTS];
        let mut f_pos = buffer(first.tracks.len())?;
        f_pos.resize(first.tracks.len(), 0);
        let mut p_pos = buffer(present.tracks.len())?;
        p_pos.resize(present.tracks.len(), 0);
        let mut refs = buffer(n)?;
        refs.resize(n, 0);
        let mut literals = 0;
        let locate = |table: &[([u32; 4], u32)], key: [u32; 4]| {
            let [frame, x, y, z] = key;
            let h = frame ^ x.rotate_left(7) ^ y.rotate_left(13) ^ z.rotate_left(23);
            let mut slot =
                (h.wrapping_mul(0x9e37_79b1) >> (32 - SLOTS.trailing_zeros())) as usize;
            while table[slot].1 != 0 && table[slot].0 != key {
                slot = (slot + 1) & (SLOTS - 1);
            }
            slot
        };
        for tick in 1..=ticks {
            let stop = u64::from(first.start) + tick * WINDOW;
            table.fill(([0; 4], 0));
            let mut used = 0;
            for (i, (track, pos)) in present.tracks.iter().zip(&mut p_pos).enumerate() {
                while *pos < track.frames.len() && u64::from(track.frames[*pos]) < stop {
                    let [x, y, z] = track.xyz[*pos].map(f32::to_bits);
                    let key = [track.frames[*pos], x, y, z];
                    let slot = locate(&table, key);
                    if table[slot].1 == 0 {
                        table[slot] = (key, i as u32 + 1);
                        used += 1;
                        if used > SLOTS / 2 {
                            return Ok(None);
                        }
                    }
                    *pos += 1;
                }
            }
            let mut start = 0;
            for (track, pos) in first.tracks.iter().zip(&mut f_pos) {
                while *pos < track.frames.len() && u64::from(track.frames[*pos]) < stop {
                    let [x, y, z] = track.xyz[*pos].map(f32::to_bits);
                    let key = [track.frames[*pos], x, y, z];
                    let slot = locate(&table, key);
                    refs[start + *pos] = table[slot].1;
                    literals += usize::from(table[slot].1 == 0);
                    *pos += 1;
                }
                start += track.frames.len();
            }
        }
        Ok(Some((refs, literals)))
    }

    fn metadata(first: &State) -> Result<Vec<u8>> {
        let mut raw = Vec::new();
        for t in &first.tracks {
            let reserve = 29usize
                .checked_add(8usize.checked_mul(t.frames.len()).ok_or_else(|| TakError(INVALID.into()))?)
                .ok_or_else(|| TakError(INVALID.into()))?;
            raw.try_reserve(reserve)
                .map_err(|e| TakError(e.to_string()))?;
            raw.push(u8::from(t.uid.is_some()) | (u8::from(t.number.is_some()) << 1));
            raw.extend_from_slice(&t.uid.unwrap_or_default());
            raw.extend_from_slice(&t.number.unwrap_or_default().to_le_bytes());
            let at = raw.len();
            raw.extend_from_slice(&[0; 4]);
            let mut count = 0u32;
            for run in t.frames.chunk_by(|a, b| a.checked_add(1) == Some(*b)) {
                raw.extend_from_slice(&run[0].to_le_bytes());
                raw.extend_from_slice(&(run.len() as u32).to_le_bytes());
                count += 1;
            }
            raw[at..at + 4].copy_from_slice(&count.to_le_bytes());
        }
        compress(&raw)
    }

    fn literals(first: &State, refs: Option<&[u32]>, count: usize) -> Result<Vec<u8>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let capacity = count.checked_mul(3).ok_or_else(|| TakError(INVALID.into()))?;
        let mut lane = buffer(capacity)?;
        let mut start = 0;
        for track in &first.tracks {
            let end = start + track.frames.len();
            for axis in 0..3 {
                if let Some(map) = refs {
                    for (xyz, &k) in track.xyz.iter().zip(&map[start..end]) {
                        if k == 0 {
                            lane.push(xyz[axis]);
                        }
                    }
                } else {
                    lane.extend(track.xyz.iter().map(|xyz| xyz[axis]));
                }
            }
            start = end;
        }
        simple_compress(&lane, &classic()).map_err(|_| TakError(INVALID.into()))
    }

    fn classic() -> ChunkConfig {
        ChunkConfig::default()
            .with_compression_level(8)
            .with_mode_spec(ModeSpec::Classic)
    }

    // For sparse timelines or dense windows use the full exact index.
    fn references(first: &State, present: &State, n: usize) -> Result<(Vec<u32>, usize)> {
        if let Some(result) = exact_refs(first, present, n)? {
            return Ok(result);
        }
        let mut map = HashMap::new();
        let total = present.tracks.iter().try_fold(0usize, |n, t| {
            n.checked_add(t.frames.len())
                .ok_or_else(|| TakError(INVALID.into()))
        })?;
        map.try_reserve(total)
            .map_err(|e| TakError(e.to_string()))?;
        for (i, t) in present.tracks.iter().enumerate() {
            for (&frame, point) in t.frames.iter().zip(&t.xyz) {
                map.entry((frame, point.map(f32::to_bits)))
                    .or_insert(i as u32 + 1);
            }
        }
        let mut refs = buffer(n)?;
        let mut missing = 0;
        for t in &first.tracks {
            for (&frame, point) in t.frames.iter().zip(&t.xyz) {
                let k = *map.get(&(frame, point.map(f32::to_bits))).unwrap_or(&0);
                missing += usize::from(k == 0);
                refs.push(k);
            }
        }
        Ok((refs, missing))
    }

    fn reference_bytes(refs: &[u32]) -> Result<Vec<u8>> {
        let capacity = refs
            .len()
            .checked_mul(4)
            .ok_or_else(|| TakError(INVALID.into()))?;
        let mut raw = buffer(capacity)?;
        for k in refs {
            raw.extend_from_slice(&k.to_le_bytes());
        }
        compress(&raw)
    }

    struct Payload {
        mode: u8,
        zeros: usize,
        refs: Vec<u8>,
        coords: Vec<u8>,
    }

    impl Payload {
        fn len(&self) -> usize {
            self.refs.len().saturating_add(self.coords.len())
        }
    }

    fn choose_gain(error: &[i32], d2: &[[u32; 3]]) -> u32 {
        let n = d2.len();
        let mut costs = [0u32; GAINS.len()];
        for i in (0..n).step_by(n.div_ceil(SAMPLE)) {
            for axis in 0..3 {
                let e = error[axis * n + i] as u32;
                for (&k, cost) in GAINS.iter().zip(&mut costs) {
                    let residual = e.wrapping_add(d2[i][axis].wrapping_mul(k)) as i32;
                    *cost += 32 - residual.unsigned_abs().leading_zeros();
                }
            }
        }
        let i = costs.iter().enumerate().min_by_key(|&(_, c)| c).unwrap().0;
        GAINS[i]
    }

    fn prediction(first: &State, present: &State, n: usize) -> Result<Option<Payload>> {
        let span = u64::from(first.stop - first.start) + 1;
        if present.tracks.is_empty() || (present.tracks.len() as u64 + 1) * span > MAX_GRID {
            return Ok(None);
        }
        let lane_len = n.checked_mul(3).ok_or_else(|| TakError(INVALID.into()))?;
        let mut refs = buffer(n)?;
        let mut lane = buffer(lane_len)?;
        lane.resize(lane_len, 0);
        let mut keys = buffer(n)?;
        let mut zeros = 0;
        for track in &first.tracks {
            for (frames, xyz) in track.frames.chunks(BLOCK).zip(track.xyz.chunks(BLOCK)) {
                let mid = frames.len() / 2;
                let hint = nearest(present, frames[mid], xyz[mid]).map(|(i, _)| i);
                for (&frame, &point) in frames.iter().zip(xyz) {
                    let candidate = hint.and_then(|i| {
                        let base = sample(&present.tracks[i], frame)?;
                        (distance(base, point) < RADIUS2).then_some((i, base))
                    });
                    let (k, base) = match candidate.or_else(|| nearest(present, frame, point)) {
                        Some((i, base)) => (i as u32 + 1, base.map(f32::to_bits)),
                        None => {
                            zeros += 1;
                            (0, [0; 3])
                        }
                    };
                    for axis in 0..3 {
                        lane[axis * n + refs.len()] =
                            point[axis].to_bits().wrapping_sub(base[axis]) as i32;
                    }
                    refs.push(k);
                    keys.push(base.map(key));
                }
            }
        }
        if zeros == n {
            return Ok(None);
        }
        let mut best = Payload {
            mode: RESIDUAL,
            zeros,
            refs: reference_bytes(&refs)?,
            coords: simple_compress(&lane, &classic()).map_err(|_| TakError(INVALID.into()))?,
        };

        let mut raw_lane = buffer(lane.len())?;
        raw_lane.extend_from_slice(&lane);
        // Reuse lane for ordered first minus ordered present. Compute curvature
        // within one first track, including transitions between block hints.
        let mut d2 = buffer(n)?;
        let mut start = 0;
        for track in &first.tracks {
            let end = start + track.frames.len();
            let local = &keys[start..end];
            let ordinals = &refs[start..end];
            for (i, point) in track.xyz.iter().enumerate() {
                for axis in 0..3 {
                    lane[axis * n + start + i] =
                        key(point[axis].to_bits()).wrapping_sub(local[i][axis]) as i32;
                }
                d2.push(curvature(&track.frames, ordinals, local, i));
            }
            start = end;
        }
        let gain = choose_gain(&lane, &d2);
        if gain != 0 {
            for (axis, values) in lane.chunks_exact_mut(n).enumerate() {
                for (word, d) in values.iter_mut().zip(&d2) {
                    *word = word.wrapping_add(gain.wrapping_mul(d[axis]) as i32);
                }
            }
            let packed = simple_compress(&lane, &classic()).map_err(|_| TakError(INVALID.into()))?;
            if packed.len() + 1 < best.coords.len() {
                best.mode = CURVATURE;
                best.coords.clear();
                best.coords.push(gain as u8);
                best.coords.extend_from_slice(&packed);
            }
        }
        if gain == 0 {
            lane = raw_lane;
        }
        for order in [0, 1] {
            if order != 0 {
                for i in (1..lane.len()).rev() {
                    lane[i] = lane[i].wrapping_sub(lane[i - 1]);
                }
            }
            let packed = spatial::pack_grouped(&lane)?;
            if packed.len() + 2 < best.coords.len() {
                best.mode = GROUPED;
                best.coords.clear();
                best.coords.extend([gain as u8, order]);
                best.coords.extend(packed);
            }
        }
        Ok(Some(best))
    }

    pub(super) fn encode(
        first: &State,
        present: &State,
        origin: Origin,
        hint: &mut FullHint,
    ) -> Result<Vec<u8>> {
        if (first.start, first.stop, first.rate) != (present.start, present.stop, present.rate) {
            return err("different time bases");
        }
        let original = fingerprint(first)?;
        let current = if std::ptr::eq(first, present) {
            original
        } else {
            fingerprint(present)?
        };
        let n = first.tracks.iter().try_fold(0usize, |n, t| {
            n.checked_add(t.frames.len())
                .ok_or_else(|| TakError(INVALID.into()))
        })?;
        let mut selected = Payload {
            mode: 0,
            zeros: 0,
            refs: Vec::new(),
            coords: Vec::new(),
        };
        let mut meta = Vec::new();
        if original != current {
            meta = metadata(first)?;
            let (refs, missing) = references(first, present, n)?;
            if missing < n {
                selected = Payload {
                    mode: 2,
                    zeros: missing,
                    refs: reference_bytes(&refs)?,
                    coords: literals(first, Some(&refs), missing)?,
                };
            }
            drop(refs);
            if missing != 0 {
                if let Some(p) = prediction(first, present, n)? {
                    if selected.mode == 0 || p.len() < selected.len() {
                        selected = p;
                    }
                }
            }
            // Reuse a measured full length only when it cannot win, even on a tie.
            let skip = selected.mode != 0
                && hint
                    .0
                    .is_some_and(|(h, bytes)| h == original && selected.len() < bytes);
            if !skip {
                let full = literals(first, None, n)?;
                hint.0 = Some((original, full.len()));
                if selected.mode == 0 || full.len() <= selected.len() {
                    selected = Payload {
                        mode: 1,
                        zeros: n,
                        refs: Vec::new(),
                        coords: full,
                    };
                }
            }
        }
        let size = HEADER
            .checked_add(SEAL)
            .and_then(|v| v.checked_add(meta.len()))
            .and_then(|v| v.checked_add(selected.len()))
            .filter(|&v| v <= LIMIT)
            .ok_or_else(|| TakError(INVALID.into()))?;
        let mut out = buffer(size)?;
        out.extend_from_slice(b"TAKMFP1\0\x01");
        out.extend_from_slice(&[selected.mode, origin as u8, 0]);
        out.extend_from_slice(&first.start.to_le_bytes());
        out.extend_from_slice(&first.stop.to_le_bytes());
        out.extend_from_slice(&first.rate.to_le_bytes());
        out.extend_from_slice(&(first.tracks.len() as u32).to_le_bytes());
        for len in [
            n,
            selected.zeros,
            meta.len(),
            selected.refs.len(),
            selected.coords.len(),
        ] {
            out.extend_from_slice(&(len as u64).to_le_bytes());
        }
        out.extend_from_slice(&original);
        out.extend_from_slice(&current);
        out.extend_from_slice(&meta);
        out.extend_from_slice(&selected.refs);
        out.extend_from_slice(&selected.coords);
        let digest = Sha256::digest(&out);
        out.extend_from_slice(&digest);
        Ok(out)
    }
}

/// Optional save-worker cache. Retain only the known full length keyed by F.
#[derive(Default)]
pub(crate) struct FullHint(Option<([u8; 32], usize)>);

impl FullHint {
    pub(crate) fn rebase(
        &mut self,
        data: &[u8],
        old_present: &State,
        new_present: &State,
    ) -> Result<Vec<u8>> {
        self.rebase_with_first(data, old_present, new_present)
            .map(|(_, updated)| updated)
    }

    pub(crate) fn rebase_with_first(
        &mut self,
        data: &[u8],
        old_present: &State,
        new_present: &State,
    ) -> Result<(State, Vec<u8>)> {
        let first = decode(data, old_present)?;
        for state in [old_present, &first, new_present] {
            check_uids(state)?;
        }
        let origin = match data.get(10).copied() {
            Some(1) => Origin::Recorded,
            Some(2) => Origin::Imported,
            Some(3) => Origin::Recomputed,
            _ => return err("invalid first-point member"),
        };
        let updated = writer::encode(&first, new_present, origin, self)?;
        if data.get(10) != updated.get(10) || data.get(72..104) != updated.get(72..104) {
            return err("first state changed during save");
        }
        decode(&updated, new_present)?;
        Ok((first, updated))
    }
}

/// Only trusted intake may set Origin::Recorded.
pub(crate) fn encode(first: &State, present: &State, origin: Origin) -> Result<Vec<u8>> {
    writer::encode(first, present, origin, &mut FullHint::default())
}

pub(crate) fn decode(data: &[u8], present: &State) -> Result<State> {
    reader::decode(data, present)
}

pub(crate) fn decode_recorded(data: &[u8], present: &State) -> Result<State> {
    if data.get(10) != Some(&(Origin::Recorded as u8)) {
        return err("no verified recording in this layer");
    }
    let first = decode(data, present)?;
    check_uids(present)?;
    check_uids(&first)?;
    Ok(first)
}

pub(crate) fn rebase(data: &[u8], old_present: &State, new_present: &State) -> Result<Vec<u8>> {
    FullHint::default().rebase(data, old_present, new_present)
}

pub(crate) fn rebase_with_first(
    data: &[u8],
    old_present: &State,
    new_present: &State,
) -> Result<(State, Vec<u8>)> {
    FullHint::default().rebase_with_first(data, old_present, new_present)
}

#[cfg(test)]
mod tests {
    use super::*;

    // At the split frame, both neighboring first tracks reference the same
    // saved ordinal. Curvature must stop at that boundary.
    fn synthetic() -> (State, State) {
        let start = u32::MAX - 512;
        let mut seed = 123u32;
        let mut base = Vec::new();
        for _ in 0..512 {
            base.push([0x3f90_0000, 0xbf90_0000, 0x3fa0_0000].map(|center| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                center + (seed >> 24)
            }));
        }
        let mut words = base.clone();
        for i in 1..511 {
            for axis in 0..3 {
                let d2 = base[i - 1][axis]
                    .wrapping_add(base[i + 1][axis])
                    .wrapping_sub(2u32.wrapping_mul(base[i][axis]));
                words[i][axis] = base[i][axis].wrapping_sub(20u32.wrapping_mul(d2));
            }
        }
        words[17] = [0x8000_0000, 0x7f80_0001, 0xffc0_1234];
        words[262] = [0, 1, 0x8000_0001];
        let track = |idx: u8, offset: u32, xyz: &[[u32; 3]]| Track {
            uid: Some([idx; 16]),
            number: (idx == 1).then_some(0),
            frames: (offset..offset + xyz.len() as u32)
                .map(|i| start + i + u32::from(i >= 100))
                .collect(),
            xyz: xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
        };
        let empty = Track {
            uid: None,
            number: None,
            frames: vec![],
            xyz: vec![],
        };
        let first = State {
            start,
            stop: u32::MAX,
            rate: 100.,
            tracks: vec![
                track(1, 0, &words[..256]),
                empty.clone(),
                track(2, 256, &words[256..]),
            ],
        };
        let present = State {
            tracks: vec![empty, track(3, 0, &base)],
            ..first.clone()
        };
        (first, present)
    }

    fn python_member() -> Vec<u8> {
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/data/compact/r6_first_vector.json"))
                .unwrap();
        let hex = vector["recorded_curve_hex"].as_str().unwrap();
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    fn size(data: &[u8], at: usize) -> usize {
        u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize
    }

    #[test]
    fn reads_python_and_rebases_through_all_modes() {
        let (first, present) = synthetic();
        let python = python_member();
        assert_eq!(encode(&first, &present, Origin::Recorded).unwrap(), python);
        let expected = fingerprint(&first).unwrap();
        let restored = decode_recorded(&python, &present).unwrap();
        assert_eq!(fingerprint(&restored).unwrap(), expected);
        let blank = State {
            tracks: vec![],
            ..first.clone()
        };
        let mut reordered = first.clone();
        reordered.tracks.reverse();
        let mut direct = first.clone();
        for track in &mut direct.tracks {
            for point in &mut track.xyz {
                point[0] = f32::from_bits(point[0].to_bits().wrapping_add(1));
            }
        }
        let mut hint = FullHint::default();
        let mut saved = python;
        let mut previous = &present;
        for (mode, next) in [&first, &blank, &reordered, &direct, &present]
            .into_iter()
            .enumerate()
        {
            saved = hint.rebase(&saved, previous, next).unwrap();
            assert_eq!(&saved[9..11], &[mode as u8, 1]);
            let restored = decode_recorded(&saved, next).unwrap();
            assert_eq!(fingerprint(&restored).unwrap(), expected);
            assert_eq!(saved, encode(&first, next, Origin::Recorded).unwrap());
            previous = next;
        }
        for origin in [Origin::Imported, Origin::Recomputed] {
            let imported = encode(&first, &present, origin).unwrap();
            assert!(decode_recorded(&imported, &present).is_err());
            let identity = rebase(&imported, &present, &first).unwrap();
            assert_eq!(&identity[9..11], &[0, origin as u8]);
        }
    }

    #[test]
    fn rejects_corruption_and_missing_predictors() {
        let (first, present) = synthetic();
        let data = python_member();
        let reseal = |data: &mut [u8]| {
            let (body, digest) = data.split_at_mut(data.len() - SEAL);
            digest.copy_from_slice(&Sha256::digest(body));
        };
        assert!(decode(&data, &first).is_err());
        for i in 0..data.len() {
            assert!(decode(&data[..i], &present).is_err());
            let mut bad = data.clone();
            bad[i] ^= 1;
            assert!(decode(&bad, &present).is_err());
        }
        let gain = HEADER + size(&data, 48) + size(&data, 56);
        assert_eq!(data[gain], 20);
        for i in [9, 10, 11, 12, 16, 20, 28, 32, 40, 48, 56, 64, 72, 104, gain] {
            let mut bad = data.clone();
            bad[i] ^= 1;
            reseal(&mut bad);
            assert!(decode(&bad, &present).is_err());
        }
        let mut bad = data.clone();
        bad[gain] = 0;
        reseal(&mut bad);
        assert!(decode(&bad, &present).is_err());
        let mut trimmed = present;
        trimmed.tracks[1].frames.remove(0);
        trimmed.tracks[1].xyz.remove(0);
        let mut bad = data;
        bad[104..136].copy_from_slice(&fingerprint(&trimmed).unwrap());
        reseal(&mut bad);
        assert!(decode(&bad, &trimmed).is_err());
    }

    #[test]
    fn reads_all_four_grouped_python_cases() {
        let (f, p) = synthetic();
        let inputs: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../../tests/data/compact/grouped.json")).unwrap();
        assert_eq!(inputs.len(), 4);
        let expected = fingerprint(&f).unwrap();
        for h in inputs.values() {
            let bytes: Vec<u8> = (0..h.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
                .collect();
            assert_eq!(bytes[9], GROUPED);
            let restored = decode_recorded(&bytes, &p).unwrap();
            assert_eq!(fingerprint(&restored).unwrap(), expected);
            let pos = HEADER + size(&bytes, 48) + size(&bytes, 56);
            let area = &bytes[pos + 2..bytes.len() - SEAL];
            let n = size(&bytes, 32);
            let words = spatial::unpack_grouped(area, 3 * n).unwrap();
            assert_eq!(spatial::pack_grouped(&words).unwrap().as_slice(), area);
            let mut body = bytes[..bytes.len() - SEAL].to_vec();
            for (i, bad) in [(pos + 1, 2), (pos + 2, 8)] {
                let original = body[i];
                body[i] = bad;
                let mut damaged = body.clone();
                damaged.extend_from_slice(&Sha256::digest(&body));
                assert!(decode(&damaged, &p).is_err());
                body[i] = original;
            }
        }
    }

    #[test]
    fn infinity_is_refused_in_both_states() {
        let (first, present) = synthetic();
        for inf in [0x7f80_0000u32, 0xff80_0000] {
            let mut bad_first = first.clone();
            bad_first.tracks[0].xyz[0][0] = f32::from_bits(inf);
            assert!(fingerprint(&bad_first).is_err());
            assert!(encode(&bad_first, &present, Origin::Recorded).is_err());
            let mut bad_present = present.clone();
            bad_present.tracks[1].xyz[0][0] = f32::from_bits(inf);
            assert!(fingerprint(&bad_present).is_err());
            assert!(encode(&first, &bad_present, Origin::Recorded).is_err());
        }
    }
}
