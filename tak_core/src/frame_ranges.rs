//! Ranges of frames: order, limits, text, merging and missing runs. First and last frame both
//! count, except in `Range`. What counts as missing is the caller's: recorded or shown samples.

use std::ops::Range;

/// A frame kept inside `first..=last`. A take that ends before it starts has one frame.
pub fn inside(frame: i64, first: i64, last: i64) -> i64 {
    frame.clamp(first, last.max(first))
}

/// A frame range from two ends given in any order: start <= end, both inside `first..=last`.
pub fn ordered_range(a: i64, b: i64, first: i64, last: i64) -> (i64, i64) {
    let (a, b) = (inside(a, first, last), inside(b, first, last));
    (a.min(b), a.max(b))
}

/// `first:last` of the report commands. A sign is allowed, a space or a reversed pair is not.
pub fn parse_colon(text: &str) -> Option<(i64, i64)> {
    let (first, last) = text.split_once(':')?;
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (first <= last).then_some((first, last))
}

/// `a-b` of the picture options, frame numbers from 0. Spaces are allowed. The order stays as
/// typed: `ordered_range` puts it right when a view takes it.
pub fn parse_dashed(text: &str) -> Option<(i64, i64)> {
    let (a, b) = text.trim().split_once('-')?;
    let frame = |text: &str| text.trim().parse::<u64>().ok().and_then(|n| i64::try_from(n).ok());
    Some((frame(a)?, frame(b)?))
}

/// Sorted ranges without overlaps. Ranges that touch become one, empty ones go.
pub fn merge<T: Copy + Ord>(mut ranges: Vec<Range<T>>) -> Vec<Range<T>> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut out: Vec<Range<T>> = Vec::new();
    for range in ranges {
        if let Some(last) = out.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else if !range.is_empty() {
            out.push(range);
        }
    }
    out
}

/// The parts of `first..=last` that no run covers. `present` is in frame order, its runs may
/// reach over both ends.
pub fn missing_runs(present: impl IntoIterator<Item = (i64, i64)>, first: i64, last: i64) -> Vec<(i64, i64)> {
    let mut missing = Vec::new();
    let mut cursor = first;
    for (start, end) in present.into_iter().skip_while(|&(_, end)| end < first).take_while(|&(start, _)| start <= last) {
        if cursor < start {
            missing.push((cursor, start - 1));
        }
        cursor = end + 1;
    }
    if cursor <= last {
        missing.push((cursor, last));
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_ascending_and_inside_the_take() {
        assert_eq!(ordered_range(900, 300, 0, 1000), (300, 900));
        assert_eq!(ordered_range(-5, 2000, 0, 1000), (0, 1000));
        assert_eq!(ordered_range(7, 7, 0, 10), (7, 7));
        assert_eq!(ordered_range(20, 30, 0, 10), (10, 10));
        assert_eq!(ordered_range(-3, -9, -5, 10), (-5, -3), "a take can start before 0");
        assert_eq!(ordered_range(i64::MAX, i64::MIN, 0, 10), (0, 10));
        assert_eq!(ordered_range(0, 9, 4, 1), (4, 4), "an end before the first frame counts as one frame");
    }
}
