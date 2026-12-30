//! Joint angles for the GRAPH cells: finds the static, keeps its calibration, follows the legs.
//! An edit repeats only the last part.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use eframe::egui;
use tak_core::{
    biomech::{
        display_angles::{self, Calibration, MissingMarkers, Unavailable},
        static_find::{session_key, validate_capture_days, StaticLookup, StaticUnavailable},
    },
    edit::Revision,
    file_stamp::{self, FileStamp},
    tak::{fast_read, Take, Uid},
    view_data::ViewData,
};

use crate::{
    body_curves::{Curves, Joints, Source},
    body_worker::{BodyWorker, SLOTS},
};

type SpeedFrame = (u64, [f32; 8], [[f32; 3]; 2]);

const KEPT_STATICS: usize = 4;
/// Settings keeps at most this many remembered picks.
pub(crate) const MAX_STATIC_PICKS: usize = 500;
/// `--static`: the static of every take that has no pick of its own.
static COMMAND: OnceLock<Arc<PathBuf>> = OnceLock::new();

pub fn take_command(args: &mut Vec<String>) -> Result<(), &'static str> {
    if let Some(path) = static_argument(args)? {
        let _ = COMMAND.set(path.into());
    }
    Ok(())
}

/// Takes `--static FILE` out of the arguments.
fn static_argument(args: &mut Vec<String>) -> Result<Option<PathBuf>, &'static str> {
    let Some(at) = args.iter().position(|arg| arg == "--static") else { return Ok(None) };
    if !args.iter().any(|arg| arg == "--screenshot" || arg.starts_with("--bench")) {
        return Err("--static은 화면을 찍거나 속도를 잴 때 써 주세요.");
    }
    let path = args.get(at + 1).map(|arg| crate::storage::workspace::resolve_path(arg))
        .filter(|path| tak_core::tak::is_take_path(path) || tak_core::takm::is_takm_path(path))
        .ok_or("--static 뒤에 .tak 또는 .takm 파일을 써 주세요.")?;
    args.drain(at..at + 2);
    if args.iter().any(|arg| arg == "--static") {
        return Err("--static을 한 번만 써 주세요.");
    }
    Ok(Some(path))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    NoStatic,
    /// The file name does not tell the person and day, so none can be looked for.
    UnnamedTake,
    /// Its folder is on another computer.
    RemoteTake,
    StaticUnreadable,
    CaptureDayMismatch(String),
    Angles(Unavailable),
    Stopped,
}

impl Reason {
    pub fn text(&self) -> &str {
        match self {
            Self::NoStatic => "같은 날 static 파일이 없어 각도를 계산할 수 없어요.",
            Self::UnnamedTake => "파일 이름에 날짜와 사람이 없어 static 파일을 찾지 못했어요.",
            Self::RemoteTake => "원격 파일은 static 파일을 직접 골라야 각도를 계산할 수 있어요.",
            Self::StaticUnreadable => "static 파일을 읽지 못했어요.",
            Self::CaptureDayMismatch(text) => text,
            Self::Angles(Unavailable::NoSkeleton) => "쓸 수 있는 뼈대가 없어요",
            Self::Angles(Unavailable::MultipleSkeletons) => "뼈대가 여러 개예요. Labeling에서 하나를 골라 주세요",
            Self::Angles(Unavailable::StaticSkeleton) => "static 파일에 이 파일과 맞는 뼈대가 없어요.",
            Self::Angles(Unavailable::StaticMismatch) => "static 파일의 사람이나 날짜가 이 파일과 달라요.",
            Self::Angles(Unavailable::StaticMarkers) => "static 파일에 이 각도에 필요한 마커가 없어요.",
            Self::Angles(Unavailable::NeverComplete) => "이 각도에 필요한 마커가 모두 보이는 프레임이 없어요.",
            Self::Angles(Unavailable::Markers) | Self::Stopped => "이 파일의 각도를 계산하지 못했어요.",
        }
    }

    /// Another static may help.
    fn asks_for_a_static(&self) -> bool {
        match self {
            Self::NoStatic | Self::UnnamedTake | Self::RemoteTake | Self::StaticUnreadable | Self::CaptureDayMismatch(_) => true,
            Self::Angles(reason) => matches!(
                reason,
                Unavailable::StaticSkeleton | Unavailable::StaticMismatch | Unavailable::StaticMarkers
            ),
            Self::Stopped => false,
        }
    }

    fn source(&self) -> Source<'_> {
        if self.asks_for_a_static() { Source::NoStatic(self.text()) } else { Source::Missing(self.text()) }
    }
}

impl From<StaticUnavailable> for Reason {
    fn from(reason: StaticUnavailable) -> Self {
        match reason {
            StaticUnavailable::NoStatic => Self::NoStatic,
            StaticUnavailable::UnnamedTake => Self::UnnamedTake,
            StaticUnavailable::RemoteTake => Self::RemoteTake,
            StaticUnavailable::CaptureDayMismatch(dates) => Self::CaptureDayMismatch(dates.to_string()),
        }
    }
}

struct Output {
    speeds: Option<crate::model::activity::Speeds>,
    generation: u64,
    joints: [[Result<Arc<Curves>, Reason>; 3]; 2],
    missing: [[MissingMarkers; 3]; 2],
    elapsed: Duration,
}

type Answer = Result<Arc<Output>, Reason>;

#[derive(Clone, PartialEq)]
struct Request {
    bars: bool,
    file: usize,
    path: PathBuf,
    revision: Option<Revision>,
    selected: Option<Uid>,
    lookup: StaticLookup,
    /// Counts saves of static files.
    statics: u32,
}

pub struct Input<'a> {
    pub bars: bool,
    pub file: usize,
    pub data: &'a Arc<ViewData>,
    pub selected: Option<Uid>,
    pub remote: bool,
}

pub struct Worker {
    work: BodyWorker<Request, Answer, Statics>,
    /// What the views with angles on screen asked for last. An edit renews those.
    asked: [Option<Request>; SLOTS],
    scales: BodyWorker<Request, Option<u16>, ()>,
    auto: bool,
    /// By `person`, so one pick serves all takes of a person and day in a folder.
    picked: BTreeMap<String, Arc<PathBuf>>,
    /// Picks chosen in this window; they win over a typed command-line static.
    session_picks: BTreeSet<String>,
    lookups: RefCell<HashMap<PathBuf, StaticLookup>>,
    statics: u32,
}

impl Default for Worker {
    fn default() -> Self {
        Self {
            work: BodyWorker::new("viewer-angles", Err(Reason::Stopped)),
            asked: Default::default(),
            scales: BodyWorker::new("viewer-joint-scale", None),
            auto: false,
            picked: BTreeMap::new(),
            session_picks: BTreeSet::new(),
            lookups: RefCell::new(HashMap::new()),
            statics: 0,
        }
    }
}

/// Folder, day and person of a take. A name without them stands for itself.
fn person(take: &Path) -> PathBuf {
    session_key(take).map_or_else(|| take.to_path_buf(), |(day, code)| take.with_file_name(format!("{day}_{code}")))
}

/// The text `Settings::static_picks` keys use.
pub(crate) fn person_key(take: &Path) -> String {
    person(take).to_string_lossy().into_owned()
}

/// Drops the first key in sorted order when the map is full, then inserts.
pub(crate) fn remember_static_pick<V>(map: &mut BTreeMap<String, V>, key: String, value: V) {
    if !map.contains_key(&key) && map.len() >= MAX_STATIC_PICKS {
        if let Some(first) = map.keys().next().cloned() { map.remove(&first); }
    }
    map.insert(key, value);
}

/// Drops the first keys in sorted order above `MAX_STATIC_PICKS`.
pub(crate) fn trim_static_picks<V>(map: &mut BTreeMap<String, V>) {
    while map.len() > MAX_STATIC_PICKS {
        let Some(first) = map.keys().next().cloned() else { break };
        map.remove(&first);
    }
}

impl Worker {
    /// Loads remembered picks from settings. None was picked in this window yet.
    pub fn set_static_picks(&mut self, picks: impl IntoIterator<Item = (String, String)>) {
        self.picked = picks.into_iter().map(|(key, path)| (key, Arc::new(PathBuf::from(path)))).collect();
        trim_static_picks(&mut self.picked);
        self.session_picks.clear();
    }

    pub fn choose_static(&mut self, take: &Path, still: PathBuf) {
        let key = person_key(take);
        remember_static_pick(&mut self.picked, key.clone(), Arc::new(still));
        self.session_picks.insert(key);
    }

    pub fn clear_static(&mut self, take: &Path) {
        let key = person_key(take);
        self.picked.remove(&key);
        self.session_picks.remove(&key);
    }

    /// A pick in this window beats a typed static, which beats a remembered pick.
    fn chosen_static(&self, take: &Path, typed: Option<Arc<PathBuf>>) -> Option<Arc<PathBuf>> {
        let key = person_key(take);
        if self.session_picks.contains(&key) {
            if let Some(picked) = self.picked.get(&key) { return Some(picked.clone()); }
        }
        typed.or_else(|| self.picked.get(&key).cloned())
    }

    pub fn picked_static(&self, take: &Path) -> Option<Arc<PathBuf>> {
        let typed = COMMAND.get().cloned()
            .or_else(|| crate::anatomy::driver::static_override().cloned().map(Arc::new));
        self.chosen_static(take, typed)
    }

    /// A remembered or window pick is there, so clearing changes the static.
    pub fn can_clear_static(&self, take: &Path) -> bool {
        self.picked.contains_key(&person_key(take))
    }

    pub fn static_lookup(&self, take: &Take, remote: bool) -> StaticLookup {
        let picked = self.picked_static(&take.path);
        let mut lookups = self.lookups.borrow_mut();
        if let Some(lookup) = lookups.get(&take.path).filter(|l| l.matches(picked.as_ref(), remote)) {
            return lookup.clone();
        }
        let lookup = StaticLookup::new(picked, remote);
        lookups.insert(take.path.clone(), lookup.clone());
        lookup
    }

    /// A file was written here. Angles that rest on it are out of date.
    pub fn saved(&mut self, path: &Path) {
        let named = path.file_stem().is_some_and(|name| name.to_string_lossy().to_ascii_lowercase().contains("static"));
        if named || self.picked.values().any(|still| **still == *path) {
            self.statics += 1;
        }
    }

    fn request(&self, input: &Input<'_>) -> Request {
        Request {
            bars: input.bars,
            file: input.file,
            path: input.data.take.path.clone(),
            revision: input.data.edit_revision,
            selected: input.selected,
            lookup: self.static_lookup(&input.data.take, input.remote),
            statics: self.statics,
        }
    }

    pub fn ready(&self, slot: usize, input: &Input<'_>) -> bool {
        let key = self.request(input);
        self.work.ready(slot, &key) && (!self.auto || !input.bars
            || self.work.accepted(slot).is_some_and(|(_, answer)| answer.is_err())
            || self.scales.ready(slot, &key))
    }

    /// While a marker edit or Undo settles, keep only this take's previous step.
    pub fn auto_step(&self, slot: usize, input: &Input<'_>) -> Option<u16> {
        let (old, step) = self.scales.accepted(slot)?;
        let mut key = self.request(input);
        key.revision = old.revision;
        (old == &key).then_some(*step).flatten()
    }

    pub fn speeds(&self, slot: usize, input: &Input<'_>, frame: i64) -> Option<Result<SpeedFrame, &str>> {
        let (key, answer) = self.work.accepted(slot)?;
        if key != &self.request(input) { return None; }
        match answer {
            Ok(out) => {
                let speeds = out.speeds.as_ref()?;
                Some(Ok((out.generation, speeds.at(frame), speeds.anchors(frame))))
            }
            Err(e) => Some(Err(e.text())),
        }
    }

    pub fn elapsed(&self, slot: usize) -> Option<Duration> {
        self.work.accepted(slot)?.1.as_ref().ok().map(|output| output.elapsed)
    }

    pub fn joints(&self, slot: usize, file: usize) -> Joints<'_> {
        match self.work.accepted(slot).filter(|(key, _)| key.file == file) {
            None => [[Source::Waiting; 3]; 2],
            Some((_, Err(reason))) => [[reason.source(); 3]; 2],
            Some((_, Ok(output))) => output.joints.each_ref().map(|side| side.each_ref().map(|joint| match joint {
                Ok(curves) => Source::Ready(curves),
                Err(reason) => reason.source(),
            })),
        }
    }

    /// The markers without which a joint of this file has no angle, `[side][joint]`. Never starts a
    /// calculation. With angles on screen the answer from before an edit stays until the new one is
    /// there, as their curves do. Off screen nothing renews it, so then only an exact one counts.
    pub fn missing(&self, slot: usize, input: &Input<'_>) -> Option<&[[MissingMarkers; 3]; 2]> {
        let answer = match self.asked[slot].as_ref().filter(|asked| asked.file == input.file) {
            Some(asked) => {
                let (key, answer) = self.work.accepted(slot)?;
                let same = Request { bars: key.bars, revision: key.revision, ..asked.clone() } == *key;
                same.then_some(answer)
            }
            None => {
                let key = self.request(input);
                self.work.known(slot, &key).or_else(|| self.work.known(slot, &Request { bars: true, ..key }))
            }
        }?;
        answer.as_ref().ok().map(|output| &output.missing)
    }

    /// `None` = no angle cell of that view is on screen.
    pub fn update(&mut self, ctx: &egui::Context, inputs: [Option<Input<'_>>; SLOTS], auto: bool) {
        self.auto = auto;
        let requests: [_; SLOTS] = std::array::from_fn(|slot| inputs[slot].as_ref().map(|input| self.request(input)));
        self.asked.clone_from(&requests);
        self.work.update(ctx, requests, |slot, request, results| {
            let data = inputs[slot].as_ref().expect("requested angle input").data.clone();
            let request = request.clone();
            let earlier = results.iter().find(|(old, _)| old.file == request.file).and_then(|(_, answer)| answer.as_ref().ok().cloned());
            move |statics: &mut Statics, cancelled: &dyn Fn() -> bool| calculate(&data, &request, earlier, statics, cancelled)
        });
        // Share the angle worker's immutable output. Switching to Auto never repeats tracking.
        if !auto && !self.scales.running() { return; }
        let keys = std::array::from_fn(|slot| {
            let input = inputs[slot].as_ref().filter(|input| auto && input.bars)?;
            let (key, answer) = self.work.accepted(slot)?;
            (answer.is_ok() && *key == self.request(input)).then(|| key.clone())
        });
        self.scales.update(ctx, keys, |slot, _, _| {
            let output = self.work.accepted(slot).unwrap().1.as_ref().unwrap().clone();
            move |_: &mut (), cancelled: &dyn Fn() -> bool| {
                (!cancelled()).then(|| output.speeds.as_ref().map(crate::model::activity::Speeds::auto_step))
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn idle(&self) -> bool {
        self.work.idle()
    }
}

/// Calibrations of the last statics. They stay with the worker thread's memory.
#[derive(Default)]
struct Statics {
    kept: VecDeque<Kept>,
    /// Static files read so far.
    reads: usize,
}

struct Kept {
    take: PathBuf,
    selected: Option<Uid>,
    still: PathBuf,
    stamp: FileStamp,
    manual: bool,
    calibration: Result<Calibration, Unavailable>,
}

/// Of a file. A folder of that name is no static.
fn stamp(path: &Path) -> Option<FileStamp> {
    std::fs::metadata(path).ok().filter(|meta| meta.is_file()).map(|meta| file_stamp::of(&meta))
}

impl Statics {
    fn calibration(&mut self, data: &ViewData, request: &Request) -> Result<&Calibration, Reason> {
        let manual = request.lookup.is_manual();
        let still = request.lookup.resolve(&data.take).map_err(Reason::from)?;
        let stamp = stamp(&still).ok_or(Reason::StaticUnreadable)?;
        let kept = self.kept.iter().position(|kept| {
            (&kept.take, kept.selected, &kept.still, kept.stamp, kept.manual)
                == (&request.path, request.selected, &still, stamp, manual)
        });
        if let Some(kept) = kept.and_then(|at| self.kept.remove(at)) {
            self.kept.push_front(kept);
        } else {
            self.reads += 1;
            let take = fast_read::read_take_fast(&still, false).map_err(|_| Reason::StaticUnreadable)?.take;
            if !manual {
                validate_capture_days(&data.take, &take).map_err(|dates| Reason::CaptureDayMismatch(dates.to_string()))?;
            }
            let calibration = display_angles::calibrate(&data.take, request.selected, data.unit_scale, &take, manual);
            self.kept.push_front(Kept { take: request.path.clone(), selected: request.selected, still, stamp, manual, calibration });
            self.kept.truncate(KEPT_STATICS);
        }
        self.kept[0].calibration.as_ref().map_err(|reason| Reason::Angles(*reason))
    }
}

fn calculate(
    data: &ViewData,
    request: &Request,
    earlier: Option<Arc<Output>>,
    statics: &mut Statics,
    cancelled: &dyn Fn() -> bool,
) -> Option<Answer> {
    let start = Instant::now();
    let calibration = match statics.calibration(data, request) {
        Ok(calibration) => calibration,
        // A file without a Skeleton says that. No static would help it.
        Err(reason) => {
            let own = display_angles::usable(&data.take, request.selected).err().map(Reason::Angles);
            return Some(Err(own.unwrap_or(reason)));
        }
    };
    let result = if request.bars {
        display_angles::display_angles_with_speeds(&data.take, request.selected, data.unit_scale, calibration, cancelled)?
            .map(|(angles, speeds)| (angles, Some(speeds)))
    } else {
        display_angles::display_angles(&data.take, request.selected, data.unit_scale, calibration, cancelled)?
            .map(|angles| (angles, None))
    };
    let (found, speeds) = match result {
        Ok(found) => found,
        Err(reason) => return Some(Err(Reason::Angles(reason))),
    };
    let mut joints = found.joints.map(|side| side.map(|joint| match joint {
        Ok(series) => Ok(Arc::new(Curves::angles(&series))),
        Err(reason) => Err(Reason::Angles(reason)),
    }));
    // A joint the edit did not touch keeps its curves, so GRAPH keeps its picture.
    if let Some(earlier) = earlier {
        for (now, before) in joints.iter_mut().flatten().zip(earlier.joints.iter().flatten()) {
            if let (Ok(now), Ok(before)) = (now, before) {
                if now == before {
                    *now = before.clone();
                }
            }
        }
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let generation = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (!cancelled()).then(|| Ok(Arc::new(Output { joints, missing: found.missing, speeds, generation, elapsed: start.elapsed() })))
}

#[cfg(test)]
mod tests;
