use super::*;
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
    pub fn first_active(&self, t: f64) -> usize {
        self.ends.partition_point(|&end| end < t)
    }
    pub fn busy(&self, t: f64) -> f32 {
        let mut sum = if self.playing_between(t, t) { 0.35 } else { 0. };
        // Gaussian tails below 1e-7 are invisible at this strip height.
        for a in &self.actions[self.first_active(t - 1050.)..] {
            if a.start > t + 1050. {
                break;
            }
            let d = (a.start - t).max(t - a.start - a.length).max(0.);
            sum += (-((d / 260.).powi(2))).exp();
            if sum >= 1. {
                return 1.;
            }
        }
        sum as f32
    }
    fn playing_between(&self, a: f64, b: f64) -> bool {
        self.playback
            .get(self.playback.partition_point(|v| v.1 <= a))
            .is_some_and(|v| v.0 < b)
    }
    pub fn length(&self) -> f64 {
        self.length
    }
    pub fn size(&self) -> Point {
        self.size
    }
    pub fn edited(&self) -> bool {
        self.restored || !self.past.is_empty() || self.cursor!=Cursor::default() || self.label_size!=22.
            || !self.singles || !self.shortcuts || !self.mouse
            || self.zoom_settings()!=(true,Motion::Focused,2.)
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
            self.ends.push(end);
            self.has_agent |= a.who == Who::Agent;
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
    pub(super) fn count_pauses(&mut self) {
        self.pause_count = self
            .pauses
            .iter()
            .filter(|&&(a, b)| {
                self.clips()[self.clips().partition_point(|c| c.end <= a + 200.)..]
                    .iter()
                    .take_while(|c| c.start < b - 200.)
                    .any(|c| !c.removed && c.speed < 4.)
            })
            .count();
    }
    pub fn clean_up(&mut self) -> bool {
        if self.pause_count == 0 {
            return false;
        }
        let mut parts = vec![];
        for &c in self.clips() {
            let mut part = c;
            for &(a, b) in &self.pauses[self.pauses.partition_point(|p| p.1 <= c.start)..] {
                if a >= c.end {
                    break;
                }
                if c.removed || c.speed >= 4. {
                    break;
                }
                if a > part.start + 60. && a < c.end - 60. {
                    parts.push(Clip { end: a, ..part });
                    part.start = a;
                }
                if b > part.start + 60. && b < c.end - 60. {
                    parts.push(Clip {
                        end: b,
                        speed: if part.start >= a - 1. { 8. } else { c.speed },
                        ..part
                    });
                    part.start = b;
                } else if part.start >= a - 1. && c.end <= b + 1. {
                    part.speed = 8.;
                }
            }
            parts.push(part);
        }
        self.edit(|s| s.clips = Arc::new(parts))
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
    pub fn disable_zoom(&mut self, i: usize, off: bool) -> bool {
        self.edit(|s| {
            if let Some(z) = Arc::make_mut(&mut s.zooms).get_mut(i) {
                z.disabled = off
            }
        })
    }
    pub fn trim(&mut self, i: usize, a: f64, b: f64) -> bool {
        let c = self.clips();
        if i >= c.len()
            || !(a >= if i == 0 { 0. } else { c[i - 1].end }
                && b <= c.get(i + 1).map_or(self.length, |v| v.start)
                && b - a >= 300.)
        {
            return false;
        }
        self.edit(|s| {
            let v = &mut Arc::make_mut(&mut s.clips)[i];
            v.start = a;
            v.end = b;
        })
    }
    pub fn remove_clip(&mut self, i: usize) -> bool {
        if self.clips().len() < 2 || i >= self.clips().len() {
            return false;
        }
        self.edit(|s| {
            Arc::make_mut(&mut s.clips).remove(i);
        })
    }
    pub fn pin(&mut self, i: usize) -> bool {
        let len = self.length;
        if self.clips().is_empty() || i > self.clips().len() {
            return false;
        }
        self.edit(|s| {
            let c = Arc::make_mut(&mut s.clips);
            if i == 0 {
                c[0].start = 0.
            } else if i == c.len() {
                c[i - 1].end = len
            } else if c[i].start > c[i - 1].end {
                c[i - 1].end = c[i].start
            } else {
                let n = c.remove(i);
                c[i - 1].end = n.end;
            }
        })
    }
    pub fn visible_zooms(&self, a: f64, b: f64) -> impl Iterator<Item = usize> + '_ {
        self.zoom_order[self.zoom_ends.partition_point(|&x| x < a)..]
            .iter()
            .copied()
            .take_while(move |&i| self.zooms()[i].start <= b)
            .filter(move |&i| self.zooms()[i].end >= a)
    }
}
