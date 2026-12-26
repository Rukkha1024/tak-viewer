//! Shared 3D geometry for view data, camera and double precision calculations.
//! Y-up world (observed Motive convention, unverified units).

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub fn from_arr(a: [f32; 3]) -> Self {
        v3(a[0], a[1], a[2])
    }
    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn normalized(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            self
        }
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl std::ops::Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl std::ops::Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl std::ops::Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}

/// Array arithmetic for fits and biomechanics. Each caller normalizes its own axes.
pub(crate) mod vec3d {
    type Point = [f64; 3];

    #[inline]
    pub(crate) fn add(a: Point, b: Point) -> Point {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    #[inline]
    pub(crate) fn sub(a: Point, b: Point) -> Point {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    #[inline]
    pub(crate) fn scale(a: Point, factor: f64) -> Point {
        a.map(|value| value * factor)
    }

    #[inline]
    pub(crate) fn cross([x, y, z]: Point, [a, b, c]: Point) -> Point {
        [y * c - z * b, z * a - x * c, x * b - y * a]
    }

    #[inline]
    pub(crate) fn dot(a: Point, b: Point) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Preserve the iterator's initial value and accumulation order.
    #[inline]
    pub(crate) fn dot_sum(a: Point, b: Point) -> f64 {
        a.into_iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[inline]
    pub(crate) fn norm(a: Point) -> f64 {
        dot(a, a).sqrt()
    }

    #[inline]
    pub(crate) fn finite(a: Point) -> bool {
        a.into_iter().all(f64::is_finite)
    }

    #[inline]
    pub(crate) fn stored(a: Point) -> Point {
        a.map(|value| f64::from(value as f32))
    }
}

/// Scale for ViewData positions in the selected-marker XYZ display.
pub const DISPLAY_MM_PER_UNIT: f64 = 1000.0;

fn delta(a: Vec3, b: Vec3) -> [f64; 3] {
    [a.x as f64 - b.x as f64, a.y as f64 - b.y as f64, a.z as f64 - b.z as f64]
}

/// Three-dimensional distance in the viewer's displayed mm.
pub fn distance_mm(a: Vec3, b: Vec3) -> Option<f64> {
    (a.is_finite() && b.is_finite()).then(|| vec3d::norm(delta(a, b)) * DISPLAY_MM_PER_UNIT)
}

/// Unsigned angle ABC in degrees, undefined when either ray has zero length.
pub fn angle_at(a: Vec3, b: Vec3, c: Vec3) -> Option<f64> {
    let u = delta(a, b);
    let v = delta(c, b);
    if !vec3d::finite(u) || !vec3d::finite(v) || u == [0.0; 3] || v == [0.0; 3] {
        return None;
    }
    Some(vec3d::norm(vec3d::cross(u, v)).atan2(vec3d::dot(u, v)).to_degrees())
}

/// Reuse the ranking buffer across gaps. Always read from the original tracks.
pub(crate) struct GapDonors {
    ranked: Vec<(f64, usize)>,
    indices: [usize; 3],
}

impl GapDonors {
    pub(crate) fn new(tracks: usize) -> Self {
        Self {
            ranked: Vec::with_capacity(tracks.saturating_sub(1)),
            indices: [0; 3],
        }
    }

    /// Return the two bracketing frames and up to three complete neighbours.
    pub(crate) fn select<T: Copy>(
        &mut self,
        tracks: &[Vec<T>],
        marker: usize,
        gap: &std::ops::Range<usize>,
        limit: usize,
        complete: impl Fn(&[T], std::ops::RangeInclusive<usize>) -> bool,
        distance: impl Fn(T, T) -> f64,
    ) -> Option<(usize, usize, &[usize])> {
        let observed = &tracks[marker];
        if gap.start == 0 || gap.end >= observed.len() || gap.len() > limit {
            return None;
        }
        let (left, right) = (gap.start - 1, gap.end);
        self.ranked.clear();
        for (index, track) in tracks.iter().enumerate() {
            if index != marker && complete(track, left..=right) {
                let score = distance(track[left], observed[left])
                    + distance(track[right], observed[right]);
                self.ranked.push((score, index));
            }
        }
        // The unique track index breaks every tie, including equal nonfinite scores.
        self.ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let count = self.ranked.len().min(self.indices.len());
        if count == 0 {
            return None;
        }
        for (slot, &(_, index)) in self.indices.iter_mut().zip(&self.ranked) {
            *slot = index;
        }
        Some((left, right, &self.indices[..count]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_measurements_distinguish_zero_and_missing() {
        let origin = Vec3::default();
        let a = v3(0.0, 3.0, 0.0);
        let b = v3(0.0, 0.0, 4.0);
        let missing = v3(f32::NAN, 0.0, 0.0);
        assert_eq!(distance_mm(a, b), Some(5000.0));
        assert_eq!(distance_mm(a, a), Some(0.0));
        assert_eq!(distance_mm(a, missing), None);
        assert_eq!(angle_at(a, origin, b), Some(90.0));
        assert_eq!(angle_at(a, origin, a), Some(0.0));
        assert_eq!(angle_at(a, a, b), None);
        assert_eq!(angle_at(a, origin, missing), None);
    }
}
