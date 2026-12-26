//! The choices of the export window that no file is written with yet: the frame range and the
//! first value of every row. Not answered by the user yet, so each stands in one place here:
//! the first range of an open file, the range of files that are not open.

use tak_core::c3d::Options;

/// What the window knows about the one open file it exports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenTake { pub whole: (i64, i64), pub working: (i64, i64), pub rate: f64 }

/// One end of the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge { Take, Working, Custom(i64) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range { pub start: Edge, pub end: Edge }

/// One open file starts with its working range. Files that are not open, and several files, give all their frames.
pub fn first_range(open: Option<&OpenTake>) -> Range {
    let edge = if open.is_some() { Edge::Working } else { Edge::Take };
    Range { start: edge, end: edge }
}

/// First values of the other rows.
pub fn first_options() -> Options { Options::default() }

impl Edge {
    pub fn label(self, end: bool) -> &'static str {
        match (self, end) {
            (Edge::Take, false) => "Take First Frame",
            (Edge::Take, true) => "Take Last Frame",
            (Edge::Working, false) => "Start of Working Range",
            (Edge::Working, true) => "End of Working Range",
            (Edge::Custom(_), _) => "Custom",
        }
    }

    fn frame(self, open: &OpenTake, end: bool) -> i64 {
        let pick = |(first, last): (i64, i64)| if end { last } else { first };
        match self { Edge::Take => pick(open.whole), Edge::Working => pick(open.working), Edge::Custom(frame) => frame.clamp(open.whole.0, open.whole.1) }
    }
}

impl Range {
    /// First and last frame.
    pub fn frames(self, open: &OpenTake) -> (i64, i64) { (self.start.frame(open, false), self.end.frame(open, true)) }

    /// Change one end. A typed number at the other end moves along, so the range never turns around.
    pub fn set(&mut self, end: bool, edge: Edge, open: &OpenTake) {
        if end { self.end = edge } else { self.start = edge }
        let (first, last) = self.frames(open);
        if first <= last { return; }
        match (end, self.start, self.end) {
            (true, Edge::Custom(_), _) => self.start = Edge::Custom(last),
            (false, _, Edge::Custom(_)) => self.end = Edge::Custom(first),
            // The other end is no number: the number just typed stops there.
            (true, ..) => self.end = Edge::Custom(first),
            (false, ..) => self.start = Edge::Custom(last),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: OpenTake = OpenTake { whole: (0, 1965), working: (100, 900), rate: 100.0 };

    #[test]
    fn an_open_file_starts_with_its_working_range_and_others_with_all_frames() {
        assert_eq!(first_range(Some(&OPEN)).frames(&OPEN), (100, 900));
        assert_eq!(first_range(None), Range { start: Edge::Take, end: Edge::Take });
        assert_eq!(first_range(None).frames(&OPEN), (0, 1965));
    }

    #[test]
    fn the_range_never_turns_around() {
        let mut range = first_range(Some(&OPEN));
        range.set(false, Edge::Custom(950), &OPEN);
        assert_eq!(range.frames(&OPEN), (900, 900), "a number stops at the other end");
        range.set(true, Edge::Take, &OPEN);
        range.set(false, Edge::Custom(1500), &OPEN);
        assert_eq!(range.frames(&OPEN), (1500, 1965));
        range.set(true, Edge::Working, &OPEN);
        assert_eq!(range, Range { start: Edge::Custom(900), end: Edge::Working }, "the typed start moves along");
        range.set(true, Edge::Custom(5000), &OPEN);
        assert_eq!(range.frames(&OPEN), (900, 1965), "never outside the take");
    }
}
