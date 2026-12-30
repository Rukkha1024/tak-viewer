//! Curves of the Body cells of GRAPH and of added force plates. The worker that computes a value
//! makes them, so the app only moves a finished result and never walks the frames of a take.
use crate::model::graph_cells::Axes;
use std::sync::Arc;
use tak_core::biomech::{
    direction::{com_lanes, ComLane, Facing, Horizontal},
    display_com::{DisplayFrame, DisplaySeries},
    inputs::Series,
};

/// (frame, value) points of a lane, one list for each stretch without a gap.
type Runs = Vec<Vec<[f64; 2]>>;

/// One lane: its letter and its runs.
#[derive(PartialEq)]
pub struct Curve {
    pub letter: &'static str,
    /// Axis it shows, 0 = X. Lanes of the same axis have one color in every cell.
    pub axis: usize,
    /// Which axis that is, for hover text. Empty when the letter says it all.
    pub about: &'static str,
    pub runs: Arc<Runs>,
}

/// The lanes of a whole cell, top to bottom.
#[derive(PartialEq)]
pub struct Curves {
    pub lanes: [Curve; 3],
    pub unit: &'static str,
    /// COM: the file's front-back axis that gave the lanes their names.
    pub front: Option<Horizontal>,
    /// First and last frame of each turn, where AP and ML have no line.
    pub turns: Vec<(i64, i64)>,
    /// AP and ML of some passes are turned around, so they are no positions in the lab.
    pub turned: bool,
}

/// Cuts frames into runs, at the same places in every lane. A frame without values ends a run,
/// and so does another pass. Also the pass of each run.
pub(in crate::model) fn cut<P: PartialEq, const N: usize>(frames: impl Iterator<Item = (i64, Option<(P, [f64; N])>)>) -> ([Runs; N], Vec<P>) {
    let mut lanes = std::array::from_fn(|_| Runs::new());
    let mut passes = Vec::new();
    let mut open = false;
    for (frame, row) in frames {
        let Some((pass, values)) = row else {
            open = false;
            continue;
        };
        if !open || passes.last() != Some(&pass) {
            lanes.iter_mut().for_each(|runs| runs.push(Vec::new()));
            passes.push(pass);
        }
        for (runs, value) in lanes.iter_mut().zip(values) {
            runs.last_mut().expect("an open run").push([frame as f64, value]);
        }
        open = true;
    }
    (lanes, passes)
}

/// Runs of some COM lanes in millimetres. `pass` names the pass of a frame, by its place in the
/// take. `None`: no line there, as where the center is missing.
fn com_runs<P: PartialEq, const N: usize>(series: &DisplaySeries, lanes: &[ComLane; N], pass: impl Fn(usize) -> Option<P>) -> ([Runs; N], Vec<P>) {
    cut((series.first_frame..).zip(&series.frames).enumerate().map(|(at, (frame, value))| {
        let DisplayFrame::Position(xyz) = *value else { return (frame, None) };
        (frame, pass(at).map(|pass| (pass, lanes.each_ref().map(|lane| f64::from(lane.value(xyz)) * 1000.0))))
    }))
}

impl Curves {
    /// COM in millimetres, as the marker graphs show it. A missing frame ends a run.
    pub fn com(series: &DisplaySeries) -> Self {
        let lanes = com_lanes(series.front_back);
        let (runs, _) = com_runs(series, &lanes, |_| Some(()));
        let mut runs = runs.into_iter();
        Self {
            lanes: lanes.map(|lane| Curve {
                letter: lane.name,
                axis: lane.axis,
                about: lane.about,
                runs: runs.next().unwrap_or_default().into(),
            }),
            unit: "mm",
            front: series.front_back,
            turns: Vec::new(),
            turned: false,
        }
    }

    /// The same with AP and ML turned half around on passes that face against the C3D direction:
    /// plus is forward in AP, and one side of the body in ML. The half turn goes around the middle
    /// of the walked path, not the file's origin, so passes both ways lie at the same height. No
    /// line while the person turns. `None`: no front-back axis, or no passes both ways. Such a take
    /// keeps the C3D signs, whichever way the person faces.
    pub fn com_walking(series: &DisplaySeries) -> Option<Self> {
        let front = series.front_back?;
        let [ap, ml, _] = com_lanes(series.front_back);
        let (lanes, passes) = com_runs(series, &[ap, ml], |at| series.facing.get(at).copied().filter(|&facing| facing != Facing::Turning));
        if !(passes.contains(&Facing::Back) && passes.contains(&Facing::Along)) {
            return None;
        }
        let mut curves = Self::com(series);
        let mut turning = false;
        for ((frame, value), &facing) in (series.first_frame..).zip(&series.frames).zip(&series.facing) {
            let seen = matches!(value, DisplayFrame::Position(_));
            if facing == Facing::Turning && seen {
                match curves.turns.last_mut().filter(|_| turning) {
                    Some(turn) => turn.1 = frame,
                    None => curves.turns.push((frame, frame)),
                }
            }
            // Frames without a center inside a turn do not cut its band.
            turning = facing == Facing::Turning && (seen || turning);
        }
        curves.turned = true;
        for (lane, mut runs) in curves.lanes.iter_mut().zip(lanes) {
            let (low, high) = runs.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &[_, v]| (low.min(v), high.max(v)));
            for point in runs.iter_mut().zip(&passes).filter(|(_, &pass)| pass == Facing::Back).flat_map(|(run, _)| run) {
                point[1] = low + high - point[1];
            }
            lane.runs = runs.into();
        }
        curves.lanes[0].about = "AP · plus = forward";
        // Facing C3D +X the C3D +Y side is the left one, facing C3D +Y the +X side is the right one.
        curves.lanes[1].about = match front {
            Horizontal::X => "ML · plus = left side of the body",
            Horizontal::Z => "ML · plus = right side of the body",
        };
        Some(curves)
    }

    /// Joint angles in degrees, as the calculation gives them. The letters say nothing about the body.
    pub fn angles(series: &Series) -> Self {
        let frames = (series.clock.first_frame..).zip(series.values.as_chunks::<3>().0).zip(&series.valid);
        let (runs, _) = cut(frames.map(|((frame, row), &valid)| (frame, valid.then(|| ((), row.map(f64::from))))));
        let mut runs = runs.into_iter().enumerate();
        Self {
            lanes: ["X", "Y", "Z"].map(|letter| {
                let (axis, runs) = runs.next().expect("three lanes");
                Curve { letter, axis, about: "", runs: runs.into() }
            }),
            unit: "°",
            front: None,
            turns: Vec::new(),
            turned: false,
        }
    }

    /// No frame has a value.
    pub fn is_empty(&self) -> bool {
        self.lanes.iter().all(|lane| lane.runs.is_empty())
    }

    /// Places of the lanes that show these axes, top to bottom.
    pub fn of(&self, axes: Axes) -> Vec<usize> {
        (0..self.lanes.len()).filter(|&at| axes.has(self.lanes[at].axis)).collect()
    }
}

/// `[side][joint]`, in the order of `graph_cells::Side::ALL` and `Joint::ALL`.
pub type Joints<'a> = [[Source<'a>; 3]; 2];

/// What a Body cell has to show now.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Waiting,
    /// Why there is no curve.
    Missing(&'a str),
    /// Why the static gives no angles. The cell offers to pick another one.
    NoStatic(&'a str),
    Ready(&'a Arc<Curves>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(front_back: Option<Horizontal>) -> DisplaySeries {
        let at = |v: f32| DisplayFrame::Position([v, 1.0, v + 0.5]);
        let gap = DisplayFrame::Missing(tak_core::biomech::display_com::BodyPart::Pelvis);
        DisplaySeries { first_frame: 40, frames: vec![at(0.0), at(0.25), gap, gap, at(1.0)], front_back, facing: vec![] }
    }

    #[test]
    fn com_lanes_are_millimetres_with_gaps_names_and_signs() {
        let shown = |front| {
            let curves = Curves::com(&series(front));
            assert_eq!((curves.unit, curves.front), ("mm", front));
            curves.lanes.map(|lane| (lane.letter, lane.axis, lane.runs.as_ref().clone()))
        };
        let x = vec![vec![[40.0, 0.0], [41.0, 250.0]], vec![[44.0, 1000.0]]];
        let up = vec![vec![[40.0, 1000.0], [41.0, 1000.0]], vec![[44.0, 1000.0]]];
        let z = |sign: f64| vec![vec![[40.0, sign * 500.0], [41.0, sign * 750.0]], vec![[44.0, sign * 1500.0]]];
        assert_eq!(shown(Some(Horizontal::X)), [("AP", 0, x.clone()), ("ML", 2, z(-1.0)), ("UD", 1, up.clone())]);
        assert_eq!(shown(Some(Horizontal::Z)), [("AP", 2, z(-1.0)), ("ML", 0, x.clone()), ("UD", 1, up.clone())]);
        assert_eq!(shown(None), [("X", 0, x), ("Y", 1, up), ("Z", 2, z(1.0))]);
    }

    /// 1 m there, a turn, 1 m back and a little beside, on file X. ML is minus file Z.
    fn walk() -> DisplaySeries {
        use Facing::*;
        let at = |x: f32, z: f32| DisplayFrame::Position([x, 1.0, z]);
        let gap = DisplayFrame::Missing(tak_core::biomech::display_com::BodyPart::Trunk);
        DisplaySeries {
            first_frame: 10,
            frames: vec![at(2.0, 0.5), at(3.0, 0.75), at(3.25, 1.0), gap, at(3.25, 1.0), at(3.0, 0.75), at(2.0, 0.5), gap, at(1.0, 0.25)],
            front_back: Some(Horizontal::X),
            facing: vec![Along, Along, Turning, Turning, Turning, Back, Back, Back, Back],
        }
    }

    #[test]
    fn a_walk_there_and_back_rises_twice_with_a_band_between() {
        let curves = Curves::com_walking(&walk()).unwrap();
        let runs = curves.lanes.each_ref().map(|lane| (*lane.runs).clone());
        // The path is 1000 to 3000 mm: the way back is turned around 2000.
        assert_eq!(runs[0], [vec![[10.0, 2000.0], [11.0, 3000.0]], vec![[15.0, 1000.0], [16.0, 2000.0]], vec![[18.0, 3000.0]]]);
        // -250 to -750 mm: turned around -500.
        assert_eq!(runs[1], [vec![[10.0, -500.0], [11.0, -750.0]], vec![[15.0, -250.0], [16.0, -500.0]], vec![[18.0, -750.0]]]);
        assert_eq!(curves.turns, [(12, 14)], "a frame without a center does not cut the band");
        assert_eq!(curves.lanes.each_ref().map(|lane| lane.about), ["AP · plus = forward", "ML · plus = left side of the body", "UD · C3D Z (file Y)"]);
        // Up and down is as without the choice, and so is everything with it off.
        let off = Curves::com(&walk());
        assert_eq!(runs[2], *off.lanes[2].runs);
        assert!(off.turns.is_empty() && !off.turned && curves.turned);
        assert_eq!(off.lanes[0].runs[1], [[14.0, 3250.0], [15.0, 3000.0], [16.0, 2000.0]]);
    }

    #[test]
    fn only_a_take_with_passes_both_ways_is_turned() {
        use Facing::*;
        let facing = |facing: Vec<Facing>| Curves::com_walking(&DisplaySeries { facing, ..walk() });
        assert!(facing(walk().facing).is_some_and(|curves| curves.turned), "both ways");
        assert!(facing(vec![Along; 9]).is_none(), "one way, along the C3D direction");
        assert!(facing(vec![Back; 9]).is_none(), "one way, against it");
        assert!(facing(vec![Back, Back, Turning, Turning, Back, Back, Back, Back, Back]).is_none(), "a glance aside");
        // The way back has no center in any frame, so there is nothing to turn.
        let mut unseen = walk();
        for frame in &mut unseen.frames[5..] { *frame = DisplayFrame::Missing(tak_core::biomech::display_com::BodyPart::Trunk); }
        assert!(Curves::com_walking(&unseen).is_none());
        assert!(Curves::com_walking(&DisplaySeries { front_back: None, facing: vec![], ..walk() }).is_none(), "no axis, nothing to follow");
        let file_z = DisplaySeries { front_back: Some(Horizontal::Z), ..walk() };
        assert_eq!(Curves::com_walking(&file_z).unwrap().lanes[1].about, "ML · plus = right side of the body");
    }

    /// The pelvis arrow decides, with its limit of 30 frames for a pass.
    #[test]
    fn a_short_look_back_does_not_turn_a_take() {
        let take = |back: usize| {
            // LASI to RASI for a person who faces +X, then +Z, then -X, then +Z.
            let side = [(100, [0.0, 0.0, 1.0]), (20, [-1.0, 0.0, 0.0]), (back, [0.0, 0.0, -1.0]), (20, [-1.0, 0.0, 0.0])];
            let rasi: Vec<[f64; 3]> = side.iter().flat_map(|&(frames, to)| vec![to; frames]).collect();
            let facing = tak_core::biomech::direction::facing(&vec![[0.0; 3]; rasi.len()], &rasi, Horizontal::X);
            let frames = (0..rasi.len()).map(|f| DisplayFrame::Position([f as f32, 1.0, 0.5])).collect();
            Curves::com_walking(&DisplaySeries { first_frame: 0, frames, front_back: Some(Horizontal::X), facing })
        };
        assert!(take(29).is_none());
        assert!(take(30).is_some_and(|curves| curves.turned && curves.turns.len() == 2));
    }

    #[test]
    fn angle_lanes_keep_degrees_signs_and_gaps() {
        use tak_core::biomech::inputs::SampleClock;
        let nan = f32::NAN;
        let series = Series {
            clock: SampleClock { rate_hz: 100.0, first_frame: 7, samples_per_point_frame: 1 },
            values: vec![1.0, -2.0, 3.0, 4.0, -5.0, 6.0, nan, nan, nan, 7.0, -8.0, 9.0],
            component_count: 3,
            valid: vec![true, true, false, true],
        };
        let curves = Curves::angles(&series);
        let runs = curves.lanes.each_ref().map(|lane| (*lane.runs).clone());
        assert_eq!(runs[0], [vec![[7.0, 1.0], [8.0, 4.0]], vec![[10.0, 7.0]]]);
        assert_eq!(runs[1], [vec![[7.0, -2.0], [8.0, -5.0]], vec![[10.0, -8.0]]]);
        assert_eq!(runs[2], [vec![[7.0, 3.0], [8.0, 6.0]], vec![[10.0, 9.0]]]);
        assert_eq!((curves.unit, curves.front), ("°", None));
        assert!(curves.lanes.iter().enumerate().all(|(axis, lane)| lane.axis == axis && lane.about.is_empty()));
    }

    #[test]
    fn one_line_cells_find_their_lane_by_axis() {
        let curves = Curves::com(&series(Some(Horizontal::Z)));
        assert_eq!(curves.of(Axes::default()), [0, 1, 2]);
        assert_eq!(curves.of(Axes::only(1)), [2], "up-down is the last lane");
        assert_eq!(curves.of(Axes::only(2)), [0], "file Z is the front-back lane here");
        assert!(!curves.is_empty());
        assert!(Curves::com(&DisplaySeries { frames: vec![], ..series(None) }).is_empty());
    }
}
