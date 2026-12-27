//! Exact finite-coordinate runs, shared by every gap in an immutable packet.
use super::{finite, Packet};
use crate::frame_ranges::merge;
use std::ops::Range;

#[derive(Clone, Debug, Default)]
pub(super) struct Rows {
    runs: Vec<Range<usize>>,
    len: usize,
}

impl Rows {
    fn push(&mut self, run: Range<usize>) {
        self.len += run.len();
        self.runs.push(run);
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn first(&self) -> Option<usize> {
        self.runs.first().map(|run| run.start)
    }

    pub(super) fn last(&self) -> Option<usize> {
        self.runs.last().map(|run| run.end - 1)
    }

    pub(super) fn runs(&self) -> &[Range<usize>] {
        &self.runs
    }

    pub(super) fn union(ranges: Vec<Range<usize>>) -> Self {
        let runs = merge(ranges);
        Self { len: runs.iter().map(Range::len).sum(), runs }
    }

    pub(super) fn without(&self, removed: &Self) -> Self {
        let mut result = Self::default();
        let mut right = removed.runs.iter().peekable();
        for left in &self.runs {
            let mut start = left.start;
            while let Some(block) = right.peek() {
                if block.end <= start {
                    right.next();
                } else if block.start >= left.end {
                    break;
                } else {
                    if start < block.start {
                        result.push(start..block.start);
                    }
                    start = block.end;
                    if start >= left.end {
                        break;
                    }
                    right.next();
                }
            }
            if start < left.end {
                result.push(start..left.end);
            }
        }
        result
    }

    pub(super) fn contains(&self, frame: usize) -> bool {
        let index = self.runs.partition_point(|run| run.end <= frame);
        self.runs.get(index).is_some_and(|run| run.contains(&frame))
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.runs.capacity() * std::mem::size_of::<Range<usize>>()
    }

    pub(super) fn overlap(&self, other: &Self) -> Self {
        let mut result = Self::default();
        let mut right = other.runs.iter().peekable();
        for a in &self.runs {
            while let Some(b) = right.peek() {
                if b.start >= a.end {
                    break;
                }
                let start = a.start.max(b.start);
                let end = a.end.min(b.end);
                if start < end {
                    result.push(start..end);
                }
                if b.end > a.end {
                    break;
                }
                right.next();
            }
        }
        result
    }

    pub(super) fn outside(&self, before: Option<usize>, after: Option<usize>) -> Self {
        let mut result = Self::default();
        for run in &self.runs {
            if let Some(end) = before.map(|bound| bound.min(run.end)).filter(|&end| end > run.start) {
                result.push(run.start..end);
            }
            if let Some(start) = after.map(|bound| bound.max(run.start)).filter(|&start| start < run.end) {
                result.push(start..run.end);
            }
        }
        result
    }

    pub(super) fn before(&self, stop: usize, limit: usize) -> Vec<usize> {
        let end = self.runs.partition_point(|run| run.start < stop);
        let mut out: Vec<_> = self.runs[..end].iter().rev()
            .flat_map(|run| (run.start..run.end.min(stop)).rev()).take(limit).collect();
        out.reverse();
        out
    }

    pub(super) fn after(&self, start: usize, limit: usize) -> Vec<usize> {
        let begin = self.runs.partition_point(|run| run.end <= start);
        self.runs[begin..].iter().flat_map(|run| run.start.max(start)..run.end)
            .take(limit).collect()
    }

    pub(super) fn intersects(&self, range: Range<usize>) -> bool {
        let first = self.runs.partition_point(|run| run.end <= range.start);
        self.runs.get(first).is_some_and(|run| run.start < range.end)
    }

    pub(super) fn sampled(&self, count: usize, index: impl Fn(usize) -> usize) -> Vec<usize> {
        if self.len <= count {
            return self.runs.iter().flat_map(|run| run.clone()).collect();
        }
        let mut runs = self.runs.iter();
        let mut run = runs.next().unwrap();
        let mut consumed = 0;
        (0..count).map(|i| {
            let j = index(i);
            while j - consumed >= run.len() {
                consumed += run.len();
                run = runs.next().unwrap();
            }
            run.start + (j - consumed)
        }).collect()
    }

    pub(super) fn spaced(&self, count: usize) -> Vec<usize> {
        self.sampled(count, |i| i * (self.len - 1) / (count - 1))
    }

    pub(super) fn linspace(&self, count: usize) -> Vec<usize> {
        let last = self.len.saturating_sub(1);
        let step = last as f64 / (count - 1) as f64;
        self.sampled(count, |i| if i == count - 1 { last } else { (i as f64 * step) as usize })
    }
}

pub(super) fn visibility(packet: &Packet) -> Vec<Rows> {
    let tracks = packet.tracks();
    let mut rows = vec![Rows::default(); tracks];
    let mut starts = vec![None; tracks];
    for (frame, points) in packet.points.chunks_exact(tracks).enumerate() {
        for ((rows, start), &point) in rows.iter_mut().zip(&mut starts).zip(points) {
            if finite(point) {
                start.get_or_insert(frame);
            } else if let Some(first) = start.take() {
                rows.push(first..frame);
            }
        }
    }
    for (rows, start) in rows.iter_mut().zip(starts) {
        if let Some(first) = start {
            rows.push(first..packet.frames);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_joins_touching_and_nested_rows_and_drops_empty_ones() {
        let rows = Rows::union(vec![9..12, 0..3, 3..4, 1..2, 12..12, 6..6, 20..21, 10..15]);
        assert_eq!(rows.runs(), [0..4, 9..15, 20..21]);
        assert_eq!((rows.len(), rows.first(), rows.last()), (11, Some(0), Some(20)));
        for none in [vec![], vec![5..5, Range { start: 7, end: 2 }]] {
            let rows = Rows::union(none);
            assert!(rows.is_empty() && rows.runs().is_empty());
        }
        assert_eq!(Rows::union(vec![usize::MAX - 1..usize::MAX, 0..1]).len(), 2);
    }
}
