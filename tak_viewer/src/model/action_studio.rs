//! Replay editor. All positions in recorded ms unless explicitly output time.
//! Row indices refer to the current slices. Actions keep stable chronological order.
mod zoom;
mod block;
pub use zoom::{Motion, Zoom};
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, BinaryHeap};
use std::sync::Arc;

pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct View {
    pub scale: f64,
    pub centre: Point,
}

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

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Clip {
    pub start: f64,
    pub end: f64,
    pub speed: f64,
    pub removed: bool,
}

impl Clip {
    fn elapsed(self, t: f64) -> f64 {
        if self.removed {
            0.
        } else {
            (t - self.start) / self.speed
        }
    }
}

mod editing;
pub use editing::{Cursor, Effect};

#[derive(Clone, PartialEq)]
struct State {
    clips: Arc<Vec<Clip>>,
    zooms: Arc<Vec<Zoom>>,
    hidden: Arc<BTreeSet<u64>>,
}

pub struct Studio {
    length: f64,
    size: Point,
    actions: Vec<Action>,
    ends: Vec<f64>,
    targets: Vec<(f64, Point)>,
    kept_targets: Vec<(f64, Point)>,
    removed: Vec<(f64, f64)>,
    state: State,
    shortcuts: bool,
    mouse: bool,
    motion: Motion,
    level: f64,
    enabled: bool,
    pub singles: bool,
    pub cursor: Cursor,
    pub label_size: f32,
    playback: Vec<(f64, f64)>,
    pauses: Vec<(f64, f64)>,
    pub pause_count: usize,
    pub key_groups: Vec<Vec<usize>>,
    pub has_agent: bool,
    past: Vec<State>,
    future: Vec<State>,
    drag: Option<State>,
    restored: bool,
    // Derived indices, rebuilt only for the affected track.
    output: Vec<f64>,
    captions: Vec<(f64, Option<usize>)>,
    zoom_order: Vec<usize>,
    zoom_ends: Vec<f64>,
}

fn bounded(x: f64, high: f64) -> f64 {
    x.max(0.).min(high)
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
            a.target = a.target.map(|p| zoom::inside(p, size));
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
                    removed: false,
                }]
            } else {
                vec![]
            }),
            zooms: Arc::new(zoom::initial(&targets, length)),
            hidden: Default::default(),
        };
        let mut editor = Self {
            shortcuts: true,
            mouse: true,
            motion: Motion::Focused,
            level: 2.,
            enabled: true,
            singles: true,
            cursor: Cursor::default(),
            label_size: 22.,
            playback: intervals,
            pauses: vec![],
            pause_count: 0,
            key_groups: vec![],
            has_agent: false,
            length,
            size,
            actions,
            targets,
            kept_targets: Vec::new(),
            removed: Vec::new(),
            ends: vec![],
            state,
            past: vec![],
            future: vec![],
            drag: None,
            restored: false,
            output: vec![],
            captions: vec![],
            zoom_order: vec![],
            zoom_ends: vec![],
        };
        editor.prepare();
        editor.index_clips();
        editor.index_captions();
        editor.index_zooms();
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
        let i = self.removed.partition_point(|&(start,_)| start <= t);
        i == 0 || (self.removed[i-1].1 <= t && self.removed[i-1].1 != self.length)
    }

    fn index_clips(&mut self) {
        self.removed = self.clips().iter().filter(|c|c.removed).map(|c|(c.start,c.end)).collect();
        self.kept_targets = self.targets.iter().copied().filter(|&(t,_)|self.kept(t)).collect();
        self.output.clear();
        let mut sum = 0.;
        for c in self.state.clips.iter() {
            self.output.push(sum);
            sum += c.elapsed(c.end);
        }
        self.output.push(sum);
        self.count_pauses();
    }

    pub fn output_len(&self) -> f64 {
        *self.output.last().unwrap()
    }

    pub fn output_at(&self, recorded: f64) -> f64 {
        let t = bounded(recorded, self.length);
        let i = self.clips().partition_point(|c| c.end <= t);
        self.output[i]
            + self
                .clips()
                .get(i)
                .map_or(0., |c| c.elapsed(t.max(c.start)))
    }

    /// Right-continuous inverse. At a deleted span jump to its end, even at zero.
    pub fn recorded_at(&self, output: f64) -> f64 {
        let t = bounded(output, self.output_len());
        let i = self.output.partition_point(|&x| x <= t) - 1;
        self.clips().get(i).map_or_else(
            || {
                self.clips()
                    .last()
                    .map_or(self.length, |c| if c.removed { self.length } else { c.end })
            },
            |c| {
                // Dividing and multiplying by a speed can end just before a whole millisecond,
                // which would show the moment before the action.
                let at = c.start + (t - self.output[i]) * c.speed;
                let whole = at.round();
                (if (at - whole).abs() < 1e-6 { whole.max(c.start) } else { at }).min(c.end)
            },
        )
    }

    pub fn advance(&self, recorded: f64, elapsed: f64, rate: f64) -> f64 {
        self.recorded_at(self.output_at(recorded) + elapsed * rate)
    }

    pub fn cut(&mut self, t: f64) -> bool {
        let i = self.clips().partition_point(|c| c.end <= t);
        let Some(&c) = self.clips().get(i) else {
            return false;
        };
        if !(c.start < t && t < c.end) {
            return false;
        }
        self.edit(|s| {
            let clips = Arc::make_mut(&mut s.clips);
            clips[i].end = t;
            clips.insert(i + 1, Clip { start: t, ..c });
        })
    }

    pub fn set_removed(&mut self, i: usize, removed: bool) -> bool {
        self.edit(|s| {
            if let Some(c) = Arc::make_mut(&mut s.clips).get_mut(i) {
                c.removed = removed;
            }
        })
    }

    pub fn set_speed(&mut self, i: usize, speed: f64) -> bool {
        if !speed.is_finite() {
            return false;
        }
        self.edit(|s| {
            if let Some(c) = Arc::make_mut(&mut s.clips).get_mut(i) {
                c.speed = speed.clamp(0.5, 16.);
            }
        })
    }

    // Sweep starts and expirations once. A long caption may resume after a short one.
    fn index_captions(&mut self) {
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
        if !self.kept(t) || !self.kept(action.start) ||
            self.removed.partition_point(|&(start,_)|start<=action.start) != self.removed.partition_point(|&(start,_)|start<=t) {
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

    /// Compare shared tracks and display settings without serializing the recording.
    pub fn changed_by(&mut self, apply: impl FnOnce(&mut Self)) -> bool {
        let settings = |s: &Self| (s.visibility(), s.singles, s.zoom_settings(), s.cursor, s.label_size);
        let before = (self.state.clone(), settings(self));
        apply(self);
        before.0 != self.state || before.1 != settings(self)
    }

    fn replace(&mut self, next: State) -> State {
        let old = std::mem::replace(&mut self.state, next);
        if !Arc::ptr_eq(&old.clips, &self.state.clips) {
            self.index_clips();
        }
        if !Arc::ptr_eq(&old.zooms, &self.state.zooms) {
            self.index_zooms();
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

    pub fn begin_drag(&mut self) {
        self.drag.get_or_insert_with(|| self.state.clone());
    }

    pub fn end_drag(&mut self) {
        if let Some(old) = self.drag.take() {
            if old != self.state {
                self.past.push(old);
                self.future.clear();
            }
        }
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
