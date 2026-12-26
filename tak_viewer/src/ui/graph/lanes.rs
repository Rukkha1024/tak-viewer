//! What a graph draws of a file: lanes of the selected markers (built on a worker) and of a force
//! plate, and the bands of its Comments. Each is made again only when its source changes.
use crate::model::device_filter::{self, Display};
use crate::ui::graph::{self, float::{LaneSet, PLATE_LANES}, Lane};
use crate::ui::theme;
use eframe::egui;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tak_core::comments::Comments;
use tak_core::tak::MarkerKind;
use tak_core::view_data::{DeviceView, ViewData, FZ_CHANNEL};

/// Lanes of the selected markers' X / Y / Z graph, built once per (file, graphed markers)
/// instead of every frame, and what the graph worked out to draw them (`graph::Drawn`). One
/// cache per graph (pane or floating). Several markers (v0.27.0, `graphed`): the first one's
/// lanes here, the others' in `graph::Drawn::push_more`, every marker in the lanes' colours
/// X red, Y green, Z blue (v0.29.0; v0.27.0 gave each marker a colour of its own).
/// The visible graph builds all selected markers on a worker, then publishes them together.
#[derive(Default)]
pub struct LaneCache {
    /// `--hover` / `--bench-hover` (agent only, v0.29.0): the graph is drawn as if the pointer
    /// were on this graphed marker's curve (its place in `graphed`), `graph::Drawn::set_hover_force`.
    pub hover_at: Option<usize>,
    /// Which of X, Y, Z the worker builds. None = all. Combined always has all.
    axes: Option<[bool; 3]>,
    lanes: Vec<Lane>,
    /// Frames where a graphed marker has no value (the frame bar's red marks): the one marker's
    /// gaps, or those of any of several.
    gaps: Vec<(i64, i64)>,
    drawn: graph::Drawn,
    /// Markers of `async_key` whose lanes are here (the first one's are `lanes`, the others' in
    /// `drawn`): none or all.
    built: usize,
    /// How many times lanes were built (tests: once per file and marker).
    #[cfg(test)]
    pub builds: usize,
    /// How many times the second file's lanes were built (tests).
    #[cfg(test)]
    pub pair_builds: usize,
    #[cfg(test)]
    topology_gate: Option<std::sync::mpsc::Receiver<()>>,
    async_key: Option<MarkerJobKey>,
    async_job: Option<MarkerJob>,
    async_source: Option<std::sync::Arc<ViewData>>,
    async_overlay: [Option<std::sync::Arc<ViewData>>; 2],
}

impl Drop for LaneCache {
    fn drop(&mut self) {
        if let Some(job) = &self.async_job {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MarkerJobKey {
    file_id: usize,
    source: usize,
    revision: Option<tak_core::edit::Revision>,
    combined: bool,
    axes: [bool; 3],
    markers: Vec<usize>,
    overlays: [Option<(PathBuf, usize)>; 2],
}

struct MarkerJob {
    rx: std::sync::mpsc::Receiver<PreparedMarkers>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

struct PreparedMarkers {
    key: MarkerJobKey,
    lanes: Vec<Lane>,
    more: Vec<Vec<Lane>>,
    pair: Option<graph::Pair>,
    more_pairs: Vec<Vec<Lane>>,
    third: Vec<Vec<Lane>>,
    gaps: Vec<(i64, i64)>,
    names: Vec<String>,
}

/// The marker of `other` with the name of `data`'s marker `mi` (plan step 9, dashed lanes): none
/// for an unlabeled marker (its name is no label) and none among `other`'s unlabeled ones; of
/// several, the one in a group of the same title (the same asset), else the first.
fn same_name(data: &ViewData, mi: usize, other: &ViewData) -> Option<usize> {
    let m = &data.markers[mi];
    if m.kind == MarkerKind::Unlabeled {
        return None;
    }
    let found: Vec<usize> = (0..other.markers.len()).filter(|&k| other.markers[k].kind != MarkerKind::Unlabeled && other.markers[k].name == m.name).collect();
    let title = &data.groups[m.group].title;
    found.iter().copied().find(|&k| other.groups[other.markers[k].group].title == *title).or(found.first().copied())
}

impl LaneCache {
    /// Show only some of X, Y, Z (at least one). The next `prepare_arc` builds just those lanes.
    pub fn set_axes(&mut self, axes: [bool; 3]) {
        self.axes = Some(axes).filter(|axes| axes.contains(&true));
    }

    /// The curves here are also those of `key` in `data`: only the file's edit differs, and each
    /// marker has the very same sample storage (held by `async_source`, so it cannot have been
    /// changed in place), name and group as before.
    fn same_curves(&self, key: &MarkerJobKey, data: &ViewData) -> bool {
        let (Some(had), Some(old)) = (&self.async_key, &self.async_source) else { return false };
        MarkerJobKey { source: had.source, revision: had.revision, ..key.clone() } == *had
            && (old.start_frame, old.end_frame, old.unit_scale) == (data.start_frame, data.end_frame, data.unit_scale)
            && key.markers.iter().all(|&mi| {
                let (a, b) = (&old.markers[mi], &data.markers[mi]);
                let (from, to) = (&old.take.trajectories[a.traj], &data.take.trajectories[b.traj]);
                from.frames.shares_storage(&to.frames) && from.xyz.shares_storage(&to.xyz)
                    && (&a.uid, &a.name, a.kind, &a.segments, &a.gaps) == (&b.uid, &b.name, b.kind, &b.segments, &b.gaps)
                    && old.groups[a.group].title == data.groups[b.group].title
            })
    }

    /// Marker topology is built from shared, immutable file data on a worker. This path is
    /// called only for a visible marker graph; `get` below then returns the published cache
    /// without walking the file's samples. A key change discards old curves and invalidates
    /// the previous worker, so a pending selection cannot display another marker's curve.
    pub fn prepare_arc(
        &mut self,
        data: &std::sync::Arc<ViewData>,
        file_id: usize,
        markers: &[usize],
        over: [Option<(&Path, &std::sync::Arc<ViewData>)>; 2],
        shown: [bool; 3],
        ctx: &egui::Context,
        combined: bool,
    ) {
        if markers.is_empty() || markers.iter().any(|&mi| mi >= data.markers.len()) {
            return;
        }
        let key = MarkerJobKey {
            file_id,
            source: data.take.trajectories.first().map_or(std::sync::Arc::as_ptr(data) as usize, |t|t.xyz.as_ptr() as usize),
            revision: data.edit_revision,
            combined,
            axes: self.axes.filter(|_| !combined).unwrap_or([true; 3]),
            markers: markers.to_vec(),
            overlays: over.map(|source| source.map(|(path, source)| (path.to_path_buf(), std::sync::Arc::as_ptr(source) as usize))),
        };
        if self.built > 0 && self.async_job.is_none() && self.same_curves(&key, data) {
            // Another marker was edited. This file's data stands in for the one before.
            self.async_key = Some(key.clone());
            crate::platform::work_queue::drop_later(self.async_source.replace(data.clone()));
        }
        if self.async_key.as_ref() != Some(&key) || (self.async_job.is_none() && self.built == 0) {
            if let Some(job) = self.async_job.take() {
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                crate::platform::work_queue::drop_later(Some(job));
            }
            self.async_key = Some(key.clone());
            crate::platform::work_queue::drop_later(Some((self.async_source.replace(data.clone()),
                std::mem::replace(&mut self.async_overlay, over.map(|source| source.map(|(_, source)| source.clone()))))));
            self.built = 0;
            crate::platform::work_queue::drop_later(Some((
                std::mem::take(&mut self.lanes),
                std::mem::take(&mut self.gaps),
                std::mem::take(&mut self.drawn),
            )));
            let data = data.clone();
            let overlays = over.map(|source| source.map(|(_, source)| source.clone()));
            let wake = ctx.clone();
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cancelled = cancel.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            #[cfg(test)]
            let gate = self.topology_gate.take();
            std::thread::spawn(move || {
                #[cfg(test)]
                if let Some(gate) = gate {
                    if gate.recv().is_err() { return; }
                }
                let is_cancelled = || cancelled.load(std::sync::atomic::Ordering::Relaxed);
                let mut lanes = Vec::new();
                let mut more = Vec::new();
                let mut pair = None;
                let mut more_pairs = Vec::new();
                let mut third = Vec::new();
                for (index, &mi) in key.markers.iter().enumerate() {
                    if is_cancelled() {
                        return;
                    }
                    let built = marker_lanes(&data, mi, key.axes);
                    if index == 0 {
                        lanes = built;
                    } else {
                        more.push(built);
                    }
                    for (slot, other) in overlays.iter().enumerate().filter_map(|(i, o)| Some((i, o.as_deref()?))) {
                        let shift = (data.start_frame - other.start_frame) as f64;
                        let mut dashed = same_name(&data, mi, other)
                            .map_or_else(Vec::new, |found| marker_lanes(other, found, key.axes));
                        for point in dashed
                            .iter_mut()
                            .flat_map(|lane| std::sync::Arc::make_mut(&mut lane.runs).iter_mut())
                            .flatten()
                        {
                            point[0] += shift;
                        }
                        if slot == 1 {
                            third.push(dashed);
                        } else if index == 0 {
                            pair = Some(graph::Pair {
                                lanes: dashed,
                                shown: [true, true],
                            });
                        } else {
                            more_pairs.push(dashed);
                        }
                    }
                }
                if is_cancelled() {
                    return;
                }
                let gaps = if key.markers.len() > 1 {
                    merged(
                        key.markers
                            .iter()
                            .map(|&mi| data.markers[mi].gaps.as_slice()),
                    )
                } else {
                    data.markers[key.markers[0]].gaps.clone()
                };
                let mut names: Vec<_> = key
                    .markers
                    .iter()
                    .map(|&mi| data.markers[mi].name.clone())
                    .collect();
                if key.combined {
                    let mut curves = graph::conveniences::combine(std::iter::once(lanes).chain(more));
                    lanes = curves.next().unwrap();
                    more = curves.collect();
                    if let Some(p) = &mut pair {
                        let mut curves = graph::conveniences::combine(
                            std::iter::once(std::mem::take(&mut p.lanes)).chain(more_pairs),
                        );
                        p.lanes = curves.next().unwrap();
                        more_pairs = curves.collect();
                    }
                    third = graph::conveniences::combine(third.into_iter()).collect();
                    lanes[0].letter.clear();
                    names = names.into_iter().flat_map(|name| [name.clone(), name.clone(), name]).collect();
                }
                let _ = tx.send(PreparedMarkers {
                    key,
                    lanes,
                    more,
                    pair,
                    more_pairs,
                    third,
                    gaps,
                    names,
                });
                wake.request_repaint();
            });
            self.async_job = Some(MarkerJob { rx, cancel });
        }
        if let Some(job) = &self.async_job {
            match job.rx.try_recv() {
                Ok(result) => {
                    self.async_job = None;
                    if self.async_key.as_ref() == Some(&result.key) {
                        let count = result.key.markers.len();
                        self.lanes = result.lanes;
                        self.gaps = result.gaps;
                        self.drawn = graph::Drawn::default();
                        self.drawn.set_names(result.names);
                        self.drawn.set_marker_overlays(result.third);
                        if let Some(pair) = result.pair {
                            self.drawn.set_pair(Some(pair));
                        }
                        for lanes in result.more {
                            self.drawn.push_more(lanes);
                        }
                        for lanes in result.more_pairs {
                            self.drawn.push_more_pair(lanes);
                        }
                        self.built = count;
                        #[cfg(test)]
                        {
                            self.builds += 1;
                            if self.async_overlay.iter().any(Option::is_some) {
                                self.pair_builds += 1;
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.async_job = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.drawn.set_file_slots(shown);
    }

    /// Includes both topology and the subsequent pixel-column thinning worker. The caller
    /// may wait for this in headless captures without forcing work on the drawing thread.
    pub fn pending_arc(&self) -> bool {
        self.async_key.is_some()
            && (self.built == 0 || self.async_job.is_some() || self.drawn.background_pending())
    }

    pub fn preparing(&self) -> bool { self.pending_arc() }

    #[cfg(test)]
    pub(crate) fn probe(&mut self) -> &mut graph::Drawn { &mut self.drawn }

    /// Tests: curves are on screen, and whether they are the ones of this marker in this data.
    #[cfg(test)]
    pub(crate) fn painted(&self, data: &ViewData, marker: usize) -> Option<bool> {
        let runs = |lanes: &[Lane]| lanes.iter().map(|l| l.runs.clone()).collect::<Vec<_>>();
        (self.drawn.drew.solid > 0).then(|| runs(&self.lanes) == runs(&marker_lanes(data, marker, [true; 3])))
    }

    pub(crate) fn rest(&mut self) { self.drawn.rest(); }

    pub(crate) fn presence(&mut self) -> &mut Vec<graph::Presence> { &mut self.drawn.presence }

    #[cfg(test)]
    pub(crate) fn hold_marker_topology(&mut self) -> std::sync::mpsc::Sender<()> {
        let (release, gate) = std::sync::mpsc::channel();
        self.gate_marker_topology(gate);
        release
    }

    #[cfg(test)]
    pub(crate) fn gate_marker_topology(&mut self, gate: std::sync::mpsc::Receiver<()>) {
        assert!(self.topology_gate.replace(gate).is_none());
    }

    #[cfg(test)]
    pub(crate) fn marker_topology_pending(&self) -> bool {
        self.async_job.is_some() && self.lanes.is_empty()
    }

    /// A visible, retained pass must paint the installed topology and thinning together.
    #[cfg(test)]
    pub(crate) fn painted_marker_graph(&self, pass: u64) -> bool {
        self.async_key.as_ref().is_some_and(|key| self.built == key.markers.len())
            && self.drawn.complete_pass == Some(pass)
    }

    #[cfg(test)]
    pub(crate) fn marker_graph_state(&self) -> String {
        format!("topology={:?}, worker={}, installed markers={}, {}",
            self.async_key, self.async_job.is_some(), self.built, self.drawn.background_state())
    }

    /// Tests: the second file's lanes and shown state in the graph.
    #[cfg(test)]
    pub fn pair_now(&self) -> Option<&graph::Pair> {
        self.drawn.pair()
    }

    /// Tests: what the graph painted last.
    #[cfg(test)]
    pub fn drew(&self) -> &graph::Drew {
        &self.drawn.drew
    }

    /// Tests: how many markers' lanes and dashed lanes are built.
    #[cfg(test)]
    pub fn built(&self) -> (usize, usize) {
        (self.built, if self.async_overlay.iter().any(Option::is_some) { self.built } else { 0 })
    }

    pub fn get(&mut self) -> (&[Lane], &[(i64, i64)], &mut graph::Drawn) {
        let combined = self.async_key.as_ref().is_some_and(|key| key.combined);
        self.drawn.set_hover_force(self.hover_at.map(|i| if combined { i * 3 + 1 } else { i }));
        (&self.lanes, &self.gaps, &mut self.drawn)
    }
}
// Most markers one graph draws (v0.27.0): a box selection can take 40, but more curves than
/// this cannot be told apart and cost frame time. Those past it are left out, said in text
/// ("선택 23개 중 8개").
pub const GRAPH_MAX: usize = 8;

/// The markers the X / Y / Z graph draws (v0.27.0), for `primary` and the selection: every
/// selected marker in LABELS order (groups top to bottom, in each its markers), so the same
/// markers are always listed in the same order whatever order they were clicked in; at most
/// `GRAPH_MAX`, the first in that order. Also how many are selected (`primary` counted).
pub fn graphed(data: &ViewData, selected: &BTreeSet<usize>, primary: usize) -> (Vec<usize>, usize) {
    let n = data.markers.len();
    let wanted = |m: usize| m < n && (m == primary || selected.contains(&m));
    let mut out: Vec<usize> = Vec::new();
    for &m in data.groups.iter().flat_map(|g| &g.members) {
        if wanted(m) && !out.contains(&m) {
            out.push(m);
        }
    }
    // A marker in no group (none in real files): after the others, by number.
    let rest: Vec<usize> = selected.iter().copied().chain([primary]).filter(|&m| wanted(m) && !out.contains(&m)).collect::<BTreeSet<_>>().into_iter().collect();
    out.extend(rest);
    let total = out.len();
    out.truncate(GRAPH_MAX);
    (out, total)
}

/// The names of a graph of several markers (`graph::Key`): name and whether it is tracked at
/// `frame`, in `graphed` order. Empty for one marker (its tag shows its name as before).
/// v0.29.0: no colour per marker any more (every curve in its lane's colour), so these are only
/// the names, written `LASI · LKNE · RKNE`.
pub fn graph_keys<'a>(data: &'a ViewData, markers: &[usize], frame: i64) -> Vec<graph::Key<'a>> {
    if markers.len() < 2 {
        return Vec::new();
    }
    markers
        .iter()
        .map(|&mi| {
            let m = &data.markers[mi];
            let name_color = if m.present(frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED };
            graph::Key { name: &m.name, name_color }
        })
        .collect()
}

/// Between two names of a graph of several markers (v0.29.0): `LASI · LKNE · RKNE`.
pub const NAME_SEP: &str = "·";

/// "선택 23개 중 8개": the graph draws `drawn` of `total` selected markers (`GRAPH_MAX`).
pub fn left_out_text(drawn: usize, total: usize) -> String {
    format!("Showing {drawn} of {total}")
}

/// The Comment bands of a marker graph (Comment plan step 6, `graph::Span`): the frames of each
/// Comment that names the graphed marker (by name, as the band strip and the COMMENTS pane do),
/// in list order, the selected one (`View::picked`) marked. Comments without markers are not
/// here (they are about the whole frame; the band strip shows them). Made again only when the
/// file, the marker, the comment list (`Comments::revision`: add / edit / delete / undo) or the
/// selected Comment changes, so a frame only paints the few bands in view.
#[derive(Default)]
pub struct SpanCache {
    key: Option<(usize, Vec<String>, u64, Option<u64>)>,
    spans: Vec<graph::Span>,
    /// How many times the bands were made (tests).
    #[cfg(test)]
    pub builds: usize,
}

impl SpanCache {
    /// One marker's bands (tests; the graphs use `get_many`).
    #[cfg(test)]
    pub fn get(&mut self, list: &Comments, file_id: usize, marker: &str, picked: Option<u64>) -> &[graph::Span] {
        self.get_many(list, file_id, &[marker], picked)
    }

    /// v0.27.0, a graph of several markers: one band for each Comment that names at least one
    /// of `markers` (once per Comment, however many of them it names).
    pub fn get_many(&mut self, list: &Comments, file_id: usize, markers: &[&str], picked: Option<u64>) -> &[graph::Span] {
        let fresh = match &self.key {
            Some((f, m, r, p)) => *f != file_id || !m.iter().map(String::as_str).eq(markers.iter().copied()) || *r != list.revision() || *p != picked,
            None => true,
        };
        if fresh {
            self.key = Some((file_id, markers.iter().map(|m| (*m).to_owned()).collect(), list.revision(), picked));
            self.spans = list
                .list()
                .iter()
                .filter(|c| c.markers.iter().any(|m| markers.contains(&m.as_str())))
                .map(|c| graph::Span { start: c.start, end: c.end, picked: picked == Some(c.id) })
                .collect();
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
        &self.spans
    }
}

/// The device of force plate `pi` (`DeviceView::plate`), when it has channels.
fn plate_device(data: &ViewData, pi: usize) -> Option<&DeviceView> {
    data.devices.iter().find(|d| d.plate == Some(pi) && !d.channels.is_empty())
}

/// Lanes plate `pi`'s graph can show (`graph_float::PLATE_LANES`): its device's channels 0..6
/// (Fx · Fy · Fz · Mx · My · Mz; a device with fewer channels offers fewer lanes). Without a
/// device only Fz (`PlateView::fz`).
pub fn plate_offer(data: &ViewData, pi: usize) -> LaneSet {
    plate_device(data, pi).map_or(LaneSet::only(FZ_CHANNEL), |d| LaneSet::first(d.channels.len()))
}

/// Lanes of a chosen force plate's graph (`graph_float::Kind::Plate`). Each channel's lane is
/// built once per (file, plate, channel), when it is first shown, and kept while that plate
/// stays: choosing one more lane builds only that one, and a lane taken away is kept for later.
/// What the graph worked out (`graph::Drawn`) is worked out again only when the lanes change.
/// Call it only once the forces are in (`ViewData::analog_pending` false).
#[derive(Default)]
pub struct PlateCache {
    processing_key: (usize, bool),
    processing_source: Option<std::sync::Arc<device_filter::Output>>,
    key: Option<(usize, usize)>,
    /// The lanes in `lanes`.
    set: LaneSet,
    /// Shown lanes, top to bottom (channel order), and per lane its channel and its frames
    /// without a value.
    lanes: Vec<Lane>,
    shown: Vec<(usize, Vec<(i64, i64)>)>,
    /// Lanes built before and not shown now: (channel, lane, frames without a value).
    kept: Vec<(usize, Lane, Vec<(i64, i64)>)>,
    /// Frames where a shown lane has no value (red marks of the frame bar).
    gaps: Vec<(i64, i64)>,
    pub(in crate::ui) drawn: graph::Drawn,
    /// How many lanes were built (tests: once per file, plate and channel).
    #[cfg(test)]
    pub builds: usize,
}

impl PlateCache {
    /// The lanes `set` (`LaneSet::shown`) of plate `pi`, the frames where one of them has no
    /// value, and what the graph worked out for them.
    pub fn get(&mut self, data: &ViewData, file_id: usize, pi: usize, set: LaneSet) -> (&[Lane], &[(i64, i64)], &mut graph::Drawn) {
        self.get_processed(data,file_id,pi,set,&Display::default())
    }

    pub fn get_processed(&mut self,data:&ViewData,file_id:usize,pi:usize,set:LaneSet,display:&Display)->(&[Lane],&[(i64,i64)],&mut graph::Drawn) {
        let processing_key=(display.output.as_ref().map_or(0,|v|std::sync::Arc::as_ptr(v) as usize),display.show_raw);
        let previous_drawn = (self.key.is_some() && self.processing_key != processing_key && (self.processing_key.0!=0 || processing_key.0!=0)).then(||std::mem::take(&mut self.drawn));
        if self.processing_key != processing_key {
            crate::platform::work_queue::drop_later(Some(std::mem::take(self)));
            self.processing_key=processing_key;
        }
        if self.key != Some((file_id, pi)) {
            *self = PlateCache { processing_key, processing_source:display.output.clone(), key: Some((file_id, pi)), set: LaneSet(0), #[cfg(test)] builds: self.builds, ..PlateCache::default() };
        }
        if self.set != set {
            let mut pool: Vec<(usize, Lane, Vec<(i64, i64)>)> = self.shown.drain(..).zip(self.lanes.drain(..)).map(|((ch, gaps), lane)| (ch, lane, gaps)).collect();
            pool.append(&mut self.kept);
            for ch in set.iter() {
                let (lane, gaps) = match pool.iter().position(|p| p.0 == ch) {
                    Some(at) => {
                        let (_, lane, gaps) = pool.swap_remove(at);
                        (lane, gaps)
                    }
                    None => {
                        let (mut lane,gaps)=self.build(data,pi,ch);
                        if let Some(signal)=display.output.as_ref().and_then(|o|o.channels.get(ch)){lane.runs=signal.runs.clone();}
                        (lane,gaps)
                    },
                };
                let mut lane=lane;
                lane.color=PLATE_LANES[ch].1;
                if let Some(signal)=display.output.as_ref().and_then(|o|o.channels.get(ch)){lane.runs=signal.runs.clone();}
                self.lanes.push(lane);
                self.shown.push((ch, gaps));
            }
            self.kept = pool;
            self.gaps = merged(self.shown.iter().map(|(_, g)| g.as_slice()));
            self.drawn = graph::Drawn::default();
            // Tests draw the graph of an unfiltered plate in one frame.
            #[cfg(test)]
            if display.output.is_none() && previous_drawn.is_none() { self.drawn = graph::Drawn::inline(); }
            if display.output.is_some() && display.show_raw {
                let raw:Vec<_>=set.iter().map(|ch|self.build(data,pi,ch).0).collect();
                let processed=std::mem::replace(&mut self.lanes,raw);
                for lane in &mut self.lanes {lane.color=lane.color.gamma_multiply(0.22);}
                self.drawn.push_more(processed);
            }
            self.set = set;
        }
        if self.processing_source.as_ref().map(std::sync::Arc::as_ptr)!=display.output.as_ref().map(std::sync::Arc::as_ptr) {self.processing_source=display.output.clone();}
        if let Some(mut previous)=previous_drawn {previous.retarget_background(std::mem::take(&mut self.drawn));self.drawn=previous;}
        (&self.lanes, &self.gaps, &mut self.drawn)
    }

    /// Lane of channel `ch` of plate `pi` and its frames without a value. Units are not
    /// verified in this project: no unit text (as in the devices pane).
    fn build(&mut self, data: &ViewData, pi: usize, ch: usize) -> (Lane, Vec<(i64, i64)>) {
        #[cfg(test)]
        {
            self.builds += 1;
        }
        let (runs, gaps) = match plate_device(data, pi).and_then(|d| d.channels.get(ch)) {
            Some(channel) => (channel.signal.runs.clone(), channel.signal.gaps.as_ref().clone()),
            None if ch == FZ_CHANNEL => {
                let signal = &data.plates[pi].fz_signal;
                (signal.runs.clone(), signal.gaps.as_ref().clone())
            }
            None => (std::sync::Arc::default(), Vec::new()),
        };
        let (letter, color) = PLATE_LANES[ch];
        (Lane { letter: letter.to_owned(), color, runs, unit: "" }, gaps)
    }
}

/// Frame ranges of several lists as one sorted list without overlaps.
pub(in crate::ui) fn merged<'a>(lists: impl Iterator<Item = &'a [(i64, i64)]>) -> Vec<(i64, i64)> {
    let mut all: Vec<(i64, i64)> = lists.flatten().copied().collect();
    all.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(all.len());
    for (a, b) in all {
        match out.last_mut() {
            Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub(in crate::ui) fn marker_lanes(data: &ViewData, mi: usize, axes: [bool; 3]) -> Vec<Lane> {
    let mut span=crate::platform::bench_timing::span("marker.topology");span.counts(||(data.markers[mi].n_samples*3,0));
    let m = &data.markers[mi];
    let t = &data.take.trajectories[m.traj];
    // Motive Graph View shows millimetres; file units assumed metres (unverified).
    let to_mm = data.unit_scale as f64 * 1000.0;
    let mut lanes = Vec::new();
    for (axis, (letter, color)) in [("X", theme::AXIS_X), ("Y", theme::AXIS_Y), ("Z", theme::AXIS_Z)].into_iter().enumerate().filter(|&(axis, _)| axes[axis]) {
        let mut runs = Vec::new();
        let mut k = 0usize;
        for &(s, e) in &m.segments {
            let n = (e - s + 1) as usize;
            #[cfg(test)]
            graph::samples_read::add(n);
            runs.push((0..n).map(|j| [t.frames[k + j] as f64, t.xyz[k + j][axis] as f64 * to_mm]).collect());
            k += n;
        }
        lanes.push(Lane { letter: letter.to_owned(), color, runs: runs.into(), unit: "mm" });
    }
    lanes
}
