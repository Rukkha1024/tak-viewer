//! Output time of every cut, also while a drag changes one part.
use super::*;

/// Where each part starts, then the end. One more than there are parts.
#[derive(Clone, Copy)]
pub struct Cuts<'a> {
    times: &'a [f64],
    /// Cuts after this part lie `shift` later than in the list.
    part: usize,
    shift: f64,
}
impl Cuts<'_> {
    pub fn get(self, i: usize) -> Option<f64> {
        self.times.get(i).map(|t| if i > self.part { t + self.shift } else { *t })
    }
    pub fn at(self, i: usize) -> f64 {
        self.get(i).unwrap()
    }
    pub fn end(self) -> f64 {
        self.at(self.times.len() - 1)
    }
    /// How many come before the first one that fails. Later cuts fail too.
    pub fn count(self, ok: impl Fn(f64) -> bool) -> usize {
        let (first, rest) = self.times.split_at(self.times.len().min(self.part.saturating_add(1)));
        let n = first.partition_point(|&t| ok(t));
        if n < first.len() { n } else { n + rest.partition_point(|&t| ok(t + self.shift)) }
    }
}

impl Studio {
    pub fn cut_times(&self) -> Cuts<'_> {
        let (part, shift) = self.moved.unwrap_or((usize::MAX, 0.));
        Cuts { times: &self.output, part, shift }
    }

    /// The last action of a row that is left and starts at or before a recorded time.
    pub fn last_shown(&self, row: usize, t: f64) -> Option<usize> {
        let start = |i: usize| self.actions[i].start;
        let last = |list: &[usize], ok: &dyn Fn(f64) -> bool| list[..list.partition_point(|&i| ok(start(i)))].last().copied();
        let found = last(&self.shown[row], &|s| s <= t);
        let Some((i, _)) = self.moved else { return found };
        // Between its neighbours only the dragged part counts, as it is now.
        let (from, after) = (self.gap(i).0, self.clips().get(i + 1));
        if t < from || after.zip(found).is_some_and(|(c, k)| start(k) >= c.start) {
            return found;
        }
        let c = self.clips()[i];
        last(&self.lanes[row], &|s| s <= t && (s < c.end || c.end == self.length))
            .filter(|&k| start(k) >= c.start)
            .or_else(|| last(&self.shown[row], &|s| s < from))
    }

    /// Is recorded time missing somewhere between part `a` and the later part `b`?
    pub(super) fn apart(&self, a: usize, b: usize) -> bool {
        let up_to = |i| self.gaps.partition_point(|&g| g <= i);
        // Both sides of a dragged part count as they are now.
        let own = |i: usize| self.moved.is_some_and(|(m, _)| i == m || i == m + 1);
        self.gaps[up_to(a)..up_to(b)].iter().any(|&i| !own(i))
            || self.moved.is_some_and(|(m, _)| [m, m + 1].iter().any(|&i| a < i && i <= b && self.clips()[i - 1].end < self.clips()[i].start))
    }
    /// Has any of these parts a speed of its own? A dragged one counts as before the drag.
    pub fn sped(&self, parts: std::ops::Range<usize>) -> bool {
        self.fast.get(self.fast.partition_point(|&i| i < parts.start)).is_some_and(|&i| i < parts.end)
    }
}
