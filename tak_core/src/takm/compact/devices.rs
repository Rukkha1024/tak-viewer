//! DEV6 channels in manifest order. A shape is (width including the frame,
//! rows). Decoding concatenates each channel's row-major words.

use super::plate;
use super::{buffer, LIMIT};
use crate::takm::{err, Result, TakError};
use pco::{
    data_types::{Number, NumberType},
    standalone::{simple_compress, DecompressorItem, FileDecompressor},
    ChunkConfig, ModeSpec,
};
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
    mem::size_of,
    sync::OnceLock,
};

const MAX_CHANNELS: usize = 1_000_000;

fn check(role: &str, specs: &[(usize, usize)]) -> Result<usize> {
    if !matches!(role, "analog" | "plates") || specs.len() > MAX_CHANNELS {
        return err("invalid DEV6 role or channel count");
    }
    let mut words = 0;
    for &(width, rows) in specs {
        if !(1..=17).contains(&width) || words > LIMIT / 4 {
            return err("invalid DEV6 shape or size");
        }
        let count = rows
            .checked_mul(width)
            .filter(|&n| n <= LIMIT / 4 - words)
            .ok_or_else(|| TakError("invalid DEV6 shape or size".into()))?;
        words += count;
    }
    Ok(words)
}

pub(super) fn pack<T: Number>(values: &[T]) -> Result<Vec<u8>> {
    if values.is_empty() {
        return Ok(Vec::new());
    }
    if values.len() > LIMIT / size_of::<T>() {
        return err("oversized DEV6 PCo stream");
    }
    let mut config = ChunkConfig::default().with_compression_level(8);
    // Classic only reorders bits. Avoid a floating multiplier for all
    // literals and dictionaries, including signed zero and NaN payloads.
    if matches!(
        NumberType::new::<T>(),
        NumberType::F16 | NumberType::F32 | NumberType::F64
    ) {
        config = config.with_mode_spec(ModeSpec::Classic);
    }
    simple_compress(values, &config).map_err(|e| TakError(e.to_string()))
}

pub(super) fn unpack<T: Number>(bytes: &[u8], n: usize) -> Result<Vec<T>> {
    if n > LIMIT / size_of::<T>() || bytes.len() > LIMIT || (n == 0) != bytes.is_empty() {
        return err("invalid DEV6 PCo size");
    }
    if n == 0 {
        return Ok(Vec::new());
    }
    let (decoder, mut src) = FileDecompressor::new(bytes).map_err(|e| TakError(e.to_string()))?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(n)
        .map_err(|e| TakError(e.to_string()))?;
    loop {
        match decoder
            .chunk_decompressor::<T, _>(src)
            .map_err(|e| TakError(e.to_string()))?
        {
            DecompressorItem::Chunk(mut chunk) => {
                let start = values.len();
                let count = chunk.n();
                if count == 0 || count > n - start {
                    return err("too many DEV6 PCo words");
                }
                values.resize(start + count, T::default());
                let progress = chunk
                    .read(&mut values[start..])
                    .map_err(|e| TakError(e.to_string()))?;
                if !progress.finished || progress.n_processed != count {
                    return err("incomplete DEV6 PCo chunk");
                }
                src = chunk.into_src();
            }
            DecompressorItem::EndOfData(rest) => {
                if !rest.is_empty() || values.len() != n {
                    return err("wrong DEV6 PCo stream length");
                }
                return Ok(values);
            }
        }
    }
}

fn put_len(out: &mut Vec<u8>, n: usize) -> Result<()> {
    let n = u32::try_from(n).map_err(|_| TakError("oversized DEV6 field".into()))?;
    out.extend(n.to_le_bytes());
    Ok(())
}

fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    put_len(out, bytes.len())?;
    out.extend_from_slice(bytes);
    Ok(())
}

fn key(word: u32) -> u32 {
    if word >> 31 != 0 {
        !word
    } else {
        word ^ 0x8000_0000
    }
}

fn literal(words: &[u32]) -> Result<Vec<u8>> {
    let values: Vec<f32> = words.iter().copied().map(f32::from_bits).collect();
    pack(&values)
}

fn ranked(words: &[u32]) -> Result<Vec<u8>> {
    let mut table = words.to_vec();
    table.sort_unstable_by_key(|&word| key(word));
    table.dedup();
    let mut out = Vec::new();
    put_len(&mut out, table.len())?;
    put_blob(&mut out, &literal(&table)?)?;
    let mut ranks = Vec::with_capacity(words.len());
    for &word in words {
        let rank = table
            .binary_search_by_key(&key(word), |&v| key(v))
            .map_err(|_| TakError("missing DEV6 dictionary entry".into()))?;
        ranks.push(rank as u32);
    }
    out.extend(pack(&ranks)?);
    Ok(out)
}

struct Lane {
    index: usize,
    slots: u8,
    mask: u16,
    constants: Vec<u8>,
    variable: Vec<u32>,
}

impl Lane {
    fn new(index: usize, width: usize, words: &[u32]) -> Result<Self> {
        let first = words.get(..width).unwrap_or(&[0; 17]);
        let mut mask = 0;
        for row in words.chunks_exact(width) {
            for slot in 1..width {
                if row[slot] != first[slot] {
                    mask |= 1u16 << (slot - 1);
                }
            }
        }
        let mut constants = Vec::new();
        for (slot, &word) in first[1..width].iter().enumerate() {
            if mask & (1 << slot) == 0 {
                constants.extend(word.to_le_bytes());
            }
        }
        let rows = words.len() / width;
        let count = rows
            .checked_mul(mask.count_ones() as usize)
            .ok_or_else(|| TakError("invalid DEV6 shape or size".into()))?;
        let mut variable = buffer(count)?;
        for row in words.chunks_exact(width) {
            for (slot, &word) in row[1..].iter().enumerate() {
                if mask & (1 << slot) != 0 {
                    variable.push(word);
                }
            }
        }
        Ok(Self {
            index,
            slots: (width - 1) as u8,
            mask,
            constants,
            variable,
        })
    }

    fn write(&self, out: &mut Vec<u8>, mode: u8, payload: &[u8]) -> Result<()> {
        put_len(out, self.index)?;
        out.push(self.slots);
        out.extend(self.mask.to_le_bytes());
        out.push(mode);
        put_blob(out, payload)
    }

    fn ordinary(&self, out: &mut Vec<u8>) -> Result<()> {
        if self.mask == 0 {
            return self.write(out, 0, &self.constants);
        }
        let raw = literal(&self.variable)?;
        let ranks = ranked(&self.variable)?;
        let mut payload = self.constants.clone();
        if ranks.len() < raw.len() {
            payload.extend(ranks);
            self.write(out, 2, &payload)
        } else {
            payload.extend(raw);
            self.write(out, 1, &payload)
        }
    }
}

fn block(role: &str, lanes: &[Lane]) -> Result<Vec<u8>> {
    let mut best = Vec::new();
    for lane in lanes {
        lane.ordinary(&mut best)?;
    }
    if role != "plates" || lanes.len() != 6 {
        return Ok(best);
    }
    let head = &lanes[0];
    if head.mask == 0
        || lanes
            .iter()
            .any(|s| (s.index, s.slots, s.mask) != (head.index, head.slots, head.mask))
    {
        return Ok(best);
    }
    // Matching frame vectors and masks give equal sample counts on all six.
    let mut samples = buffer(head.variable.len())?;
    for i in 0..head.variable.len() {
        samples.push(std::array::from_fn(|j| lanes[j].variable[i]));
    }
    if let Some((mode, body)) = plate::pack(&samples)? {
        if !(3..=6).contains(&mode) {
            return err("invalid DEV6 plate mode");
        }
        let mut payload = Vec::new();
        for lane in lanes {
            payload.extend_from_slice(&lane.constants);
        }
        payload.extend(body);
        if 12 + payload.len() < best.len() {
            best.clear();
            head.write(&mut best, mode, &payload)?;
        }
    }
    Ok(best)
}

pub(super) fn encode(
    role: &str,
    channels: &[Vec<u32>],
    specs: &[(usize, usize)],
) -> Result<Vec<u8>> {
    check(role, specs)?;
    if channels.len() != specs.len() {
        return err("DEV6 channel count mismatch");
    }
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = b"DEV6".to_vec();
    put_len(&mut out, specs.len())?;
    put_len(&mut out, 0)?;
    let mut frames = HashMap::new();
    let mut indices = Vec::with_capacity(specs.len());
    for (words, &(width, rows)) in channels.iter().zip(specs) {
        let size = rows
            .checked_mul(width)
            .ok_or_else(|| TakError("invalid DEV6 shape or size".into()))?;
        if words.len() != size {
            return err("DEV6 channel size mismatch");
        }
        let sequence: Vec<u32> = words.chunks_exact(width).map(|row| row[0]).collect();
        let next = frames.len();
        let index = match frames.entry(sequence) {
            Entry::Occupied(found) => *found.get(),
            Entry::Vacant(new) => {
                put_len(&mut out, rows)?;
                put_blob(&mut out, &pack(new.key())?)?;
                new.insert(next);
                next
            }
        };
        indices.push(index);
    }
    out[8..12].copy_from_slice(&(frames.len() as u32).to_le_bytes());
    drop(frames);
    for base in (0..channels.len()).step_by(6) {
        let mut lanes = Vec::with_capacity((base + 6).min(channels.len()) - base);
        for i in base..(base + 6).min(channels.len()) {
            lanes.push(Lane::new(indices[i], specs[i].0, &channels[i])?);
        }
        let packed = block(role, &lanes)?;
        if out.len() > LIMIT || packed.len() > LIMIT - out.len() {
            return err("oversized DEV6 member");
        }
        out.extend(packed);
    }
    Ok(out)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (part, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| TakError("truncated DEV6 input".into()))?;
        self.0 = rest;
        Ok(part)
    }

    fn field<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| TakError("truncated DEV6 field".into()))
    }

    fn word(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.field()?))
    }

    fn blob(&mut self) -> Result<&'a [u8]> {
        let n = self.word()? as usize;
        self.take(n)
    }
}

struct Group<'a> {
    frames: &'a [u32],
    width: usize,
    mask: u16,
    mode: u8,
    channels: usize,
    payload: &'a [u8],
}

pub(crate) fn decode(
    role: &str,
    specs: &[(usize, usize)],
    packed: &[u8],
    threads: usize,
) -> Result<Vec<u32>> {
    let words = check(role, specs)?;
    if threads == 0 || packed.len() > LIMIT || specs.is_empty() != packed.is_empty() {
        return err("invalid DEV6 input or thread count");
    }
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut reader = Reader(packed);
    if reader.take(4)? != b"DEV6" || reader.word()? as usize != specs.len() {
        return err("invalid DEV6 header");
    }
    let count = reader.word()? as usize;
    if !(1..=specs.len()).contains(&count) || count > reader.0.len() / 8 {
        return err("invalid DEV6 frame vector count");
    }
    let mut budget = specs
        .iter()
        .try_fold(0usize, |sum, &(_, rows)| sum.checked_add(rows))
        .ok_or_else(|| TakError("too many DEV6 frame rows".into()))?;
    let mut vectors = buffer(count)?;
    for _ in 0..count {
        let rows = reader.word()? as usize;
        budget = budget
            .checked_sub(rows)
            .ok_or_else(|| TakError("too many DEV6 frame rows".into()))?;
        vectors.push(unpack::<u32>(reader.blob()?, rows)?);
    }
    let mut seen = HashSet::new();
    if vectors.iter().any(|v| !seen.insert(v.as_slice())) {
        return err("duplicate DEV6 frame vector");
    }
    let mut groups = Vec::new();
    let mut index = 0;
    let mut used = 0;
    while index < specs.len() {
        let id = reader.word()? as usize;
        let frames = vectors
            .get(id)
            .ok_or_else(|| TakError("bad DEV6 frame vector".into()))?;
        let slots = u8::from_le_bytes(reader.field()?) as usize;
        let width = slots + 1;
        let mask = u16::from_le_bytes(reader.field()?);
        let mode = u8::from_le_bytes(reader.field()?);
        let payload = reader.blob()?;
        if id > used
            || slots > 16
            || (u32::from(mask) >> slots) != 0
            || (mode == 0) != (mask == 0)
            || (mode != 0 && frames.is_empty())
        {
            return err("invalid DEV6 channel layout");
        }
        used = used.max(id + 1);
        let channels = match mode {
            0..=2 => 1,
            3..=6 if role == "plates" => 6,
            _ => return err("invalid DEV6 mode for role"),
        };
        let shapes = specs
            .get(index..index + channels)
            .ok_or_else(|| TakError("excess DEV6 channels".into()))?;
        if shapes.iter().any(|&shape| shape != (width, frames.len())) {
            return err("DEV6 channel shape mismatch");
        }
        index += channels;
        groups.push(Group {
            frames,
            width,
            mask,
            mode,
            channels,
            payload,
        });
    }
    if used != count || !reader.0.is_empty() {
        return err("unused or trailing DEV6 data");
    }
    // Validate the whole shape table before allocating the output.
    let mut output = buffer(words)?;
    output.resize(words, 0);
    let mut rest = output.as_mut_slice();
    let mut jobs = Vec::with_capacity(groups.len());
    for group in groups {
        let n = group
            .channels
            .checked_mul(group.frames.len())
            .and_then(|n| n.checked_mul(group.width))
            .ok_or_else(|| TakError("DEV6 size overflow".into()))?;
        let (out, tail) = rest
            .split_at_mut_checked(n)
            .ok_or_else(|| TakError("DEV6 size overflow".into()))?;
        jobs.push((group, out));
        rest = tail;
    }
    if !rest.is_empty() {
        return err("incomplete DEV6 output");
    }
    jobs.sort_unstable_by_key(|(_, out)| std::cmp::Reverse(out.len()));
    run(jobs, threads)?;
    Ok(output)
}

// Each worker owns a disjoint output slice. The caller is one worker.
type Job<'a> = (Group<'a>, &'a mut [u32]);

fn run(jobs: Vec<Job<'_>>, threads: usize) -> Result<()> {
    let workers = threads.min(jobs.len()).min(64);
    if workers <= 1 {
        return jobs.into_iter().try_for_each(restore);
    }
    let failure: OnceLock<TakError> = OnceLock::new();
    crate::par::for_each_cpu(jobs.into_iter(), workers, || (), |job| {
        if let Err(e) = restore(job) {
            let _ = failure.set(e);
        }
    });
    if let Some(e) = failure.into_inner() {
        return Err(e);
    }
    Ok(())
}

fn restore((group, out): Job<'_>) -> Result<()> {
    let Group {
        frames,
        width,
        mask,
        mode,
        channels,
        payload,
    } = group;
    let mut input = Reader(payload);
    let mut templates = [[0; 17]; 6];
    let mut positions = [0; 16];
    let mut variables = 0;
    for slot in 1..width {
        if mask & (1 << (slot - 1)) != 0 {
            positions[variables] = slot;
            variables += 1;
        }
    }
    for template in &mut templates[..channels] {
        for (slot, word) in template[1..width].iter_mut().enumerate() {
            if mask & (1 << slot) == 0 {
                *word = input.word()?;
                if frames.is_empty() && *word != 0 {
                    return err("nonzero DEV6 empty-channel constant");
                }
            }
        }
    }
    let slots = &positions[..variables];
    let n = frames.len() * variables;
    let head = &templates[0][..width];
    match mode {
        0 => {
            if !input.0.is_empty() {
                return err("excess DEV6 constants");
            }
            expand(out, frames, head, slots, std::iter::empty())
        }
        1 => {
            let words = unpack::<f32>(input.0, n)?;
            expand(
                out,
                frames,
                head,
                slots,
                words.into_iter().map(f32::to_bits),
            )
        }
        2 => {
            let size = input.word()? as usize;
            if !(1..=n).contains(&size) {
                return err("invalid DEV6 dictionary size");
            }
            let table = unpack::<f32>(input.blob()?, size)?;
            if table
                .windows(2)
                .any(|p| key(p[0].to_bits()) >= key(p[1].to_bits()))
            {
                return err("unordered DEV6 dictionary");
            }
            let ranks = unpack::<u32>(input.0, n)?;
            if ranks.iter().any(|&rank| rank as usize >= size) {
                return err("out-of-range DEV6 rank");
            }
            let values = ranks.into_iter().map(|rank| table[rank as usize].to_bits());
            expand(out, frames, head, slots, values)
        }
        3..=6 => {
            let samples = plate::unpack(mode, input.0, n)?;
            if samples.len() != n {
                return err("wrong DEV6 plate sample count");
            }
            for (j, channel) in out.chunks_exact_mut(frames.len() * width).enumerate() {
                let values = samples.iter().map(|sample| sample[j]);
                expand(channel, frames, &templates[j][..width], slots, values)?;
            }
            Ok(())
        }
        _ => err("invalid DEV6 channel mode"),
    }
}

fn expand(
    out: &mut [u32],
    frames: &[u32],
    template: &[u32],
    slots: &[usize],
    mut values: impl Iterator<Item = u32>,
) -> Result<()> {
    // The common acquisition has ten varying slots and six constants.
    if template.len() == 17 && slots == [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
        for (row, &frame) in out.chunks_exact_mut(17).zip(frames) {
            row[0] = frame;
            for word in &mut row[1..11] {
                *word = values
                    .next()
                    .ok_or_else(|| TakError("short DEV6 samples".into()))?;
            }
            row[11..].copy_from_slice(&template[11..]);
        }
    } else {
        for (row, &frame) in out.chunks_exact_mut(template.len()).zip(frames) {
            row.copy_from_slice(template);
            row[0] = frame;
            for &slot in slots {
                row[slot] = values
                    .next()
                    .ok_or_else(|| TakError("short DEV6 samples".into()))?;
            }
        }
    }
    if values.next().is_some() {
        return err("excess DEV6 samples");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_shared_frames_preserve_every_slot() -> Result<()> {
        let a = 0x7fa0_1234u32;
        let b = 0x8000_0000u32;
        let c = 0xffc0_5555u32;
        let channels = [
            vec![],
            vec![9, 1, 9],
            vec![9, a, b, 1, a, 0, 9, a, c],
            vec![9, b, 1, 0, 9, c],
            vec![u32::MAX, a],
        ];
        let shapes = [(17, 0), (1, 3), (3, 3), (2, 3), (2, 1)];
        for role in ["analog", "plates"] {
            assert!(encode(role, &[], &[])?.is_empty());
            assert!(decode(role, &[], &[], 1)?.is_empty());
            let bytes = encode(role, &channels, &shapes)?;
            assert_eq!(&bytes[..4], b"DEV6");
            assert_eq!(&bytes[8..12], &3u32.to_le_bytes());
            for threads in [1, 4] {
                assert_eq!(decode(role, &shapes, &bytes, threads)?, channels.concat());
            }
            for cut in 0..bytes.len() {
                assert!(decode(role, &shapes, &bytes[..cut], 1).is_err());
            }
            assert!(decode(role, &shapes, &bytes, 0).is_err());
            assert!(decode(role, &[(2, usize::MAX)], &bytes, 1).is_err());
            let mut extra = bytes;
            extra.push(0);
            assert!(decode(role, &shapes, &extra, 1).is_err());
        }
        Ok(())
    }

    #[test]
    fn dictionary_checks_order_bounds_and_internal_length() -> Result<()> {
        let frames = [7u32, 8, 11];
        let mut prefix = b"DEV6".to_vec();
        for count in [1, 1, frames.len()] {
            put_len(&mut prefix, count)?;
        }
        put_blob(&mut prefix, &pack(&frames)?)?;
        let lane = Lane::new(0, 2, &[7, 1, 8, 0, 11, 2])?;
        let make = |table: &[u32], ranks: &[u32], trailing: bool| -> Result<Vec<u8>> {
            let mut payload = Vec::new();
            put_len(&mut payload, table.len())?;
            put_blob(&mut payload, &literal(table)?)?;
            payload.extend(pack(ranks)?);
            if trailing {
                payload.push(0);
            }
            let mut data = prefix.clone();
            lane.write(&mut data, 2, &payload)?;
            Ok(data)
        };
        let valid = [0x8000_0000u32, 0, 0x7fa0_0001];
        let ranks = [2, 0, 1];
        let read = |data: &[u8]| decode("analog", &[(2, 3)], data, 1);
        assert_eq!(
            read(&make(&valid, &ranks, false)?)?,
            [7, valid[2], 8, valid[0], 11, valid[1]]
        );
        assert!(read(&make(&[0, valid[0], valid[2]], &ranks, false)?).is_err());
        assert!(read(&make(&[0, 0, valid[2]], &ranks, false)?).is_err());
        assert!(read(&make(&valid, &[3, 0, 1], false)?).is_err());
        assert!(read(&make(&valid, &ranks, true)?).is_err());
        Ok(())
    }
}
