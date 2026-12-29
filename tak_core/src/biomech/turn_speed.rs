//! Unsigned joint rotation rates on the recorded point clock, before Euler signs.

use std::collections::VecDeque;

use super::angles::{relative_rotation, Rotation};
use super::inputs::SampleClock;
use super::model::{geometry::V, lab_to_tak, SegmentId, Side, TrackedModel};
use super::registry::AngleJoint;

/// Degrees per second, left hip, knee, ankle then right hip, knee, ankle, trunk and neck.
/// Missing values are NaN. Index zero corresponds to `clock.first_frame`.
#[derive(Debug)]
pub struct TurnSpeeds {
    pub clock: SampleClock,
    pub joints: [Vec<f32>; 8],
    anchors: Vec<[[f32; 3]; 2]>,
}

impl TurnSpeeds {
    /// Highest speed held for three consecutive samples by any one joint.
    /// A gap breaks the run. With no run, even the smallest step suffices.
    pub fn auto_step(&self) -> u16 {
        let peak = self.joints.iter().flat_map(|lane| lane.windows(3))
            .filter(|run| run.iter().all(|speed| speed.is_finite()))
            .map(|run| run[0].min(run[1]).min(run[2]))
            .fold(0_f32, f32::max);
        [100, 200, 400, 800].into_iter().find(|&step| peak <= f32::from(step)).unwrap_or(1600)
    }

    fn index(&self, frame: i64) -> Option<usize> {
        usize::try_from(frame.checked_sub(self.clock.first_frame)?).ok()
    }

    /// Lower chest and neck drawing points in file axes, metres.
    pub fn anchors(&self, frame: i64) -> [[f32; 3]; 2] {
        self.index(frame).and_then(|i| self.anchors.get(i)).copied().unwrap_or([[f32::NAN; 3]; 2])
    }

    pub fn at(&self, frame: i64) -> [f32; 8] {
        let Some(index) = self.index(frame) else { return [f32::NAN; 8] };
        self.joints.each_ref().map(|lane| lane.get(index).copied().unwrap_or(f32::NAN))
    }
}

type History = VecDeque<Option<Rotation>>;

/// Keep only the 100 ms needed for the next centre, even on long recordings.
pub(super) struct Collector {
    result: TurnSpeeds,
    history: [History; 8],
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
            result: TurnSpeeds {
                clock,
                joints: std::array::from_fn(|_| vec![f32::NAN; count]),
                anchors: vec![[[f32::NAN; 3]; 2]; count],
            },
            history: std::array::from_fn(|_| History::with_capacity(2 * radius + 1)),
            radius,
            endpoints: [-20., 0., 20.].map(|ms| (sample(ms - 30.), sample(ms + 30.))),
        }
    }

    pub fn push(&mut self, index: usize, side: Side, joint: AngleJoint, rotation: Option<Rotation>) {
        self.collect(index, side as usize * 3 + joint as usize, rotation);
    }

    pub fn upper(&mut self, model: &TrackedModel<'_>, index: usize) {
        use SegmentId::{Head, Pelvis, Thorax};
        let thorax = model.pose(Thorax, index);
        if let Some((pose, middle)) = thorax.zip(model.centroid_lab(Thorax, index)) {
            // Equal end radii place the centre halfway down the thorax.
            // Draw at the lower end and a quarter length above the collar.
            let collar = V(pose.origin_lab);
            let down = V(middle) - collar;
            self.result.anchors[index] = [
                lab_to_tak((collar + down * 2.).0),
                lab_to_tak((collar - down * 0.5).0),
            ];
        }
        let trunk = model.pose(Pelvis, index).zip(thorax);
        let neck = thorax.zip(model.pose(Head, index));
        for (lane, poses) in [(6, trunk), (7, neck)] {
            self.collect(index, lane, poses.map(|(reference, moving)| {
                relative_rotation(reference.axes_lab.map(V), moving.axes_lab.map(V))
            }));
        }
    }

    fn collect(&mut self, index: usize, lane: usize, rotation: Option<Rotation>) {
        if self.radius == 0 {
            return;
        }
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
    // A complete six-endpoint window can straddle a gap in the displayed pose.
    history[history.len() / 2]?;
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
    use crate::sample_tak::{sample_full_body_static, sample_full_body_tak, standing_marker};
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
            assert_eq!(missing(100.), [5, 7, 9, 10, 11, 13, 15].contains(&gap));
            // At 125 Hz the offsets are ±1.25, ±3.75 and ±6.25 frames.
            assert_eq!(missing(125.), [0, 1, 2, 3, 4, 6, 7].contains(&gap.abs_diff(10)));
        }
    }

    #[test]
    fn auto_step_uses_consecutive_samples_of_the_same_joint_without_rounding() {
        let mut data = run(100., 0, |_| None);
        assert_eq!(data.auto_step(), 100);
        data.joints[0] = vec![500., 600.];
        data.joints[1] = vec![0., 0., 900., 900., f32::NAN, 900., 900.];
        assert_eq!(data.auto_step(), 100);
        for lane in 0..8 {
            for (low, expected) in [(100., 100), (100.01, 200), (200., 200), (201., 400),
                (400., 400), (401., 800), (800., 800), (801., 1600), (1700., 1600)] {
                data.joints[lane] = vec![0., 2100., low, 2200.];
                assert_eq!(data.auto_step(), expected);
            }
            data.joints[lane].clear();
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
    fn common_turn_cancels_and_only_the_head_can_exceed_full_scale() {
        let dir = TempDir::new("bar_rotations");
        let read = |name: &str, bytes| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            crate::tak::read_take(&path).unwrap()
        };
        let still = read("still", sample_full_body_static());
        let measure = |common: bool, gaps: bool| {
            let motion = sample_full_body_tak(60, |name, i| {
                if gaps && (name == "LFHD" || (name == "RFHD" && i == 15)
                    || (matches!(name, "T10" | "STRN") && (32..=35).contains(&i))) {
                    return None;
                }
                let rate = if common { 2. } else if name.ends_with("HD") { 9. } else { 0. };
                Some(standing_marker(name, rate * i as f32))
            });
            let take = read("motion", motion);
            let calibration = calibrate(&take, None, 1., &still, false).unwrap();
            display_angles_with_speeds(&take, None, 1., &calibration, &|| false).unwrap().unwrap().1
        };
        let common = measure(true, false);
        let head = measure(false, false);
        let gaps = measure(false, true);
        for frame in 5..55 {
            let together = common.at(frame);
            assert!(together[6] < 0.001 && together[7] < 0.001);
            let expected = head.at(frame);
            assert_eq!(expected[6], 0.);
            assert!((expected[7] - 900.).abs() < 0.001);
            let actual = gaps.at(frame);
            assert_eq!(&actual[..6], &expected[..6]);
            let chest_gap = (27..=40).contains(&frame);
            assert_eq!(actual[6].is_nan(), chest_gap);
            let head_gap = [10, 12, 14, 15, 16, 18, 20].contains(&frame);
            assert_eq!(actual[7].is_nan(), head_gap || chest_gap);
            if actual[7].is_finite() {
                assert!((actual[7] - 900.).abs() < 0.001);
            }
        }
        let [trunk, neck] = head.anchors(15);
        assert!((trunk[1] - 1.26).abs() < 0.001);
        assert!((neck[1] - 1.4975).abs() < 0.001);
        for frame in [-1, 0, 4, 55, 59, 60] {
            assert!(head.at(frame).into_iter().all(f32::is_nan));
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
        let calibration = calibrate(&take, None, 1., &still, false).unwrap();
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
