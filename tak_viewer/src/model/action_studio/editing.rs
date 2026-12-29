use super::*;
/// Shortest part a trim may leave, in recorded ms.
pub const MIN_PART: f64 = 300.;
/// Shortest part a cut may leave on either side. Extract drops a shorter rest.
const MIN_CUT: f64 = 60.;
/// Rounding of recorded times stays far below this.
const SLIP: f64 = 1e-6;
/// Is this long enough for a part of its own?
pub(super) fn stays(ms: f64) -> bool {
    ms >= MIN_CUT - SLIP
}
/// Speeds a part can have, 1 = as recorded.
pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.5..=16.;

/// Rows of the timeline from the top.
pub const LANES: [Who; 3] = [Who::Shortcut, Who::Mouse, Who::Agent];

/// What lies between part `i - 1` and part `i`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joint {
    /// Recorded ms removed here.
    Removed(f64),
    /// Cut only. Both sides go on as if there were no cut.
    Through,
    /// The speed changes here, or the recording starts or ends.
    Edge,
}
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Effect {
    None,
    Ring,
    Filled,
}
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Cursor {
    pub show: bool,
    pub size: f32,
    pub idle: bool,
    pub effect: Effect,
}
impl Default for Cursor {
    fn default() -> Self {
        Self {
            show: true,
            size: 38.,
            idle: false,
            effect: Effect::Ring,
        }
    }
}
impl Studio {
    fn playing_between(&self, a: f64, b: f64) -> bool {
        self.playback
            .get(self.playback.partition_point(|v| v.1 <= a))
            .is_some_and(|v| v.0 < b)
    }
    pub fn length(&self) -> f64 {
        self.length
    }
    /// The part shown at a recorded time. At a cut the later one, at the end the last one.
    pub fn clip_at(&self, t: f64) -> Option<usize> {
        let n = self.clips().len();
        (n > 0).then(|| self.clips().partition_point(|c| c.end <= t).min(n - 1))
    }
    /// Actions of one row in order of time, as indices into `actions`.
    pub fn lane(&self, i: usize) -> &[usize] {
        &self.lanes[i]
    }
    pub fn size(&self) -> Point {
        self.size
    }
    pub fn edited(&self) -> bool {
        self.restored || !self.past.is_empty() || self.cursor!=Cursor::default() || self.label_size!=22.
            || !self.singles || !self.shortcuts || !self.mouse
    }
    pub(super) fn prepare(&mut self) {
        let mut map = std::collections::HashMap::new();
        let mut end: f64 = 0.;
        for (i, a) in self.actions.iter().enumerate() {
            if a.start - end > 2600. && !self.playing_between(end, a.start) {
                self.pauses
                    .push((end + 900., a.start - if a.length > 0. { 700. } else { 0. }));
            }
            end = end.max(a.start + a.length);
            if let Some(lane) = LANES.iter().position(|&who| who == a.who) {
                self.lanes[lane].push(i);
            }
            if a.who == Who::Shortcut {
                let j = *map.entry(&a.keys).or_insert_with(|| {
                    self.key_groups.push(vec![]);
                    self.key_groups.len() - 1
                });
                self.key_groups[j].push(i);
            }
        }
        if self.length - end > 2600. && !self.playing_between(end, self.length) {
            self.pauses.push((end + 900., self.length));
        }
    }
    /// The parts with every idle stretch at 8 times. None if there is nothing to speed up.
    fn cleaned(&self) -> Option<Vec<Clip>> {
        let mut parts = vec![];
        for &c in self.clips() {
            let mut part = c;
            for &(a, b) in &self.pauses[self.pauses.partition_point(|p| p.1 <= c.start)..] {
                if a >= c.end || c.speed >= 4. {
                    break;
                }
                // What stays as it is on either side gets at least the shortest part. The idle time gives way.
                let from = if a > part.start { a.max(part.start + MIN_CUT) } else { part.start };
                let to = if b < c.end { b.min(c.end - MIN_CUT) } else { c.end };
                if to - from <= 200. {
                    continue;
                }
                if from > part.start {
                    parts.push(Clip { end: from, ..part });
                }
                parts.push(Clip { start: from, end: to, speed: 8. });
                part.start = to;
            }
            if part.start < part.end {
                parts.push(part);
            }
        }
        (parts != self.clips()).then_some(parts)
    }
    pub fn can_clean(&self) -> bool {
        *self.idle.get_or_init(|| self.cleaned().is_some())
    }
    pub fn clean_up(&mut self) -> bool {
        self.cleaned().is_some_and(|parts| self.edit(|s| s.clips = Arc::new(parts)))
    }
    pub fn set_singles(&mut self, on: bool) {
        self.singles = on;
        self.index_captions();
    }
    pub fn hide_key(&mut self, i: usize, hide: bool) -> bool {
        let Some(a) = self.actions.get(i).filter(|a| a.who == Who::Shortcut) else {
            return false;
        };
        let ids: Vec<_> = self
            .actions
            .iter()
            .enumerate()
            .filter(|(_, v)| v.who == Who::Shortcut && v.keys == a.keys)
            .map(|(_, a)| a.seq)
            .collect();
        self.edit(|s| {
            let h = Arc::make_mut(&mut s.hidden);
            for j in ids {
                if hide {
                    h.insert(j);
                } else {
                    h.remove(&j);
                }
            }
        })
    }
    /// 300 ms stay. A part that is shorter already may keep its length.
    pub fn trim(&mut self, i: usize, a: f64, b: f64) -> bool {
        let Some(&c) = self.clips().get(i) else { return false };
        let before = self.drag.as_ref().and_then(|d| d.clips.get(i)).unwrap_or(&c);
        let least = MIN_PART.min(before.end - before.start);
        let (low, high) = (self.gap(i).0, self.gap(i + 1).1);
        if !(a >= low && b <= high && b - a >= least - SLIP) {
            return false;
        }
        // Back at its neighbour but for rounding: nothing is removed there.
        let (a, b) = (if a - low < SLIP { low } else { a }, if high - b < SLIP { high } else { b });
        self.edit_part(i, Clip { start: a, end: b, ..c })
    }
    pub fn remove_clip(&mut self, i: usize) -> bool {
        if self.clips().len() < 2 || i >= self.clips().len() {
            return false;
        }
        self.edit(|s| {
            Arc::make_mut(&mut s.clips).remove(i);
        })
    }
    /// The parts that lose something without recorded time `a` to `b`, and what stays of the first and the last.
    /// None if nothing goes or nothing would stay.
    fn without(&self, a: f64, b: f64) -> Option<(std::ops::Range<usize>, [Option<Clip>; 2])> {
        let c = self.clips();
        let (i, j) = (c.partition_point(|c| c.end <= a), c.partition_point(|c| c.start < b));
        if !(b - a > SLIP && i < j) {
            return None;
        }
        let rest = [Clip { end: a, ..c[i] }, Clip { start: b, ..c[j - 1] }].map(|p| stays(p.end - p.start).then_some(p));
        (i > 0 || j < c.len() || rest.iter().any(Option::is_some)).then_some((i..j, rest))
    }
    pub fn can_extract(&self, a: f64, b: f64) -> bool {
        self.without(a, b).is_some()
    }
    /// Remove recorded time `a` to `b` from every part and close up. One undo step.
    /// The last part always stays.
    pub fn extract(&mut self, a: f64, b: f64) -> bool {
        self.without(a, b).is_some_and(|(gone, rest)| self.edit(|s| {
            Arc::make_mut(&mut s.clips).splice(gone, rest.into_iter().flatten());
        }))
    }
    /// Recorded time missing before part `i`. `i == clips().len()` is the end of the recording.
    pub fn gap(&self, i: usize) -> (f64, f64) {
        let c = self.clips();
        let start = i.checked_sub(1).and_then(|i| c.get(i)).map_or(0., |c| c.end);
        (start, c.get(i).map_or(self.length, |c| c.start))
    }
    pub fn joint(&self, i: usize) -> Joint {
        let c = self.clips();
        let (a, b) = self.gap(i);
        if a < b && i <= c.len() {
            return Joint::Removed(b - a);
        }
        match i.checked_sub(1).and_then(|j| c.get(j)).zip(c.get(i)) {
            Some((l, r)) if l.speed == r.speed => Joint::Through,
            _ => Joint::Edge,
        }
    }
    /// Parts that fill the removed time before part `i`, with a mark for those that the file held as removed.
    /// These come back as they were. The rest takes the speed of the part it touches, the one before first.
    fn filling(&self, i: usize) -> Vec<(Clip, bool)> {
        let ((mut at, end), c) = (self.gap(i), self.clips());
        let speed = |i: usize| c.get(i.min(c.len().saturating_sub(1))).map_or(1., |c| c.speed);
        let mut out: Vec<(Clip, bool)> = vec![];
        for p in marked(&self.state.dropped, at, end) {
            if at < p.start {
                out.push((Clip { start: at, end: p.start, speed: out.last().map_or(speed(i.saturating_sub(1)), |v| v.0.speed) }, false));
            }
            at = p.end;
            out.push((p, true));
        }
        if at < end {
            out.push((Clip { start: at, end, speed: speed(if out.is_empty() { i.saturating_sub(1) } else { i }) }, false));
        }
        out
    }
    /// Output time that `restore` adds.
    pub fn restored_time(&self, i: usize) -> f64 {
        if i > self.clips().len() { 0. } else { self.filling(i).iter().map(|c| c.0.duration()).sum() }
    }
    /// Put the time removed before part `i` back.
    pub fn restore(&mut self, i: usize) -> bool {
        matches!(self.joint(i), Joint::Removed(_)) && self.pin(i)
    }
    /// Take away the cut before part `i` when nothing changes there.
    pub fn join(&mut self, i: usize) -> bool {
        self.joint(i) == Joint::Through && self.pin(i)
    }
    /// Close what lies before part `i`: bring removed time back, or drop the cut.
    pub fn pin(&mut self, i: usize) -> bool {
        let n = self.clips().len();
        if n == 0 || i > n {
            return false;
        }
        let (from, to) = self.gap(i);
        let mut fill = self.filling(i);
        self.edit(|s| {
            let c = Arc::make_mut(&mut s.clips);
            if fill.is_empty() {
                if (1..n).contains(&i) {
                    let part = c.remove(i);
                    c[i - 1].end = part.end;
                }
                return;
            }
            // No new cut where nothing changes.
            if i > 0 && !fill[0].1 {
                c[i - 1].end = fill.remove(0).0.end;
            }
            if i < n && fill.last().is_some_and(|v| !v.1) {
                c[i].start = fill.pop().unwrap().0.start;
            }
            c.splice(i..i, fill.into_iter().map(|v| v.0));
            if marked(&s.dropped, from, to).next().is_some() {
                // Only what came back loses its mark.
                s.dropped = Arc::new(s.dropped.iter().flat_map(|d| [Clip { end: d.end.min(from), ..*d }, Clip { start: d.start.max(to), ..*d }])
                    .filter(|d| d.start < d.end).collect());
            }
        })
    }
}

/// What the marked parts cover of a stretch of removed time.
pub(super) fn marked(dropped: &[Clip], a: f64, b: f64) -> impl Iterator<Item = Clip> + '_ {
    dropped[dropped.partition_point(|c| c.end <= a)..].iter().take_while(move |c| a < b && c.start < b)
        .map(move |c| Clip { start: c.start.max(a), end: c.end.min(b), ..*c })
}
