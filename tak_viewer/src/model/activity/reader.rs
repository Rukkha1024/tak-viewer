//! One lazy source shared with GRAPH. Only this worker expands the recorded slots.
use super::*;
use crate::model::body::worker::BodyWorker;
use eframe::egui;
use std::collections::BTreeMap;
use tak_core::anatomy::{Layer, Model};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Explicit {
    pub device: usize,
    pub assignments: Vec<Assignment>,
}

pub fn read_map(name: &str) -> Result<Vec<Explicit>, String> {
    let path = crate::storage::workspace::literal_path(name);
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    serde_json::from_reader(std::io::BufReader::new(f)).map_err(|e| format!("근전도 연결 파일을 확인해 주세요. {e}"))
}

pub type Channel = (usize, usize);
pub struct Resolved {
    pub assignment: Assignment,
    /// `None`: a saved ID this version does not know.
    pub target: Option<targets::Target>,
    /// Another device of the file names the same muscle.
    pub twice: bool,
}
pub type Table = BTreeMap<Channel, Resolved>;
pub type Traces = BTreeMap<Channel, Result<Arc<Trace>, String>>;

/// A wrong row of a command stops it. A saved one only loses its own muscle, all others stay.
pub fn resolve(data: &ViewData, bindings: &Bindings, explicit: Option<&[Explicit]>) -> Result<Table, String> {
    let mut table = Table::new();
    let who = person(data);
    let headers: Vec<_> = (0..data.devices.len()).map(|d| DeviceSignature::of(data, d)).collect();
    let mut add = |d: usize, rows: &[Assignment]| -> Result<(), String> {
        let signature = headers.get(d).and_then(Option::as_ref).ok_or("근전도 장치를 확인해 주세요.")?;
        for a in rows {
            let target = targets::lookup(&a.structure_id)?;
            if a.channel >= signature.channels.len()
                || table.values().any(|v| v.assignment.structure_id == a.structure_id)
                || table.insert((d, a.channel), Resolved { assignment: a.clone(), target: Some(target), twice: false }).is_some() {
                return Err("근전도 채널과 근육 연결이 겹치거나 올바르지 않아요.".into());
            }
        }
        Ok(())
    };
    if let Some(devices) = explicit {
        for d in devices { add(d.device, &d.assignments)?; }
        if table.is_empty() { return Err("근전도 채널을 지정해 주세요.".into()); }
    } else {
        let twice = bindings.twice(headers.iter().flatten(), who.as_deref());
        for (d, signature) in headers.iter().enumerate() {
            let Some(signature) = signature else { continue };
            for a in bindings.get(signature, who.as_deref()) {
                if a.channel >= signature.channels.len() { continue; }
                let target = targets::lookup(&a.structure_id).ok();
                table.insert((d, a.channel), Resolved { target, twice: twice.contains(&a.structure_id), assignment: a });
            }
        }
    }
    Ok(table)
}

/// The muscles without a value because of two devices, and the words for it.
fn doubled(table: &Table, data: &ViewData) -> (std::collections::BTreeSet<String>, Option<Arc<str>>) {
    let ids: std::collections::BTreeSet<_> = table.values().filter(|r| r.twice).map(|r| r.assignment.structure_id.clone()).collect();
    let name = table.values().find(|r| r.twice).map(|r| r.target.map_or(r.assignment.structure_id.clone(),
        |t| format!("{} {}", t.muscle.name, ["L", "R"][t.side])));
    let what = match ids.len() { 0 => return (ids, None), 1 => name.unwrap_or_default(), n => format!("근육 {n}개") };
    let devices: std::collections::BTreeSet<_> = table.iter().filter(|(_, r)| r.twice).map(|(&(d, _), _)| d).collect();
    let mut seen = std::collections::BTreeSet::new();
    let identical = devices.into_iter().filter_map(|d| DeviceSignature::of(data, d)).any(|sig| !seen.insert(sig));
    let text = if identical {
        format!("{what} 색을 정할 수 없어요. 두 장치가 같은 표를 써요. 다음 촬영 전에 장치 이름을 서로 다르게 정해 주세요.")
    } else {
        format!("두 장치에 함께 연결돼 색을 못 정해요: {what}. Channels…에서 한쪽을 지워 주세요.")
    };
    (ids, Some(text.into()))
}

pub fn calculate(data: &ViewData, (d, c): Channel, cancel: &dyn Fn() -> bool) -> Result<Arc<Trace>, String> {
    let channel = &data.devices[d].channels[c];
    let first = data.start_frame;
    let samples = channel.full_rate(&data.take.analog[d].channels[c], first, data.end_frame)
        .ok_or("장치의 표본 수를 확인할 수 없어요.")?;
    let valid: Vec<_> = samples.iter().map(|v| v.is_finite()).collect();
    let signal = tak_core::signal::emg::trace(&samples, &valid, channel.samples_per_frame,
        channel.sample_rate_hz.ok_or("기록 속도가 없어요.")?, cancel)?;
    Ok(Arc::new(Trace { first, ratios: signal.strength, file_max: signal.file_max,
        peak_frame: first + signal.peak_frame as i64 }))
}

#[derive(Clone, PartialEq)]
struct Source {
    file: usize,
    analog: u64,
    first: i64,
    last: i64,
    rate: u64,
    // A new source may reuse a file id on refresh. Marker edits keep sample storage.
    buffers: Vec<(usize, usize)>,
    sampling: Vec<Option<(usize, u64)>>,
    path: std::path::PathBuf,
}

impl Source {
    fn new(file: usize, data: &ViewData) -> Self {
        Self { file, path: data.take.path.clone(),
            sampling: data.take.device_sampling.iter().map(|s| s.map(|s| (s.samples_per_frame, s.rate_hz.to_bits()))).collect(),
            analog: data.analog_generation(), first: data.start_frame, last: data.end_frame,
            rate: data.take.frame_rate.to_bits(), buffers: data.take.analog.iter()
                .flat_map(|d| &d.channels).map(|c| (c.frames.as_ptr() as usize, c.values.as_ptr() as usize)).collect() }
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    source: Source,
    channels: Vec<Channel>,
}

type Answer = Result<Arc<Traces>, String>;

pub struct Reader {
    worker: BodyWorker<Key, Answer, ()>,
    input: Option<(Source, Bindings)>,
    table: Result<Table, String>,
    twice: Arc<std::collections::BTreeSet<String>>,
    twice_reason: Option<Arc<str>>,
    generation: Generation,
    ready: bool,
    pub pending: bool,
    result: Option<Answer>,
}

impl Default for Reader {
    fn default() -> Self {
        Self { worker: BodyWorker::new("anatomy-emg", Err("근전도 계산이 멈췄어요.".into())),
            input: None, table: Ok(Table::new()), twice: Default::default(), twice_reason: None, generation: Generation::default(),
            ready: false, pending: false, result: None }
    }
}

impl Reader {
    /// Return true only to request the existing lazy job. Do not consume GRAPH's demand.
    pub fn update(&mut self, ctx: &egui::Context, input: Option<(usize, &Arc<ViewData>)>,
        bindings: &Bindings, explicit: Option<&[Explicit]>, failure: Option<&str>) -> bool {
        if input.is_none() && self.input.is_none() && !self.worker.running() { return false; }
        let mut request = false;
        let mut key = None;
        self.pending = false;
        let mut result = None;
        if let Some((file, data)) = input {
            let source = Source::new(file, data);
            if !self.input.as_ref().is_some_and(|(s, b)| s == &source && b == bindings) {
                self.table = resolve(data, bindings, explicit);
                let (twice, reason) = self.table.as_ref().map(|table| doubled(table, data)).unwrap_or_default();
                (self.twice, self.twice_reason) = (Arc::new(twice), reason);
                self.generation.analog = source.analog;
                self.generation.bindings = self.generation.bindings.wrapping_add(1);
                self.input = Some((source.clone(), bindings.clone()));
            }
            if let Ok(table) = &self.table {
                if !table.is_empty() {
                    if let Some(error) = failure {
                        result = Some(Err(format!("{error} 파일을 다시 열어 주세요.")));
                    } else if data.analog_pending || data.emg_pending {
                        self.pending = true;
                        request = !data.analog_pending;
                    } else {
                        key = Some(Key { source, channels: table.keys().copied().collect() });
                    }
                }
            }
        } else if self.input.take().is_some() {
            self.table = Ok(Table::new());
            (self.twice, self.twice_reason) = Default::default();
            self.generation.bindings = self.generation.bindings.wrapping_add(1);
        }
        // Only the active anatomy requests traces. One slot shares them across panes.
        self.worker.update(ctx, std::array::from_fn(|i| if i == 0 { key.clone() } else { None }),
            |_, k, previous| {
                let data = input.unwrap().1.clone();
                let mut traces = Traces::new();
                for (old, answer) in previous {
                    if old.source != k.source { continue; }
                    if let Ok(known) = answer {
                        for c in &k.channels {
                            if let Some(trace) = known.get(c) { traces.insert(*c, trace.clone()); }
                        }
                    }
                }
                let channels = k.channels.clone();
                move |_: &mut (), cancel: &dyn Fn() -> bool| {
                    for c in channels {
                        if cancel() { return None; }
                        traces.entry(c).or_insert_with(|| calculate(&data, c, cancel));
                    }
                    (!cancel()).then(|| Ok(Arc::new(traces)))
                }
            });
        if let Some(key) = key {
            result = self.worker.accepted(0).filter(|(old, _)| old == &key).map(|(_, v)| v.clone());
            self.pending = result.is_none();
        }
        if self.ready != result.is_some() {
            self.ready = result.is_some();
            self.generation.traces = self.generation.traces.wrapping_add(1);
        }
        if let Some(old) = std::mem::replace(&mut self.result, result) {
            if let Ok(old) = old {
                if Arc::strong_count(&old) == 1 { crate::platform::work_queue::retire(old); }
            }
        }
        request
    }

    /// A tab can change between polling jobs and publishing the anatomy pose.
    pub fn matches(&self, file: usize, data: &ViewData, bindings: &Bindings) -> bool {
        self.input.as_ref().is_some_and(|(source, saved)| {
            source.file == file && source.analog == data.analog_generation()
                && source.path == data.take.path && saved == bindings
        })
    }

    /// Let the read-only Settings table and the overlay see the same explicit map.
    pub fn display_bindings(&self, data: &ViewData) -> Bindings {
        let mut bindings = Bindings::default();
        if let Ok(rows) = &self.table {
            for d in 0..data.devices.len() {
                let Some(device) = DeviceSignature::of(data, d) else { continue };
                let everyone: BTreeMap<_, _> = rows.range((d, 0)..=(d, usize::MAX))
                    .map(|((_, channel), row)| (*channel, row.assignment.structure_id.clone())).collect();
                if !everyone.is_empty() {
                    bindings.0.push(Binding { device, everyone, people: BTreeMap::new() });
                }
            }
        }
        bindings
    }

    pub fn snapshot(&self, frame: i64, model: &Model, catalog: &crate::anatomy::panel::Catalog) -> Activity {
        let mut out = Activity { generation: self.generation, pending: self.pending, ..Activity::default() };
        let rows = match &self.table {
            Ok(rows) if rows.is_empty() => return out,
            Ok(rows) => rows,
            Err(e) => { out.error = Some(e.as_str().into()); return out; }
        };
        out.twice = self.twice.clone();
        out.error = self.twice_reason.clone();
        let mut strength = vec![Strength::NoElectrode; model.structures.len()];
        for (key, row) in rows {
            let trace = match self.result.as_ref() {
                Some(Ok(traces)) => traces.get(key),
                Some(Err(e)) => { out.error = Some(e.as_str().into()); None }
                None => None,
            };
            let value = if row.twice { Strength::Missing } else { match trace {
                Some(Ok(t)) => t.at(frame),
                Some(Err(e)) => { out.error = Some(e.as_str().into()); Strength::Missing }
                None => Strength::Missing,
            } };
            if let Some((target, level)) = row.target.and_then(|t| Some((t, t.muscle.place?))) {
                out.places[target.side][level] = value;
            } else if let Some(i) = catalog.index(&row.assignment.structure_id)
                .filter(|&i| model.structures[i].layer == Layer::Muscles) {
                strength[i] = value;
            } else {
                out.error = Some("연결된 근육을 찾지 못했어요.".into());
            }
        }
        out.strengths = strength.into();
        out
    }
}
