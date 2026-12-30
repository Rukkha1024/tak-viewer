//! Current motion in three stages. Prediction runs across gaps and channel
//! boundaries, independently for each component. No float arithmetic is used.
use super::logical::Layout;
use super::{buffer, LIMIT};
use crate::takm::v2::{self, decode_pco};
use crate::takm::v2_write::put_blob;
use crate::takm::{err, Result, TakError};
use pco::{
    data_types::Number,
    standalone::simple_compress,
    ChunkConfig, DeltaSpec, ModeSpec,
};

type Parts = (Vec<u8>, String, Vec<u8>, String, Vec<u8>);
const MAX_AXES: usize = 16;
const MAX_ORDER: usize = 6;
const PREFIX: usize = 16_384;
const BLOCK: usize = 128;
const GROUPS: usize = 8;
const FIRST: usize = 0;
const PREVIEW: usize = 1;
const EXACT: usize = 2;

fn push_lane<T: Number>(out: &mut Vec<u8>, lane: &[T], residual: bool) -> Result<()> {
    let mut cfg = ChunkConfig::default()
        .with_compression_level(8)
        .with_mode_spec(ModeSpec::Classic);
    if residual {
        cfg = cfg.with_delta_spec(DeltaSpec::NoOp);
    }
    let bytes = if lane.is_empty() {
        Vec::new()
    } else {
        simple_compress(lane, &cfg).map_err(|e| TakError(e.to_string()))?
    };
    put_blob(out, &bytes)
}

// Use the manifest count, never a stream's suggested allocation. Require the
// type and count of every chunk and exhaustion of the length-prefixed blob.
fn read_lane<T: Number + Default + Clone>(bytes: &[u8], n: usize) -> Result<Vec<T>> {
    if n > LIMIT / 4 || bytes.len() > LIMIT {
        return err("spatial word count or lane exceeds limit");
    }
    if n == 0 {
        return if bytes.is_empty() {
            Ok(Vec::new())
        } else {
            err("nonempty spatial lane for zero samples")
        };
    }
    decode_pco::<T>(bytes, n)
}

pub(super) fn pack_grouped(lane: &[i32]) -> Result<Vec<u8>> {
    let count = lane.len().div_ceil(BLOCK);
    let mut ranks = buffer(count)?;
    for (i, block) in lane.chunks(BLOCK).enumerate() {
        let bits: u32 = block
            .iter()
            .map(|v| 32 - v.unsigned_abs().leading_zeros())
            .sum();
        ranks.push((bits as usize * BLOCK / block.len(), i));
    }
    // The original ordinal breaks score ties, including a short last block.
    ranks.sort_unstable();
    let mut bytes = buffer(count + 8 * GROUPS)?;
    bytes.resize(count, 0);
    for (rank, (_, index)) in ranks.into_iter().enumerate() {
        bytes[index] = (rank * GROUPS / count) as u8;
    }
    let mut stream = buffer(count.div_ceil(GROUPS) * BLOCK)?;
    for group in 0..GROUPS {
        stream.clear();
        for (&id, block) in bytes[..count].iter().zip(lane.chunks(BLOCK)) {
            if usize::from(id) == group {
                stream.extend_from_slice(block);
            }
        }
        push_lane(&mut bytes, &stream, true)?;
    }
    Ok(bytes)
}

/// Decode one gK component after its outer u64 length. The ID table is in
/// sample order. Only the last block of the entire component may be short.
pub(super) fn unpack_grouped(data: &[u8], n: usize) -> Result<Vec<i32>> {
    if n > LIMIT / 4 || data.len() > LIMIT {
        return err("grouped component exceeds limit");
    }
    let (ids, rest) = data
        .split_at_checked(n.div_ceil(BLOCK))
        .ok_or_else(|| TakError("short group table".into()))?;
    let mut counts = [0usize; GROUPS];
    for (i, &id) in ids.iter().enumerate() {
        let count = counts
            .get_mut(usize::from(id))
            .ok_or_else(|| TakError("invalid spatial group ID".into()))?;
        *count += BLOCK.min(n - i * BLOCK);
    }
    let parts = v2::blobs(rest, GROUPS)?;
    let mut groups: [Vec<i32>; GROUPS] = std::array::from_fn(|_| Vec::new());
    for ((group, count), blob) in groups.iter_mut().zip(counts).zip(parts) {
        *group = read_lane::<i32>(blob, count)?;
    }
    let mut chunks = groups.each_ref().map(|lane| lane.chunks(BLOCK));
    let mut out = buffer(n)?;
    for &id in ids {
        let block = chunks[usize::from(id)]
            .next()
            .ok_or_else(|| TakError("short spatial group".into()))?;
        out.extend_from_slice(block);
    }
    Ok(out)
}

struct Track<'a> {
    index: usize,
    width: usize,
    frames: &'a [u32],
    counts: [usize; 3],
}

struct Motion<'a> {
    start: u32,
    first: u32,
    tracks: Vec<Track<'a>>,
    axes: usize,
    words: [usize; 3],
    exact_counts: [usize; MAX_AXES],
}

impl<'a> Motion<'a> {
    fn stage(&self, frame: u32) -> usize {
        if frame == self.first {
            FIRST
        } else if frame % 8 == self.start % 8 {
            PREVIEW
        } else {
            EXACT
        }
    }

    fn new(layout: &'a Layout, frames: &'a [Vec<u32>], channels: Option<&[Vec<u32>]>) -> Result<Self> {
        let n = layout.specs.len();
        if n > 1_000_000
            || layout.roles.len() != n
            || frames.len() != n
            || channels.is_some_and(|v| v.len() != n)
            || !(layout.start..=layout.stop).contains(&layout.first)
        {
            return err("invalid spatial layout");
        }
        let mut motion = Self {
            start: layout.start,
            first: layout.first,
            tracks: buffer(n)?,
            axes: 0,
            words: [0; 3],
            exact_counts: [0; MAX_AXES],
        };
        let mut remaining = LIMIT / 4;
        for (index, &(width, count)) in layout.specs.iter().enumerate() {
            match layout.roles[index].as_str() {
                "plates" | "analog" => continue,
                "spatial" => (),
                _ => return err("unknown channel role"),
            }
            let frames = &frames[index];
            if !(2..=MAX_AXES + 1).contains(&width)
                || count > remaining / width
                || frames.len() != count
                || frames.windows(2).any(|w| w[0] >= w[1])
            {
                return err("invalid spatial dimensions or frame order");
            }
            remaining -= count * width;
            if let Some(channels) = channels {
                let data = &channels[index];
                if data.len() != count * width
                    || data
                        .chunks_exact(width)
                        .zip(frames)
                        .any(|(row, &f)| row[0] != f)
                {
                    return err("spatial rows disagree with presence");
                }
            }
            if count == 0 {
                continue;
            }
            let mut counts = [0; 3];
            for &frame in frames {
                counts[motion.stage(frame)] += 1;
            }
            motion.axes = motion.axes.max(width - 1);
            for (total, rows) in motion.words.iter_mut().zip(counts) {
                *total += rows * (width - 1);
            }
            for n in &mut motion.exact_counts[..width - 1] {
                *n += counts[EXACT];
            }
            motion.tracks.push(Track {
                index,
                width,
                frames,
                counts,
            });
        }
        Ok(motion)
    }

    fn axis(&self, j: usize) -> impl Iterator<Item = &Track<'a>> {
        self.tracks.iter().filter(move |t| j < t.width)
    }

    // Both float arrangements use one blob. Only the order of (track, axis)
    // changes. Each column still visits its selected samples in frame order.
    fn visit(&self, stage: usize, by_axis: bool, mut f: impl FnMut(usize, usize)) {
        let mut column = |track: &Track<'_>, j: usize| {
            if track.counts[stage] == 0 {
                return;
            }
            for (i, &frame) in track.frames.iter().enumerate() {
                if self.stage(frame) == stage {
                    f(track.index, i * track.width + j);
                    if stage == FIRST {
                        break;
                    }
                }
            }
        };
        if by_axis {
            for j in 1..=self.axes {
                for track in self.axis(j) {
                    column(track, j);
                }
            }
        } else {
            for track in &self.tracks {
                for j in 1..track.width {
                    column(track, j);
                }
            }
        }
    }

    fn pack_stage(&self, channels: &[Vec<u32>], stage: usize, by_axis: bool) -> Result<Vec<u8>> {
        let mut lane = buffer(self.words[stage])?;
        self.visit(stage, by_axis, |t, i| {
            lane.push(f32::from_bits(channels[t][i]))
        });
        let mut bytes = Vec::new();
        push_lane(&mut bytes, &lane, false)?;
        Ok(bytes)
    }

    fn fill_stage(
        &self,
        channels: &mut [Vec<u32>],
        stage: usize,
        by_axis: bool,
        bytes: &[u8],
    ) -> Result<()> {
        let parts = v2::blobs(bytes, 1)?;
        let lane = read_lane::<f32>(parts[0], self.words[stage])?;
        let mut at = 0;
        self.visit(stage, by_axis, |t, i| {
            channels[t][i] = lane[at].to_bits();
            at += 1;
        });
        Ok(())
    }

    fn order(&self, channels: &[Vec<u32>]) -> Result<usize> {
        let mut costs = [0u64; MAX_ORDER];
        let mut prefix = buffer(PREFIX)?;
        for j in 1..=self.axes {
            prefix.clear();
            prefix.extend(
                self.axis(j)
                    .flat_map(|t| channels[t.index].chunks_exact(t.width))
                    .take(PREFIX)
                    .map(|row| key(row[j] as i32)),
            );
            for (d, cost) in costs.iter_mut().enumerate() {
                for i in (d + 1..prefix.len()).rev() {
                    prefix[i] = prefix[i].wrapping_sub(prefix[i - 1]);
                }
                *cost += prefix
                    .iter()
                    .map(|v| u64::from(32 - v.unsigned_abs().leading_zeros()))
                    .sum::<u64>();
            }
        }
        let mut best = 0;
        for i in 1..MAX_ORDER {
            if costs[i] < costs[best] {
                best = i;
            }
        }
        Ok(best + 1)
    }

    fn pack_exact(&self, channels: &[Vec<u32>], order: usize) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut direct = Vec::new();
        let mut grouped = Vec::new();
        for j in 1..=self.axes {
            let mut lane = buffer(self.exact_counts[j - 1])?;
            let mut history = History::new(order);
            for t in self.axis(j) {
                for row in channels[t.index].chunks_exact(t.width) {
                    let x = history.observe(key(row[j] as i32));
                    if self.stage(row[0]) == EXACT {
                        lane.push(x);
                    }
                }
            }
            push_lane(&mut direct, &lane, true)?;
            put_blob(&mut grouped, &pack_grouped(&lane)?)?;
        }
        Ok((direct, grouped))
    }

    fn fill_exact(
        &self,
        channels: &mut [Vec<u32>],
        order: usize,
        grouped: bool,
        bytes: &[u8],
    ) -> Result<()> {
        let parts = v2::blobs(bytes, self.axes)?;
        for (j, part) in parts.into_iter().enumerate() {
            let j = j + 1;
            let count = self.exact_counts[j - 1];
            let lane = if grouped {
                unpack_grouped(part, count)?
            } else {
                read_lane::<i32>(part, count)?
            };
            let mut values = lane.into_iter();
            let mut history = History::new(order);
            for t in self.axis(j) {
                for row in channels[t.index].chunks_exact_mut(t.width) {
                    if self.stage(row[0]) == EXACT {
                        let x = history
                            .restore(values.next().ok_or_else(|| TakError("short exact component".into()))?);
                        row[j] = key(x) as u32;
                    } else {
                        history.observe(key(row[j] as i32));
                    }
                }
            }
            if values.next().is_some() {
                return err("surplus exact samples");
            }
        }
        Ok(())
    }
}

fn key(x: i32) -> i32 {
    x ^ ((x >> 31) & i32::MAX)
}

// Before sample i, the valid prefix holds the previous value and its first
// min(i, order)-1 differences. The first few samples bootstrap one level each.
struct History {
    state: [i32; MAX_ORDER],
    len: usize,
    order: usize,
}

impl History {
    fn new(order: usize) -> Self {
        Self {
            state: [0; MAX_ORDER],
            len: 0,
            order,
        }
    }

    fn observe(&mut self, mut x: i32) -> i32 {
        for prev in &mut self.state[..self.len] {
            x = x.wrapping_sub(std::mem::replace(prev, x));
        }
        if self.len < self.order {
            self.state[self.len] = x;
            self.len += 1;
        }
        x
    }

    fn restore(&mut self, mut x: i32) -> i32 {
        let depth = self.len;
        if depth < self.order {
            self.state[depth] = x;
            self.len += 1;
        }
        for prev in self.state[..depth].iter_mut().rev() {
            x = x.wrapping_add(*prev);
            *prev = x;
        }
        x
    }
}

struct PlanTrack {
    index: usize,
    width: usize,
    count: usize,
    counts: [usize; 3],
}

/// Stage shape and word counts built once from presence runs.
pub(crate) struct Plan {
    start: u32,
    first: u32,
    tracks: Vec<PlanTrack>,
    record_counts: Vec<[usize; 3]>,
    spatial: Vec<usize>,
    ordinal: Vec<usize>,
    axes: usize,
    words: [usize; 3],
    exact_counts: [usize; MAX_AXES],
}

fn stage_of(frame: u32, first: u32, start: u32) -> usize {
    if frame == first {
        FIRST
    } else if frame % 8 == start % 8 {
        PREVIEW
    } else {
        EXACT
    }
}

impl Plan {
    pub(crate) fn new(layout: &Layout) -> Result<Self> {
        let n = layout.specs.len();
        if n > 1_000_000
            || layout.roles.len() != n
            || layout.runs.len() != n
            || !(layout.start..=layout.stop).contains(&layout.first)
        {
            return err("invalid spatial layout");
        }
        let mut plan = Self {
            start: layout.start,
            first: layout.first,
            tracks: buffer(n)?,
            record_counts: vec![[0; 3]; n],
            spatial: Vec::new(),
            ordinal: vec![usize::MAX; n],
            axes: 0,
            words: [0; 3],
            exact_counts: [0; MAX_AXES],
        };
        let mut remaining = LIMIT / 4;
        let start_mod = layout.start % 8;
        for (index, &(width, count)) in layout.specs.iter().enumerate() {
            match layout.roles[index].as_str() {
                "plates" | "analog" => continue,
                "spatial" => (),
                _ => return err("unknown channel role"),
            }
            let runs = &layout.runs[index];
            let total = runs
                .iter()
                .try_fold(0usize, |sum, &(_, n)| sum.checked_add(n as usize))
                .ok_or_else(|| TakError("run count overflow".into()))?;
            let mut previous_end = None;
            for &(lo, n) in runs {
                let last = lo
                    .checked_add(n.checked_sub(1).ok_or_else(|| TakError("zero run".into()))?)
                    .ok_or_else(|| TakError("frame overflow".into()))?;
                if previous_end.is_some_and(|end| end >= lo) {
                    return err("invalid spatial dimensions or frame order");
                }
                previous_end = Some(last);
            }
            if !(2..=MAX_AXES + 1).contains(&width) || count > remaining / width || total != count {
                return err("invalid spatial dimensions or frame order");
            }
            remaining -= count * width;
            plan.ordinal[index] = plan.spatial.len();
            plan.spatial.push(index);
            if count == 0 {
                continue;
            }
            let mut counts = [0; 3];
            for &(lo, n) in runs {
                let first_in = layout.first >= lo && layout.first - lo < n;
                let skip = (8 + start_mod - lo % 8) % 8;
                let grid = if skip < n { (n - skip).div_ceil(8) } else { 0 };
                let preview = grid - u32::from(first_in && layout.first % 8 == start_mod);
                counts[FIRST] += usize::from(first_in);
                counts[PREVIEW] += preview as usize;
                counts[EXACT] += (n - u32::from(first_in) - preview) as usize;
            }
            plan.record_counts[index] = counts;
            plan.axes = plan.axes.max(width - 1);
            for (total, rows) in plan.words.iter_mut().zip(counts) {
                *total += rows * (width - 1);
            }
            for n in &mut plan.exact_counts[..width - 1] {
                *n += counts[EXACT];
            }
            plan.tracks.push(PlanTrack { index, width, count, counts });
        }
        Ok(plan)
    }

    fn axis(&self, j: usize) -> impl Iterator<Item = &PlanTrack> {
        self.tracks.iter().filter(move |t| j < t.width)
    }

    fn fill_stage(
        &self,
        layout: &Layout,
        channels: &mut [Vec<u32>],
        stage: usize,
        by_axis: bool,
        bytes: &[u8],
    ) -> Result<()> {
        let parts = v2::blobs(bytes, 1)?;
        let lane = read_lane::<f32>(parts[0], self.words[stage])?;
        let mut at = 0usize;
        let mut fill_column = |t: &PlanTrack, j: usize, channels: &mut [Vec<u32>]| -> Result<()> {
            if t.counts[stage] == 0 {
                return Ok(());
            }
            let mut row = 0usize;
            for &(lo, n) in &layout.runs[t.index] {
                for off in 0..n {
                    let frame = lo + off;
                    if stage_of(frame, self.first, self.start) == stage {
                        let word = *lane
                            .get(at)
                            .ok_or_else(|| TakError("short spatial lane".into()))?;
                        at += 1;
                        channels[t.index][row * t.width + j] = word.to_bits();
                        if stage == FIRST {
                            return Ok(());
                        }
                    }
                    row += 1;
                }
            }
            Ok(())
        };
        if by_axis {
            for j in 1..=self.axes {
                for t in self.axis(j) {
                    fill_column(t, j, channels)?;
                }
            }
        } else {
            for t in &self.tracks {
                for j in 1..t.width {
                    fill_column(t, j, channels)?;
                }
            }
        }
        if at != lane.len() {
            return err("TAKM2 PCo sample count mismatch");
        }
        Ok(())
    }

    fn fill_exact(
        &self,
        layout: &Layout,
        channels: &mut [Vec<u32>],
        order: usize,
        grouped: bool,
        bytes: &[u8],
    ) -> Result<()> {
        let parts = v2::blobs(bytes, self.axes)?;
        for (j, part) in parts.into_iter().enumerate() {
            let j = j + 1;
            let count = self.exact_counts[j - 1];
            let lane = if grouped {
                unpack_grouped(part, count)?
            } else {
                read_lane::<i32>(part, count)?
            };
            let mut values = lane.into_iter();
            let mut history = History::new(order);
            for t in self.axis(j) {
                let mut row = 0usize;
                for &(lo, n) in &layout.runs[t.index] {
                    for off in 0..n {
                        let frame = lo + off;
                        let at = row * t.width + j;
                        if stage_of(frame, self.first, self.start) == EXACT {
                            let x = history.restore(
                                values.next().ok_or_else(|| TakError("short exact component".into()))?,
                            );
                            channels[t.index][at] = key(x) as u32;
                        } else {
                            history.observe(key(channels[t.index][at] as i32));
                        }
                        row += 1;
                    }
                }
            }
            if values.next().is_some() {
                return err("surplus exact samples");
            }
        }
        Ok(())
    }
}

pub(super) fn encode(layout: &Layout, channels: &[Vec<u32>]) -> Result<Parts> {
    let frames = layout.expanded_frames()?;
    let motion = Motion::new(layout, &frames, Some(channels))?;
    let first = motion.pack_stage(channels, FIRST, false)?;
    let preview = motion.pack_stage(channels, PREVIEW, false)?;
    let axis = motion.pack_stage(channels, PREVIEW, true)?;
    let (tag, preview) = if axis.len() < preview.len() {
        ("axis", axis)
    } else {
        ("pco", preview)
    };
    let order = motion.order(channels)?;
    let (direct, grouped) = motion.pack_exact(channels, order)?;
    let (tag_exact, exact) = if grouped.len() < direct.len() {
        ('g', grouped)
    } else {
        ('d', direct)
    };
    let plain = motion.pack_stage(channels, EXACT, false)?;
    let (codec, exact) = if exact.len() <= plain.len() {
        (format!("{tag_exact}{order}"), exact)
    } else {
        ("pco".to_owned(), plain)
    };
    Ok((first, tag.to_owned(), preview, codec, exact))
}

/// Returns all channel slots in manifest order. Device slots stay empty.
pub(super) fn decode(
    layout: &Layout,
    first: &[u8],
    preview_tag: &str,
    preview: &[u8],
    exact_tag: &str,
    exact: &[u8],
) -> Result<Vec<Vec<u32>>> {
    let by_axis = match preview_tag {
        "pco" => false,
        "axis" => true,
        _ => return err("unsupported preview codec"),
    };
    let order = match exact_tag.as_bytes() {
        b"pco" => None,
        [kind @ (b'd' | b'g'), d @ b'1'..=b'6'] => Some((usize::from(*d - b'0'), *kind == b'g')),
        _ => return err("unsupported exact codec"),
    };
    let plan = Plan::new(layout)?;
    let mut channels = init_channels(layout, &plan)?;
    plan.fill_stage(layout, &mut channels, FIRST, false, first)?;
    plan.fill_stage(layout, &mut channels, PREVIEW, by_axis, preview)?;
    if let Some((order, grouped)) = order {
        plan.fill_exact(layout, &mut channels, order, grouped, exact)?;
    } else {
        plan.fill_stage(layout, &mut channels, EXACT, false, exact)?;
    }
    Ok(channels)
}

/// Allocate one channel per manifest record with frame columns filled.
fn init_channels(layout: &Layout, plan: &Plan) -> Result<Vec<Vec<u32>>> {
    let mut channels = buffer(layout.specs.len())?;
    channels.resize_with(layout.specs.len(), Vec::new);
    for t in &plan.tracks {
        let n = t.count * t.width;
        let mut data = buffer(n)?;
        data.resize(n, 0);
        let mut row = 0usize;
        for &(lo, count) in &layout.runs[t.index] {
            for off in 0..count {
                data[row * t.width] = lo + off;
                row += 1;
            }
        }
        if row != t.count {
            return err("spatial rows disagree with presence");
        }
        channels[t.index] = data;
    }
    Ok(channels)
}

/// Decode the first-pose member straight into row bytes in spatial record order.
pub(crate) fn first_rows(layout: &Layout, plan: &Plan, bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    let parts = v2::blobs(bytes, 1)?;
    let lane = read_lane::<f32>(parts[0], plan.words[FIRST])?;
    let mut out = Vec::new();
    let mut at = 0usize;
    for (index, &(width, _)) in layout.specs.iter().enumerate() {
        if layout.roles[index] != "spatial" {
            continue;
        }
        let present = layout.runs[index]
            .iter()
            .any(|&(lo, n)| layout.first >= lo && layout.first - lo < n);
        if !present {
            out.push(Vec::new());
            continue;
        }
        let mut row = buffer(width * 4)?;
        row.extend_from_slice(&layout.first.to_le_bytes());
        for _ in 1..width {
            let word = *lane.get(at).ok_or_else(|| TakError("short spatial lane".into()))?;
            at += 1;
            row.extend_from_slice(&word.to_bits().to_le_bytes());
        }
        out.push(row);
    }
    if at != lane.len() {
        return err("TAKM2 PCo sample count mismatch");
    }
    Ok(out)
}

/// Decode the preview member into preview-only row bytes in spatial record order.
pub(crate) fn preview_rows(
    layout: &Layout,
    plan: &Plan,
    by_axis: bool,
    bytes: &[u8],
) -> Result<Vec<Vec<u8>>> {
    let parts = v2::blobs(bytes, 1)?;
    let lane = read_lane::<f32>(parts[0], plan.words[PREVIEW])?;
    let mut rows: Vec<Vec<u8>> = Vec::new();
    rows.try_reserve_exact(plan.spatial.len())
        .map_err(|e| TakError(e.to_string()))?;
    rows.resize_with(plan.spatial.len(), Vec::new);
    let start_mod = plan.start % 8;
    for t in &plan.tracks {
        let ordinal = plan.ordinal[t.index];
        let count = t.counts[PREVIEW];
        if count == 0 {
            continue;
        }
        let width = t.width;
        let n = count
            .checked_mul(width * 4)
            .ok_or_else(|| TakError("spatial row count overflow".into()))?;
        let mut data = buffer(n)?;
        data.resize(n, 0);
        let mut rank = 0usize;
        for &(lo, run_n) in &layout.runs[t.index] {
            let first_in = plan.first >= lo && plan.first - lo < run_n;
            let skip = (8 + start_mod - lo % 8) % 8;
            let mut off = skip;
            while off < run_n {
                if !(first_in && lo + off == plan.first) {
                    data[rank * width * 4..rank * width * 4 + 4]
                        .copy_from_slice(&(lo + off).to_le_bytes());
                    rank += 1;
                }
                off += 8;
            }
        }
        if rank != count {
            return err("spatial rows disagree with presence");
        }
        rows[ordinal] = data;
    }
    let mut at = 0usize;
    if by_axis {
        for j in 1..=plan.axes {
            for t in plan.axis(j) {
                let ordinal = plan.ordinal[t.index];
                let count = t.counts[PREVIEW];
                if count == 0 {
                    continue;
                }
                let width = t.width;
                let data = &mut rows[ordinal];
                for rank in 0..count {
                    let word = *lane
                        .get(at)
                        .ok_or_else(|| TakError("short spatial lane".into()))?;
                    at += 1;
                    let pos = (rank * width + j) * 4;
                    data[pos..pos + 4].copy_from_slice(&word.to_bits().to_le_bytes());
                }
            }
        }
    } else {
        for t in &plan.tracks {
            let ordinal = plan.ordinal[t.index];
            let count = t.counts[PREVIEW];
            if count == 0 {
                continue;
            }
            let width = t.width;
            let data = &mut rows[ordinal];
            for j in 1..width {
                for rank in 0..count {
                    let word = *lane
                        .get(at)
                        .ok_or_else(|| TakError("short spatial lane".into()))?;
                    at += 1;
                    let pos = (rank * width + j) * 4;
                    data[pos..pos + 4].copy_from_slice(&word.to_bits().to_le_bytes());
                }
            }
        }
    }
    if at != lane.len() {
        return err("TAKM2 PCo sample count mismatch");
    }
    Ok(rows)
}

/// Visit output rows of one spatial record in frame order, without walking missing frames.
fn for_each_output_row(
    layout: &Layout,
    plan: &Plan,
    index: usize,
    through: usize,
    mut f: impl FnMut(u32, usize, usize) -> Result<()>,
) -> Result<usize> {
    let start_mod = plan.start % 8;
    let mut out_row = 0usize;
    match through {
        FIRST => {
            for &(lo, run_n) in &layout.runs[index] {
                if plan.first >= lo && plan.first - lo < run_n {
                    f(plan.first, FIRST, out_row)?;
                    out_row += 1;
                }
            }
        }
        PREVIEW => {
            for &(lo, run_n) in &layout.runs[index] {
                let first_in = plan.first >= lo && plan.first - lo < run_n;
                let first_off = if first_in { Some(plan.first - lo) } else { None };
                let skip = (8 + start_mod - lo % 8) % 8;
                let mut p = skip;
                let mut first_pending = first_in;
                loop {
                    if p < run_n && first_in && Some(p) == first_off {
                        p += 8;
                    }
                    let next_preview = (p < run_n).then_some(p);
                    let next_first = if first_pending { first_off } else { None };
                    match (next_first, next_preview) {
                        (Some(fo), Some(po)) if fo <= po => {
                            f(lo + fo, FIRST, out_row)?;
                            out_row += 1;
                            first_pending = false;
                            if fo == po {
                                p += 8;
                            }
                        }
                        (Some(fo), None) => {
                            f(lo + fo, FIRST, out_row)?;
                            out_row += 1;
                            first_pending = false;
                        }
                        (_, Some(po)) => {
                            f(lo + po, PREVIEW, out_row)?;
                            out_row += 1;
                            p += 8;
                        }
                        (None, None) => break,
                    }
                }
            }
        }
        EXACT => {
            for &(lo, run_n) in &layout.runs[index] {
                for off in 0..run_n {
                    let frame = lo + off;
                    let stage = stage_of(frame, plan.first, plan.start);
                    f(frame, stage, out_row)?;
                    out_row += 1;
                }
            }
        }
        _ => return err("invalid spatial stage"),
    }
    Ok(out_row)
}

fn build_spatial(
    layout: &Layout,
    plan: &Plan,
    first: &[Vec<u8>],
    preview: &[Vec<u8>],
    through: usize,
) -> Result<(Vec<u8>, Vec<usize>)> {
    if first.len() != plan.spatial.len()
        || (through != FIRST && preview.len() != plan.spatial.len())
    {
        return err("channel count mismatch");
    }
    let mut rows_for = buffer(plan.spatial.len())?;
    let mut total = 10usize;
    for &index in &plan.spatial {
        let (width, count) = layout.specs[index];
        let counts = plan.record_counts[index];
        let rows = match through {
            FIRST => counts[FIRST],
            PREVIEW => counts[FIRST] + counts[PREVIEW],
            EXACT => count,
            _ => return err("invalid spatial stage"),
        };
        let head = layout.record_head(index);
        let bytes = rows
            .checked_mul(width * 4)
            .and_then(|n| n.checked_add(head.len()))
            .ok_or_else(|| TakError("spatial row count overflow".into()))?;
        total = total
            .checked_add(bytes)
            .ok_or_else(|| TakError("spatial row count overflow".into()))?;
        rows_for.push(rows);
    }
    let mut out = buffer(total)?;
    out.resize(total, 0);
    let mut header = layout.prefix();
    header[6..].copy_from_slice(&(plan.spatial.len() as u32).to_le_bytes());
    out[..10].copy_from_slice(&header);
    let mut bases = buffer(plan.spatial.len())?;
    let mut at = 10usize;
    for (ordinal, &index) in plan.spatial.iter().enumerate() {
        let width = layout.specs[index].0;
        let rows = rows_for[ordinal];
        let counts = plan.record_counts[index];
        let head = layout.record_head(index);
        let count_at = head.len() - 4;
        out[at..at + count_at].copy_from_slice(&head[..count_at]);
        out[at + count_at..at + count_at + 4].copy_from_slice(&(rows as u32).to_le_bytes());
        at += head.len();
        let base = at;
        bases.push(base);
        let first_row = &first[ordinal];
        if first_row.len() != counts[FIRST] * width * 4 {
            return err("spatial rows disagree with presence");
        }
        let preview_rows: &[u8] = if through == FIRST { &[] } else { &preview[ordinal] };
        if through != FIRST && preview_rows.len() != counts[PREVIEW] * width * 4 {
            return err("spatial rows disagree with presence");
        }
        let mut preview_at = 0usize;
        let written = for_each_output_row(layout, plan, index, through, |frame, stage, row| {
            let dest = base + row * width * 4;
            match stage {
                FIRST => out[dest..dest + width * 4].copy_from_slice(first_row),
                PREVIEW => {
                    let src = preview_at * width * 4;
                    out[dest..dest + width * 4]
                        .copy_from_slice(&preview_rows[src..src + width * 4]);
                    preview_at += 1;
                }
                EXACT => out[dest..dest + 4].copy_from_slice(&frame.to_le_bytes()),
                _ => {}
            }
            Ok(())
        })?;
        if written != rows || (through != FIRST && preview_at != counts[PREVIEW]) {
            return err("spatial rows disagree with presence");
        }
        at = at
            .checked_add(rows * width * 4)
            .ok_or_else(|| TakError("spatial row count overflow".into()))?;
    }
    if at != total {
        return err("spatial row count mismatch");
    }
    Ok((out, bases))
}

pub(crate) fn output_rows(
    layout: &Layout,
    plan: &Plan,
    first: &[Vec<u8>],
    preview: &[Vec<u8>],
    through: usize,
) -> Result<Vec<u8>> {
    build_spatial(layout, plan, first, preview, through).map(|(out, _)| out)
}

pub(crate) fn exact_rows(
    layout: &Layout,
    plan: &Plan,
    first: &[Vec<u8>],
    preview: &[Vec<u8>],
) -> Result<(Vec<u8>, Vec<usize>)> {
    build_spatial(layout, plan, first, preview, EXACT)
}

/// Fill exact lanes straight into the final channel stream rows.
pub(crate) fn fill_exact_rows(
    layout: &Layout,
    plan: &Plan,
    out: &mut [u8],
    bases: &[usize],
    tag: &str,
    bytes: &[u8],
) -> Result<()> {
    if bases.len() != plan.spatial.len() {
        return err("channel count mismatch");
    }
    let order = match tag.as_bytes() {
        b"pco" => None,
        [kind @ (b'd' | b'g'), d @ b'1'..=b'6'] => Some((usize::from(*d - b'0'), *kind == b'g')),
        _ => return err("unsupported exact codec"),
    };
    let Some((order, grouped)) = order else {
        let parts = v2::blobs(bytes, 1)?;
        let lane = read_lane::<f32>(parts[0], plan.words[EXACT])?;
        let mut at = 0usize;
        for t in &plan.tracks {
            let base = bases[plan.ordinal[t.index]];
            let width = t.width;
            let count = t.counts[EXACT];
            let record_start = at;
            let mut row = 0usize;
            let mut rank = 0usize;
            for &(lo, run_n) in &layout.runs[t.index] {
                for off in 0..run_n {
                    let frame = lo + off;
                    if stage_of(frame, plan.first, plan.start) == EXACT {
                        let dest = base + row * width * 4;
                        for j in 1..width {
                            let pos = record_start + (j - 1) * count + rank;
                            let word = *lane
                                .get(pos)
                                .ok_or_else(|| TakError("TAKM2 PCo sample count mismatch".into()))?;
                            let dst = dest + j * 4;
                            out[dst..dst + 4].copy_from_slice(&word.to_bits().to_le_bytes());
                        }
                        rank += 1;
                    }
                    row += 1;
                }
            }
            if rank != count {
                return err("TAKM2 PCo sample count mismatch");
            }
            at = at
                .checked_add((width - 1) * count)
                .ok_or_else(|| TakError("spatial row count overflow".into()))?;
        }
        if at != lane.len() {
            return err("TAKM2 PCo sample count mismatch");
        }
        return Ok(());
    };
    let parts = v2::blobs(bytes, plan.axes)?;
    for (j, part) in parts.into_iter().enumerate() {
        let j = j + 1;
        let count = plan.exact_counts[j - 1];
        let lane = if grouped {
            unpack_grouped(part, count)?
        } else {
            read_lane::<i32>(part, count)?
        };
        let mut values = lane.into_iter();
        let mut history = History::new(order);
        for t in plan.axis(j) {
            let base = bases[plan.ordinal[t.index]];
            let width = t.width;
            let mut row = 0usize;
            for &(lo, run_n) in &layout.runs[t.index] {
                for off in 0..run_n {
                    let frame = lo + off;
                    let pos = base + row * width * 4 + j * 4;
                    if stage_of(frame, plan.first, plan.start) == EXACT {
                        let x = history.restore(
                            values.next().ok_or_else(|| TakError("short exact component".into()))?,
                        );
                        out[pos..pos + 4].copy_from_slice(&(key(x) as u32).to_le_bytes());
                    } else {
                        let word = u32::from_le_bytes([out[pos], out[pos + 1], out[pos + 2], out[pos + 3]]);
                        history.observe(key(word as i32));
                    }
                    row += 1;
                }
            }
        }
        if values.next().is_some() {
            return err("surplus exact samples");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_widths_off_grid_first_and_empty_exact_component() -> Result<()> {
        let mut exact_counts = [0; MAX_AXES];
        exact_counts[..4].copy_from_slice(&[5, 3, 3, 0]);
        let motion = Motion {
            start: 2,
            first: 5,
            axes: 4,
            words: [8, 12, 11],
            exact_counts,
            tracks: vec![
                Track {
                    index: 0,
                    width: 4,
                    frames: &[5, 6, 10, 11, 18, 30],
                    counts: [1, 2, 3],
                },
                Track {
                    index: 2,
                    width: 2,
                    frames: &[2, 4, 5, 19, 26],
                    counts: [1, 2, 2],
                },
                Track {
                    index: 3,
                    width: 5,
                    frames: &[5, 10],
                    counts: [1, 1, 0],
                },
            ],
        };
        let bits = [
            0u32,
            0x8000_0000,
            0xff80_0123,
            0x7fc0_4321,
            1,
            0x8000_0001,
            0x7f7f_ffff,
        ];
        let mut source = vec![Vec::new(); 4];
        let mut blank = source.clone();
        for t in &motion.tracks {
            let words = &mut source[t.index];
            for &frame in t.frames {
                words.push(frame);
                blank[t.index].push(frame);
                for _ in 1..t.width {
                    words.push(bits[words.len() % bits.len()]);
                    blank[t.index].push(0);
                }
            }
        }
        let first = motion.pack_stage(&source, FIRST, false)?;
        for by_axis in [false, true] {
            let preview = motion.pack_stage(&source, PREVIEW, by_axis)?;
            let mut anchors = blank.clone();
            motion.fill_stage(&mut anchors, FIRST, false, &first)?;
            motion.fill_stage(&mut anchors, PREVIEW, by_axis, &preview)?;
            for order in 1..=MAX_ORDER {
                let (direct, grouped) = motion.pack_exact(&source, order)?;
                for (is_grouped, exact) in [(false, direct), (true, grouped)] {
                    let mut out = anchors.clone();
                    motion.fill_exact(&mut out, order, is_grouped, &exact)?;
                    assert_eq!(out, source);
                    let mut bad = exact.clone();
                    bad.push(0);
                    assert!(motion.fill_exact(&mut out, order, is_grouped, &bad).is_err());
                }
            }
            let exact = motion.pack_stage(&source, EXACT, false)?;
            motion.fill_stage(&mut anchors, EXACT, false, &exact)?;
            assert_eq!(anchors, source);
        }
        Ok(())
    }

    #[test]
    fn grouped_order_ties_short_tail_and_invalid_ids() -> Result<()> {
        let mut values = Vec::new();
        for value in [8, 1, 4, 2, 4, 2, 0, i32::MIN, 8] {
            values.extend([value; BLOCK]);
        }
        values.push(1);
        let mut body = pack_grouped(&values)?;
        assert_eq!(&body[..10], &[5, 0, 4, 2, 4, 3, 0, 7, 6, 1]);
        assert_eq!(unpack_grouped(&body, values.len())?, values);
        assert!(unpack_grouped(&body, values.len() + 1).is_err());
        assert!(unpack_grouped(&body, usize::MAX).is_err());
        body[0] = 8;
        assert!(unpack_grouped(&body, values.len()).is_err());
        for n in [0, 1, BLOCK - 1, BLOCK, BLOCK + 1, 9 * BLOCK] {
            let mut body = pack_grouped(&values[..n])?;
            assert_eq!(unpack_grouped(&body, n)?, values[..n]);
            body.pop();
            assert!(unpack_grouped(&body, n).is_err());
        }
        Ok(())
    }

    #[test]
    fn refuse_wrong_type_count_and_framing() -> Result<()> {
        let mut packed = Vec::new();
        push_lane(&mut packed, &[1i32, i32::MIN, 0, i32::MAX], true)?;
        let parts = v2::blobs(&packed, 1)?;
        let lane = parts[0];
        assert!(read_lane::<f32>(lane, 4).is_err());
        for n in [0, 3, 5, usize::MAX] {
            assert!(read_lane::<i32>(lane, n).is_err());
        }
        for n in 0..lane.len() {
            assert!(read_lane::<i32>(&lane[..n], 4).is_err());
        }
        let mut extra = lane.to_vec();
        extra.push(0);
        assert!(read_lane::<i32>(&extra, 4).is_err());
        assert!(v2::blobs(&packed[..packed.len() - 1], 1).is_err());
        Ok(())
    }
}
