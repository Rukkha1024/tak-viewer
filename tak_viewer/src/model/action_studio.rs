//! Replay editor. All positions in recorded ms unless explicitly output time.
//! Row indices refer to the current slices. Actions keep stable chronological order.
mod block;
#[cfg(test)]
mod tests;

use std::cell::OnceCell;
use std::collections::{BTreeSet, BinaryHeap};
use std::sync::Arc;

pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Shortcut,
    Mouse,
    Agent,
    Other,
}

pub struct Action {
    pub seq: u64,
    pub start: f64,
    pub length: f64,
    pub who: Who,
    pub keys: String,
    pub caption: String,
    pub target: Option<Point>,
}

impl Action {
    fn expires(&self) -> f64 {
        self.start + self.length.max(1400.)
    }

    pub fn caps(&self) -> impl Iterator<Item = &str> {
        self.keys
            .split('+')
            .map(str::trim)
            .filter(|key| self.who == Who::Shortcut && !key.is_empty())
    }
}

pub struct Caption<'a> {
    pub index: usize,
    pub action: &'a Action,
    pub opacity: f64,
}

/// One kept part. Recorded time between two clips is removed and takes no output time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub start: f64,
    pub end: f64,
    pub speed: f64,
}

impl Clip {
    fn elapsed(self, t: f64) -> f64 {
        (t - self.start) / self.speed
    }
    /// Output time of the whole part.
    pub fn duration(self) -> f64 {
        self.elapsed(self.end)
    }
}

mod cuts;
mod editing;
pub use block::Snapshot;
pub use editing::{Cursor, Effect, Joint, LANES, MIN_PART, SPEEDS};

#[derive(Clone, PartialEq)]
struct State {
    clips: Arc<Vec<Clip>>,
    /// Parts that the file marks as removed. They count only where no part lies now.
    dropped: Arc<Vec<Clip>>,
    hidden: Arc<BTreeSet<u64>>,
}

pub struct Studio {
    length: f64,
    size: Point,
    actions: Vec<Action>,
    /// Written for viewers up to v0.152.0, which followed clicks with a zoom.
    targets: Arc<Vec<(f64, Point)>>,
    /// Zooms saved by those viewers. Not used here. Written back unchanged.
    zooms: Arc<block::Zooms>,
    state: State,
    shortcuts: bool,
    mouse: bool,
    pub singles: bool,
    pub cursor: Cursor,
    pub label_size: f32,
    playback: Vec<(f64, f64)>,
    pauses: Vec<(f64, f64)>,
    /// Would Clean Up change anything? Found when asked, once per edit.
    idle: OnceCell<bool>,
    pub key_groups: Vec<Vec<usize>>,
    /// Per group: at least one of its presses is not hidden.
    pub key_shown: Vec<bool>,
    lanes: [Vec<usize>; 3],
    /// The same without the removed actions.
    shown: [Vec<usize>; 3],
    past: Vec<State>,
    future: Vec<State>,
    drag: Option<State>,
    restored: bool,
    // Derived indices, rebuilt only for the affected track.
    output: Vec<f64>,
    /// Parts with removed time before them, and parts with a speed of their own.
    gaps: Vec<usize>,
    fast: Vec<usize>,
    /// The part that a drag changes, and how much later everything after it lies. `output` and
    /// `shown` stay as they were, so that a move costs the same with any number of parts.
    moved: Option<(usize, f64)>,
    captions: Vec<(f64, Option<usize>)>,
}

fn bounded(x: f64, high: f64) -> f64 {
    x.max(0.).min(high)
}
fn inside(p: Point, size: Point) -> Point {
    [bounded(p[0], size[0]), bounded(p[1], size[1])]
}

impl Studio {
    pub fn new(actions: Vec<Action>, length: f64, size: Point) -> Self {
        Self::with_playback(actions, length, size, vec![])
    }
    /// Playback intervals use recorded milliseconds. An interval is busy even without input.
    pub fn with_playback(
        mut actions: Vec<Action>,
        length: f64,
        size: Point,
        mut playback: Vec<(f64, f64)>,
    ) -> Self {
        playback.retain(|&(a, b)| a.is_finite() && b.is_finite() && a < b);
        playback.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut intervals: Vec<(f64, f64)> = Vec::new();
        for (a, b) in playback {
            if let Some(last) = intervals.last_mut().filter(|v| v.1 >= a) {
                last.1 = last.1.max(b);
            } else {
                intervals.push((a, b));
            }
        }
        let length = bounded(length, f64::MAX);
        let size = size.map(|n| bounded(n, f64::MAX));
        for a in &mut actions {
            a.start = bounded(a.start, length);
            a.length = bounded(a.length, f64::MAX);
            a.target = a.target.map(|p| inside(p, size));
        }
        actions.sort_by(|a, b| a.start.total_cmp(&b.start));
        let targets: Vec<_> = actions
            .iter()
            .filter(|a| a.who == Who::Mouse)
            .filter_map(|a| Some((a.start, a.target?)))
            .collect();
        let state = State {
            clips: Arc::new(if length > 0. {
                vec![Clip {
                    start: 0.,
                    end: length,
                    speed: 1.,
                }]
            } else {
                vec![]
            }),
            dropped: Default::default(),
            hidden: Default::default(),
        };
        let mut editor = Self {
            shortcuts: true,
            mouse: true,
            singles: true,
            cursor: Cursor::default(),
            label_size: 22.,
            playback: intervals,
            pauses: vec![],
            idle: OnceCell::new(),
            key_groups: vec![],
            key_shown: vec![],
            lanes: Default::default(),
            shown: Default::default(),
            length,
            size,
            actions,
            targets: Arc::new(targets),
            zooms: Default::default(),
            state,
            past: vec![],
            future: vec![],
            drag: None,
            restored: false,
            output: vec![],
            gaps: vec![],
            fast: vec![],
            moved: None,
            captions: vec![],
        };
        editor.prepare();
        editor.index_clips();
        editor.index_captions();
        editor
    }

    pub fn actions(&self) -> &[Action] {
        &self.actions
    }
    pub fn clips(&self) -> &[Clip] {
        &self.state.clips
    }
    pub fn hidden(&self, i: usize) -> bool {
        self.actions.get(i).is_some_and(|a| a.who == Who::Shortcut && self.state.hidden.contains(&a.seq))
    }
    pub fn visibility(&self) -> (bool, bool) {
        (self.shortcuts, self.mouse)
    }

    pub fn kept(&self, t: f64) -> bool {
        let c = self.clips();
        match c.get(c.partition_point(|c| c.end <= t)) {
            Some(c) => c.start <= t,
            None => c.last().is_none_or(|c| c.end >= self.length),
        }
    }

    fn index_clips(&mut self) {
        self.moved = None;
        self.idle = OnceCell::new();
        self.output.clear();
        let mut sum = 0.;
        for c in self.state.clips.iter() {
            self.output.push(sum);
            sum += c.elapsed(c.end);
        }
        self.output.push(sum);
        let c = &self.state.clips;
        self.gaps = (1..c.len()).filter(|&i| c[i - 1].end < c[i].start).collect();
        self.fast = (0..c.len()).filter(|&i| c[i].speed != 1.).collect();
        self.shown = self.lanes.each_ref().map(|lane| lane.iter().copied().filter(|&i| self.kept(self.actions[i].start)).collect());
    }

    pub fn output_len(&self) -> f64 {
        self.cut_times().end()
    }

    pub fn output_at(&self, recorded: f64) -> f64 {
        let t = bounded(recorded, self.length);
        let i = self.clips().partition_point(|c| c.end <= t);
        self.cut_times().at(i)
            + self
                .clips()
                .get(i)
                .map_or(0., |c| c.elapsed(t.max(c.start)))
    }

    /// Right-continuous inverse. At a deleted span jump to its end, even at zero.
    pub fn recorded_at(&self, output: f64) -> f64 {
        let cuts = self.cut_times();
        let t = bounded(output, cuts.end());
        let i = cuts.count(|x| x <= t).max(1) - 1;
        self.clips().get(i).map_or_else(
            || {
                self.clips().last().map_or(self.length, |c| c.end)
            },
            |c| {
                // Dividing and multiplying by a speed can end just before a whole millisecond,
                // which would show the moment before the action.
                let at = c.start + (t - cuts.at(i)) * c.speed;
                let whole = at.round();
                (if (at - whole).abs() < 1e-6 { whole.max(c.start) } else { at }).min(c.end)
            },
        )
    }

    /// The moment to show for a recorded time. The end of the last part already belongs to what
    /// was removed after it, so the last whole millisecond before stands for it.
    pub fn shown_at(&self, t: f64) -> f64 {
        match self.clips().last() {
            Some(c) if t >= c.end && c.end < self.length => (c.end.ceil() - 1.).max(c.start),
            _ => t,
        }
    }

    pub fn advance(&self, recorded: f64, elapsed: f64, rate: f64) -> f64 {
        self.recorded_at(self.output_at(recorded) + elapsed * rate)
    }

    /// The part that a cut at this time would split. None if a side would get too short.
    pub fn can_cut(&self, t: f64) -> Option<usize> {
        let i = self.clips().partition_point(|c| c.end <= t);
        let c = self.clips().get(i)?;
        (editing::stays(t - c.start) && editing::stays(c.end - t)).then_some(i)
    }
    pub fn cut(&mut self, t: f64) -> bool {
        let Some(i) = self.can_cut(t) else { return false };
        self.edit(|s| {
            let clips = Arc::make_mut(&mut s.clips);
            let c = clips[i];
            clips[i].end = t;
            clips.insert(i + 1, Clip { start: t, ..c });
        })
    }

    pub fn set_speed(&mut self, i: usize, speed: f64) -> bool {
        let Some(&c) = self.clips().get(i).filter(|_| speed.is_finite()) else { return false };
        self.edit_part(i, Clip { speed: speed.clamp(*SPEEDS.start(), *SPEEDS.end()), ..c })
    }

    // Sweep starts and expirations once. A long caption may resume after a short one.
    fn index_captions(&mut self) {
        self.key_shown = self.key_groups.iter().map(|g| g.iter().any(|&i| !self.hidden(i))).collect();
        self.captions.clear();
        let mut events = Vec::new();
        for (i, a) in self.actions.iter().enumerate() {
            match a.who {
                Who::Shortcut
                    if !self.shortcuts
                        || self.hidden(i)
                        || (!self.singles && !a.keys.contains('+')) =>
                {
                    continue
                }
                Who::Mouse if !self.mouse => continue,
                _ => {}
            }
            events.push((a.start, Some(i)));
            events.push((a.expires(), None));
        }
        events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut active = BinaryHeap::<usize>::new();
        for (t, start) in events {
            active.extend(start);
            while active
                .peek()
                .is_some_and(|&i| self.actions[i].expires() <= t)
            {
                active.pop();
            }
            self.captions.push((t, active.peek().copied()));
        }
    }

    pub fn caption_at(&self, t: f64) -> Option<Caption<'_>> {
        if t > self.length {
            return None;
        }
        let k = self.captions.partition_point(|&(x, _)| x <= t);
        let index = self.captions[k.checked_sub(1)?].1?;
        let action = &self.actions[index];
        // Not across removed time.
        let (a, b) = self.clip_at(action.start).zip(self.clip_at(t)).unwrap_or_default();
        if !self.kept(t) || !self.kept(action.start) || self.apart(a, b) {
            return None;
        }
        let opacity = ((t - action.start) / 110.)
            .min((action.expires() - t) / 180.)
            .min(1.);
        Some(Caption {
            index,
            action,
            opacity,
        })
    }

    pub fn set_hidden(&mut self, i: usize, hidden: bool) -> bool {
        if self.actions.get(i).map(|a| a.who) != Some(Who::Shortcut) {
            return false;
        }
        let seq = self.actions[i].seq;
        self.edit(|s| {
            if hidden {
                Arc::make_mut(&mut s.hidden).insert(seq);
            } else {
                Arc::make_mut(&mut s.hidden).remove(&seq);
            }
        })
    }

    pub fn set_visibility(&mut self, shortcuts: bool, mouse: bool) -> bool {
        if self.visibility() == (shortcuts, mouse) {
            return false;
        }
        self.shortcuts = shortcuts;
        self.mouse = mouse;
        self.index_captions();
        true
    }

    fn replace(&mut self, next: State) -> State {
        let old = std::mem::replace(&mut self.state, next);
        if !Arc::ptr_eq(&old.clips, &self.state.clips) || self.moved.is_some() {
            self.index_clips();
        }
        if !Arc::ptr_eq(&old.hidden, &self.state.hidden) {
            self.index_captions();
        }
        old
    }

    fn edit(&mut self, change: impl FnOnce(&mut State)) -> bool {
        let mut next = self.state.clone();
        change(&mut next);
        if next == self.state {
            return false;
        }
        let old = self.replace(next);
        if self.drag.is_none() {
            self.past.push(old);
            self.future.clear();
        }
        true
    }

    /// Change one part. A drag calls this for every move, so it touches nothing else then.
    fn edit_part(&mut self, i: usize, part: Clip) -> bool {
        if self.clips()[i] == part {
            return false;
        }
        if self.drag.is_none() {
            return self.edit(|s| Arc::make_mut(&mut s.clips)[i] = part);
        }
        if self.moved.is_some_and(|(at, _)| at != i) {
            self.index_clips();
        }
        // Only the first move copies the list, away from the state that the drag may go back to.
        Arc::make_mut(&mut self.state.clips)[i] = part;
        self.moved = Some((i, part.duration() - (self.output[i + 1] - self.output[i])));
        true
    }

    pub fn begin_drag(&mut self) {
        self.drag.get_or_insert_with(|| self.state.clone());
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn end_drag(&mut self) {
        let Some(old) = self.drag.take() else { return };
        if self.moved.is_some() {
            self.index_clips();
        }
        if old != self.state {
            self.past.push(old);
            self.future.clear();
        }
    }

    /// Put back what the running drag changed. No undo step.
    pub fn cancel_drag(&mut self) {
        if let Some(old) = self.drag.take() {
            self.replace(old);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.end_drag();
        let Some(previous) = self.past.pop() else {
            return false;
        };
        let current = self.replace(previous);
        self.future.push(current);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end_drag();
        let Some(next) = self.future.pop() else {
            return false;
        };
        let current = self.replace(next);
        self.past.push(current);
        true
    }
}
