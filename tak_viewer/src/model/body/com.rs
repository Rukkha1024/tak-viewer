//! Read-only centre of mass for the 3D ball and the GRAPH cell. The app moves ready results, reads
//! one frame and hands finished curves on.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{
    body_curves::{Curves, Source},
    body_worker::{BodyWorker, SLOTS},
};
use eframe::egui;
use tak_core::{
    biomech::display_com::{self, BodyPart, DisplayFrame, DisplaySeries, Unavailable},
    edit::Revision,
    geom::Vec3,
    tak::Uid,
    view_data::ViewData,
};

const FAILED: &str = "무게중심을 계산하지 못했어요";
static COMMAND: AtomicBool = AtomicBool::new(false);
static AUTO_DIR: AtomicBool = AtomicBool::new(false);

/// `--com-auto-dir`: `auto dir` on, in a picture or bench.
pub fn command_auto_dir() -> bool {
    AUTO_DIR.load(Ordering::Relaxed)
}

pub fn command_enabled() -> bool {
    COMMAND.load(Ordering::Relaxed)
}

pub fn parse_command(args: &mut Vec<String>) -> Result<(), &'static str> {
    if args.iter().any(|arg| arg == "--com-auto-dir") {
        args.retain(|arg| arg != "--com-auto-dir");
        AUTO_DIR.store(true, Ordering::Relaxed);
    }
    let count = args.iter().filter(|arg| *arg == "--com").count();
    if count == 0 {
        return Ok(());
    }
    if count != 1 {
        return Err("--com을 한 번만 써 주세요.");
    }
    if !args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--screenshot" | "--capture" | "--bench"))
    {
        return Err("--com은 화면을 찍거나 속도를 잴 때 써 주세요.");
    }
    args.retain(|arg| arg != "--com");
    COMMAND.store(true, Ordering::Relaxed);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Skeleton(Unavailable),
    Missing(BodyPart),
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Self::Skeleton(Unavailable::NoSkeleton) => "쓸 수 있는 뼈대가 없어요",
            Self::Skeleton(Unavailable::MultipleSkeletons) => {
                "뼈대가 여러 개예요. Labeling에서 하나를 골라 주세요"
            }
            Self::Skeleton(Unavailable::NoTrunk) => "이 마커 세트에는 몸통 마커가 없어요",
            Self::Missing(BodyPart::Trunk) => "이 프레임에 몸통 마커가 안 보여요",
            Self::Missing(BodyPart::Pelvis) => "이 프레임에 골반 마커가 안 보여요",
            Self::Missing(BodyPart::Knee) => "이 프레임에 무릎 마커가 안 보여요",
            Self::Missing(BodyPart::Ankle) => "이 프레임에 발목 마커가 안 보여요",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Frame {
    Position { center: Vec3, floor_y: f32 },
    Unavailable(Reason),
}

struct Output {
    series: DisplaySeries,
    /// The same frames for GRAPH.
    curves: Arc<Curves>,
    /// The same with the signs of the walking direction (`Curves::com_walking`).
    walking: Arc<Curves>,
    floor_y: Option<f32>,
    elapsed: Duration,
}

type ResultSeries = Result<Arc<Output>, Option<Reason>>;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Request {
    file: usize,
    path: PathBuf,
    revision: Option<Revision>,
    selected: Option<Uid>,
}

pub struct Input<'a> {
    pub file: usize,
    pub data: &'a Arc<ViewData>,
    pub selected: Option<Uid>,
}

pub struct Worker {
    floors: HashMap<usize, f32>,
    work: BodyWorker<Request, ResultSeries, ()>,
}

impl Default for Worker {
    fn default() -> Self {
        Self { floors: HashMap::new(), work: BodyWorker::new("viewer-com", Err(None)) }
    }
}

impl Worker {
    fn request(&self, input: &Input<'_>) -> Request {
        Request {
            file: input.file,
            path: input.data.take.path.clone(),
            revision: input.data.edit_revision,
            selected: input.selected,
        }
    }

    pub fn ready(&self, slot: usize, input: &Input<'_>) -> bool {
        self.work.ready(slot, &self.request(input))
    }

    pub fn elapsed(&self, slot: usize) -> Option<Duration> {
        self.work.accepted(slot)?
            .1
            .as_ref()
            .ok()
            .map(|output| output.elapsed)
    }

    pub fn frame(&self, slot: usize, file: usize, frame: i64) -> Option<Frame> {
        let (_, result) = self.work.accepted(slot)
            .filter(|(key, _)| key.file == file)?;
        match result {
            Ok(output) => Some(match output.series.at(frame)? {
                DisplayFrame::Position(xyz) => Frame::Position {
                    center: Vec3::from_arr(xyz),
                    floor_y: self.floors.get(&file).copied().unwrap_or(0.0),
                },
                DisplayFrame::Missing(part) => Frame::Unavailable(Reason::Missing(part)),
            }),
            Err(reason) => reason.map(Frame::Unavailable),
        }
    }

    /// Curves for GRAPH, from the result the ball uses.
    /// `walking`: AP and ML follow the walking direction.
    pub fn curves(&self, slot: usize, file: usize, frame: i64, walking: bool) -> Source<'_> {
        let Some((_, result)) = self.work.accepted(slot).filter(|(key, _)| key.file == file) else {
            return Source::Waiting;
        };
        match result {
            Ok(output) if !output.curves.is_empty() => Source::Ready(if walking { &output.walking } else { &output.curves }),
            Ok(_) => Source::Missing(match self.frame(slot, file, frame) {
                Some(Frame::Unavailable(reason)) => reason.text(),
                _ => FAILED,
            }),
            Err(reason) => Source::Missing(reason.map_or(FAILED, Reason::text)),
        }
    }

    #[cfg(test)]
    pub(crate) fn idle(&self) -> bool {
        self.work.idle()
    }

    #[cfg(test)]
    pub(crate) fn set_test_position(&mut self, input: &Input<'_>, frame: i64, center: Vec3) {
        let series = DisplaySeries {
            first_frame: frame,
            frames: vec![DisplayFrame::Position([center.x, center.y, center.z])],
            front_back: None,
            facing: Vec::new(),
        };
        let curves = Arc::new(Curves::com(&series));
        let output = Output {
            walking: curves.clone(),
            curves,
            series,
            floor_y: Some(0.0),
            elapsed: Duration::ZERO,
        };
        self.work.install(0, self.request(input), Ok(Arc::new(output)));
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        enabled: bool,
        inputs: [Option<Input<'_>>; SLOTS],
    ) {
        let requests = std::array::from_fn(|slot| inputs[slot].as_ref().filter(|_| enabled).map(|input| self.request(input)));
        let floors = &self.floors;
        self.work.update(ctx, requests, |slot, request, results| {
            let data = inputs[slot].as_ref().expect("requested COM input").data.clone();
            let selected = request.selected;
            let need_floor = !floors.contains_key(&request.file);
            let earlier = results.iter().find(|(old, _)| old.file == request.file)
                .and_then(|(_, result)| result.as_ref().ok().map(|output| (output.curves.clone(), output.walking.clone())));
            move |_: &mut (), cancelled: &dyn Fn() -> bool| calculate(&data, selected, need_floor, earlier, cancelled)
        });
        for (request, result) in (0..SLOTS).filter_map(|slot| self.work.accepted(slot)) {
            if let Some(height) = result.as_ref().ok().and_then(|output| output.floor_y) {
                self.floors.entry(request.file).or_insert(height);
            }
        }
    }
}

fn calculate(
    data: &ViewData,
    selected: Option<Uid>,
    need_floor: bool,
    earlier: Option<(Arc<Curves>, Arc<Curves>)>,
    cancelled: &dyn Fn() -> bool,
) -> Option<ResultSeries> {
    let start = Instant::now();
    let series =
        match display_com::display_series(&data.take, selected, data.unit_scale, cancelled)? {
            Ok(series) => series,
            Err(reason) => return Some(Err(Some(Reason::Skeleton(reason)))),
        };
    let floor_y = (need_floor
        && series
            .frames
            .iter()
            .any(|frame| matches!(frame, DisplayFrame::Position(_))))
    .then(|| {
        floor_height(
            &series,
            data.plates.iter().map(|plate| plate.corners),
            cancelled,
        )
    });
    if cancelled() {
        return None;
    }
    // An edit of other markers leaves the curves, so GRAPH keeps its picture.
    let kept = |new: Curves, earlier: Option<Arc<Curves>>| {
        let new = Arc::new(new);
        earlier.filter(|earlier| *earlier == new).unwrap_or(new)
    };
    let (earlier, earlier_walking) = earlier.unzip();
    let curves = kept(Curves::com(&series), earlier);
    let walking = Curves::com_walking(&series).map_or_else(|| curves.clone(), |new| kept(new, earlier_walking));
    (!cancelled()).then(|| {
        Ok(Arc::new(Output {
            series,
            curves,
            walking,
            floor_y,
            elapsed: start.elapsed(),
        }))
    })
}

fn floor_height(
    series: &DisplaySeries,
    plates: impl IntoIterator<Item = [Vec3; 4]>,
    cancelled: &dyn Fn() -> bool,
) -> f32 {
    let mut best = None::<(usize, f64, f32)>;
    for corners in plates {
        let Some(outline) = Outline::new(corners) else {
            continue;
        };
        let mut votes = 0;
        let mut distance = 0.0;
        for frame in &series.frames {
            if cancelled() {
                return 0.0;
            }
            if let DisplayFrame::Position([x, _, z]) = *frame {
                let gap = outline.distance_sq([x.into(), z.into()]);
                votes += usize::from(gap == 0.0);
                distance += gap;
            }
        }
        if best.is_none_or(|(count, gap, _)| votes > count || (votes == count && distance < gap)) {
            best = Some((votes, distance, outline.height));
        }
    }
    best.map_or(0.0, |(_, _, y)| y)
}

struct Outline {
    corners: [[f64; 2]; 4],
    height: f32,
}

impl Outline {
    fn new(corners: [Vec3; 4]) -> Option<Self> {
        if !corners.iter().all(|point| point.is_finite()) {
            return None;
        }
        let points = corners.map(|corner| [f64::from(corner.x), f64::from(corner.z)]);
        let area: f64 = (0..4).map(|i| cross(points[i], points[(i + 1) % 4])).sum();
        (area.abs() > 1e-9).then(|| Self {
            corners: points,
            height: corners.iter().map(|corner| corner.y * 0.25).sum(),
        })
    }

    fn distance_sq(&self, point: [f64; 2]) -> f64 {
        let mut positive = false;
        let mut negative = false;
        let mut min = f64::INFINITY;
        for i in 0..4 {
            let [x, z] = self.corners[i];
            let [nx, nz] = self.corners[(i + 1) % 4];
            let edge @ [ex, ez] = [nx - x, nz - z];
            let offset @ [px, pz] = [point[0] - x, point[1] - z];
            let side = cross(edge, offset);
            positive |= side > 1e-10;
            negative |= side < -1e-10;
            let length_sq = ex * ex + ez * ez;
            if length_sq > 0.0 {
                let along = ((px * ex + pz * ez) / length_sq).clamp(0.0, 1.0);
                min = min.min((px - along * ex).powi(2) + (pz - along * ez).powi(2));
            }
        }
        if positive && negative {
            min
        } else {
            0.0
        }
    }
}

fn cross([x, z]: [f64; 2], [u, v]: [f64; 2]) -> f64 {
    x * v - z * u
}

#[cfg(test)]
mod tests {
    use super::*;
    use tak_core::geom::v3;

    fn plate(x: f32, height: f32, width: f32) -> [Vec3; 4] {
        [
            v3(x, height, 0.0),
            v3(x + width, height, 0.0),
            v3(x + width, height, width),
            v3(x, height, width),
        ]
    }

    fn series(points: &[[f32; 3]]) -> DisplaySeries {
        DisplaySeries {
            first_frame: 100,
            frames: points.iter().copied().map(DisplayFrame::Position).collect(),
            front_back: None,
            facing: Vec::new(),
        }
    }

    #[test]
    fn floor_height_uses_all_frames_and_distances_to_outlines() {
        let a = plate(0.0, 0.125, 1.0);
        let b = plate(1.0, 0.250, 1.0);
        let c = plate(4.0, 0.375, 3.0);
        assert_eq!(
            floor_height(
                &series(&[[0.5, 1.0, 0.5], [1.5, 1.0, 0.5]]),
                [a, b],
                &|| false
            ),
            0.125
        );
        assert_eq!(
            floor_height(&series(&[[1.0, 1.0, 0.5]]), [a, b], &|| false),
            0.125
        );
        assert_eq!(
            floor_height(
                &series(&[[0.5, 1.0, 0.5], [6.9, 1.0, 0.5], [6.5, 1.0, 0.5]]),
                [a, c],
                &|| false
            ),
            0.375
        );
        assert_eq!(
            floor_height(
                &series(&[[7.1, 1.0, 0.5], [7.5, 1.0, 0.5]]),
                [a, c],
                &|| false
            ),
            0.375
        );
        assert_eq!(
            floor_height(&series(&[[0.5, 1.0, 0.5]]), [], &|| false),
            0.0
        );
        let mut uneven = a;
        uneven[1].y = 0.25;
        uneven[2].y = 0.375;
        uneven[3].y = 0.50;
        assert_eq!(
            floor_height(&series(&[[0.5, 1.0, 0.5]]), [uneven], &|| false),
            0.3125
        );
    }

    fn inputs(data: &Arc<ViewData>) -> [Option<Input<'_>>; SLOTS] {
        [
            Some(Input {
                file: 8,
                data,
                selected: None,
            }),
            None,
            None,
            None,
        ]
    }

    #[test]
    fn off_starts_no_com_work() {
        let ctx = egui::Context::default();
        let data = Arc::new(crate::model::views::sample_data("test.takm", &["A"]));
        let mut worker = Worker::default();
        worker.update(&ctx, false, inputs(&data));
        assert!(worker.idle());
        assert!(worker.frame(0, 8, 0).is_none());
    }

    fn revise(data: &mut Arc<ViewData>, name: &str) {
        Arc::make_mut(data).edit_revision = Some(tak_core::edit::EditDocument::unloaded(name.into()).revision());
    }

    #[test]
    fn the_last_result_stays_visible_during_an_edit() {
        let mut data = Arc::new(crate::model::views::sample_data("test.takm", &["A"]));
        let mut worker = Worker::default();
        worker.set_test_position(inputs(&data)[0].as_ref().unwrap(), 0, v3(1.0, 2.0, 3.0));
        revise(&mut data, "new");
        assert!(
            matches!(worker.frame(0, 8, 0), Some(Frame::Position { center, .. }) if center == v3(1.0, 2.0, 3.0))
        );
        assert!(!worker.ready(0, inputs(&data)[0].as_ref().unwrap()));
        assert!(worker.frame(0, 9, 0).is_none());
    }

    #[test]
    fn the_first_valid_floor_stays_fixed_across_marker_revisions() {
        let ctx = egui::Context::default();
        let mut data = Arc::new(crate::model::views::sample_data("test.takm", &["A"]));
        let mut worker = Worker::default();
        for (name, height) in [("first", 0.125), ("edited", 0.250)] {
            revise(&mut data, name);
            let series = series(&[[1.0, 1.0, 1.0]]);
            let output = Output { curves: Curves::com(&series).into(), walking: Curves::com(&series).into(), series, floor_y: Some(height), elapsed: Duration::ZERO };
            let request = worker.request(inputs(&data)[0].as_ref().unwrap());
            worker.work.install(0, request, Ok(Arc::new(output)));
            worker.update(&ctx, true, inputs(&data));
            assert!(
                matches!(worker.frame(0, 8, 100), Some(Frame::Position { floor_y, .. }) if floor_y == 0.125),
                "{name}"
            );
        }
    }

    /// Frames until the worker has an answer for this data.
    fn settle(ctx: &egui::Context, worker: &mut Worker, data: &Arc<ViewData>) -> Arc<Curves> {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while !worker.ready(0, inputs(data)[0].as_ref().unwrap()) {
            worker.update(ctx, true, inputs(data));
            watchdog.pause(|| "COM result".into());
        }
        let Source::Ready(curves) = worker.curves(0, 8, 0, false) else { panic!("curves") };
        curves.clone()
    }

    #[test]
    fn an_edit_of_another_marker_keeps_the_curve_and_one_of_a_com_marker_does_not() {
        use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
        let dir = tak_core::test_support::TempDir::new("com_curve_reuse");
        let read = |name: &str, hidden: &str| {
            let path = dir.join(format!("{name}.tak"));
            std::fs::write(&path, sample_full_body_tak(120, |marker, _| (marker != hidden).then(|| standing_marker(marker, 90.0)))).unwrap();
            let mut data = ViewData::build(tak_core::tak::read_take(&path).unwrap());
            data.edit_revision = Some(tak_core::edit::EditDocument::unloaded(name.into()).revision());
            Arc::new(data)
        };
        let ctx = egui::Context::default();
        let mut worker = Worker::default();
        assert!(matches!(worker.curves(0, 8, 0, false), Source::Waiting));
        let first = settle(&ctx, &mut worker, &read("first", ""));
        assert_eq!(first.lanes.each_ref().map(|lane| lane.letter), ["AP", "ML", "UD"]);
        let hand = settle(&ctx, &mut worker, &read("hand", "LFIN"));
        assert!(Arc::ptr_eq(&first, &hand), "GRAPH keeps its picture");
        let data = read("pelvis", "LASI");
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while !worker.ready(0, inputs(&data)[0].as_ref().unwrap()) {
            worker.update(&ctx, true, inputs(&data));
            watchdog.pause(|| "COM result".into());
        }
        assert!(matches!(worker.curves(0, 8, 0, false), Source::Missing(text) if text == Reason::Missing(BodyPart::Pelvis).text()));
        assert!(matches!(worker.curves(0, 9, 0, false), Source::Waiting), "another file");
    }

    #[test]
    fn unavailable_reasons_have_one_short_korean_note() {
        for (reason, phrase) in [
            (Reason::Skeleton(Unavailable::NoSkeleton), "뼈대가 없어요"),
            (
                Reason::Skeleton(Unavailable::MultipleSkeletons),
                "뼈대가 여러 개예요",
            ),
            (Reason::Skeleton(Unavailable::NoTrunk), "몸통 마커가 없어요"),
            (Reason::Missing(BodyPart::Trunk), "몸통 마커가 안 보여요"),
            (Reason::Missing(BodyPart::Pelvis), "골반 마커가 안 보여요"),
            (Reason::Missing(BodyPart::Knee), "무릎 마커가 안 보여요"),
            (Reason::Missing(BodyPart::Ankle), "발목 마커가 안 보여요"),
        ] {
            assert!(reason.text().contains(phrase));
            assert!(!reason.text().contains('\n'));
        }
    }
}
