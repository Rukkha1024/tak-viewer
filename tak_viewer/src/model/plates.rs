//! Force plates added up for GRAPH: which ones are ticked, and the force and center of pressure a
//! worker makes of them. The drawing thread only looks up finished values.
use crate::model::{
    body::curves::{cut, Curve, Curves},
    device_filter::{Display, Output},
    graph_cells::Cell,
};
use crate::platform::work_queue;
use eframe::egui;
use std::collections::BTreeSet;
use std::sync::{mpsc, Arc};
use tak_core::view_data::{add_up, floor_mm, PlateLoad, PlateView, SignalView, ViewData};

/// Titles of the ticked plates' devices, as plate cells are saved (`Settings::combined_plates`).
/// A plate that is not in the open file stays ticked and does not count there.
pub type Ticks = BTreeSet<String>;

pub const TICK_TWO: &str = "Tick two force plates in the list (▶) to add them up.";
const NO_COP: &str = "이 힘판은 힘의 방향이나 위치를 알 수 없어 압력중심을 계산할 수 없어요.";
const NOT_USABLE: &str = "이 힘판은 힘의 방향이나 위치를 알 수 없어 합칠 수 없어요.";
const SAME_NAME: &str = "이름이 같은 힘판이 또 있어 합칠 수 없어요.";

pub fn plate(data: &ViewData, di: usize) -> Option<&PlateView> {
    data.plates.get(data.devices.get(di)?.plate?)
}

/// Its corners seen from above, in millimetres.
pub fn outline(plate: &PlateView) -> [[f64; 2]; 4] {
    plate.corners.map(|corner| floor_mm([corner.x, corner.y, corner.z].map(f64::from)))
}

/// Why this plate cannot be added to others. A tick is kept by name, so the name must be its own.
pub fn refusal(data: &ViewData, di: usize) -> Option<&'static str> {
    if !plate(data, di).is_some_and(PlateView::measures) { return Some(NOT_USABLE); }
    let title = &data.devices[di].title;
    (data.devices.iter().filter(|device| device.title == *title).count() > 1).then_some(SAME_NAME)
}

/// Devices of the plates that can be added up, lowest floor number first.
pub fn usable(data: &ViewData) -> Vec<usize> {
    let mut found: Vec<_> = (0..data.devices.len())
        .filter_map(|di| Some((plate(data, di).filter(|_| refusal(data, di).is_none())?.number, di)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, di)| di).collect()
}

/// The ticked ones of them.
pub fn ticked(data: &ViewData, ticks: &Ticks) -> Vec<usize> {
    let mut found = usable(data);
    found.retain(|&di| ticks.contains(&data.devices[di].title));
    found
}

/// Device titles of the plates with these floor numbers, for commands.
pub fn titles(data: &ViewData, numbers: &[u32]) -> Result<Ticks, String> {
    let usable = usable(data);
    let title = |number: &u32| {
        // Two plates of one number: which one is meant?
        let mut found = usable.iter().filter(|&&di| plate(data, di).is_some_and(|plate| plate.number == *number));
        found.next().filter(|_| found.next().is_none()).map(|&di| data.devices[di].title.clone()).ok_or_else(|| {
            let known: Vec<_> = usable.iter().filter_map(|&di| Some(plate(data, di)?.number.to_string())).collect();
            format!("{number}번 힘판은 합칠 수 없어요. 합칠 수 있는 힘판: {}", if known.is_empty() { "없음".into() } else { known.join(", ") })
        })
    };
    numbers.iter().map(title).collect()
}

/// `1+2`: the numbers on the floor.
pub fn numbers(data: &ViewData, devices: &[usize]) -> String {
    devices.iter().filter_map(|&di| Some(plate(data, di)?.number.to_string())).collect::<Vec<_>>().join("+")
}

/// Devices of the plates a combined or COP cell is about, or what the cell says instead.
pub fn of_cell(data: &ViewData, ticks: &Ticks, cell: &Cell) -> Result<Vec<usize>, &'static str> {
    if let Cell::Cop { device: Some(_), .. } = cell {
        let (di, _) = cell.resolve(data).ok_or("Not in this file")?;
        return if plate(data, di).is_some_and(PlateView::measures) { Ok(vec![di]) } else { Err(NO_COP) };
    }
    if !cell.fits(data) { return Err("Not in this file"); }
    Some(ticked(data, ticks)).filter(|devices| devices.len() > 1).ok_or(TICK_TWO)
}

/// Force and center of pressure of the plates of a cell in the whole take.
pub struct Loads {
    first_frame: i64,
    frames: Vec<PlateLoad>,
    /// Fx, Fy, Fz.
    pub force: Arc<Curves>,
    /// X and Y in millimetres, seen from above (`floor_mm`). The third lane is empty.
    pub cop: Arc<Curves>,
    /// Smallest and largest X and Y of the center of pressure.
    pub reach: Option<[[f64; 2]; 2]>,
}

impl Loads {
    pub(crate) fn new(first_frame: i64, frames: Vec<PlateLoad>) -> Self {
        let rows = || (first_frame..).zip(&frames);
        let on = |load: &PlateLoad| if let PlateLoad::On { force, cop } = *load { Some((force, floor_mm(cop))) } else { None };
        let (force, _) = cut(rows().map(|(frame, load)| (frame, on(load).map(|(force, _)| ((), force)))));
        let (cop, _) = cut(rows().map(|(frame, load)| (frame, on(load).map(|(_, cop)| ((), cop)))));
        let reach = frames.iter().filter_map(on).fold(None, |reach: Option<[[f64; 2]; 2]>, (_, cop)| {
            let [low, high] = reach.unwrap_or([cop; 2]);
            Some([[0, 1].map(|k| low[k].min(cop[k])), [0, 1].map(|k| high[k].max(cop[k]))])
        });
        let curves = |names: [(&'static str, &'static str); 3], unit, runs: [Vec<Vec<[f64; 2]>>; 3]| {
            let mut runs = runs.into_iter().enumerate();
            let lanes = names.map(|(letter, about)| {
                let (axis, runs) = runs.next().expect("three lanes");
                Curve { letter, axis, about, runs: runs.into() }
            });
            Arc::new(Curves { lanes, unit, front: None, turns: Vec::new(), turned: false })
        };
        let [x, y] = cop;
        Self {
            force: curves([("Fx", ""), ("Fy", ""), ("Fz", "")], "", force),
            cop: curves([("X", "X of the 3D view"), ("Y", "Opposite of Z of the 3D view"), ("", "")], "mm", [x, y, Vec::new()]),
            first_frame, frames, reach,
        }
    }

    fn at(&self, frame: i64) -> Option<&PlateLoad> {
        self.frames.get(usize::try_from(frame.checked_sub(self.first_frame)?).ok()?)
    }
    /// X and Y in millimetres. `None`: no load, or a plate without a whole sample.
    pub fn cop_at(&self, frame: i64) -> Option<[f64; 2]> {
        if let PlateLoad::On { cop, .. } = *self.at(frame)? { Some(floor_mm(cop)) } else { None }
    }
    /// Every plate has its sample and none reaches the minimum force.
    pub fn no_load(&self, frame: i64) -> bool {
        matches!(self.at(frame), Some(PlateLoad::Light))
    }
}

/// What the values of a cell depend on.
#[derive(Clone)]
struct Key {
    devices: Vec<usize>,
    /// Recorded samples of each plate, held so that no other ones get the same address.
    samples: Vec<Arc<SignalView>>,
    filters: Vec<Option<Arc<Output>>>,
    minimum: Option<f32>,
}

impl Key {
    /// Only the minimum force may differ.
    fn same_signals(&self, other: &Self) -> bool {
        let output = |filter: &Option<Arc<Output>>| filter.as_ref().map(Arc::as_ptr);
        self.devices == other.devices
            && self.samples.iter().map(Arc::as_ptr).eq(other.samples.iter().map(Arc::as_ptr))
            && self.filters.iter().map(output).eq(other.filters.iter().map(output))
    }
    fn same(&self, other: &Self) -> bool {
        self.same_signals(other) && self.minimum.map(f32::to_bits) == other.minimum.map(f32::to_bits)
    }
    fn work_out(&self, data: &ViewData) -> Loads {
        let plates: Option<Vec<_>> = self.devices.iter().zip(&self.filters)
            .map(|(&di, filter)| Some((plate(data, di)?, filter.as_ref().map(|output| &output.channels[..])))).collect();
        Loads::new(data.start_frame, add_up(&plates.unwrap_or_default(), data.start_frame, self.minimum))
    }
}

struct Entry {
    devices: Vec<usize>,
    /// The values on screen, with what they were made of.
    ready: Option<(Key, Arc<Loads>)>,
    /// One worker at a time. What is asked for meanwhile starts when it is done.
    job: Option<(Key, mpsc::Receiver<Loads>)>,
}

/// Results of the cells of one view, one for each choice of plates. Cells of the same plates share it.
#[derive(Default)]
pub struct Cache(Vec<Entry>);

impl Cache {
    /// The values of these plates, `None` until a worker made them. Another minimum force keeps the
    /// values of the old one for that long. `start`: what the worker needs, with the filter of each
    /// device as its plate cell shows it. Without it none is started.
    pub fn get(&mut self, data: &Arc<ViewData>, devices: &[usize], start: Option<(&egui::Context, &[Display], Option<f32>)>) -> Option<Arc<Loads>> {
        let Some((ctx, displays, minimum)) = start else {
            return self.0.iter().find(|entry| entry.devices == devices)?.ready.as_ref().map(|(_, loads)| loads.clone());
        };
        let samples = devices.iter().filter_map(|&di| Some(plate(data, di)?.fz_signal.clone())).collect();
        let key = Key { devices: devices.to_vec(), samples, filters: displays.iter().map(|d| d.output.clone()).collect(), minimum };
        let at = self.0.iter().position(|entry| entry.devices == devices).unwrap_or_else(|| {
            self.0.push(Entry { devices: devices.to_vec(), ready: None, job: None });
            self.0.len() - 1
        });
        let entry = &mut self.0[at];
        let current = |entry: &Entry| entry.ready.as_ref().is_some_and(|(made, _)| made.same(&key));
        let answer = match entry.job.as_ref().map(|(_, job)| job.try_recv()) {
            Some(Ok(loads)) => Some(loads),
            // The worker crashed: no value in any frame, instead of waiting for ever.
            Some(Err(mpsc::TryRecvError::Disconnected)) => Some(Loads::new(0, Vec::new())),
            _ => None,
        };
        if let Some(loads) = answer {
            let (made, _) = entry.job.take().expect("answered");
            if made.same_signals(&key) && !current(entry) {
                work_queue::drop_later(entry.ready.replace((made, Arc::new(loads))));
            } else { work_queue::drop_later(Some(loads)); }
        }
        if entry.ready.as_ref().is_some_and(|(made, _)| !made.same_signals(&key)) { work_queue::drop_later(entry.ready.take()); }
        if !current(entry) && entry.job.is_none() {
            let (asked, data) = (key.clone(), data.clone());
            entry.job = Some((asked, work_queue::spawn(ctx, move || key.work_out(&data))));
        }
        entry.ready.as_ref().map(|(_, loads)| loads.clone())
    }

    /// A worker is still at the values of these plates. Of others nobody may be looking.
    pub fn waiting(&self, devices: &[usize]) -> bool { self.0.iter().any(|entry| entry.devices == devices && entry.job.is_some()) }

    /// Forget the plates no cell is about.
    pub fn keep(&mut self, wanted: impl Fn(&[usize]) -> bool) {
        let mut at = 0;
        while at < self.0.len() {
            if wanted(&self.0[at].devices) { at += 1; } else { work_queue::drop_later(Some(self.0.swap_remove(at))); }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
