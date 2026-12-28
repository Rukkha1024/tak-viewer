//! Headless driver for the production Fill and undo paths.
use super::*;
use crate::app::history::undo::MAX_UNDO;
use crate::command::headless::{frame_input, CLEAR};
use crate::pictures::soft_render::{self, Textures};
use crate::platform::bench_timing::{ms_since, nearest_rank};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use tak_core::file_stamp;
use tak_core::tak::{uid_hex, MarkerKind};
use tak_core::view_data::ViewData;

pub(crate) const USAGE: &str = "tak_viewer --bench-edit pattern|cubic FILE (--most-gaps N | --markers NAME,uid:HEX,… | --set-markers N|all) [--range A-B] [--max-gap FRAMES] [--repeat N] [--inject FRAMES] [--inject-at FRAME] [--successive] [--support-reference] [--prepared]";
const SIZE: [usize; 2] = [1600, 960];
const TIMEOUT: Duration = Duration::from_secs(120);
type Hide = (Uid, u32, u32);
pub(super) type Timing = Arc<Mutex<Attempt>>;

#[derive(Clone)]
pub(crate) struct Active {
    pub(super) timing: Timing,
    pub(super) hides: Arc<[Hide]>,
    file_id: usize,
}

impl TakViewerApp {
    pub(in crate::app) fn edit_benchmark_view(&self, slot: usize) -> bool {
        self.no_persist
            && self.edit_benchmark.as_ref().is_some_and(|bench| {
                self.views
                    .get(slot)
                    .is_some_and(|view| view.file_id == bench.file_id && view.remote.is_none())
            })
    }

    pub(super) fn edit_bench_timing(&self, slot: usize) -> Option<&Timing> {
        self.edit_benchmark
            .as_ref()
            .filter(|_| self.edit_benchmark_view(slot))
            .map(|bench| &bench.timing)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Stamp {
    Dispatch,
    PrepareStart,
    PrepareReadEnd,
    PrepareEnd,
    PrepareInstalled,
    CalculationStart,
    PreparedHit,
    CalculationEnd,
    PatchEnd,
    RebuildStart,
    RebuildEnd,
    CommitStart,
    CommitEnd,
    PublishEnd,
    Ready,
    UiEnd,
    TessellationEnd,
    PaintEnd,
    SourceOpenStart,
    SourceOpenEnd,
    SourceRecheckStart,
    SourceRecheckEnd,
}
use Stamp::*;

const STAMPS: [(Stamp, &str); 22] = [
    (Dispatch, "dispatch"),
    (PrepareStart, "prepare_start"),
    (PrepareReadEnd, "prepare_read_end"),
    (PrepareEnd, "prepare_end"),
    (PrepareInstalled, "prepare_installed"),
    (CalculationStart, "calculation_start"),
    (PreparedHit, "prepared_hit"),
    (CalculationEnd, "calculation_end"),
    (PatchEnd, "patch_end"),
    (RebuildStart, "rebuild_start"),
    (RebuildEnd, "rebuild_end"),
    (CommitStart, "commit_start"),
    (CommitEnd, "commit_end"),
    (PublishEnd, "publish_end"),
    (Ready, "ready"),
    (UiEnd, "ui_end"),
    (TessellationEnd, "tessellation_end"),
    (PaintEnd, "paint_end"),
    (SourceOpenStart, "source_open_start"),
    (SourceOpenEnd, "source_open_end"),
    (SourceRecheckStart, "source_recheck_start"),
    (SourceRecheckEnd, "source_recheck_end"),
];
const STAGES: [(&str, Stamp, Stamp); 15] = [
    ("prepare", PrepareStart, PrepareReadEnd),
    ("inject", PrepareReadEnd, PrepareEnd),
    ("install_wait", PrepareEnd, PrepareInstalled),
    ("calculation", CalculationStart, CalculationEnd),
    ("patch", CalculationEnd, PatchEnd),
    ("calculation_and_patch", CalculationStart, RebuildStart),
    ("view_rebuild", RebuildStart, RebuildEnd),
    ("commit_wait", RebuildEnd, CommitStart),
    ("commit_undo", CommitStart, CommitEnd),
    ("publish", CommitEnd, PublishEnd),
    ("post_ready_ui", Ready, UiEnd),
    ("tessellation", UiEnd, TessellationEnd),
    ("paint", TessellationEnd, PaintEnd),
    ("source_open", SourceOpenStart, SourceOpenEnd),
    ("source_recheck", SourceRecheckStart, SourceRecheckEnd),
];

pub(super) struct Attempt {
    stamps: [Option<Instant>; STAMPS.len()],
    counts: [usize; 4],
    pub(super) pattern_profile: Option<tak_core::edit::fill::pattern::Profile>,
}

impl Attempt {
    fn dispatch() -> Timing {
        let mut stamps = [None; STAMPS.len()];
        stamps[Dispatch as usize] = Some(Instant::now());
        Arc::new(Mutex::new(Self {
            stamps,
            counts: [0; 4],
            pattern_profile: None,
        }))
    }

    pub(super) fn fill_result(&mut self, result: &tak_core::edit::EditResult) {
        self.counts = [result.tracks, result.gaps, result.samples, result.skipped];
    }

    fn has(&self, stamp: Stamp) -> bool {
        self.stamps[stamp as usize].is_some()
    }

    fn duration(&self, from: Stamp, to: Stamp) -> Option<f64> {
        Some(
            self.stamps[to as usize]?
                .duration_since(self.stamps[from as usize]?)
                .as_secs_f64()
                * 1000.0,
        )
    }

    fn receipt(
        &self,
        target: Option<Uid>,
        selected_count: usize,
        frame: u32,
        before: Revision,
        after: Revision,
    ) -> Value {
        let [tracks, gaps, samples, skipped] = self.counts;
        let stamps: serde_json::Map<String, Value> = STAMPS
            .iter()
            .map(|&(stamp, name)| (name.into(), json!(self.duration(Dispatch, stamp))))
            .collect();
        let mut stages: serde_json::Map<String, Value> = STAGES
            .iter()
            .map(|&(name, from, to)| (name.into(), json!(self.duration(from, to))))
            .collect();
        stages.insert(
            "dispatch_to_worker".into(),
            json!(self
                .duration(Dispatch, PrepareStart)
                .or_else(|| self.duration(Dispatch, CalculationStart))),
        );
        stages.insert("total".into(), json!(self.duration(Dispatch, PaintEnd)));
        let millis = |d: Duration| d.as_secs_f64() * 1000.0;
        let pattern = self.pattern_profile.as_ref().map(|profile| {
            let mut values = json!({
            "incumbent": millis(profile.incumbent),
            "set_query": millis(profile.set_query), "set_rehearsal": millis(profile.set_rehearsal),
            "set_placement": millis(profile.set_placement), "targets": millis(profile.targets),
            "long_sol": millis(profile.long.sol), "long_astra": millis(profile.long.astra),
            "long_triangles": millis(profile.long.triangles),
            "long_envelope_and_join": millis(profile.long.envelope_and_join),
            "long_sol_rank_deficient_frames": profile.long.sol_rank_deficient_frames,
            "long_astra_collinear_pose_rows": profile.long.astra_collinear_pose_rows,
            "long_astra_tied_frames": profile.long.astra_tied_frames,
            });
            if let Some(map) = values.as_object_mut() {
                for (&name, &duration) in &profile.composition {
                    map.insert(format!("composition_{name}"), json!(millis(duration)));
                }
            }
            values
        });
        json!({
            "target": target.as_ref().map(uid_hex), "selected_count": selected_count,
            "frame": frame, "before_revision": format!("{before:?}"),
            "after_revision": format!("{after:?}"), "committed": self.has(PublishEnd),
            "tracks_changed": tracks, "gaps_filled": gaps, "samples_filled": samples,
            "gaps_skipped": skipped, "stamps_ms": stamps, "stages_ms": stages, "pattern_ms": pattern,
        })
    }
}

pub(super) fn mark(timing: Option<&Timing>, stamp: Stamp) {
    if let Some(timing) = timing {
        let now = Instant::now();
        timing.lock().unwrap().stamps[stamp as usize] = Some(now);
    }
}

enum Choose {
    Most(usize),
    Markers(Vec<String>),
    Set(Option<usize>),
}

struct Options {
    method: FillMethod,
    path: PathBuf,
    choose: Choose,
    range: Option<(u32, u32)>,
    max_gap: u32,
    repeats: usize,
    inject: u32,
    inject_at: Option<u32>,
    successive: bool,
    support_reference: bool,
    prepared: bool,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, &'static str> {
        let method = match args.first().map(String::as_str) {
            Some("pattern") => FillMethod::PatternBased,
            Some("cubic") => FillMethod::Cubic,
            _ => return Err("pattern 또는 cubic을 써 주세요."),
        };
        let path = args
            .get(1)
            .map(PathBuf::from)
            .filter(|path| tak_core::tak::is_take_path(path) || tak_core::takm::is_takm_path(path)
                || tak_core::c3d::command::is_c3d(path))
            .ok_or("로컬 TAK, TAKM 또는 C3D 파일 경로를 써 주세요.")?;
        let mut choose = None;
        let mut range = None;
        let mut max_gap = None;
        let mut repeats = None;
        let mut inject = None;
        let mut inject_at = None;
        let mut successive = false;
        let mut support_reference = false;
        let mut prepared = false;
        let mut args = args[2..].iter().map(String::as_str);
        while let Some(arg) = args.next() {
            match arg {
                "--most-gaps" if choose.is_none() => {
                    let count = args
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&n| (1..=MAX_UNDO).contains(&n))
                        .ok_or("마커 수는 1~500으로 써 주세요.")?;
                    choose = Some(Choose::Most(count));
                }
                "--markers" if choose.is_none() => {
                    let list: Vec<_> = args
                        .next()
                        .unwrap_or("")
                        .split(',')
                        .map(str::trim)
                        .map(str::to_owned)
                        .collect();
                    if list.len() > MAX_UNDO || list.iter().any(String::is_empty) {
                        return Err("마커 이름이나 번호를 써 주세요.");
                    }
                    choose = Some(Choose::Markers(list));
                }
                "--set-markers" if choose.is_none() && method == FillMethod::PatternBased => {
                    let count = match args.next() {
                        Some("all") => None,
                        Some(value) => Some(
                            value
                                .parse::<usize>()
                                .ok()
                                .filter(|&n| n > 0)
                                .ok_or("세트 마커 수 또는 all을 써 주세요.")?,
                        ),
                        None => return Err("세트 마커 수 또는 all을 써 주세요."),
                    };
                    choose = Some(Choose::Set(count));
                }
                "--range" if range.is_none() => {
                    range = args
                        .next()
                        .and_then(|s| s.split_once('-'))
                        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
                        .filter(|(a, b)| a <= b);
                    if range.is_none() {
                        return Err("프레임 범위를 A-B로 써 주세요.");
                    }
                }
                "--max-gap" if max_gap.is_none() => {
                    max_gap = Some(args.next().and_then(|s| s.parse::<u32>().ok())
                        .filter(|&n| n > 0)
                        .ok_or("Max. Gap Size에 1 이상의 정수를 써 주세요.")?);
                }
                "--repeat" if repeats.is_none() => {
                    repeats = Some(
                        args.next()
                            .and_then(|s| s.parse::<usize>().ok())
                            .filter(|&n| (1..=200).contains(&n))
                            .ok_or("반복 횟수는 1~200으로 써 주세요.")?,
                    );
                }
                "--inject" if inject.is_none() => {
                    let max = if method == FillMethod::PatternBased {
                        u32::MAX
                    } else {
                        75
                    };
                    inject = Some(
                        args.next()
                            .and_then(|s| s.parse::<u32>().ok())
                            .filter(|&n| (1..=max).contains(&n))
                            .ok_or(
                                "빈 구간 길이를 양의 프레임 수로 써 주세요. Cubic은 75까지예요.",
                            )?,
                    );
                }
                "--inject-at" if inject_at.is_none() => {
                    inject_at = Some(args.next().and_then(|s| s.parse().ok())
                        .ok_or("빈 구간을 시작할 프레임 번호를 써 주세요.")?);
                }
                "--successive" if !successive && method == FillMethod::PatternBased => {
                    successive = true
                }
                "--prepared" if !prepared && method == FillMethod::PatternBased => {
                    prepared = true
                }
                "--support-reference"
                    if !support_reference && method == FillMethod::PatternBased =>
                {
                    support_reference = true
                }
                _ => return Err("옵션이나 중복된 값을 확인해 주세요."),
            }
        }
        let choose = choose.ok_or("마커를 고르는 옵션을 써 주세요.")?;
        if inject_at.is_some() && (inject.is_none() || !matches!(&choose, Choose::Markers(_))) {
            return Err("--inject-at에는 --markers와 --inject를 함께 써 주세요.");
        }
        if matches!(&choose, Choose::Set(_))
            && (inject.is_none() || successive || support_reference)
        {
            return Err("--set-markers에는 --inject를 함께 쓰고, Fill은 한 번만 실행해 주세요.");
        }
        Ok(Self {
            method,
            path,
            choose,
            range,
            max_gap: max_gap.unwrap_or(tak_core::edit::fill::DEFAULT_MAX_GAP_FRAMES),
            repeats: repeats.unwrap_or(6),
            inject: inject.unwrap_or(0),
            inject_at,
            successive,
            support_reference,
            prepared,
        })
    }
}

struct SelectionPlan {
    targets: Vec<usize>,
    donor: Option<usize>,
    hides: Arc<[Hide]>,
}

fn marker_indices(
    data: &ViewData,
    choose: &Choose,
    range: (u32, u32),
) -> Result<(Vec<usize>, usize), String> {
    let markers = &data.markers;
    let Choose::Markers(list) = choose else {
        let Choose::Most(count) = *choose else {
            unreachable!()
        };
        let mut ranking: Vec<_> = (0..markers.len())
            .filter(|&i| markers[i].n_samples > 0)
            .collect();
        ranking.sort_by_cached_key(|&i| {
            let m = &markers[i];
            let gaps = m
                .gaps
                .iter()
                .filter(|&&(a, b)| a <= i64::from(range.1) && b >= i64::from(range.0))
                .count();
            (
                std::cmp::Reverse(gaps),
                std::cmp::Reverse(m.n_samples),
                m.uid,
            )
        });
        return Ok((ranking, count));
    };
    let mut indices = Vec::with_capacity(list.len());
    for label in list {
        let mut matches = markers.iter().enumerate().filter(|(_, marker)| {
            label
                .strip_prefix("uid:")
                .map_or(marker.name == *label, |hex| {
                    hex.eq_ignore_ascii_case(&uid_hex(&marker.uid))
                })
        });
        let Some((i, _)) = matches.next() else {
            return Err(format!("마커를 찾을 수 없어요. {label} (--dump FILE OUT.json)"));
        };
        if matches.next().is_some() || indices.contains(&i) {
            return Err(format!("마커가 겹쳐요. 고유 번호를 확인해 주세요. {label}"));
        }
        indices.push(i);
    }
    Ok((indices, list.len()))
}

fn hide_range(
    segments: &[(i64, i64)],
    range: (u32, u32),
    length: u32,
    occupied: &[Hide],
) -> Option<(u32, u32)> {
    let length = i64::from(length);
    for &(a, b) in segments {
        let mut first = (a + 1).max(i64::from(range.0));
        let last = (b - 1).min(i64::from(range.1));
        for &(_, lo, hi) in occupied {
            if i64::from(lo) > first + length {
                break;
            }
            first = first.max(i64::from(hi) + 2);
        }
        if first + length - 1 <= last {
            return Some((
                u32::try_from(first).ok()?,
                u32::try_from(first + length - 1).ok()?,
            ));
        }
    }
    None
}

fn select(data: &ViewData, options: &Options, range: (u32, u32)) -> Result<SelectionPlan, String> {
    if let Choose::Set(count) = options.choose {
        return set_marker_plan(data, count, range, options.inject);
    }
    let (indices, count) = marker_indices(data, &options.choose, range)?;
    let fixed = options.inject_at.map(|first| {
        first.checked_add(options.inject - 1)
            .filter(|&last| range.0 < first && last < range.1)
            .map(|last| (first, last))
            .ok_or("선택 범위에 빈 구간과 양쪽 점이 모두 들어가지 않아요.")
    }).transpose()?;
    let mut targets = Vec::new();
    let mut hides = Vec::new();
    for i in indices {
        let marker = &data.markers[i];
        if options.inject > 0 {
            let (bounds, excluded) = fixed.map_or((range, hides.as_slice()), |bounds| (bounds, &[]));
            let Some((a, b)) = hide_range(&marker.segments, bounds, options.inject, excluded) else {
                continue;
            };
            hides.push((marker.uid, a, b));
            hides.sort_unstable_by_key(|&(_, first, _)| first);
        }
        targets.push(i);
        if targets.len() == count {
            break;
        }
    }
    if targets.len() != count {
        return Err(format!(
            "{count}개 중 {}개 마커만 고를 수 있어요. 마커나 빈 구간을 확인해 주세요.",
            targets.len()
        ));
    }
    let donor = if options.support_reference {
        if count != 1 {
            return Err("기준 마커 보충은 대상이 하나일 때만 쓸 수 있어요.".into());
        }
        let (a, b) = hides.first().map_or(range, |&(_, a, b)| (a - 1, b + 1));
        Some(
            (0..data.markers.len())
                .filter(|&i| i != targets[0] && data.markers[i].n_samples > 0)
                .max_by_key(|&i| {
                    let marker = &data.markers[i];
                    (
                        marker
                            .segments
                            .iter()
                            .any(|&(lo, hi)| lo <= i64::from(a) && hi >= i64::from(b)),
                        marker.n_samples,
                        marker.uid,
                    )
                })
                .ok_or("Pattern Based에 쓸 기준 마커가 없어요.")?,
        )
    } else {
        None
    };
    Ok(SelectionPlan {
        targets,
        donor,
        hides: hides.into(),
    })
}

fn set_marker_plan(
    data: &ViewData,
    count: Option<usize>,
    range: (u32, u32),
    length: u32,
) -> Result<SelectionPlan, String> {
    let templates: Vec<_> = data
        .markers
        .iter()
        .enumerate()
        .filter_map(|(i, m)| (m.kind == MarkerKind::Template).then_some(i))
        .collect();
    let count = count.unwrap_or(templates.len());
    if count == 0 || count > templates.len() {
        return Err(format!(
            "세트 마커 {count}개를 골라야 하지만 {}개만 있어요.",
            templates.len()
        ));
    }
    let targets: Vec<_> = (0..count)
        .map(|i| templates[(2 * i + 1) * templates.len() / (2 * count)])
        .collect();

    // Retain observed donors. Spread hides across disjoint windows with room for both
    // anchors. If only one window fits, some selected tracks keep all their samples.
    let frame_count = u64::from(range.1) - u64::from(range.0) + 1;
    let slot_count = (frame_count / (u64::from(length) + 2)).min(count as u64);
    if slot_count == 0 {
        return Err("선택 범위에 빈 구간과 양쪽 점이 모두 들어가지 않아요.".into());
    }
    let capacity_per_slot = templates.len().div_ceil(2);
    let mut slots = vec![0; slot_count as usize];
    let edge = |slot| u64::from(range.0) + slot * frame_count / slot_count;
    let mut hides = Vec::new();
    // Thin every other selected track first so reduced hide counts still span the set.
    for (i, &index) in targets
        .iter()
        .step_by(2)
        .chain(targets.iter().skip(1).step_by(2))
        .enumerate()
    {
        let marker = &data.markers[index];
        for placement in 0..slot_count {
            let slot = (i as u64 + placement) % slot_count;
            if slots[slot as usize] >= capacity_per_slot {
                continue;
            }
            let interior = ((edge(slot) + 1) as u32, (edge(slot + 1) - 2) as u32);
            let middle = interior.0 + (interior.1 - interior.0 + 1 - length) / 2;
            let center = (middle, middle + (length - 1));
            if let Some((first, last)) = hide_range(&marker.segments, center, length, &[])
                .or_else(|| hide_range(&marker.segments, interior, length, &[]))
            {
                hides.push((marker.uid, first, last));
                slots[slot as usize] += 1;
                break;
            }
        }
    }
    if hides.is_empty() {
        return Err("양쪽 점이 있는 빈 구간을 만들 수 없어요.".into());
    }
    if count < templates.len() && hides.len() < count {
        return Err(format!(
            "세트 마커 {count}개 중 {}개에만 빈 구간을 만들 수 있어요.",
            hides.len()
        ));
    }
    hides.sort_unstable_by_key(|&(_, first, _)| first);
    Ok(SelectionPlan {
        targets,
        donor: None,
        hides: hides.into(),
    })
}

struct Pump {
    ctx: egui::Context,
    born: Instant,
    textures: Textures,
    wake: mpsc::Receiver<()>,
}

impl Pump {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let (tx, wake) = mpsc::sync_channel(1);
        let driver = std::thread::current().id();
        ctx.set_request_repaint_callback(move |request| {
            if request.delay.is_zero() && std::thread::current().id() != driver {
                let _ = tx.try_send(());
            }
        });
        Self {
            ctx,
            born: Instant::now(),
            textures: Textures::default(),
            wake,
        }
    }

    fn frame(&mut self, app: &mut TakViewerApp, slot: usize, paint: bool) {
        let screen =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0] as f32, SIZE[1] as f32));
        let out = self
            .ctx
            .run(frame_input(screen, self.born, vec![]), |ctx| app.frame(ctx));
        let timing = app
            .edit_bench_timing(slot)
            .filter(|timing| timing.lock().unwrap().has(Ready));
        mark(timing, UiEnd);
        self.textures.set(&out.textures_delta);
        let ppp = out.pixels_per_point;
        let primitives = self.ctx.tessellate(out.shapes, ppp);
        if paint || timing.is_some() {
            mark(timing, TessellationEnd);
            let image = soft_render::paint(&primitives, &self.textures, SIZE, ppp, CLEAR);
            std::hint::black_box(&image);
            mark(timing, PaintEnd);
        }
        self.textures.free(&out.textures_delta);
    }

    fn wait(&self, since: Instant) -> Result<(), String> {
        if since.elapsed() > TIMEOUT {
            return Err("뷰어 작업이 제한 시간 안에 끝나지 않았어요.".into());
        }
        let _ = self.wake.recv_timeout(Duration::from_millis(16));
        Ok(())
    }
}

fn revision(app: &TakViewerApp, slot: usize) -> Result<Revision, String> {
    app.views[slot]
        .edit_document
        .as_ref()
        .and_then(|doc| doc.lock().ok().map(|d| d.revision()))
        .ok_or_else(|| "편집 문서를 찾을 수 없어요.".into())
}

fn set_selection(
    app: &mut TakViewerApp,
    slot: usize,
    plan: &SelectionPlan,
    primary: Option<usize>,
    options: &Options,
    first: u32,
) -> (Option<Uid>, u32) {
    let view = &mut app.views[slot];
    let single_pattern_target = options.method == FillMethod::PatternBased
        && (options.successive || plan.targets.len() == 1)
        && !matches!(&options.choose, Choose::Set(_));
    let target = if single_pattern_target {
        primary.and_then(|i| view.data.as_ref()?.markers.get(i).map(|marker| marker.uid))
    } else {
        None
    };
    let frame = plan
        .hides
        .iter()
        .find(|(uid, _, _)| target.is_none_or(|target| *uid == target))
        .map_or(first, |&(_, frame, _)| frame);
    view.pb.set_frame(i64::from(frame), 0.0);
    let selected = if options.successive {
        primary.into_iter().collect()
    } else {
        plan.targets.clone()
    };
    view.select_many(selected, primary, false);
    app.observe(false);
    (target, frame)
}

fn summary(cold: &Value, warm: &[Value], fields: impl Iterator<Item = &'static str>) -> Value {
    let mut result = serde_json::Map::new();
    for key in fields {
        let mut values: Vec<f64> = warm.iter().filter_map(|row| row[key].as_f64()).collect();
        values.sort_by(f64::total_cmp);
        result.insert(
            key.into(),
            json!({"cold": cold[key], "warm_n": values.len(),
            "p50": nearest_rank(&values, 50), "p95": nearest_rank(&values, 95), "max": values.last()}),
        );
    }
    result.into()
}

fn totals(actions: &[Value]) -> Value {
    let mut totals = serde_json::Map::new();
    for name in stage_names() {
        let values: Vec<_> = actions
            .iter()
            .filter_map(|action| action["stages_ms"][name].as_f64())
            .collect();
        let total = (!values.is_empty()).then(|| values.into_iter().sum::<f64>());
        totals.insert(name.into(), json!(total));
    }
    totals.into()
}

fn stage_names() -> impl Iterator<Item = &'static str> {
    STAGES
        .iter()
        .map(|&(name, _, _)| name)
        .chain(["dispatch_to_worker", "total"])
}

fn execute(options: Options) -> Result<Value, String> {
    let path = workspace::resolve_path(&options.path.to_string_lossy());
    let before_file = source_stamp(&path)?;
    let mut pump = Pump::new();
    let mut app = TakViewerApp::build(&pump.ctx, None, vec![], None, None);
    app.set_command_run();
    let opening = Instant::now();
    app.bench_open(&pump.ctx, std::slice::from_ref(&path));
    let slot = app.active;
    let mut markers_ms = None;
    loop {
        pump.frame(&mut app, slot, false);
        let state = app.bench_state();
        if state.markers_shown && markers_ms.is_none() {
            markers_ms = Some(ms_since(opening));
        }
        if let Some(error) = state.error {
            return Err(error);
        }
        if state.loaded
            && state.markers_shown
            && !state.analog_pending
            && app.views[slot].data.is_some()
        {
            break;
        }
        pump.wait(opening)?;
    }
    let data = app.views[slot].data.as_ref().unwrap();
    let bounds = (
        u32::try_from(data.start_frame).map_err(|_| "시작 프레임을 확인해 주세요.")?,
        u32::try_from(data.end_frame).map_err(|_| "끝 프레임을 확인해 주세요.")?,
    );
    let range = options.range.unwrap_or(bounds);
    if range.0 < bounds.0 || range.1 > bounds.1 {
        return Err(format!("파일 안의 프레임 범위를 써 주세요. {}~{}", bounds.0, bounds.1));
    }
    let plan = select(data, &options, range)?;
    let chosen: Vec<_> = plan
        .targets
        .iter()
        .copied()
        .map(|i| json!({"name": data.markers[i].name, "uid": uid_hex(&data.markers[i].uid)}))
        .collect();
    let support_uid = plan.donor.map(|i| uid_hex(&data.markers[i].uid));
    let track_count = data.markers.len();
    let set_track_count = data
        .markers
        .iter()
        .filter(|marker| marker.kind == MarkerKind::Template)
        .count();
    let frame_rate = data.take.frame_rate;
    let baseline = revision(&app, slot)?;
    let file_id = app.views[slot].file_id;
    app.views[slot].range = options.range.map(|(a, b)| (i64::from(a), i64::from(b)));
    app.apply_panel_setting(slot, &PanelSetting::Interpolation(options.method));
    app.apply_panel_setting(slot, &PanelSetting::MaxGap(options.max_gap.to_string()));
    let scope = if options.range.is_some() {
        edit_tools::FillScope::SelectedRange
    } else {
        edit_tools::FillScope::SelectedTracksAllFrames
    };
    let steps: Vec<Option<usize>> = if options.successive {
        plan.targets.iter().copied().map(Some).collect()
    } else {
        vec![plan.targets.last().copied()]
    };
    set_selection(&mut app, slot, &plan, steps[0], &options, range.0);
    pump.frame(&mut app, slot, true);
    let preparation = if options.prepared {
        let requested = Instant::now();
        let memory_before = crate::command::bench_load::ProcessMemory::sample();
        let (built, long_cache_bytes, workspace_bytes, composition_cache_bytes) = loop {
            if let Some(built) = app.prepare_pattern(&pump.ctx, slot, &plan.hides, true) {
                break built;
            }
            if app.pattern_preparation_unavailable() {
                return Err("미리 편집 자료를 만들 수 없는 파일이에요.".into());
            }
            pump.frame(&mut app, slot, false);
            pump.wait(requested)?;
        };
        Some(json!({
            "open_to_markers_ms": markers_ms,
            "open_to_ready_ms": ms_since(opening),
            "worker_ms": built.as_secs_f64() * 1000.0,
            "long_cache_bytes": long_cache_bytes,
            "workspace_bytes": workspace_bytes,
            "composition_cache_bytes": composition_cache_bytes,
            "memory_before": memory_before,
            "memory_ready": crate::command::bench_load::ProcessMemory::sample(),
        }))
    } else {
        None
    };

    let mut rounds = Vec::with_capacity(options.repeats);
    for round in 0..options.repeats {
        let mut actions = Vec::with_capacity(steps.len());
        let mut restore = Vec::new();
        let round_started = Instant::now();
        for &primary in &steps {
            let (target, frame) = set_selection(&mut app, slot, &plan, primary, &options, range.0);
            let selected_count = app.views[slot].edit_selection_state().selected.len();
            let before = revision(&app, slot)?;
            let pushed = app.history.pushed;
            let timing = Attempt::dispatch();
            app.edit_benchmark = Some(Active {
                timing: timing.clone(),
                hides: plan.hides.clone(),
                file_id,
            });
            let previous_note = app.takm_note.clone();
            app.tools_action(&pump.ctx, slot, EditToolsAction::Fill(scope));
            let pending_note = (app.takm_note != previous_note)
                .then(|| app.takm_note.as_ref().map(|(note, _)| note.clone())).flatten();

            let pending = Instant::now();
            loop {
                pump.frame(&mut app, slot, false);
                if timing.lock().unwrap().has(PaintEnd) {
                    break;
                }
                if !app.marker_job_running(slot) {
                    return Err(app
                        .takm_note
                        .as_ref()
                        .map(|(note, _)| note.clone())
                        .unwrap_or_else(|| "Fill 작업을 시작할 수 없어요.".into()));
                }
                pump.wait(pending)?;
            }
            app.edit_benchmark = None;
            let after = revision(&app, slot)?;
            let timing = timing.lock().unwrap();
            if options.prepared && round == 0 && actions.is_empty() && !timing.has(PreparedHit) {
                return Err("준비된 마커 자료를 사용하지 못했어요.".into());
            }
            if timing.has(PublishEnd) {
                let view = &app.views[slot];
                if before == after
                    || app.history.pushed != pushed + 1
                    || view.edit_refresh.is_some()
                    || view.data.as_ref().and_then(|data| data.edit_revision) != Some(after)
                    || !view.scene_rect.is_positive()
                {
                    return Err("새 편집과 실행 취소 기록을 화면에서 확인할 수 없어요.".into());
                }
                restore.push(before);
            } else if before != after || app.history.pushed != pushed {
                return Err("바꿀 점이 없는데 편집 기록이 바뀌었어요.".into());
            }
            let mut receipt = timing.receipt(target, selected_count, frame, before, after);
            if timing.has(PublishEnd) && !plan.hides.is_empty()
                && std::env::var_os("TAK_BENCH_FILLED_BYTES").is_some()
            {
                use std::fmt::Write;
                let document = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap();
                let snapshot = document.snapshot();
                let mut packed = String::new();
                for &(uid, first, last) in plan.hides.iter() {
                    let track = snapshot.track(&uid).expect("benchmark hid an existing track");
                    let start = track.samples.partition_point(|sample| sample.frame() < first);
                    let end = track.samples.partition_point(|sample| sample.frame() <= last);
                    write!(packed, "{}{first:08x}{last:08x}", uid_hex(&uid)).unwrap();
                    for sample in &track.samples[start..end] {
                        for byte in sample.0 {
                            write!(packed, "{byte:02x}").unwrap();
                        }
                    }
                }
                receipt["filled_bytes"] = json!(packed);
            }
            receipt["status_on_dispatch"] = json!(pending_note);
            receipt["status_at_ready"] = json!(app.takm_note.as_ref().map(|(note, _)| note));
            actions.push(receipt);
        }
        let wall_ms = ms_since(round_started);
        let stages = totals(&actions);
        let committed = restore.len();
        let undo_started = Instant::now();
        for expected in restore.into_iter().rev() {
            app.undo_redo(&pump.ctx, false);
            if revision(&app, slot)? != expected {
                return Err("실행 취소로 편집 전 기록을 되찾지 못했어요.".into());
            }
            let refreshing = Instant::now();
            loop {
                pump.frame(&mut app, slot, false);
                if app.views[slot].edit_refresh.is_none()
                    && app.views[slot]
                        .data
                        .as_ref()
                        .and_then(|data| data.edit_revision)
                        == Some(expected)
                {
                    break;
                }
                if !app.marker_job_running(slot) {
                    return Err("실행 취소 화면을 갱신하지 못했어요.".into());
                }
                pump.wait(refreshing)?;
            }
        }
        if revision(&app, slot)? != baseline {
            return Err("실행 취소 뒤 처음 기록과 달라요.".into());
        }
        rounds.push(
            json!({"actions": actions, "committed": committed, "stages_ms": stages,
            "wall_ms": wall_ms, "undo_ms": ms_since(undo_started)}),
        );
    }
    if source_stamp(&path)? != before_file {
        return Err("측정하는 동안 원본 파일이 바뀌었어요.".into());
    }
    let warm: Vec<_> = rounds
        .iter()
        .skip(1)
        .map(|round| round["stages_ms"].clone())
        .collect();
    let wall: Vec<_> = rounds
        .iter()
        .skip(1)
        .map(|round| json!({"wall": round["wall_ms"]}))
        .collect();
    let aggregate = summary(&rounds[0]["stages_ms"], &warm, stage_names());
    let wall = summary(
        &json!({"wall": rounds[0]["wall_ms"]}),
        &wall,
        ["wall"].into_iter(),
    );
    Ok(json!({
        "schema": 1, "file": path, "file_bytes": before_file.0, "method": if options.method == FillMethod::PatternBased { "pattern" } else { "cubic" },
        "successive": options.successive, "range": range, "whole_take": options.range.is_none(),
        "max_gap": options.max_gap,
        "frames": u64::from(bounds.1) - u64::from(bounds.0) + 1, "tracks": track_count,
        "frame_rate": frame_rate, "set_tracks": set_track_count,
        "targets_requested": plan.targets.len(), "selected": chosen,
        "support_reference": support_uid.is_some(), "support_reference_uid": support_uid,
        "hides": plan.hides.iter().map(|&(uid, a, b)| json!({"uid": uid_hex(&uid), "first": a, "last": b})).collect::<Vec<_>>(),
        "paint": "headless_cpu", "viewport": SIZE,
        "background_preparation": preparation,
        "rounds": rounds, "summary_ms": aggregate, "wall_summary_ms": wall["wall"],
    }))
}

fn source_stamp(path: &Path) -> Result<file_stamp::FileStamp, String> {
    file_stamp::at(path).map_err(|e| format!("파일을 읽을 수 없어요. {e}"))
}

#[cfg(test)]
pub(crate) fn validate_args(args: &[String]) -> Result<(), String> {
    Options::parse(args).map(|_| ()).map_err(String::from)
}

pub(crate) fn run(args: &[String]) -> i32 {
    let options = match Options::parse(args) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return 2;
        }
    };
    match execute(options) {
        Ok(value) => {
            println!("bench-edit-json:{value}");
            0
        }
        Err(error) => {
            eprintln!("bench-edit: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_benchmark_prepares_publishes_paints_and_undoes_without_writing() {
        let dir = tak_core::test_support::TempDir::new("bench_edit");
        let path = dir.join("take.tak");
        let original = tak_core::sample_tak::sample_tak();
        std::fs::write(&path, &original).unwrap();
        for (method, markers, count) in [
            (FillMethod::PatternBased, vec!["RKNE".into()], 1),
            (
                FillMethod::Cubic,
                vec!["LKNE".into(), format!("uid:{}", uid_hex(&[2; 16]))],
                2,
            ),
        ] {
            let receipt = execute(Options {
                method,
                path: path.clone(),
                choose: Choose::Markers(markers),
                range: Some((145, 180)),
                max_gap: 75,
                repeats: 2,
                inject: 4,
                inject_at: None,
                successive: false,
                support_reference: method == FillMethod::PatternBased,
                prepared: method == FillMethod::PatternBased,
            })
            .unwrap();
            assert_eq!(receipt["hides"].as_array().unwrap().len(), count);
            let rounds = receipt["rounds"].as_array().unwrap();
            for (round, values) in rounds.iter().enumerate() {
                let action = &values["actions"][0];
                assert_eq!(action["selected_count"], count);
                assert_eq!(action["committed"], true);
                assert_eq!(action["samples_filled"], 4 * count);
                let stamps = &action["stamps_ms"];
                assert_eq!(stamps["prepared_hit"].is_null(), method != FillMethod::PatternBased || round != 0);
                assert_eq!(stamps["prepare_start"].is_null(), round > 0);
                let ms = |key: &str| stamps[key].as_f64().unwrap();
                assert!(ms("patch_end") >= ms("calculation_end"));
                assert!(ms("rebuild_end") >= ms("patch_end"));
                assert!(ms("publish_end") >= ms("commit_end"));
                assert!(ms("paint_end") >= ms("publish_end"));
                assert_ne!(action["before_revision"], action["after_revision"]);
                assert_eq!(
                    action["before_revision"],
                    rounds[0]["actions"][0]["before_revision"]
                );
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }
}
