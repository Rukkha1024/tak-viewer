use super::{bounded, Arc, Point, Studio, View};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Motion {
    Focused,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Zoom {
    pub start: f64,
    pub end: f64,
    pub level: Option<f64>,
    pub aim: Option<Point>,
    pub disabled: bool,
}

pub(super) fn inside(p: Point, size: Point) -> Point {
    [bounded(p[0], size[0]), bounded(p[1], size[1])]
}

pub(super) fn initial(targets: &[(f64, Point)], length: f64) -> Vec<Zoom> {
    let mut result: Vec<Zoom> = Vec::new();
    if length == 0. {
        return result;
    }
    for &(t, _) in targets {
        let start = (t - 650.).max(0.);
        let end = (t + 1500.).min(length);
        if let Some(last) = result.last_mut() {
            if start - last.end < 900. {
                last.end = end;
                continue;
            }
        }
        result.push(Zoom {
            start,
            end,
            level: None,
            aim: None,
            disabled: false,
        });
    }
    result
}

fn ease(k: f64) -> f64 {
    let k = k.clamp(0., 1.);
    k * k * k * (k * (6. * k - 15.) + 10.)
}

fn mix(a: Point, b: Point, k: f64) -> Point {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

impl Studio {
    pub fn zooms(&self) -> &[Zoom] {
        &self.state.zooms
    }

    pub fn zoom_settings(&self) -> (bool, Motion, f64) {
        (self.enabled, self.motion, self.level)
    }

    pub fn set_zoom_settings(&mut self, enabled: bool, motion: Motion, level: f64) -> bool {
        if !level.is_finite() {
            return false;
        }
        let old = self.zoom_settings();
        self.enabled = enabled;
        self.motion = motion;
        self.level = level.clamp(1.2, 4.);
        old != self.zoom_settings()
    }

    pub fn add_zoom(&mut self, t: f64) -> Option<usize> {
        if self.length == 0. || !t.is_finite() {
            return None;
        }
        let t = bounded(t, (self.length - 600.).max(0.));
        let follow = self
            .targets
            .get(self.targets.partition_point(|p| p.0 < t))
            .is_some_and(|p| p.0 <= t + 2000.);
        let i = self.zooms().len();
        let z = Zoom {
            start: t,
            end: (t + 2000.).min(self.length),
            level: None,
            aim: (!follow).then(|| self.size.map(|d| d / 2.)),
            disabled: false,
        };
        self.edit(|s| Arc::make_mut(&mut s.zooms).push(z));
        Some(i)
    }

    pub fn remove_zoom(&mut self, i: usize) -> bool {
        if i >= self.zooms().len() {
            return false;
        }
        self.edit(|s| {
            Arc::make_mut(&mut s.zooms).remove(i);
        })
    }

    /// Absolute start. Keep row identity when crossing another zoom.
    pub fn move_zoom(&mut self, i: usize, start: f64) -> bool {
        let Some(z) = self.zooms().get(i) else {
            return false;
        };
        let width = z.end - z.start;
        let start = bounded(start, self.length - width);
        self.resize_zoom(i, start, start + width)
    }

    pub fn resize_zoom(&mut self, i: usize, start: f64, end: f64) -> bool {
        let (start, end) = (bounded(start, self.length), bounded(end, self.length));
        if start >= end || i >= self.zooms().len() {
            return false;
        }
        self.edit(|s| {
            let z = &mut Arc::make_mut(&mut s.zooms)[i];
            z.start = start;
            z.end = end;
        })
    }

    pub fn set_level(&mut self, i: usize, level: Option<f64>) -> bool {
        if i >= self.zooms().len() || level.is_some_and(|l| !l.is_finite()) {
            return false;
        }
        self.edit(|s| {
            Arc::make_mut(&mut s.zooms)[i].level = level.map(|l| l.clamp(1.2, 4.));
        })
    }

    pub fn aim(&mut self, i: usize, aim: Option<Point>) -> bool {
        if i >= self.zooms().len() {
            return false;
        }
        let aim = aim.map(|p| inside(p, self.size));
        self.edit(|s| Arc::make_mut(&mut s.zooms)[i].aim = aim)
    }

    pub(super) fn index_zooms(&mut self) {
        let zooms = &self.state.zooms;
        self.zoom_order = (0..zooms.len()).collect();
        self.zoom_order
            .sort_unstable_by(|&i, &j| zooms[i].start.total_cmp(&zooms[j].start));
        self.zoom_ends.clear();
        let mut end: f64 = 0.;
        for &i in &self.zoom_order {
            end = end.max(zooms[i].end);
            self.zoom_ends.push(end);
        }
    }

    // Finish 50 ms before each action. Last target wins at equal times.
    fn follow(&self, z: &Zoom, t: f64, middle: Point) -> Point {
        let first = self.kept_targets.partition_point(|&(x, _)| x < z.start);
        let end = self.kept_targets.partition_point(|&(x, _)| x <= z.end);
        let points = &self.kept_targets[first..end];
        if points.is_empty() {
            return middle;
        }
        let n = points.partition_point(|&(x, _)| x <= t + 50.);
        if n == points.len() {
            return points[n - 1].1;
        }
        let at = points[n].0;
        let next = points[points.partition_point(|&(x, _)| x <= at) - 1].1;
        if n == 0 {
            return next;
        }
        let (prev, from) = points[n - 1];
        let duration = (at - prev).min(600.);
        mix(from, next, ease(1. - (at - (t + 50.)) / duration))
    }

    /// Blend by envelope weight. Peak envelope returns the crop to the full window
    /// continuously even when all weights approach zero together.
    pub fn zoom_at(&self, t: f64) -> View {
        let middle = self.size.map(|d| d / 2.);
        let base = View {
            scale: 1.,
            centre: middle,
        };
        if !self.enabled || !self.kept(t) || !(0. < t && t < self.length) {
            return base;
        }
        let ramp = match self.motion {
            Motion::Focused => 450.,
            Motion::Smooth => 850.,
        };
        let mut weight = 0.;
        let mut peak: f64 = 0.;
        let mut level = 0.;
        let mut target = [0.; 2];
        let first = self.zoom_ends.partition_point(|&end| end <= t);
        for &i in &self.zoom_order[first..] {
            let z = &self.zooms()[i];
            if z.start >= t {
                break;
            }
            if z.disabled || z.end <= t {
                continue;
            }
            let mut span = (z.start,z.end);
            if z.aim.is_none() && !self.removed.is_empty() {
                let between = |points: &[(f64,Point)]| {
                    let a = points.partition_point(|&(ms,_)|ms < z.start);
                    let b = points.partition_point(|&(ms,_)|ms <= z.end);
                    a..b
                };
                let original = between(&self.targets);
                let kept = between(&self.kept_targets);
                if !original.is_empty() && kept.is_empty() { continue; }
                if kept.len() < original.len() {
                    span.0 = span.0.max(self.kept_targets[kept.start].0 - 650.);
                    span.1 = span.1.min(self.kept_targets[kept.end-1].0 + 1500.);
                    if t <= span.0 || t >= span.1 { continue; }
                }
            }
            let k = ease((t - span.0).min(span.1 - t) / ramp);
            peak = peak.max(k);
            weight += k;
            level += k * z.level.unwrap_or(self.level);
            let p = z.aim.unwrap_or_else(|| self.follow(z, t, middle));
            for axis in 0..2 {
                target[axis] += k * p[axis];
            }
        }
        if weight == 0. {
            return base;
        }
        let scale = (1. + peak * (level / weight - 1.)).clamp(1., 4.);
        let focus = mix(middle, target.map(|x| x / weight), (peak * 1.15).min(1.));
        let centre = std::array::from_fn(|i| {
            let margin = middle[i] / scale;
            focus[i].clamp(margin, self.size[i] - margin)
        });
        View { scale, centre }
    }
}
