//! One on-demand pose owner. The drawing thread reads completed frame handles.
use super::{Frame, Renderer, SceneFrame};
use crate::model::views::View;
use crate::platform::bench_timing::ms_since;
use eframe::egui;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tak_core::anatomy::{fit::Fitted, gap};
use tak_core::biomech::static_find::{manual_difference, StaticLookup};
use tak_core::file_stamp::TimedStamp;

const CACHE_FRAMES: usize = 96;

#[cfg(test)]
pub(crate) static POSE_TRACE: Mutex<Option<Vec<[f64; 7]>>> = Mutex::new(None);
#[cfg(test)]
pub(crate) static GAP_TRACE: Mutex<Option<Vec<(i64, f64)>>> = Mutex::new(None);

#[derive(Default)]
struct Config {
    static_path: Option<PathBuf>,
    skeleton: Option<String>,
    capture: bool,
    panel: bool,
    display: super::panel::Display,
    emg_map: Option<Vec<crate::model::activity::reader::Explicit>>,
    pick: Option<String>,
    hide: Option<String>,
    search: Option<String>,
    joint: Option<super::panel::JointFocus>,
    about: bool,
    view_menu: bool,
    expand: Option<String>,
}
static CONFIG: OnceLock<Config> = OnceLock::new();
pub fn enabled() -> bool {
    CONFIG.get().is_some()
}
pub fn panel_open() -> bool { CONFIG.get().is_some_and(|c| c.panel) }
pub fn about_open() -> bool { CONFIG.get().is_some_and(|c| c.about) }
pub fn view_menu_open() -> bool { CONFIG.get().is_some_and(|c| c.view_menu) }
pub fn expand() -> Option<&'static str> { CONFIG.get().and_then(|c| c.expand.as_deref()) }
pub fn display() -> Option<super::panel::Display> { CONFIG.get().map(|c| c.display.clone()) }
pub fn emg_map() -> Option<&'static [crate::model::activity::reader::Explicit]> {
    CONFIG.get()?.emg_map.as_deref()
}
pub fn hide() -> Option<&'static str> { CONFIG.get().and_then(|c| c.hide.as_deref()) }
pub fn pick() -> Option<&'static str> { CONFIG.get().and_then(|c| c.pick.as_deref()) }
pub fn search() -> Option<&'static str> { CONFIG.get().and_then(|c| c.search.as_deref()) }
pub fn joint() -> Option<super::panel::JointFocus> { CONFIG.get().and_then(|c| c.joint.clone()) }
pub fn static_override() -> Option<&'static PathBuf> { CONFIG.get().and_then(|c| c.static_path.as_ref()) }
pub fn take_args(args: &mut Vec<String>) -> Result<(), String> {
    parse_args(args, true)
}

pub fn scale_name(scale: u16) -> String {
    if scale == 0 { "auto".into() } else { scale.to_string() }
}

pub fn parse_scale(value: &str) -> Result<u16, String> {
    super::panel::JOINT_SCALES.into_iter().find(|&s| scale_name(s) == value)
        .ok_or_else(|| format!("--joint-bar-scale 값이 잘못됐어요. ({value})"))
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BarScale {
    #[serde(serialize_with = "serialize_scale")]
    pub joint_bar_scale: u16,
    pub joint_bar_step: u16,
}

fn serialize_scale<S: serde::Serializer>(choice: &u16, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&scale_name(*choice))
}

pub(crate) fn parse_args(args: &mut Vec<String>, install: bool) -> Result<(), String> {
    let mut on = false;
    let mut scale = None;
    let mut config = Config {
        capture: args.iter().any(|a| a == "--headless") && args.iter().any(|a| a == "--screenshot"),
        ..Default::default()
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--joint-bar-scale" => {
                args.remove(i);
                if i == args.len() || scale.is_some() { return Err("--joint-bar-scale 값을 하나만 지정해 주세요.".into()); }
                scale = Some(parse_scale(&args.remove(i))?);
                config.display.joint_bars = true;
                on = true;
            }
            "--joint-bars" | "--emg-colors" => {
                on = true;
                if args.remove(i) == "--joint-bars" { config.display.joint_bars = true; }
                else { config.display.emg_colors = true; }
            }
            "--emg-map" => {
                args.remove(i);
                if i == args.len() || config.emg_map.is_some() { return Err("--emg-map 파일 하나를 지정해 주세요.".into()); }
                config.emg_map = Some(crate::model::activity::reader::read_map(&args.remove(i))?);
            }
            "--anatomy" => {
                on = true;
                args.remove(i);
            }
            "--anatomy-panel" | "--anatomy-xray" | "--anatomy-stretch" | "--anatomy-about" | "--anatomy-view-menu" => {
                on = true;
                match args.remove(i).as_str() {
                    "--anatomy-panel" => config.panel = true,
                    "--anatomy-xray" => config.display.xray = true,
                    "--anatomy-stretch" => config.display.stretch = true,
                    "--anatomy-view-menu" => config.view_menu = true,
                    _ => config.about = true,
                }
            }
            "--anatomy-layers" | "--anatomy-hide" | "--anatomy-pick" | "--anatomy-search" | "--anatomy-joint" | "--anatomy-expand" => {
                on = true;
                let key = args.remove(i);
                if i == args.len() { return Err(format!("{key} needs a value")); }
                let value = args.remove(i);
                match key.as_str() {
                    "--anatomy-layers" => {
                        config.display.layers = [false; 4];
                        for layer in value.split(',') {
                            let k = match layer {
                                "muscles" => 0, "bones" => 1, "connective" => 2, "head" => 3,
                                "none" => continue,
                                _ => return Err(format!("Unknown anatomy layer {layer}")),
                            };
                            config.display.layers[k] = true;
                        }
                    }
                    "--anatomy-hide" => config.hide = Some(value),
                    "--anatomy-pick" => config.pick = Some(value),
                    "--anatomy-search" => config.search = Some(value),
                    "--anatomy-expand" => config.expand = Some(value),
                    _ => {
                        let (reference, moving) = value.split_once(',').ok_or("Use reference,moving joint names")?;
                        config.joint = Some(super::panel::JointFocus { reference: reference.into(), moving: moving.into() });
                    }
                }
            }
            "--anatomy-static" | "--anatomy-skeleton" => {
                let key = args.remove(i);
                if i == args.len() {
                    return Err(format!("{key} needs a value"));
                }
                let value = args.remove(i);
                if key == "--anatomy-static" {
                    config.static_path = Some(crate::storage::workspace::resolve_path(&value));
                } else {
                    config.skeleton = Some(value);
                }
            }
            _ => i += 1,
        }
    }
    if let Some(choice) = scale { config.display.joint_scale = choice; }
    if config.display.emg_colors && config.display.stretch {
        return Err("근전도 색과 근육 길이 색 중 하나만 골라 주세요.".into());
    }
    if config.emg_map.is_some() && !config.display.emg_colors {
        return Err("--emg-map은 --emg-colors와 함께 써 주세요.".into());
    }
    if config.display.emg_colors && config.emg_map.is_none()
        && args.iter().any(|a| matches!(a.as_str(), "--headless" | "--capture" | "--screenshot")) {
        return Err("근전도 색을 쓰려면 --emg-map 파일을 지정해 주세요.".into());
    }
    if !on && (config.static_path.is_some() || config.skeleton.is_some()) {
        return Err("Use --anatomy with the anatomy options".into());
    }
    let names = [(&config.pick, "--anatomy-pick"), (&config.hide, "--anatomy-hide")];
    if names.iter().any(|(ids, _)| ids.is_some()) {
        let catalog = super::panel::Catalog::new(&tak_core::anatomy::Model::bundled()?);
        for (ids, option) in names {
            if let Some(id) = ids.as_ref().and_then(|ids| catalog.unknown(ids)) {
                return Err(format!("몸에 이런 이름이 없어요. {option} {id}"));
            }
        }
    }
    if on && install {
        let _ = CONFIG.set(config);
    }
    Ok(())
}

type Key = (usize, Option<tak_core::edit::Revision>);
type Calibration = tak_core::anatomy::take::Calibration;
#[derive(Clone)]
struct Person {
    skeleton: Option<String>,
    static_path: PathBuf,
    static_stamp: Option<TimedStamp>,
    /// A hand pick that names another person or day than the take.
    static_differs: bool,
    calibration: Arc<Calibration>,
    renderer: Arc<Renderer>,
    surface: Arc<OnceLock<gap::Surface>>,
}

#[derive(Clone)]
struct ReadyFrame {
    index: i64,
    frame: Frame,
    elapsed: f64,
    gaps: Arc<OnceLock<Arc<[gap::Line]>>>,
    head_beyond_neck_m: f64,
}

struct Ready {
    person: Person,
    store: Arc<Store>,
    /// Around the shown frame, only for poses that the store has no room for.
    frames: Arc<VecDeque<ReadyFrame>>,
}

impl Ready {
    fn get(&self, frame: i64) -> Option<&ReadyFrame> {
        self.store.get(frame).or_else(|| self.frames.iter().find(|entry| entry.index == frame))
    }
}

/// The most memory that kept poses take. A pose is about 20 KB, 0.1 s apart is 7 minutes in 80 MB.
const KEEP_BYTES: usize = 256 << 20;

/// Poses of the whole take, so a jump finds one at once. A slot is written once and read without
/// a lock. An edit starts a new store.
struct Store {
    first: i64,
    /// Frames in 0.1 s. Showing a pose this far from the markers is the limit.
    step: i64,
    slots: Box<[OnceLock<ReadyFrame>]>,
    limit: OnceLock<usize>,
    kept: AtomicUsize,
    /// How many of `coarse` are kept.
    coarse_kept: AtomicUsize,
    /// Leg points of every pose made, also of those without room.
    legs: super::bars::Track,
    rate: f64,
}

impl Store {
    fn new(first: i64, count: usize, rate: f64) -> Self {
        Self {
            first, step: reach(rate).max(1), slots: (0..count).map(|_| OnceLock::new()).collect(),
            limit: OnceLock::new(), kept: AtomicUsize::new(0), coarse_kept: AtomicUsize::new(0),
            legs: super::bars::Track::off(), rate,
        }
    }

    fn get(&self, frame: i64) -> Option<&ReadyFrame> {
        self.slots.get(usize::try_from(frame - self.first).ok()?)?.get()
    }

    /// One pose each 0.1 s, and the last one.
    fn coarse(&self, frame: i64) -> bool {
        let i = frame - self.first;
        i % self.step == 0 || i + 1 == self.slots.len() as i64
    }

    fn coarse_missing(&self) -> usize {
        let (count, step) = (self.slots.len(), self.step as usize);
        let all = count.div_ceil(step) + usize::from(count > 0 && (count - 1) % step != 0);
        all - self.coarse_kept.load(Ordering::Acquire)
    }

    fn limit(&self) -> usize {
        self.limit.get().copied().unwrap_or(usize::MAX)
    }

    /// False when there is no room. The others leave room for the coarse ones.
    fn keep(&self, entry: &ReadyFrame) -> bool {
        let kept = self.set(entry);
        // After the slot: points that another thread makes meanwhile find the pose there.
        self.legs.put(entry.index, &entry.frame.pose);
        kept
    }

    fn set(&self, entry: &ReadyFrame) -> bool {
        let limit = *self.limit.get_or_init(|| KEEP_BYTES / entry.bytes());
        let coarse = self.coarse(entry.index);
        if !self.room(limit, coarse) { return false; }
        if self.slots[(entry.index - self.first) as usize].set(entry.clone()).is_ok() {
            self.kept.fetch_add(1, Ordering::AcqRel);
            self.coarse_kept.fetch_add(usize::from(coarse), Ordering::AcqRel);
        }
        true
    }

    fn room(&self, limit: usize, coarse: bool) -> bool {
        self.kept.load(Ordering::Acquire) < if coarse { limit } else { limit.saturating_sub(self.coarse_missing()) }
    }

    /// Any pose can still be kept, not only a coarse one.
    fn has_room(&self) -> bool { self.room(self.limit(), false) }

    /// The next pose to make ahead: one each 0.2 s of the take, then each 0.1 s, then all. Nearest
    /// first. While playing in `ahead`, what comes goes before what has passed.
    fn next(&self, at: i64, ahead: Option<i64>, all: bool, claimed: impl Fn(i64) -> bool) -> Option<i64> {
        if self.kept.load(Ordering::Acquire) >= self.slots.len().min(self.limit()) { return None; }
        let (count, step) = (self.slots.len() as i64, self.step as usize);
        let nearest = |offsets: &mut dyn Iterator<Item = i64>| {
            offsets.map(|i| self.first + i).filter(|&i| self.get(i).is_none() && !claimed(i))
                .min_by_key(|&i| (ahead.is_some_and(|way| (i - at) * way < 0), i.abs_diff(at)))
        };
        if self.coarse_missing() > 0 {
            let next = nearest(&mut (0..count).step_by(2 * step).chain([count - 1]))
                .or_else(|| nearest(&mut (step as i64..count).step_by(2 * step)));
            if next.is_some() { return next; }
        }
        if all { nearest(&mut (0..count)) } else { None }
    }
}

impl ReadyFrame {
    /// The gap lines come later. They take about 5 KB.
    fn bytes(&self) -> usize {
        let f = &self.frame;
        size_of::<Self>() + 6 * 1024 + f.pose.matrices.len() * size_of::<[[f32; 4]; 3]>() + f.pose.visible.len()
            + size_of_val(&*f.paint) + size_of_val(&*f.direct_stretch)
    }
}

/// How the shown frame moves. It decides which poses are made first.
#[derive(Clone, Copy, PartialEq)]
enum Pace { Paused, Playing, Fast }

impl Pace {
    fn of(playing: bool, speed: f64) -> Self {
        // A lab computer makes about 170 poses a second. Playback at 2x and more skips frames.
        if !playing { Self::Paused } else if speed <= 1.5 { Self::Playing } else { Self::Fast }
    }
    fn load(from: &AtomicU8) -> Self {
        match from.load(Ordering::Relaxed) { 1 => Self::Playing, 2 => Self::Fast, _ => Self::Paused }
    }
}
struct Work {
    #[cfg(windows)]
    early: Arc<OnceLock<(std::sync::Weak<Renderer>, Frame)>>,
    // Once retired by the window, this worker can never serve another request.
    // The shared stop flag is also set by GapWorker during worker teardown.
    key: Option<Key>,
    cancel: Arc<AtomicBool>,
    request: Arc<AtomicI64>,
    reverse: Arc<AtomicBool>,
    pace: Arc<AtomicU8>,
    gaps_enabled: Arc<AtomicBool>,
    ready: Arc<Mutex<Option<Ready>>>,
    error: Arc<Mutex<Option<String>>>,
    thread: JoinHandle<()>,
}

struct GapWorker {
    thread: JoinHandle<()>,
    cancel: Arc<AtomicBool>,
}

impl Drop for GapWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.thread.thread().unpark();
    }
}

fn gap_worker(
    prepared: Arc<tak_core::anatomy::take::Prepared>,
    surface: Arc<OnceLock<gap::Surface>>,
    cancel: Arc<AtomicBool>,
    request: Arc<AtomicI64>,
    reverse: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    ready: Arc<Mutex<Option<Ready>>>,
    ctx: egui::Context,
) -> GapWorker {
    let stop = cancel.clone();
    let thread = thread::spawn(move || {
        // Poses and lines are drawn when ready. The window comes first.
        #[cfg(windows)]
        super::cpu::background_priority();
        let subject = &prepared.calibration.subject;
        let mut sampler = None;
        while !stop.load(Ordering::Acquire) {
            if !enabled.load(Ordering::Acquire) {
                thread::park_timeout(Duration::from_millis(5));
                continue;
            }
            let sampler = sampler.get_or_insert_with(|| {
                surface.get_or_init(|| gap::Surface::new(&subject.model, subject.lower_only))
                    .sampler(&subject.model)
            });
            let current = request.load(Ordering::Acquire);
            let backward = reverse.load(Ordering::Relaxed);
            let next = ready.lock().unwrap().as_ref().and_then(|ready| {
                let way = if backward { -1 } else { 1 };
                (0..CACHE_FRAMES as i64).chain((1..CACHE_FRAMES as i64).map(|i| -i))
                    .filter_map(|i| ready.get(current + i * way)).find(|entry| entry.gaps.get().is_none())
                    .map(|entry| (entry.index, entry.frame.pose.clone(), entry.gaps.clone()))
            });
            let Some((index, pose, output)) = next else {
                thread::park_timeout(Duration::from_millis(5));
                continue;
            };
            #[cfg(test)]
            let at = Instant::now();
            let sample = &prepared.frames[(index - prepared.first) as usize];
            let lines = sampler.lines(&pose, &sample.markers, subject.body_scale());
            #[cfg(test)]
            if let Some(trace) = GAP_TRACE.lock().unwrap().as_mut() {
                trace.push((index, ms_since(at)));
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
            let _ = output.set(lines.into());
            if request.load(Ordering::Acquire) == index {
                ctx.request_repaint();
            }
        }
    });
    GapWorker { thread, cancel }
}
struct PoseJob {
    prepared: Arc<tak_core::anatomy::take::Prepared>,
    renderer: Arc<Renderer>,
    cancel: Arc<AtomicBool>,
    request: Arc<AtomicI64>,
    reverse: Arc<AtomicBool>,
    pace: Arc<AtomicU8>,
    store: Arc<Store>,
    ready: Arc<Mutex<Option<Ready>>>,
    /// The frame each thread works on.
    claims: Mutex<Vec<(usize, i64)>>,
    gap: thread::Thread,
    ctx: egui::Context,
    /// Setup time and start, when a capture wants the solve reported.
    capture: Option<(f64, Instant)>,
}

/// Leaves half of the processors and one more to the window, the painter and the gap lines.
fn pose_threads(processors: usize) -> usize {
    (processors / 2).saturating_sub(1).clamp(1, 4)
}

/// How many frames from the shown one on go before poses for the whole take. After a rest playback
/// may start. It needs a lead. While the time bar moves, or at 2x and more, none do.
fn first_wanted(pace: Pace, still: Duration) -> usize {
    match pace {
        Pace::Playing => CACHE_FRAMES,
        Pace::Paused if still >= Duration::from_millis(100) => CACHE_FRAMES / 3,
        _ => 0,
    }
}

/// Frames in 0.1 s, the most that a shown pose may be away from the markers.
fn reach(rate: f64) -> i64 {
    if rate.is_finite() && rate > 0. { (rate / 10.) as i64 } else { 0 }
}

/// A pose that is not ready yet gives way to the nearest one within 0.1 s. The exact one follows.
fn pose_to_show(frame: i64, rate: f64, has: impl Fn(i64) -> bool) -> Option<i64> {
    (0..=reach(rate)).flat_map(|d| [frame - d, frame + d]).find(|&i| has(i))
}

fn solve_poses(job: &PoseJob, worker: usize) {
    let PoseJob { prepared, store, ready: out, .. } = job;
    let count = prepared.frames.len() as i64;
    let cancelled = || job.cancel.load(Ordering::Acquire);
    let mut reported = None;
    let mut still = (i64::MIN, Instant::now());
    #[cfg(test)]
    let trace = POSE_TRACE.lock().unwrap().is_some();
    #[cfg(not(test))]
    let trace = false;
    let mut waited = Duration::ZERO;
    while !cancelled() {
        let current = job.request.load(Ordering::Acquire).clamp(prepared.first, prepared.first + count - 1);
        // Keep the current frame, then work in the current playback direction.
        // No unbounded queue, no dependency on a frame having been visited before.
        let direction = if job.reverse.load(Ordering::Relaxed) { -1 } else { 1 };
        let desired: Vec<_> = std::iter::once(current)
            .chain((1..CACHE_FRAMES as i64).map(|i| current + i * direction))
            .chain((1..CACHE_FRAMES as i64).map(|i| current - i * direction))
            .filter(|i| *i >= prepared.first && *i < prepared.first + count)
            .take(CACHE_FRAMES)
            .collect();
        let pace = Pace::load(&job.pace);
        if still.0 != current { still = (current, Instant::now()); }
        let next = {
            let guard = out.lock().unwrap();
            let ready = guard.as_ref().unwrap();
            if let Some((setup_ms, start)) = job.capture.filter(|_| worker == 0 && reported != Some(current)) {
                if let Some(entry) = ready.get(current) {
                    // Copy the completed handles before formatting or printing on the worker.
                    let subject = &ready.person.calibration.subject;
                    let notes: Vec<_> = super::notes::Notes { head_beyond_neck_m: entry.head_beyond_neck_m,
                        low_pelvis: subject.low_pelvis, wrong_order: &subject.wrong_order }.labels().collect();
                    let (model, lower_only) = (subject.model.clone(), subject.lower_only);
                    let pose = entry.frame.pose.clone();
                    let ms = entry.elapsed;
                    drop(guard);
                    eprintln!(
                        "anatomy pose {}",
                        serde_json::json!({"frame":current,"setup_ms":setup_ms,"ready_ms":ms_since(start),"compute_ms":ms,"lower_only":lower_only,"notes":notes,"joint_positions":model.joints.iter().map(|j|j.position).collect::<Vec<_>>(),"pose":pose})
                    );
                    reported = Some(current);
                    continue;
                }
            }
            let window = ready.frames.clone();
            drop(guard);
            let entry = |i: i64| store.get(i).or_else(|| window.iter().find(|entry| entry.index == i));
            // Joint Bars was switched on. All of it takes less time than a pose or two.
            if store.legs.make(&prepared.calibration.subject.model, prepared.first, prepared.frames.len(), store.rate,
                |i| entry(i).map(|entry| &*entry.frame.pose)) {
                job.ctx.request_repaint();
                continue;
            }
            let cached = |i: i64| entry(i).is_some();
            let mut claims = job.claims.lock().unwrap();
            claims.retain(|(owner, _)| *owner != worker);
            let claimed = |i: i64| claims.iter().any(|(_, frame)| *frame == i);
            let taken = |i: i64| cached(i) || claimed(i);
            let free = |frames: &[i64]| frames.iter().copied().find(|&i| !taken(i));
            // Playing at 1x needs every frame. A jump or a faster way needs one near any frame.
            let ahead = (pace != Pace::Paused).then_some(direction);
            let far = |all| store.next(current, ahead, all, claimed);
            let near = first_wanted(pace, still.1.elapsed()).min(desired.len());
            // The shown frame goes first.
            let next = free(&[current]).or_else(|| free(&desired[..near]))
                .or_else(|| store.legs.next(false, claimed))
                // During playback the gap lines need a processor of their own.
                .or_else(|| if worker == 0 || pace != Pace::Playing { far(false) } else { None })
                // Joint bars on screen follow the second before and after. While playing a take that
                // is too long to keep, such a pose would only be made twice.
                .or_else(|| if pace == Pace::Paused || store.has_room() { store.legs.next(true, claimed) } else { None })
                .or_else(|| free(&desired))
                // One thread makes the rest. It leaves the computer to other programs.
                .or_else(|| far(worker == 0));
            claims.extend(next.map(|i| (worker, i)));
            next
        };
        if let Some(next) = next {
            let at = Instant::now();
            let (mut fit, mut finish) = (None, None);
            let (frame, fitted) = complete_profiled(prepared, next, &job.renderer.catalog, || {
                fit = trace.then(Instant::now);
            }, || {
                finish = trace.then(Instant::now);
            });
            let packed = trace.then(Instant::now);
            let head_beyond_neck_m = fitted.head_beyond_neck_m;
            let elapsed = ms_since(at);
            if cancelled() {
                break;
            }
            let entry = ReadyFrame { index: next, frame, elapsed, gaps: Arc::default(), head_beyond_neck_m };
            // A pose only for the bars leaves the window as it is.
            if !store.keep(&entry) && desired.contains(&next) {
                let mut guard = out.lock().unwrap();
                let cache = Arc::make_mut(&mut guard.as_mut().unwrap().frames);
                if !cache.iter().any(|entry| entry.index == next) {
                    if cache.len() >= CACHE_FRAMES {
                        let i = cache.iter().position(|entry| !desired.contains(&entry.index)).unwrap_or(0);
                        cache.remove(i);
                    }
                    cache.push_back(entry);
                }
            }
            job.gap.unpark();
            if let (Some(_fit), Some(_finish), Some(_packed)) = (fit, finish, packed) {
                #[cfg(test)]
                if let Some(rows) = POSE_TRACE.lock().unwrap().as_mut() {
                    let ms = |d: Duration| d.as_secs_f64() * 1000.;
                    rows.push([next as f64, ms(_fit - at), ms(_finish - _fit), ms(_packed - _finish),
                        0., ms(_packed.elapsed()), ms(waited)]);
                }
                waited = Duration::ZERO;
            }
            if job.request.load(Ordering::Acquire) == next {
                job.ctx.request_repaint();
            }
        } else {
            let parked = trace.then(Instant::now);
            // The window wakes the first thread only. The others look again soon.
            thread::park_timeout(Duration::from_millis(if worker == 0 { 20 } else { 5 }));
            if let Some(parked) = parked {
                waited += parked.elapsed();
            }
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.thread.thread().unpark();
    }
}

#[derive(Default)]
pub struct Driver {
    work: Option<Work>,
    pub error: Option<String>,
    published: Option<(Key, i64)>,
    saved: HashMap<usize, Person>,
    failed: Option<Key>,
    gaps: Option<Arc<[gap::Line]>>,
    frames: Arc<VecDeque<ReadyFrame>>,
    store: Option<Arc<Store>>,
}
fn key(view: &View) -> Key {
    (
        view.file_id,
        view.data.as_ref().and_then(|d| d.edit_revision),
    )
}
impl View {
    pub(crate) fn chosen_skeleton(&self) -> Option<&str> {
        self.skeleton_choice.as_ref().filter(|(id, _)| *id == self.file_id)
            .map(|(_, name)| name.as_str()).or_else(|| CONFIG.get()?.skeleton.as_deref())
    }
}

impl Driver {
    /// Observe the real Work destructor without loading a model or a recording.
    #[cfg(test)]
    pub(crate) fn parked_job() -> (Self, std::sync::mpsc::Receiver<()>) {
        Self::parked_until(|| {})
    }

    #[cfg(test)]
    fn parked_until(on_stop: impl FnOnce() + Send + 'static) -> (Self, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let thread = thread::spawn(move || {
            while !stop.load(Ordering::Acquire) { thread::park(); }
            let _ = tx.send(());
            on_stop();
        });
        let work = Work {
            #[cfg(windows)]
            early: Arc::default(),
            key: Some((1, None)), cancel, thread, request: Default::default(), reverse: Default::default(),
            pace: Default::default(), gaps_enabled: Default::default(),
            ready: Default::default(), error: Default::default(),
        };
        (Self { work: Some(work), ..Default::default() }, rx)
    }

    pub fn draw_gaps(
        &self, view: &View, frame: i64, camera: &crate::model::camera::View, painter: &egui::Painter,
    ) {
        if self.published != Some((key(view), frame)) {
            return;
        }
        let (Some(data), Some(gaps)) = (view.data.as_ref(), self.gaps.as_ref()) else { return };
        let point = |p: [f64; 3]| tak_core::geom::Vec3::from_arr(p.map(|x| x as f32));
        for line in gaps.iter() {
            let observed = point(line.marker);
            if !camera.project(observed).is_some_and(|(p, _)| painter.clip_rect().contains(p)) {
                continue;
            }
            let shown = data.markers.iter().any(|marker| {
                marker.name == line.name && marker.position(frame)
                    .is_some_and(|p| (p - observed).length() < 0.001)
            });
            if !shown {
                continue;
            }
            let spans = [
                (point(line.surface), point(line.usual_end), egui::Color32::from_gray(157)),
                (point(line.usual_end), observed, egui::Color32::from_rgb(234, 163, 56)),
            ];
            for (a, b, color) in spans {
                if let Some((a, b)) = camera.project_segment(a, b) {
                    painter.line_segment([a, b], egui::Stroke::new(0.8_f32, color));
                }
            }
        }
    }

    /// A finished pose of the shown frame with these gap lines.
    #[cfg(test)]
    pub(crate) fn with_lines(view: &View, lines: Vec<gap::Line>) -> Self {
        Self { published: Some((key(view), view.pb.frame)), gaps: Some(lines.into()), ..Default::default() }
    }

    pub fn retain_takes(&mut self, open: &[usize]) {
        for (_, old) in self.saved.extract_if(|id, _| !open.contains(id)) {
            crate::platform::work_queue::drop_later(Some(old));
        }
    }

    /// Poses for every 0.1 s are there (or all that fit), and how many are kept.
    pub(crate) fn kept(&self) -> (bool, usize) {
        self.store.as_ref().map_or((false, 0), |s| {
            let kept = s.kept.load(Ordering::Acquire);
            (s.coarse_missing() == 0 || kept >= s.limit(), kept)
        })
    }

    fn entry(&self, frame: i64) -> Option<&ReadyFrame> {
        self.store.as_ref().and_then(|s| s.get(frame))
            .or_else(|| self.frames.iter().find(|entry| entry.index == frame))
    }

    pub fn ready(&self, view: &View) -> bool {
        self.failed == Some(key(view)) || self.published == Some((key(view), view.pb.frame))
    }
    /// The static file of `view` and whether a hand pick differs, once the worker has it.
    pub fn static_info(&self, view: &View) -> Option<(&Path, bool)> {
        let person = self.saved.get(&view.file_id)?;
        Some((person.static_path.as_path(), person.static_differs))
    }
    /// Take the lines away as if they were still being worked out, or bring them back.
    #[cfg(test)]
    pub(crate) fn swap_lines(&mut self, lines: &mut Option<Arc<[gap::Line]>>) {
        std::mem::swap(&mut self.gaps, lines);
    }
    pub fn gaps_ready(&self, view: &View) -> bool {
        self.failed == Some(key(view))
            || (self.published == Some((key(view), view.pb.frame)) && self.gaps.is_some())
    }
    pub(crate) fn notes_for(&self, view: &View) -> Option<super::notes::Notes<'_>> {
        let file = key(view);
        if self.published != Some((file, view.pb.frame)) {
            return None;
        }
        let subject = &self.saved.get(&file.0)?.calibration.subject;
        let pose = self.entry(view.pb.frame)?;
        Some(super::notes::Notes {
            head_beyond_neck_m: pose.head_beyond_neck_m,
            low_pelvis: subject.low_pelvis,
            wrong_order: &subject.wrong_order,
        })
    }
    pub fn cancel(&mut self) {
        if let Some(w) = &mut self.work {
            if w.key.take().is_none() { return; }
            w.cancel.store(true, Ordering::Release);
            w.thread.thread().unpark();
        }
    }
    #[cfg(windows)]
    pub(crate) fn prime_device(&self, view: &View, ctx: &egui::Context, start: Instant) {
        if super::probe::DIRECT.load(Ordering::Relaxed) { return; }
        let Some(w) = self.work.as_ref().filter(|w| w.key == Some(key(view)) && !w.cancel.load(Ordering::Acquire)) else { return };
        let Some((weak, frame)) = w.early.get() else { return };
        let Some(renderer) = weak.upgrade() else { return };
        if renderer.gpu.try_lock().is_ok_and(|g| g.is_none()) {
            let rect = view.scene_rect;
            super::gpu::Trial::measure(&renderer, ctx, frame, view.cam.view(rect), rect, start);
            if w.ready.try_lock().is_ok_and(|r| r.is_none()) {
                ctx.request_repaint_after(Duration::from_millis(3));
            }
        }
    }

    pub fn update(&mut self, view: &mut View, ctx: &egui::Context, static_lookup: StaticLookup, show_gaps: bool) {
        let key = key(view);
        let frame = view.pb.frame;
        if view.edit_refresh.is_some() {
            return;
        }
        if self.failed.is_some_and(|old| old != key) {
            self.failed = None;
            self.error = None;
        }
        if view
            .anatomy
            .as_ref()
            .is_some_and(|a| a.file_id != view.file_id)
        {
            crate::platform::work_queue::drop_later(view.anatomy.take());
        }
        if self.work.as_ref().and_then(|w| w.key).is_some_and(|old| old != key) {
            self.cancel();
            self.error = None;
            self.published = None;
            crate::platform::work_queue::drop_later(Some((std::mem::take(&mut self.frames), self.store.take())));
            crate::platform::work_queue::drop_later(view.anatomy.take());
        }
        if let Some(w) = self.work.as_ref().filter(|w| w.key.is_none()) {
            if !w.thread.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(5));
                return;
            }
            crate::platform::work_queue::drop_later(self.work.take());
        }
        if let Some(w) = &self.work {
            w.request.store(frame, Ordering::Release);
            w.reverse.store(view.pb.reverse(), Ordering::Relaxed);
            w.pace.store(Pace::of(view.pb.playing, view.pb.speed) as u8, Ordering::Relaxed);
            w.gaps_enabled.store(show_gaps, Ordering::Relaxed);
            w.thread.thread().unpark();
            if let Ok(mut error) = w.error.try_lock() {
                if let Some(reason) = error.take() {
                    eprintln!("{reason}");
                    self.error = Some(reason);
                    self.failed = Some(key);
                    crate::platform::work_queue::drop_later(view.anatomy.take());
                }
            }
            if let Ok(guard) = w.ready.try_lock() {
                if let Some(ready) = guard.as_ref() {
                    if self.saved.get(&key.0).is_none_or(|person| {
                        !Arc::ptr_eq(&person.calibration, &ready.person.calibration)
                    }) {
                        crate::platform::work_queue::drop_later(self.saved.insert(key.0, ready.person.clone()));
                    }
                    if self.store.is_none() { self.store = Some(ready.store.clone()); }
                    if !Arc::ptr_eq(&self.frames, &ready.frames) {
                        crate::platform::work_queue::drop_later(Some(std::mem::replace(&mut self.frames, ready.frames.clone())));
                    }
                }
            }
            let show = pose_to_show(frame, view.pb.rate, |i| self.entry(i).is_some());
            if let Some(pose) = show.and_then(|i| self.entry(i)).cloned() {
                self.gaps = pose.gaps.get().cloned();
                if self.failed != Some(key) && (self.published != Some((key, pose.index)) || view.anatomy.is_none()) {
                    self.published = Some((key, pose.index));
                    let legs = self.store.as_ref().map(|s| s.legs.clone()).unwrap_or_default();
                    let scene = SceneFrame {
                        file_id: key.0,
                        frame_index: pose.index,
                        renderer: self.saved[&key.0].renderer.clone(),
                        frame: pose.frame.clone(),
                        original: pose.frame.clone(),
                        activity: Default::default(),
                        legs,
                        decoration: None,
                        pick_name: None,
                    };
                    crate::platform::work_queue::drop_later(view.anatomy.replace(scene));
                    self.error = None;
                }
            }
            if !self.ready(view) && w.thread.is_finished() {
                self.error = Some("해부 모델의 자세를 구할 수 없어요.".into());
                self.failed = Some(key);
            }
            return;
        }
        let Some(data) = view.data.as_ref().filter(|d| !d.is_preview()).cloned() else {
            return;
        };
        if view.remote.is_some() {
            self.error = Some("이 파일의 정적 촬영을 읽을 수 없어요.".into());
            self.failed = Some(key);
            return;
        }
        // No anatomy allocations or file access are made until this method is called.
        let cancel = Arc::new(AtomicBool::new(false));
        let request = Arc::new(AtomicI64::new(frame));
        let reverse = Arc::new(AtomicBool::new(view.pb.reverse()));
        let pace = Arc::new(AtomicU8::new(Pace::of(view.pb.playing, view.pb.speed) as u8));
        let how = pace.clone();
        let gaps_enabled = Arc::new(AtomicBool::new(show_gaps));
        let gap_display = gaps_enabled.clone();
        let ready = Arc::new(Mutex::new(None));
        let error = Arc::new(Mutex::new(None));
        let (c, r, d, out, failure) = (
            cancel.clone(),
            request.clone(),
            reverse.clone(),
            ready.clone(),
            error.clone(),
        );
        let ctx = ctx.clone();
        let config = CONFIG.get();
        let skeleton = view.chosen_skeleton().map(str::to_owned);
        let known: Vec<_> = self.saved.values().cloned().collect();
        let manual = static_lookup.is_manual();
        #[cfg(windows)]
        let early = Arc::new(OnceLock::new());
        #[cfg(windows)]
        let signal = early.clone();
        let worker = thread::spawn(move || {
            // Poses and lines are drawn when ready. The window comes first.
            #[cfg(windows)]
            super::cpu::background_priority();
            let start = Instant::now();
            let cancelled = || c.load(Ordering::Acquire);
            let static_path = match static_lookup.resolve(&data.take) {
                Ok(path) => path,
                Err(e) => {
                    *failure.lock().unwrap() = Some(e.to_string());
                    ctx.request_repaint();
                    return;
                }
            };
            let static_path = static_path.canonicalize().unwrap_or(static_path);
            let static_stamp = TimedStamp::at(&static_path);
            let static_differs = manual && manual_difference(&data.take, &static_path).is_some();
            let reuse = known.iter().find(|person| {
                static_stamp.is_some() && person.static_stamp == static_stamp
                    && person.static_path == static_path && person.skeleton == skeleton
            });
            let prepared = tak_core::anatomy::take::prepare_chosen(
                &data.take,
                &static_path,
                manual,
                skeleton.as_deref(),
                reuse.map(|person| person.calibration.clone()),
                cancelled,
            );
            let rate = data.take.frame_rate;
            drop(data);
            if cancelled() {
                return;
            }
            let prepared = match prepared {
                Ok(p) => Arc::new(p),
                Err(e) => {
                    *failure.lock().unwrap() = Some(e);
                    ctx.request_repaint();
                    return;
                }
            };
            let store = Arc::new(Store::new(prepared.first, prepared.frames.len(), rate));
            let renderer = reuse.map(|person| person.renderer.clone()).unwrap_or_else(|| {
                Renderer::prepare(prepared.calibration.subject.model.clone(), None, |_renderer| {
                    #[cfg(windows)]
                    if super::gpu::device_available() && !config.is_some_and(|c| c.capture) && !cancelled() {
                        let index = r.load(Ordering::Acquire);
                        if !(prepared.first..prepared.first + prepared.frames.len() as i64).contains(&index) { return; }
                        let at = Instant::now();
                        let (frame, fitted) = complete_profiled(&prepared, index, &_renderer.catalog, || {}, || {});
                        store.keep(&ReadyFrame { index, frame: frame.clone(), elapsed: ms_since(at),
                            gaps: Arc::default(), head_beyond_neck_m: fitted.head_beyond_neck_m });
                        let _ = signal.set((Arc::downgrade(_renderer), frame));
                        ctx.request_repaint();
                    }
                })
            });
            let surface = reuse.map(|person| person.surface.clone()).unwrap_or_default();
            drop(known);
            let setup_ms = ms_since(start);
            let capture = config.is_some_and(|c| c.capture);
            *out.lock().unwrap() = Some(Ready {
                store: store.clone(),
                person: Person {
                    skeleton,
                    static_path,
                    static_stamp,
                    static_differs,
                    calibration: prepared.calibration.clone(),
                    renderer: renderer.clone(),
                    surface: surface.clone(),
                },
                frames: Arc::default(),
            });
            // The requested pose can already be cached, so the pose workers
            // may never finish another copy that would wake the window.
            if store.get(r.load(Ordering::Acquire)).is_some() { ctx.request_repaint(); }
            let count = prepared.frames.len() as i64;
            if count == 0 {
                return;
            }
            let gap = gap_worker(prepared.clone(), surface, c.clone(), r.clone(), d.clone(),
                gap_display, out.clone(), ctx.clone());
            let job = PoseJob {
                prepared, renderer, cancel: c, request: r, reverse: d, pace: how, store, ready: out, claims: Mutex::default(),
                gap: gap.thread.thread().clone(), ctx, capture: capture.then_some((setup_ms, start)),
            };
            // One thread solves about 60 poses a second on a lab computer, playback shows 100.
            let threads = pose_threads(thread::available_parallelism().map_or(1, |n| n.get()));
            thread::scope(|scope| {
                for worker in 1..threads {
                    let job = &job;
                    scope.spawn(move || {
                        #[cfg(windows)]
                        super::cpu::background_priority();
                        solve_poses(job, worker);
                    });
                }
                solve_poses(&job, 0);
            });
        });
        self.error = None;
        self.work = Some(Work {
            #[cfg(windows)]
            early,
            key: Some(key),
            cancel,
            request,
            reverse,
            pace,
            gaps_enabled,
            ready,
            error,
            thread: worker,
        });
    }
}

/// Fade into the blue palette over the first half percentage point above +4.5%.
/// The solve's full intensity spans 15.5 percentage points. Results depend only
/// on this frame, including after a seek or reverse playback.
pub(super) fn stretch_onset(amount: f32) -> f32 {
    let t = (amount * 31.).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn stretch_color(neutral: [f32; 3], amount: f32) -> [f32; 3] {
    let light = [125., 180., 250.];
    let full = [44., 114., 194.];
    let blend = stretch_onset(amount);
    std::array::from_fn(|c| {
        let color = (light[c] + (full[c] - light[c]) * amount) / 255.;
        neutral[c] * (1. - blend) + color * blend
    })
}

pub(super) fn complete(p: &tak_core::anatomy::take::Prepared, frame: i64, catalog: &super::panel::Catalog) -> Frame {
    complete_profiled(p, frame, catalog, || {}, || {}).0
}

fn complete_profiled(
    p: &tak_core::anatomy::take::Prepared,
    frame: i64,
    catalog: &super::panel::Catalog,
    fit_done: impl FnOnce(),
    finish_done: impl FnOnce(),
) -> (Frame, Fitted) {
    let subject = &p.calibration.subject;
    let index = (frame - p.first) as usize;
    let f = subject.pose_profiled(&p.frames[index], fit_done);
    finish_done();
    let mut frame = Frame::new(&subject.model, Arc::new(f.pose.clone()));
    frame.lower_only = subject.lower_only;
    frame.direct_stretch = f.stretch.clone().into();
    solid_stretch(&mut frame, &subject.model, catalog);
    (frame, f)
}

pub(super) fn solid_stretch(frame: &mut Frame, model: &tak_core::anatomy::Model, catalog: &super::panel::Catalog) {
    let mut stretch = frame.direct_stretch.to_vec();
    for (i, s) in model.structures.iter().enumerate().take(stretch.len()) {
        if stretch[i] > 0. && frame.paint[i].visible {
            for over in &s.surface {
                if let Some(k) = catalog.index(over) {
                    stretch[k] = stretch[k].max(stretch[i]);
                }
            }
        }
    }
    for (paint, amount) in Arc::make_mut(&mut frame.paint).iter_mut().zip(stretch) {
        if amount > 0. && paint.visible {
            let base = paint.rgba[..3].try_into().unwrap();
            paint.rgba[..3].copy_from_slice(&stretch_color(base, amount));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tak_core::{edit::EditDocument, tak::Take, view_data::ViewData};

    #[test]
    fn returning_twice_during_playback_retires_the_cancelled_pose_worker() {
        let ctx = egui::Context::default();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (mut driver, stopping) = Driver::parked_until(move || { let _ = wait.recv(); });
        let mut first = View::default();
        first.file_id = 1;
        first.data = Some(Arc::new(crate::model::views::sample_data("motion.takm", &["M"])));
        first.pb.playing = true;
        let mut second = View::default();
        second.file_id = 2;
        second.data = Some(Arc::new(crate::model::views::sample_data("other.takm", &["N"])));
        let update = |driver: &mut Driver, view: &mut View| {
            driver.update(view, &ctx, StaticLookup::new(None, false), false);
        };
        let id = |driver: &Driver| driver.work.as_ref().unwrap().thread.thread().id();
        let old = id(&driver);
        for frame in [1, 2] {
            update(&mut driver, &mut second);
            if frame == 1 { stopping.recv_timeout(Duration::from_secs(5)).unwrap(); }
            first.pb.frame = frame;
            update(&mut driver, &mut first);
            assert_eq!(id(&driver), old, "do not overlap workers");
            assert_eq!(driver.work.as_ref().unwrap().request.load(Ordering::Acquire), 0);
        }
        release.send(()).unwrap();
        let finished = |driver: &Driver| {
            let start = Instant::now();
            while !driver.work.as_ref().unwrap().thread.is_finished() {
                assert!(start.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(1));
            }
        };
        finished(&driver);
        update(&mut driver, &mut first);
        assert_eq!(driver.error, None, "a cancelled worker cannot report a missing pose");
        let replacement = id(&driver);
        assert_ne!(replacement, old);
        let job = driver.work.as_ref().unwrap();
        assert_eq!(job.request.load(Ordering::Acquire), 2);
        assert!(Pace::load(&job.pace) == Pace::Playing);
        // The synthetic view has no static. This real error must not start a retry loop.
        finished(&driver);
        // A worker can also signal its own teardown without the window cancelling it.
        job.cancel.store(true, Ordering::Release);
        for _ in 0..10 {
            update(&mut driver, &mut first);
            assert_eq!(id(&driver), replacement);
            assert!(driver.error.is_some());
        }
    }

    #[test]
    fn pose_threads_leave_processors_for_the_window() {
        assert_eq!([1, 2, 4, 8, 16, 64].map(pose_threads), [1, 1, 1, 3, 4, 4]);
    }

    #[test]
    fn a_rest_makes_a_lead_for_playback_and_a_moving_time_bar_does_not() {
        let ms = Duration::from_millis;
        assert_eq!(first_wanted(Pace::of(true, 1.), ms(0)), 96);
        assert_eq!(first_wanted(Pace::of(false, 1.), ms(150)), 32);
        assert_eq!(first_wanted(Pace::of(false, 8.), ms(20)), 0);
        assert_eq!(first_wanted(Pace::of(true, 8.), ms(500)), 0);
        for pace in [Pace::Paused, Pace::Playing, Pace::Fast] {
            assert!(Pace::load(&AtomicU8::new(pace as u8)) == pace);
        }
    }

    #[test]
    fn a_missing_pose_gives_way_to_the_nearest_within_a_tenth_of_a_second() {
        let show = |ready: &[i64], frame| pose_to_show(frame, 100., |i| ready.contains(&i));
        assert_eq!(show(&[8, 9, 10], 10), Some(10));
        assert_eq!(show(&[5, 8, 14], 10), Some(8));
        assert_eq!(show(&[10, 30], 21), Some(30));
        assert_eq!(show(&[10, 32], 21), None, "more than 0.1 s away");
        assert_eq!(show(&[], 10), None);
        assert_eq!(pose_to_show(3, 0., |i| i == 4), None);
        assert_eq!(pose_to_show(3, f64::NAN, |i| i == 3), Some(3));
    }

    fn entry(index: i64) -> ReadyFrame {
        let frame = Frame {
            pose: Arc::new(tak_core::anatomy::Pose { matrices: Vec::new(), visible: Vec::new() }),
            paint: Arc::from([]), mode: super::super::Mode::Solid, layer_visible: [true; 4], lower_only: false,
            direct_stretch: Arc::from([]),
        };
        ReadyFrame { index, frame, elapsed: 0., gaps: Arc::default(), head_beyond_neck_m: 0. }
    }

    #[test]
    fn a_jump_finds_a_pose_long_before_all_are_made() {
        let (first, count) = (7, 4767);
        let store = Store::new(first, count, 100.);
        let mut made = 0;
        let covered = |store: &Store| (first..first + count as i64)
            .all(|i| pose_to_show(i, 100., |i| store.get(i).is_some()).is_some());
        // One each 0.2 s from the shown frame outward already covers the take.
        while let Some(next) = store.next(2000, None, false, |_| false) {
            if made == 0 { assert!((next - 2000).abs() <= 10); }
            assert!(store.keep(&entry(next)));
            made += 1;
            if made == count.div_ceil(20) + 1 { assert!(covered(&store)); }
        }
        assert_eq!((made, store.coarse_missing()), (count.div_ceil(10) + 1, 0));
        // Then the rest, nearest first, until every frame is there.
        assert_eq!(store.next(2000, None, true, |_| false), Some(2000));
        assert_eq!(store.next(2000, Some(1), true, |i| i == 2000), Some(2001));
        while let Some(next) = store.next(2000, None, true, |_| false) { assert!(store.keep(&entry(next))); }
        assert_eq!(store.kept.load(Ordering::Acquire), count);
        assert!((first..first + count as i64).all(|i| store.get(i).unwrap().index == i));
        assert!(store.get(first - 1).is_none() && store.get(first + count as i64).is_none());
    }

    #[test]
    fn a_long_take_keeps_room_for_the_poses_that_jumps_need() {
        let store = Store::new(0, 1000, 100.);
        store.limit.set(150).unwrap();
        // Playback asks for every frame. It may not use the room of the 101 coarse ones.
        let kept = (0..1000).filter(|i| i % 10 != 0 && *i != 999).filter(|&i| store.keep(&entry(i))).count();
        assert_eq!(kept, 49);
        assert!(!store.has_room() && Store::new(0, 1000, 100.).has_room());
        while let Some(next) = store.next(0, None, true, |_| false) { assert!(store.keep(&entry(next))); }
        assert_eq!((store.coarse_missing(), store.kept.load(Ordering::Acquire)), (0, 150));
        // Short takes and slow cameras.
        for (count, rate) in [(1, 100.), (2, 100.), (10, 100.), (11, 100.), (12, 100.), (9, 5.)] {
            let store = Store::new(3, count, rate);
            while let Some(next) = store.next(3, None, false, |_| false) { assert!(store.keep(&entry(next))); }
            assert_eq!(store.coarse_missing(), 0, "{count} frames at {rate} Hz");
            assert!((3..3 + count as i64).all(|i| pose_to_show(i, rate, |i| store.get(i).is_some()).is_some()));
        }
        assert!(Store::new(0, 0, 100.).next(0, None, true, |_| false).is_none());
    }

    #[test]
    fn anatomy_stretch_color_has_continuous_onset() {
        let neutral = [150. / 255., 152. / 255., 158. / 255.];
        assert_eq!(stretch_color(neutral, 0.), neutral);
        let just_above = stretch_color(neutral, 1e-5);
        assert!(just_above.iter().zip(neutral).all(|(a, b)| (*a - b).abs() < 0.0001));
        let half = stretch_color(neutral, 0.5);
        for (actual, expected) in half.iter().zip([84.5 / 255., 147. / 255., 222. / 255.]) {
            assert!((*actual - expected).abs() < 1e-6);
        }
        assert_eq!(stretch_color(neutral, 1.), [44. / 255., 114. / 255., 194. / 255.]);
    }

    #[test]
    fn readiness_is_bound_to_file_frame_and_edited_snapshot() {
        let take = Take {
            path: "synthetic.takm".into(),
            file_size: 0,
            metadata: vec![],
            frame_rate: 100.,
            start_frame: 0,
            end_frame: 10,
            trajectories: vec![],
            assets: vec![],
            label_groups: vec![],
            label_groups_unread: false,
            plates: vec![],
            analog: vec![],
            device_sampling: vec![],
            device_names: vec![],
            warnings: vec![],
        };
        let mut data = ViewData::build(take);
        let a = EditDocument::unloaded("synthetic.takm".into()).revision();
        let b = EditDocument::unloaded("synthetic.takm".into()).revision();
        data.edit_revision = Some(a);
        let mut view = View::default();
        view.file_id = 1;
        view.pb.frame = 5;
        view.data = Some(Arc::new(data));
        let driver = Driver {
            published: Some((key(&view), 5)),
            ..Default::default()
        };
        assert!(driver.ready(&view));
        view.pb.frame = 6;
        assert!(!driver.ready(&view));
        view.pb.frame = 5;
        Arc::make_mut(view.data.as_mut().unwrap()).edit_revision = Some(b);
        assert!(!driver.ready(&view));
        Arc::make_mut(view.data.as_mut().unwrap()).edit_revision = Some(a);
        assert!(driver.ready(&view));
        view.file_id = 2;
        assert!(!driver.ready(&view));
        assert!(!crate::ui::scene::SceneOptions::default().anatomy);
    }
}
