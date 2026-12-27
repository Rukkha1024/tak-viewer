//! Unsigned joint rotation rates on the recorded point clock, before Euler signs.

use std::collections::VecDeque;

use super::angles::{relative_rotation, Rotation};
use super::inputs::SampleClock;
use super::model::{geometry::V, Side};
use super::registry::AngleJoint;

/// Degrees per second, left hip, knee, ankle then right hip, knee, ankle.
/// Missing values are NaN. Index zero corresponds to `clock.first_frame`.
#[derive(Debug)]
pub struct TurnSpeeds {
    pub clock: SampleClock,
    pub joints: [Vec<f32>; 6],
}

impl TurnSpeeds {
    pub fn at(&self, frame: i64) -> [f32; 6] {
        let Some(index) = frame.checked_sub(self.clock.first_frame).and_then(|i| usize::try_from(i).ok()) else {
            return [f32::NAN; 6];
        };
        self.joints.each_ref().map(|lane| lane.get(index).copied().unwrap_or(f32::NAN))
    }
}

type History = VecDeque<Option<Rotation>>;

/// Keep only the 100 ms needed for the next centre, even on long recordings.
pub(super) struct Collector {
    result: TurnSpeeds,
    history: [History; 6],
    radius: usize,
    endpoints: [(Sample, Sample); 3],
}

impl Collector {
    pub fn new(clock: SampleClock, count: usize) -> Self {
        let hz = clock.rate_hz;
        let radius = (hz / 20.).ceil() as usize;
        let radius = if hz.is_finite() && hz > 0. && radius <= count.saturating_sub(1) / 2 {
            radius
        } else {
            0 // No complete window.
        };
        let sample = |ms: f64| {
            let offset = ms * hz / 1000.;
            Sample {
                lower: (radius as f64 + offset.floor()) as usize,
                fraction: offset - offset.floor(),
            }
        };
        Self {
            result: TurnSpeeds { clock, joints: std::array::from_fn(|_| vec![f32::NAN; count]) },
            history: std::array::from_fn(|_| History::with_capacity(2 * radius + 1)),
            radius,
            endpoints: [-20., 0., 20.].map(|ms| (sample(ms - 30.), sample(ms + 30.))),
        }
    }

    pub fn push(&mut self, index: usize, side: Side, joint: AngleJoint, rotation: Option<Rotation>) {
        if self.radius == 0 {
            return;
        }
        let lane = side as usize * 3 + joint as usize;
        let history = &mut self.history[lane];
        history.push_back(rotation);
        if history.len() == 2 * self.radius + 1 {
            if let Some(speed) = median_speed(history, &self.endpoints) {
                self.result.joints[lane][index - self.radius] = speed as f32;
            }
            history.pop_front();
        }
    }

    pub fn finish(self) -> TurnSpeeds {
        self.result
    }
}

struct Sample {
    lower: usize,
    fraction: f64,
}

impl Sample {
    fn read(&self, history: &History) -> Option<Rotation> {
        let start = history[self.lower]?;
        if self.fraction == 0. {
            return Some(start);
        }
        interpolate(start, history[self.lower + 1]?, self.fraction)
    }
}

fn median_speed(history: &History, endpoints: &[(Sample, Sample); 3]) -> Option<f64> {
    let mut radians = [0.; 3];
    for (value, (start, end)) in radians.iter_mut().zip(endpoints) {
        let delta = change(start.read(history)?, end.read(history)?);
        *value = angle(delta).0;
        if !value.is_finite() {
            return None;
        }
    }
    let [a, b, c] = radians;
    let median = a.min(b).max(a.max(b).min(c));
    Some(median.to_degrees() / 0.060)
}

fn change(start: Rotation, end: Rotation) -> Rotation {
    let columns = |r: Rotation| [0, 1, 2].map(|i| V(r.map(|row| row[i])));
    relative_rotation(columns(start), columns(end))
}

fn angle(r: Rotation) -> (f64, V) {
    let skew = V([r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]]);
    let twice_cos = r[0][0] + r[1][1] + r[2][2] - 1.;
    (skew.norm().atan2(twice_cos), skew)
}

/// Apply a fraction of the shortest rotation from start to end (Rodrigues' formula).
fn interpolate(start: Rotation, end: Rotation, fraction: f64) -> Option<Rotation> {
    let delta = change(start, end);
    let (theta, skew) = angle(delta);
    if theta < 1e-12 {
        return Some(start);
    }
    let axis = if theta > std::f64::consts::PI - 1e-6 {
        // At half a turn the skew vanishes. Recover the axis from the symmetric part.
        let i = (0..3).max_by(|&i, &j| delta[i][i].total_cmp(&delta[j][j]))?;
        let mut row = delta[i];
        for j in 0..3 {
            row[j] += delta[j][i];
        }
        row[i] -= 2. * theta.cos();
        let axis = V(row).unit()?;
        if axis.dot(skew) < 0. { axis * -1. } else { axis }
    } else {
        skew.unit()?
    };
    let (sin, cos) = (theta * fraction).sin_cos();
    // Right multiplication rotates each row about the inverse axis.
    Some(start.map(|row| {
        let v = V(row);
        (v * cos + v.cross(axis) * sin + axis * (v.dot(axis) * (1. - cos))).0
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biomech::display_angles::{calibrate, display_angles, display_angles_with_speeds, Unavailable};
    use crate::sample_tak::{sample_full_body_tak, standing_marker};
    use crate::test_support::TempDir;

    fn turn(degrees: f64) -> Rotation {
        let (s, c) = degrees.to_radians().sin_cos();
        [[c, -s, 0.], [s, c, 0.], [0., 0., 1.]]
    }

    fn run(hz: f64, count: usize, pose: impl Fn(usize) -> Option<Rotation>) -> TurnSpeeds {
        let clock = SampleClock { rate_hz: hz, first_frame: 101, samples_per_point_frame: 1 };
        let mut speeds = Collector::new(clock, count);
        for i in 0..count {
            speeds.push(i, Side::Right, AngleJoint::Knee, pose(i));
        }
        speeds.finish()
    }

    #[test]
    fn crosses_180_both_ways_on_the_recorded_clock() {
        for hz in [100., 200., 123., 119.88] {
            for rate in [-240_f64, 240.] {
                let result = run(hz, 61, |i| Some(turn(180. + rate * (i as f64 - 30.) / hz)));
                for i in 0..61 {
                    let value = result.at(101 + i)[4];
                    if i.min(60 - i) as f64 >= hz / 20. {
                        assert!((value - rate.abs() as f32).abs() < 1e-4, "{hz} {i} {value}");
                    } else {
                        assert!(value.is_nan());
                    }
                }
                assert!(result.at(100)[4].is_nan() && result.at(162)[4].is_nan());
            }
        }
    }

    #[test]
    fn median_uses_all_six_endpoints_and_requires_each_bracket() {
        // At frame 10 the three intervals turn 6, 18 and 12 degrees.
        let result = run(100., 21, |i| Some(turn(match i {
            11 => 6., 13 => 18., 15 => 12., _ => 0.,
        })));
        assert_eq!(result.at(111)[4], 200.);
        for gap in 0..21 {
            let missing = |hz| run(hz, 21, |i| (gap != i).then(|| turn(0.))).at(111)[4].is_nan();
            assert_eq!(missing(100.), [5, 7, 9, 11, 13, 15].contains(&gap));
            // At 125 Hz the offsets are ±1.25, ±3.75 and ±6.25 frames.
            assert_eq!(missing(125.), [1, 2, 3, 4, 6, 7].contains(&gap.abs_diff(10)));
        }
    }

    #[test]
    fn standstill_needs_a_complete_window() {
        for n in [0, 1, 10, 11] {
            let result = run(100., n, |_| Some(turn(15.)));
            assert_eq!(result.joints[4].len(), n);
            assert_eq!(result.joints[4].iter().filter(|v| **v == 0.).count(), usize::from(n == 11));
            assert!(result.joints[4].iter().all(|v| v.is_nan() || *v == 0.));
        }
        for hz in [0., -1., f64::NAN, f64::INFINITY] {
            assert!(run(hz, 40, |_| Some(turn(0.))).joints[4].iter().all(|v| v.is_nan()));
        }
    }

    #[test]
    fn off_grid_half_turn_about_an_oblique_axis() {
        let start = turn(37.);
        // A half turn about (1,1,0) exchanges X and Y and reverses Z.
        let end = start.map(|[x, y, z]| [y, x, -z]);
        let middle = interpolate(start, end, 0.5).unwrap();
        for (a, b) in [(start, middle), (middle, end)] {
            assert!((angle(change(a, b)).0.to_degrees() - 90.).abs() < 1e-9);
        }
    }

    #[test]
    fn shared_tracking_preserves_curves_static_reasons_and_cancellation() {
        let dir = TempDir::new("turn_speed");
        let path = dir.join("body");
        let data = sample_full_body_tak(40, |name, i| {
            Some(standing_marker(name, if name.ends_with("ASI") || name.ends_with("PSI") { i as f32 } else { 0. }))
        });
        std::fs::write(&path, data).unwrap();
        let take = crate::tak::read_take(&path).unwrap();
        let mut still = take.clone();
        still.trajectories.retain(|track| track.name != "RTOE");
        let calibration = calibrate(&take, None, 1., &still).unwrap();
        let curves = display_angles(&take, None, 1., &calibration, &|| false).unwrap().unwrap();
        let both = |cancel: &dyn Fn() -> bool| display_angles_with_speeds(&take, None, 1., &calibration, cancel);
        assert!(both(&|| true).is_none());
        let (angles, speeds) = both(&|| false).unwrap().unwrap();
        for j in 0..3 {
            let before = curves.joints[0][j].as_ref().unwrap();
            let after = angles.joints[0][j].as_ref().unwrap();
            assert_eq!(before.values, after.values);
            assert_eq!(before.valid, after.valid);
            assert_eq!(angles.joints[1][j].as_ref().err(), Some(&Unavailable::StaticMarkers));
            assert!(speeds.joints[j + 3].iter().all(|v| v.is_nan()));
        }
        assert!(speeds.at(12)[0] > 0.);
    }
}
