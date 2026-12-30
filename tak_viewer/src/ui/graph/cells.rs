//! GRAPH pane: a toolbar, a foldable list of what the file has, and one to sixteen cells.
//!
//! `State` belongs to one view: its arrangement (`Arrangement`, undoable) and per cell the
//! prepared curves and the value zoom (`Runtime`, neither saved nor undoable). All cells of a
//! view share one time extent (`graph::tracks::graph_id`), the frame and the yellow range.
//!
//! One pass of `show`: toolbar and list, then `input` of every visible cell and strip, one
//! `follow`, then `paint` of every visible cell. So no cell paints an older extent. What the
//! mouse asked for (`Edit`) changes the arrangement once, after the drawing.
//!
//! Only a visible cell asks for EMG samples or prepares curves. The list reads metadata only.
mod content;
mod controls;
mod cop;
mod filter;

pub(super) use self::content::CellGraph;

use self::content::{cell_name, chip_text, common_badge, device_title, display_badge, Content, CurveGraph, PlateLoads, Shown};
use self::cop::FloorMap;
use crate::model::action_source::{ActionSource, Via};
use crate::ui::action_queue::{ui_action_from, view_source, widget_source};
use self::controls::{elided, filter_box, list, toolbar};
use crate::ui::{
    graph::{self, conveniences::ValueZoom, lanes::{LaneCache, SpanCache}, tracks},
    graph_float::LaneSet,
    key_focus::{self, Target},
    panels::Action,
    playback, theme,
};
use crate::{
    body_curves::{Curves, Joints, Source},
    device_filter::{Display, SharedFilters},
    graph_cells::{self as model, Cell, ChannelNames, Clicked, CopView, Joint, Layout, MarkerLookup, Open, Side},
    model::plates::{self, Ticks},
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, Ui,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    sync::Arc,
};
use tak_core::{
    biomech::{direction::Horizontal, display_angles::MissingMarkers},
    comments::Comments, view_data::ViewData,
};

// For the tests below this module.
#[cfg(test)]
use crate::{device_filter, graph_cells::Axes};

/// Name row above each plot.
const CHIP_H: f32 = 18.0;
const GAP: egui::Vec2 = vec2(4.0, 3.0);
/// The list is this wide, and wider in a wide pane: the names of force plates lie beside six columns.
const LIST_W: std::ops::RangeInclusive<f32> = 190.0..=232.0;
/// A button beside a cell name without its word, and the least a name keeps.
const MARK_W: f32 = 16.0;
const MIN_NAME_W: f32 = 14.0;
/// Between toolbar buttons.
const TOOL_GAP: f32 = 4.0;
const MARKER_DOT: Color32 = Color32::from_rgb(0x66, 0xd0, 0xf0);
const EMG_DOT: Color32 = Color32::from_rgb(192, 128, 192);
/// The COM ball of the 3D view.
const BODY_DOT: Color32 = Color32::from_rgb(255, 154, 60);
const AXES: [(&str, Color32); 3] = [("X", theme::AXIS_X), ("Y", theme::AXIS_Y), ("Z", theme::AXIS_Z)];
/// The button and the tag that says it turned something: AP and ML of the COM cell follow the walk.
const AUTO_DIR: &str = "auto dir";
const BADGE_BG: Color32 = Color32::from_rgb(9, 71, 113);
const BUTTON_BG: Color32 = Color32::from_gray(54);
const NOTHING_PICKED: &str = "Pick a marker in 3D or Labeling to see its graph.";
const EMPTY_PANE: &str = "Click a name in the list (▶) or drag it here.";
const STRIP_TIP: &str = "V/B flags · Right drag ↔ time ↕ values";

/// What undo puts back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub layout: Option<Layout>,
    pub list_open: bool,
    pub enlarged: Option<usize>,
}

/// Said in the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    Changed(&'static str),
    Refused(&'static str),
}

#[derive(Default)]
pub struct State {
    /// `None` until the file's devices are known (`Layout::first`).
    pub layout: Option<Layout>,
    pub list_open: bool,
    /// Place of the one cell shown alone.
    pub enlarged: Option<usize>,
    pub note: Option<Note>,
    /// Buttons beside the cell names in the last pass: cell, button, place.
    #[cfg(test)]
    marks: Vec<(usize, &'static str, Rect)>,
    /// Popup menus whose button was drawn in this pass, and the one of them that was open.
    menus: Vec<Id>,
    menu_open: Option<Id>,
    /// Places of the marker and Tracks cells on screen.
    on_screen: Vec<usize>,
    /// The egui pass that drew it last (`hidden`).
    drawn_in: u64,
    /// A visible cell needs samples of a device that is no force plate.
    pub request_emg: bool,
    /// A COM cell is on screen, so its worker has to run.
    pub com_shown: bool,
    /// The same for a joint-angle cell.
    pub angles_shown: bool,
    /// Joint selected by its graph chip for the anatomy display.
    pub joint_focus: Option<(Joint, Side)>,
    /// A visible Body cell, or one of added plates, has no result yet.
    body_waiting: bool,
    /// Values of the combined and COP cells.
    plates: plates::Cache,
    /// The file's front-back axis, once COM told it (`Cell::Com`).
    pub front: Option<Horizontal>,
    /// `--hover`, `--bench-hover`: as if the pointer were on this marker's curve.
    pub hover: Option<usize>,
    /// `--graph-open`: drawn open once.
    pub open: Option<Open>,
    runtimes: Vec<Option<Runtime>>,
    /// Frame strip shared by the grid.
    strip: graph::Strip,
    /// Places drawn last.
    visible: Vec<usize>,
    /// Value lanes actually offered by each cell on the last draw.
    value_lanes: [usize; model::MAX_CELLS],
    spans: SpanCache,
    lookup: MarkerLookup,
    /// Closed groups of the list, and its open plate and device rows.
    pub(crate) closed_groups: [bool; 4],
    pub(crate) expanded: HashSet<usize>,
    pub(crate) list_scroll: f32,
    save_name: Option<String>,
    focus_name: bool,
    filter: Option<FilterBox>,
    #[cfg(test)]
    topology_gate: Option<std::sync::mpsc::Receiver<()>>,
}

/// Curves and value zoom of one cell. They move with the cell when its place changes.
struct Runtime {
    cell: Cell,
    zoom: ValueZoom,
    body: Body,
}
enum Body {
    Markers(Box<LaneCache>),
    Device(Option<Box<CellGraph>>),
    Curves(Option<Box<CurveGraph>>),
    Floor(Box<FloorMap>),
    Tracks,
}
impl Runtime {
    fn new(cell: &Cell) -> Self {
        Self {
            cell: cell.clone(),
            zoom: ValueZoom::default(),
            body: match cell {
                Cell::Selected { .. } | Cell::Marker { .. } | Cell::Combined => Body::Markers(Default::default()),
                Cell::Tracks => Body::Tracks,
                Cell::Cop { view: CopView::Floor, .. } => Body::Floor(Default::default()),
                Cell::Com { .. } | Cell::Joint { .. } | Cell::PlateSum { .. } | Cell::Cop { .. } => Body::Curves(None),
                _ => Body::Device(None),
            },
        }
    }
}

struct FilterBox {
    /// Devices of the group whose badge opened it, and the one shown.
    devices: Vec<usize>,
    shown: usize,
    at: egui::Pos2,
    /// A field or a list of the box had the keyboard in the last frame: Esc is for that.
    busy: bool,
}

/// One gesture on the arrangement = one undo step.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Click(Cell),
    /// The name of a joint: both sides.
    Joint(Joint),
    Close(usize),
    Reshape(usize, usize),
    Load(Layout),
    Fill(usize),
    FillJoints,
    Drop(usize, Vec<Cell>),
    Move(usize, usize),
    Lanes(usize, LaneSet),
    /// `Time | Floor` of a COP cell.
    Cop(usize, CopView),
    Enlarge(Option<usize>),
    List(bool),
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Edit) = |action| match action {
    Edit::Click { .. } | Edit::Joint { .. } | Edit::Close { .. } | Edit::Reshape { .. }
    | Edit::Load { .. } | Edit::Fill { .. } | Edit::FillJoints { .. } | Edit::Drop { .. }
    | Edit::Move { .. } | Edit::Lanes { .. } | Edit::Cop { .. } | Edit::Enlarge { .. } | Edit::List { .. } => (),
};

#[derive(Clone)]
struct Payload {
    label: String,
    items: Vec<Cell>,
    from: Option<usize>,
}

pub enum Preset {
    Save(Layout),
    Delete(usize),
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Preset) = |action| match action {
    Preset::Save { .. } | Preset::Delete { .. } => (),
};

/// What the pane shows, from the view and the settings.
pub struct Pane<'a> {
    /// How playback moves the current frame.
    pub flow: graph::Flow,
    pub slot: usize,
    pub file_id: usize,
    pub data: &'a Arc<ViewData>,
    pub frame: i64,
    pub selected: &'a BTreeSet<usize>,
    pub primary: Option<usize>,
    /// Markers of the cells that follow the selection (or its lock), and how many there are.
    pub graphed: (Vec<usize>, usize),
    /// Markers selected now: rows of the list.
    pub offered: Vec<usize>,
    pub locked: bool,
    pub overlays: [Option<(&'a Path, &'a Arc<ViewData>)>; 2],
    pub shown: [bool; 3],
    pub comments: &'a Comments,
    pub picked: Option<u64>,
    pub range: &'a mut Option<(i64, i64)>,
    pub tracks: &'a mut tracks::State,
    pub chosen_plate: Option<usize>,
    pub emg_failure: Option<&'a str>,
    pub com: Source<'a>,
    /// AP and ML of `com` follow the walking direction.
    pub auto_dir: bool,
    pub joints: Joints<'a>,
    /// Markers without which a joint has no angle, `[side][joint]`. `None`: nothing calculated them.
    pub missing: Option<&'a [[MissingMarkers; 3]; 2]>,
    pub focus_joints: bool,
    pub filters: &'a SharedFilters,
    /// Force plates ticked in the `Combine` column.
    pub ticks: &'a Ticks,
    /// `Minimum force` of the settings.
    pub minimum_force: Option<f32>,
    pub names: &'a ChannelNames,
    pub recording: bool,
    /// No held M and no open Comment edit.
    pub enabled: bool,
    pub start: &'a dyn Fn() -> Layout,
    pub presets: &'a dyn Fn() -> Vec<Layout>,
}

#[derive(Default)]
pub struct Out {
    pub action_source: Option<ActionSource>,
    pub action: Option<Action>,
    pub toggle_lock: bool,
    pub fit: bool,
    /// Merge Up = true.
    pub merge: Option<bool>,
    pub click: Option<tracks::Click>,
    pub preset: Option<Preset>,
    pub edit: Option<Edit>,
    /// `Pick Static…` of a joint-angle cell.
    pub pick_static: bool,
    /// `auto dir` was clicked: on or off now.
    pub auto_dir: Option<bool>,
    /// A tick of the `Combine` column was clicked: device title, on or off now.
    pub combine: Option<(String, bool)>,
}

impl State {
    pub(crate) fn log_boxes(&self) -> (Option<usize>, bool) {
        (self.filter.as_ref().map(|f| f.shown), self.save_name.is_some())
    }

    pub fn arrangement(&self) -> Arrangement {
        Arrangement { layout: self.layout.clone(), list_open: self.list_open, enlarged: self.enlarged }
    }
    /// Compared every frame, so without copies.
    pub fn is(&self, a: &Arrangement) -> bool {
        self.layout == a.layout && self.list_open == a.list_open && self.enlarged == a.enlarged
    }
    fn retain_joint_focus(&mut self) {
        if let Some((joint, side)) = self.joint_focus {
            if !self.layout.as_ref().is_some_and(|layout| layout.cells.contains(&Some(Cell::Joint { joint, side }))) {
                self.joint_focus = None;
            }
        }
    }
    /// Another file in the view. An open list stays open.
    pub fn reset(&mut self) {
        let next = Self { list_open: self.list_open, ..Self::default() };
        crate::platform::work_queue::drop_later(Some(std::mem::replace(self, next)));
    }

    /// The cell last drawn at this place. The arrangement may be another one by now.
    pub fn drawn_cell(&self, at: usize) -> Option<&Cell> {
        self.runtimes.get(at)?.as_ref().map(|runtime| &runtime.cell)
    }

    /// The cell on screen that follows the selection: `Selected`, else `Combined`, else `Tracks`.
    pub fn following_cell(&self) -> Option<(usize, &Cell)> {
        let rank = |cell: &Cell| match cell { Cell::Selected { .. } => Some(0), Cell::Combined => Some(1), Cell::Tracks => Some(2), _ => None };
        self.on_screen.iter().filter_map(|&at| { let cell = self.drawn_cell(at)?; Some((rank(cell)?, at, cell)) })
            .min_by_key(|(rank, at, _)| (*rank, *at)).map(|(_, at, cell)| (at, cell))
    }

    /// Cells that are not on screen: all but these places (`graph::Drawn::rest`).
    pub fn rest(&mut self, shown: &[usize]) {
        for (at, runtime) in self.runtimes.iter_mut().enumerate() {
            match runtime.as_mut().filter(|_| !shown.contains(&at)).map(|r| &mut r.body) {
                Some(Body::Markers(cache)) => cache.rest(),
                Some(Body::Device(Some(graph))) => graph.drawn.rest(),
                Some(Body::Curves(Some(graph))) => graph.drawn.rest(),
                _ => {}
            }
        }
    }

    /// The pane is not on screen: nothing is asked for.
    pub fn off_screen(&mut self) {
        self.rest(&[]);
        self.com_shown = false;
        self.angles_shown = false;
        self.body_waiting = false;
    }

    /// A menu whose button is gone (no room, its cell replaced) is not drawn, so it could not
    /// close itself, and an open menu keeps every key.
    fn close_lost_menu(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.menu_open.take().filter(|id| !self.menus.contains(id)) {
            ctx.memory_mut(|m| if m.is_popup_open(id) { m.close_popup() });
        }
        self.menu_open = self.menus.iter().copied().find(|&id| ctx.memory(|m| m.is_popup_open(id)));
    }

    /// Not drawn in the frame that just laid out the panels.
    pub fn hidden(&self, ctx: &egui::Context) -> bool {
        self.drawn_in != ctx.cumulative_pass_nr()
    }

    /// The curves on screen are not all as they will be.
    pub fn preparing(&self) -> bool {
        self.body_waiting || self.visible.iter().filter_map(|&at| self.runtimes.get(at)?.as_ref()).any(|cell| match &cell.body {
            Body::Markers(cache) => cache.preparing(),
            Body::Device(graph) => graph.as_ref().is_some_and(|g| g.drawn.background_pending()),
            Body::Curves(graph) => graph.as_ref().is_some_and(|g| g.drawn.background_pending()),
            Body::Floor(map) => map.preparing(),
            Body::Tracks => false,
        })
    }
    /// Per place, how often its lanes were painted with and without their curves, since the last call.
    pub fn take_presence(&mut self) -> Vec<(usize, Vec<graph::Presence>)> {
        self.runtimes.iter_mut().enumerate().filter_map(|(at, cell)| Some((at, match &mut cell.as_mut()?.body {
            Body::Markers(cache) => std::mem::take(cache.presence()),
            Body::Device(Some(graph)) => std::mem::take(&mut graph.drawn.presence),
            Body::Curves(Some(graph)) => std::mem::take(&mut graph.drawn.presence),
            _ => return None,
        }))).collect()
    }
    /// Cells with a graph, and those of them that show a finished filter result.
    pub fn ready_cells(&self) -> (usize, usize) {
        let graphs = self.runtimes.iter().flatten().filter(|cell| !matches!(cell.body, Body::Device(None) | Body::Curves(None)));
        let filtered = graphs.clone().filter(|cell| matches!(&cell.body, Body::Device(Some(g)) if g._display.output.is_some()));
        (graphs.count(), filtered.count())
    }

    pub fn zoomed(&self) -> bool {
        self.runtimes.iter().flatten().any(|cell| !cell.zoom.is_auto())
    }

    pub(crate) fn drawn_value_lanes(&self, at: usize) -> usize {
        self.value_lanes.get(at).copied().unwrap_or_default()
    }
    pub fn reset_zoom(&mut self) {
        for cell in self.runtimes.iter_mut().flatten() { cell.zoom = ValueZoom::default(); }
    }
    /// Value zoom of every place, for the action log.
    pub fn zoom_scales(&self) -> [[f64; graph::conveniences::MAX_LANES]; model::MAX_CELLS] {
        std::array::from_fn(|at| self.runtimes.get(at).and_then(Option::as_ref).map_or(ValueZoom::default().scales(), |cell| cell.zoom.scales()))
    }
    pub fn zoom_mut(&mut self, at: usize) -> Option<&mut ValueZoom> {
        let cells = self.layout.as_ref()?.cells.clone();
        self.sync(&cells);
        Some(&mut self.runtimes.get_mut(at)?.as_mut()?.zoom)
    }
    pub fn magnify(&mut self, by: f64) {
        for at in 0..model::MAX_CELLS {
            if let Some(zoom) = self.zoom_mut(at) { zoom.magnify(by); }
        }
    }

    /// Change the arrangement. Nothing changes on a refusal, only its note is shown.
    pub fn apply(&mut self, data: &ViewData, edit: Edit) {
        match edit {
            Edit::List(open) => return self.list_open = open,
            Edit::Enlarge(at) => {
                self.value_lanes.fill(0);
                return self.enlarged = at;
            }
            _ => {}
        }
        let Some(before) = &self.layout else { return };
        let mut next = before.clone();
        let edit_at = if let Edit::Drop(at, _) = &edit { Some(*at) } else { None };
        let note = match edit {
            Edit::Click(cell) => match next.click(&cell) {
                Ok(Clicked::Added(_)) => "Cell added",
                Ok(Clicked::Closed(_)) => "Cell closed",
                Ok(Clicked::Lines(_)) => "Lines changed",
                Err(refused) => return self.note = Some(Note::Refused(refused)),
            },
            Edit::Joint(joint) => match next.click_joint(joint) {
                Ok(Clicked::Closed(_)) => "Cells closed",
                Ok(_) => "Cells added",
                Err(refused) => return self.note = Some(Note::Refused(refused)),
            },
            Edit::Close(at) => { next.close(at); "Cell closed" }
            Edit::Reshape(rows, cols) => { next.reshape(rows, cols); "Shape changed" }
            Edit::Load(layout) => { next = layout; "Layout loaded" }
            Edit::Fill(di) => { next.fill_grid(data, di); "Grid filled" }
            Edit::FillJoints => { next.fill_joints(); "Grid filled" }
            Edit::Drop(at, items) => {
                let replaced = next.cells.get(at).is_some_and(Option::is_some);
                next.drop_on(at, &items);
                if replaced { "Cell replaced" } else { "Cell placed" }
            }
            Edit::Move(from, to) => {
                let swapped = next.cells.get(to).is_some_and(Option::is_some);
                next.move_cell(from, to);
                if swapped { "Cells swapped" } else { "Cell moved" }
            }
            Edit::Lanes(at, set) => {
                if let Some(Some(Cell::Plate { lanes, .. })) = next.cells.get_mut(at) { *lanes = set; }
                "Lines changed"
            }
            Edit::Cop(at, shown) => {
                if let Some(Some(Cell::Cop { view, .. })) = next.cells.get_mut(at) { *view = shown; }
                "View changed"
            }
            Edit::List(_) | Edit::Enlarge(_) => return,
        };
        if next == *before { return; }
        self.value_lanes.fill(0);
        // The enlarged cell stays so wherever it moves. A new cell ends it.
        let dropped_on = |was| matches!(edit_at, Some(at) if at == was);
        self.enlarged = self.enlarged.and_then(|was| {
            let filled = |l: &Layout| l.cells.iter().flatten().count();
            let from = model::moved(&before.cells, &next.cells);
            let stays = filled(&next) > 1 && filled(&next) <= filled(before);
            from.iter().position(|&f| f == Some(was)).or(dropped_on(was).then_some(was)).filter(|_| stays)
        });
        self.layout = Some(next);
        self.retain_joint_focus();
        self.note = Some(Note::Changed(note));
    }

    /// Runtimes for these cells. The same cell keeps its curves and zoom wherever it is now.
    fn sync(&mut self, cells: &[Option<Cell>]) {
        if self.runtimes.len() == cells.len()
            && self.runtimes.iter().map(|r| r.as_ref().map(|r| &r.cell)).eq(cells.iter().map(Option::as_ref)) {
            return;
        }
        let mut old = std::mem::take(&mut self.runtimes);
        let places: Vec<_> = old.iter().map(|r| r.as_ref().map(|r| r.cell.clone())).collect();
        self.runtimes = model::moved(&places, cells).into_iter().zip(cells).map(|(from, cell)| {
            let cell = cell.as_ref()?;
            let mut runtime = from.and_then(|from| old[from].take()).unwrap_or_else(|| Runtime::new(cell));
            if runtime.cell != *cell {
                runtime.zoom.follow_lines(&runtime.cell.lines(), &cell.lines());
                if runtime.cell.is_floor() != cell.is_floor() {
                    crate::platform::work_queue::drop_later(Some(std::mem::replace(&mut runtime.body, Runtime::new(cell).body)));
                }
                runtime.cell = cell.clone();
            }
            Some(runtime)
        }).collect();
        crate::platform::work_queue::drop_later(Some(old));
        #[cfg(test)]
        if let Some(gate) = self.topology_gate.take() { self.gate_first(gate); }
    }

    /// The whole of what `--graph-cells`, `--graph-list`, `--graph-enlarge`, `--graph-open` ask.
    pub fn apply_probe(&mut self, probe: &model::GraphProbe, data: &ViewData) {
        if let Some(layout) = probe.layout(data) { self.layout = Some(layout); }
        self.list_open |= probe.list_open;
        self.enlarged = probe.enlarge;
        self.open = probe.open;
    }
    /// `--device-open`, `--device-chain`: this device's graphs and its filter box.
    pub fn open_device(&mut self, data: &ViewData, di: usize) {
        let cells: Vec<_> = model::items(data, di).into_iter().take(model::MAX_CELLS).collect();
        if !cells.is_empty() { self.layout = Some(Layout::stacked(cells)); }
        self.list_open = true;
        self.expanded.insert(di);
        self.filter = Some(FilterBox { devices: vec![di], shown: di, at: egui::Pos2::ZERO, busy: false });
    }

    pub(crate) fn take_overlay_warning(&mut self) -> bool {
        let mut warning = false;
        for runtime in self.runtimes.iter_mut().flatten() {
            if let Body::Markers(cache) = &mut runtime.body {
                warning |= std::mem::take(&mut cache.overlay_warning);
            }
        }
        warning
    }

    #[cfg(test)]
    pub(crate) fn markers(&self, at: usize) -> Option<&LaneCache> {
        match &self.runtimes.get(at)?.as_ref()?.body { Body::Markers(cache) => Some(cache), _ => None }
    }
    #[cfg(test)]
    pub(crate) fn device_drew(&self, at: usize) -> Option<&graph::Drew> {
        match &self.runtimes.get(at)?.as_ref()?.body { Body::Device(Some(g)) => Some(&g.drawn.drew), _ => None }
    }
    #[cfg(test)]
    pub(crate) fn curves_drew(&self, at: usize) -> Option<(&Arc<Curves>, &graph::Drew)> {
        match &self.runtimes.get(at)?.as_ref()?.body { Body::Curves(Some(g)) => Some((&g.curves, &g.drawn.drew)), _ => None }
    }
    #[cfg(test)]
    fn gate_first(&mut self, gate: std::sync::mpsc::Receiver<()>) {
        for cell in self.runtimes.iter_mut().flatten() {
            if let Body::Markers(cache) = &mut cell.body { cache.gate_marker_topology(gate); return; }
        }
        self.topology_gate = Some(gate);
    }
    /// The next marker cell to prepare waits until this is sent to.
    #[cfg(test)]
    pub(crate) fn hold_marker_topology(&mut self) -> std::sync::mpsc::Sender<()> {
        let (release, gate) = std::sync::mpsc::channel();
        self.gate_first(gate);
        release
    }
}

/// Cells in one column share the same plot edges.
struct Column {
    gutter: f32,
    /// Kept free on the right (scroll bar of Tracks rows).
    inset: f32,
    bottom_tracks: bool,
}

/// Cell rectangles of the pane.
struct Grid {
    area: Rect,
    rows: usize,
    cols: usize,
    /// Heights of the rows in units (`Layout::row_units`). Two units have the gap between them too.
    units: [usize; model::SIDE],
    /// The one cell shown, enlarged.
    alone: Option<usize>,
}
impl Grid {
    fn new(area: Rect, layout: &Layout, alone: Option<usize>) -> Self {
        let (rows, cols) = if alone.is_some() { (1, 1) } else { (layout.rows, layout.cols) };
        Self { area, alone, rows, cols, units: if alone.is_some() { [1; model::SIDE] } else { layout.row_units() } }
    }
    fn column_width(&self) -> f32 {
        let cols = self.cols as f32;
        ((self.area.width() - GAP.x * (cols - 1.0)) / cols).max(1.0)
    }
    /// Top and height of a row, from the top of the area.
    fn row(&self, row: usize) -> (f32, f32) {
        let sum = |rows: &[usize]| rows.iter().sum::<usize>() as f32;
        let units = sum(&self.units[..self.rows]);
        let unit = ((self.area.height() - graph::NAV_H - GAP.y * (units - 1.0)) / units).max(1.0);
        let own = self.units[row] as f32;
        (sum(&self.units[..row]) * (unit + GAP.y), own * unit + (own - 1.0) * GAP.y)
    }
    fn spot(&self, at: usize) -> (usize, usize) {
        if self.alone.is_some() { (0, 0) } else { (at / self.cols, at % self.cols) }
    }
    fn rect(&self, at: usize) -> Rect {
        let (row, col) = self.spot(at);
        let (width, (top, height)) = (self.column_width(), self.row(row));
        Rect::from_min_size(self.area.min + vec2(col as f32 * (width + GAP.x), top), vec2(width, height))
    }
}

/// The GRAPH pane of the view `p` tells about.
pub fn show(ui: &mut Ui, st: &mut State, p: Pane<'_>) -> Out {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.show"));
    let mut out = Out::default();
    if !ui.is_visible() { return out; }
    st.drawn_in = ui.ctx().cumulative_pass_nr();
    st.value_lanes.fill(0);
    st.menus.clear();
    st.on_screen.clear();
    #[cfg(test)] st.marks.clear();
    let area = ui.available_rect_before_wrap();
    // Delete is for the marker plots (`paint_cells`); the rest of the pane only takes F.
    key_focus::region(ui, area, Target::GraphTools(p.slot));
    if st.layout.is_none() { st.layout = Layout::first(&(p.start)(), p.data); }
    if let Source::Ready(curves) = p.com { st.front = curves.front; }
    // While force plates load, the last arrangement is drawn but not decided yet.
    let ready = st.layout.is_some();
    let layout = st.layout.clone().unwrap_or_else(|| {
        let mut layout = (p.start)();
        layout.normalize();
        layout
    }); // <=16 small names, never samples.
    let mut edit = None;
    ui.scope(|ui| {
        if !p.enabled || !ready { ui.disable(); }
        ui.spacing_mut().item_spacing = vec2(TOOL_GAP, 2.0);
        toolbar(ui, st, &p, &layout, &mut edit, &mut out);
    });
    let mut grid_area = Rect::from_min_max(pos2(area.left(), ui.cursor().top()), area.max);
    let mut outlined = None;
    if st.list_open {
        let width = (grid_area.width() * 0.42).clamp(*LIST_W.start(), *LIST_W.end()).min((grid_area.width() - 80.0).max(100.0));
        let rect = Rect::from_min_size(grid_area.min, vec2(width, grid_area.height()));
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt("graph_list").max_rect(rect), |ui| {
            if !p.enabled || !ready { ui.disable(); }
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            outlined = list(ui, st, &p, &layout, &mut edit, &mut out);
        });
        grid_area.min.x = rect.right() + 5.0;
        ui.painter().vline(rect.right() + 2.0, grid_area.y_range(), Stroke::new(1.0_f32, Color32::from_gray(60)));
    }
    cells(ui, st, p, &layout, ready, grid_area, outlined, &mut edit, &mut out);
    st.open = None;
    ui.advance_cursor_after_rect(area);
    if let Some(edit) = edit.filter(|_| ready) {
        // The data went with `p`; the caller applies it.
        out.edit = Some(edit);
    }
    out
}

// ───────────────────────────── Cells ─────────────────────────────

#[allow(clippy::too_many_arguments)]
fn cells(ui: &mut Ui, st: &mut State, p: Pane<'_>, layout: &Layout, ready: bool, area: Rect, outlined: Option<usize>, edit: &mut Option<Edit>, out: &mut Out) {
    let Pane { data, frame, file_id, slot, .. } = p;
    let filled = layout.cells.iter().flatten().count();
    let alone = st.enlarged.filter(|&at| filled > 1 && layout.cells.get(at).is_some_and(Option::is_some));
    let grid = Grid::new(area, layout, alone);
    st.sync(&layout.cells);
    let places: Vec<usize> = alone.map_or_else(|| (0..layout.cells.len()).collect(), |at| vec![at]);
    let extent = tracks::graph_id(file_id);
    let take = (data.start_frame, data.end_frame);
    // Measuring or thrown-away passes ask for no samples and start no worker.
    let drawing = !ui.is_sizing_pass() && !ui.ctx().will_discard();

    // What each visible cell shows. Only this asks for samples, filters and marker curves.
    let mut displays: HashMap<usize, Display> = HashMap::new();
    let mut shown = Vec::new();
    let (mut com_shown, mut angles_shown, mut body_waiting) = (false, false, false);
    for &at in &places {
        let Some(cell) = &layout.cells[at] else { continue };
        let rect = grid.rect(at);
        if !ui.is_rect_visible(rect) { continue; }
        let mut display = |di: usize| displays.entry(di).or_insert_with(|| {
            let mut guard = p.filters.lock().unwrap();
            let filter = guard.devices.entry(di).or_default();
            if drawing { filter.update(data, di, ui.ctx()); }
            filter.display()
        }).clone();
        let mut plates = None;
        let content = match cell {
            Cell::Tracks => Content::Tracks,
            Cell::Selected { .. } | Cell::Combined if p.graphed.0.is_empty() => Content::Text(NOTHING_PICKED),
            Cell::Selected { .. } | Cell::Combined => Content::Markers(p.graphed.0.clone()),
            Cell::Marker { .. } => match st.lookup.find(data, file_id, cell) {
                Some(marker) => Content::Markers(vec![marker]),
                None => Content::Text(st.lookup.why(cell)),
            },
            Cell::Com { .. } => {
                com_shown = true;
                body_waiting |= matches!(p.com, Source::Waiting);
                Content::body(p.com, "Calculating Center of Mass…", |curves| curves.of(cell.com_axes(curves.front)))
            }
            Cell::Joint { joint, side } => {
                angles_shown = true;
                let source = p.joints[*side as usize][*joint as usize];
                body_waiting |= matches!(source, Source::Waiting);
                Content::body(source, "Calculating joint angles…", |_| cell.lines())
            }
            _ if data.analog_pending => Content::Text("Loading force plates…"),
            Cell::PlateSum { .. } | Cell::Cop { .. } => match plates::of_cell(data, p.ticks, cell) {
                Err(text) => Content::Text(text),
                Ok(devices) => {
                    let shown: Vec<_> = devices.iter().map(|&di| display(di)).collect();
                    let start = drawing.then(|| (ui.ctx(), &shown[..], p.minimum_force));
                    let loads = st.plates.get(data, &devices, start);
                    body_waiting |= st.plates.waiting(&devices);
                    let content = match (&loads, cell) {
                        (None, _) => Content::Text("Calculating…"),
                        (Some(loads), Cell::Cop { view: CopView::Floor, .. }) => Content::Floor(loads.clone()),
                        (Some(loads), Cell::Cop { .. }) => Content::Curves { curves: loads.cop.clone(), places: cell.lines() },
                        (Some(loads), _) => Content::Curves { curves: loads.force.clone(), places: cell.lines() },
                    };
                    plates = Some(PlateLoads { devices, badge: common_badge(&shown), loads });
                    content
                }
            },
            _ => match cell.resolve(data) {
                None => Content::Text("Not in this file"),
                Some((di, _)) if data.devices[di].plate.is_none() && data.emg_pending => {
                    if p.emg_failure.is_none() && drawing { st.request_emg = true; }
                    Content::Text(if p.emg_failure.is_some() { "장치 자료를 읽지 못했어요." } else { "Loading EMG…" })
                }
                Some((di, channels)) => Content::Device { di, channels, display: display(di) },
            },
        };
        if drawing { st.prepare(ui, &p, at, cell, &content); }
        shown.push(Shown { at, cell: cell.clone(), rect, content, plates });
    }
    st.visible = shown.iter().map(|s| s.at).collect();
    if drawing {
        // The app starts the workers in its next frame.
        if com_shown && !st.com_shown || angles_shown && !st.angles_shown { ui.ctx().request_repaint(); }
        (st.com_shown, st.angles_shown, st.body_waiting) = (com_shown, angles_shown, body_waiting);
        // Also of cells behind an enlarged one, which come back at once.
        st.plates.keep(|devices| layout.cells.iter().flatten().any(|cell| {
            matches!(cell, Cell::PlateSum { .. } | Cell::Cop { .. }) && plates::of_cell(data, p.ticks, cell).is_ok_and(|of| of == devices)
        }));
    }

    let columns = columns(&grid, &shown);
    // A drag of a name or a chip over the cells: no plot takes the mouse.
    let probe = model::PROBE.get().and_then(|p| p.drag).filter(|(di, at)| *di < p.data.devices.len() && places.contains(at));
    let payload = egui::DragAndDrop::payload::<Payload>(ui.ctx())
        .or_else(|| probe.map(|(di, _)| Arc::new(Payload { label: device_title(p.data, di), items: model::items(p.data, di), from: None })));
    let pointer = probe.map(|(_, at)| grid.rect(at).center()).or_else(|| ui.input(|i| i.pointer.hover_pos()));
    let target = payload.as_ref().and(pointer).and_then(|p| places.iter().copied().find(|&at| grid.rect(at).contains(p)));

    // 1. The mouse in every cell and strip: one extent, one range.
    let mouse = crate::ui::action_queue::graph_pointer();
    let before = p.recording.then(|| (graph::action_log_extent(ui.ctx(), extent), *p.range, p.tracks.scroll_offset()));
    let mut goto = None;
    let mut inputs = Vec::new();
    for s in &shown {
        let column = &columns[grid.spot(s.at).1];
        let mut rows = None;
        let place = match &s.content {
            // The floor has no time axis: the mouse changes nothing there.
            Content::Text(_) | Content::NoStatic(_) | Content::Floor(_) => None,
            Content::Tracks => {
                let (body, band) = tracks_rects(s, &grid);
                rows = ui.add_enabled_ui(p.enabled && payload.is_none(), |ui| {
                    tracks::input(ui, tracks::Place { rows: body, band, gutter: column.gutter }, p.tracks, data, file_id, frame, p.primary, p.range)
                }).inner;
                None
            }
            Content::Markers(_) | Content::Device { .. } | Content::Curves { .. } => {
                let lanes = st.lane_count(s);
                if drawing { st.value_lanes[s.at] = lanes; }
                Some(graph::Place::cell(s.body().with_max_x(s.body().right() - column.inset), column.gutter, lanes))
            }
        };
        let input = place.map(|place| {
            let keep_out = if payload.is_some() { s.rect } else { Rect::NOTHING };
            let zoom = st.runtimes[s.at].as_mut().map(|r| &mut r.zoom);
            let input = graph::input(ui, extent, cell_id(extent, s.at), &place, keep_out, take, Some(frame), Some(p.range), zoom);
            if input.value_drag_lane.is_some() { view_source(ui.ctx(), slot, "graph_value", None, mouse); }
            goto = goto.or(input.goto);
            (place, input)
        });
        inputs.push((input, rows));
    }
    let bottom_tracks = columns.iter().any(|c| c.bottom_tracks);
    let bottom = area.bottom() - if grid.cols == 1 && bottom_tracks { playback::BAND_H } else { 0.0 };
    let row = Rect::from_x_y_ranges(area.x_range(), bottom - graph::NAV_H..=bottom);
    let strip = graph::Place::strip(row.with_max_x(row.right() - columns[grid.cols - 1].inset), columns[0].gutter, row.width());
    // With Tracks above it, the whole strip rests during held M or Comment editing.
    let input = ui.add_enabled_ui(p.enabled || !bottom_tracks, |ui| {
        graph::input(ui, extent, extent.with("strip"), &strip, Rect::NOTHING, take, Some(frame), Some(p.range), None)
    }).inner;
    input.resp.on_hover_text(STRIP_TIP);
    goto = goto.or(input.goto);
    key_focus::region(ui, row, Target::GraphStrip(slot));

    // 2. The current frame stays in view.
    let manual = p.recording.then(|| graph::action_log_extent(ui.ctx(), extent)).flatten();
    graph::follow(ui.ctx(), extent, take, frame);
    if let Some((time, range, scroll)) = before {
        if range != *p.range { view_source(ui.ctx(), slot, "range", None, mouse); }
        if scroll != p.tracks.scroll_offset() { view_source(ui.ctx(), slot, "graph_scroll", None, mouse); }
        let after = graph::action_log_extent(ui.ctx(), extent);
        if after != manual {
            view_source(ui.ctx(), slot, "graph_time", None, ActionSource::program());
            ui_action_from(ui.ctx(), ActionSource::program(), "graph_follow", "Followed frame",
                || serde_json::json!({"slot":slot, "frame":frame, "extent":after}));
        } else if time.is_some() && time != manual {
            view_source(ui.ctx(), slot, "graph_time", None, mouse);
        }
    }

    st.on_screen = shown.iter().filter(|s| matches!(s.content, Content::Markers(_) | Content::Tracks)).map(|s| s.at).collect();
    let drawn: Vec<usize> = shown.iter().map(|s| s.at).collect();
    st.rest(&drawn);

    // 3. Paint with the extent all of them left.
    let mut names: Vec<&str> = Vec::new();
    for s in &shown {
        if let Content::Markers(markers) = &s.content { names.extend(markers.iter().map(|&m| data.markers[m].name.as_str())); }
    }
    names.sort_unstable();
    names.dedup();
    if names.is_empty() { names.extend(p.graphed.0.iter().map(|&m| data.markers[m].name.as_str())); }
    let mut spans = std::mem::take(&mut st.spans);
    let bands = spans.get_many(p.comments, file_id, &names, p.picked);
    for (s, (input, rows)) in shown.iter().zip(inputs) {
        let mut values = graph::Parts::new();
        key_focus::region(ui, s.rect, Target::GraphCell(slot, s.at));
        if let Some((place, input)) = &input {
            if matches!(s.content, Content::Markers(_)) { key_focus::region(ui, place.plot(), Target::Graph(slot, s.at)); }
            values = st.paint(ui, s, place, input, &p, extent, bands);
            if let Content::Curves { curves, places } = &s.content { lane_hints(ui, s.at, place, curves, places); }
        } else if let Some(rows) = rows {
            let (body, band) = tracks_rects(s, &grid);
            key_focus::region(ui, body, Target::Graph(slot, s.at));
            key_focus::region(ui, band, Target::Graph(slot, s.at));
            if rows.click.is_some() { out.action_source = Some(mouse); out.click = rows.click; }
            tracks::paint(ui, p.tracks, rows, data, file_id, frame, p.selected, *p.range, p.comments, p.picked);
        } else if let Content::Floor(loads) = &s.content {
            st.paint_floor(ui, s, loads, &p, extent);
        } else if let Content::Text(text) = s.content {
            ui.painter().rect_filled(s.body(), 0.0, theme::GRAPH_BG);
            message(ui, s.body(), text);
        } else if let Content::NoStatic(text) = s.content {
            ui.painter().rect_filled(s.body(), 0.0, theme::GRAPH_BG);
            let id = ui.id().with(("pick static", s.at));
            let pick = ui.add_enabled_ui(p.enabled && payload.is_none(), |ui| no_static(ui, s.body(), id, text)).inner;
            if pick.clicked() {
                out.action_source = Some(widget_source(&pick, Via::Button));
                out.pick_static = true;
            }
        }
        if s.plates.as_ref().and_then(|plates| plates.loads.as_ref()).is_some_and(|loads| loads.no_load(frame)) {
            values.push(("No load".to_owned(), theme::TEXT_DIM));
        }
        chip_row(ui, st, s, &p, &values, filled > 1, alone.is_some(), ready && p.enabled, edit, out);
    }
    st.spans = spans;
    st.strip.paint(ui, &strip, extent, take, *p.range, (grid.cols > 1).then_some(frame));
    for &at in places.iter().filter(|&&at| layout.cells[at].is_none()) {
        let rect = grid.rect(at).shrink(1.0);
        dashed(ui, rect, if payload.is_some() { theme::ACCENT } else { Color32::from_gray(65) });
        message(ui, rect, if filled == 0 && at == 0 { EMPTY_PANE } else { "Drop here" });
    }
    if let Some(at) = outlined.filter(|at| places.contains(at)) { mark(ui, grid.rect(at)); }
    if let Some(payload) = &payload {
        if let Some(pointer) = pointer { drag_preview(ui, payload, pointer, target, &grid, layout, &p); }
        if ui.input(|i| i.pointer.any_released()) {
            // Taken here also when let go beside the cells: the drag is over.
            egui::DragAndDrop::take_payload::<Payload>(ui.ctx());
            if let Some(at) = target {
                out.action_source = Some(mouse);
                *edit = match payload.from {
                    Some(from) => (from != at).then_some(Edit::Move(from, at)),
                    None => Some(Edit::Drop(at, payload.items.clone())),
                };
            }
        }
    }
    if st.open == Some(Open::Filter) {
        let devices = shown.iter().map(Shown::devices).find(|devices| !devices.is_empty()).map(<[usize]>::to_vec);
        if let Some(devices) = devices { st.toggle_filter(&devices, area.min + vec2(20.0, 24.0)); }
    }
    // Opened by an option, not by a click on a badge.
    if let Some(open) = st.filter.as_mut().filter(|open| open.at == egui::Pos2::ZERO) { open.at = area.min + vec2(20.0, 24.0); }
    filter_box(ui, st, &p);
    st.close_lost_menu(ui.ctx());
    if out.action.is_none() && goto.is_some() { out.action_source = Some(mouse); out.action = goto.map(Action::GotoFrame); }
}

/// Key of a cell's own drags. The first one's is the extent's (benchmarks look it up).
fn cell_id(extent: Id, at: usize) -> Id {
    if at == 0 { extent } else { extent.with(("cell", at)) }
}

fn columns(grid: &Grid, shown: &[Shown<'_>]) -> Vec<Column> {
    let width = grid.column_width();
    (0..grid.cols).map(|col| {
        let mut inside = shown.iter().filter(|s| grid.spot(s.at).1 == col && matches!(s.content, Content::Tracks)).peekable();
        let tracks = inside.peek().is_some();
        Column {
            gutter: if tracks { tracks::name_width(width) } else { graph::gutter(width) },
            inset: if tracks { tracks::scroll_width() } else { 0.0 },
            bottom_tracks: inside.any(|s| grid.spot(s.at).0 + 1 == grid.rows),
        }
    }).collect()
}

/// Rows and band of a Tracks cell.
fn tracks_rects(s: &Shown<'_>, grid: &Grid) -> (Rect, Rect) {
    let body = s.body();
    let split = pos2(body.right(), body.bottom() - playback::BAND_H);
    let rows = Rect::from_min_max(body.min, split);
    // Only a single column can put its bottom band below the time strip.
    let bottom = if grid.cols == 1 && grid.spot(s.at).0 + 1 == grid.rows { grid.area.bottom() } else { body.bottom() };
    let band = Rect::from_x_y_ranges(body.x_range(), bottom - playback::BAND_H..=bottom);
    (rows, band)
}

/// Pointing at a lane's letter says which axis it is.
fn lane_hints(ui: &Ui, at: usize, place: &graph::Place, curves: &Curves, places: &[usize]) {
    let plot = place.plot();
    let size = vec2(place.gutter(), plot.height() / places.len().max(1) as f32);
    for (row, &lane) in places.iter().enumerate() {
        let about = curves.lanes[lane].about;
        if about.is_empty() || !size.x.is_normal() { continue; }
        let rect = Rect::from_min_size(pos2(plot.left() - size.x, plot.top() + row as f32 * size.y), size);
        ui.interact(rect, ui.id().with(("lane_about", at, lane)), Sense::hover()).on_hover_text(about);
    }
}

/// Text in the middle of a cell, on as many lines as it needs.
fn message(ui: &Ui, rect: Rect, text: &str) {
    let galley = ui.painter().layout(text.to_owned(), FontId::proportional(11.0), theme::TEXT_DIM, (rect.width() - 12.0).max(20.0));
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(rect.center() - galley.size() / 2.0, galley, theme::TEXT_DIM);
}

/// Why the static gives no angles, and `Pick Static…` below it. True when that was clicked.
fn no_static(ui: &Ui, rect: Rect, id: Id, text: &str) -> egui::Response {
    const GAP: f32 = 7.0;
    let font = FontId::proportional(11.0);
    let why = ui.painter().layout(text.to_owned(), font.clone(), theme::TEXT_DIM, (rect.width() - 12.0).max(20.0));
    let mut link = egui::text::LayoutJob::default();
    let format = egui::TextFormat { font_id: font, color: theme::ACCENT, underline: Stroke::new(1.0_f32, theme::ACCENT), ..Default::default() };
    link.append("Pick Static…", 0.0, format);
    let link = ui.painter().layout_job(link);
    // A cell too low for both keeps the link and tells the reason on hover.
    let both = why.size().y + GAP + link.size().y <= rect.height();
    let height = if both { why.size().y + GAP } else { 0.0 } + link.size().y;
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let mut top = rect.center() - vec2(0.0, height / 2.0);
    if both {
        painter.galley(top - vec2(why.size().x / 2.0, 0.0), why.clone(), theme::TEXT_DIM);
        top.y += why.size().y + GAP;
    }
    let place = Rect::from_min_size(top - vec2(link.size().x / 2.0, 0.0), link.size());
    painter.galley(place.min, link, theme::ACCENT);
    let response = ui.interact(place.expand2(vec2(6.0, 3.0)).intersect(rect), id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = "Same person and day, .tak or .takm";
    if both { response.on_hover_text(hover) } else { response.on_hover_text(format!("{text}\n{hover}")) }
}

/// A cell the list or a drag points at.
fn mark(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, 0.0, theme::ACCENT.gamma_multiply(0.10));
    ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5_f32, theme::ACCENT));
}

/// The row above a plot: name chip with ×, enlarge, plate lines, filter; at the right end the
/// value of a one-line cell or the merge buttons of Tracks.
#[allow(clippy::too_many_arguments)]
fn chip_row(ui: &mut Ui, st: &mut State, s: &Shown<'_>, p: &Pane<'_>, values: &graph::Parts, several: bool, enlarged: bool, ready: bool, edit: &mut Option<Edit>, out: &mut Out) {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.chip"));
    let row = s.chip_row();
    let painter = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
    painter.rect_filled(row, 0.0, theme::PANEL_BG);
    let hovered = ui.rect_contains_pointer(s.rect);
    let id = ui.id().with(("graph_chip", s.at));
    // The buttons beside the name have their room before the name gets the rest. What does not fit
    // as a word there is a mark of `MARK_W`.
    let badge = match (&s.content, &s.plates) {
        (Content::Device { display, .. }, _) => display_badge(display),
        (_, Some(plates)) => plates.badge.as_deref(),
        _ => None,
    };
    let devices = s.devices();
    let enlarges = ready && several && (hovered || enlarged);
    let filters = badge.is_some() || !devices.is_empty() && hovered;
    let narrow = row.width() < cop::NARROW_W;
    let switch = if let Cell::Cop { view, .. } = s.cell { Some(view) } else { None };
    let plate_lines = ready && hovered && matches!(&s.content, Content::Device { di, .. } if p.data.devices[*di].plate.is_some() && p.data.devices[*di].channels.len() > 1);
    let turned = matches!(&s.content, Content::Curves { curves, .. } if curves.turned);
    let marks = [enlarges, filters, plate_lines, turned].iter().filter(|on| **on).count() as f32 * (MARK_W + 4.0);
    // The switch must not move when the pointer comes: its neighbours always have their room.
    let marks = match switch {
        Some(_) if narrow => MARK_W + 4.0,
        Some(_) => cop::SWITCH_W + 4.0 + 2.0 * (MARK_W + 4.0),
        None => marks,
    };
    let mut right = row.right() - if switch.is_some() && narrow { 0.0 } else { 4.0 };
    if s.cell == Cell::Tracks {
        right = merge_buttons(ui, st, row, p, out);
    } else if !values.is_empty() {
        let space = Rect::from_min_max(row.min + vec2(29.0 + MIN_NAME_W + marks, 0.0), pos2(right, row.bottom()));
        if let Some(left) = graph::row_values(&painter, space, values) {
            right = left - 6.0;
        } else if space.width() > 14.0 {
            // No room: say so, with the values on hover.
            let more = Rect::from_min_max(pos2(right - 14.0, row.top()), pos2(right, row.bottom()));
            painter.text(more.center(), Align2::CENTER_CENTER, "···", FontId::proportional(10.0), theme::TEXT_DIM);
            let all: Vec<&str> = values.iter().map(|(text, _)| text.as_str()).collect();
            ui.interact(more, id.with("values"), Sense::hover()).on_hover_text(all.join(" "));
            right = more.left() - 4.0;
        }
    }

    let (mut head, mut tail, about) = chip_text(s, p);
    // A narrow COP cell has no room for a dot.
    let lead = if switch.is_some() && narrow { 4.0 } else { 13.0 };
    let room = right - row.left() - lead - 16.0 - marks;
    if let ([(name, color)], true, Cell::Channel { .. } | Cell::ChannelIndex { .. }) = (&mut head[..], tail.is_empty(), &s.cell) {
        // `AnalogChannel12` in a narrow cell: its number tells it from the others.
        let number = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        if number < name.len() && elided(&painter, &[(name.clone(), *color)], 10.5, f32::INFINITY).size().x > room {
            tail.push((name.split_off(number), *color));
        }
    }
    let tail = elided(&painter, &tail, 10.5, f32::INFINITY);
    // The menu of a narrow COP cell comes before its name, which stays on hover.
    let bare = switch.is_some() && narrow && tail.size().x > room;
    let tail = if bare { elided(&painter, &[], 10.5, 0.0) } else { tail };
    let room = room - tail.size().x;
    // The number alone when nothing of the name fits.
    let head = if room < 12.0 && (bare || !tail.is_empty()) { elided(&painter, &[], 10.5, 0.0) } else { elided(&painter, &head, 10.5, room.max(12.0)) };
    let chip = Rect::from_min_size(row.min + vec2(0.0, 0.5), vec2((lead + head.size().x + tail.size().x + 16.0).min(row.width()), CHIP_H - 1.5));
    let joint = match &s.cell {
        Cell::Joint { joint, side } if p.focus_joints => Some((*joint, *side)),
        _ => None,
    };
    let focused = joint.is_some() && joint == st.joint_focus;
    painter.rect_filled(chip, 2.0, if focused { theme::ACTIVE_VIEW } else { Color32::from_gray(18) });
    let dot = match &s.cell {
        Cell::PlateSum { .. } | Cell::Cop { device: None, .. } => theme::PLATE_SUM,
        Cell::Plate { .. } | Cell::Cop { .. } => theme::ACCENT,
        Cell::Channel { .. } | Cell::ChannelIndex { .. } => EMG_DOT,
        Cell::Com { .. } | Cell::Joint { .. } => BODY_DOT,
        _ => MARKER_DOT,
    };
    if lead > 6.0 { painter.circle_filled(chip.left_center() + vec2(6.0, 0.0), 2.5, dot); }
    let text_y = |galley: &egui::Galley| chip.center().y - galley.size().y / 2.0;
    let head_w = head.size().x;
    let text_x = chip.left() + lead - 1.0;
    painter.galley(pos2(text_x, text_y(&head)), head, theme::TEXT);
    painter.galley(pos2(text_x + head_w, text_y(&tail)), tail, theme::TEXT);
    let cross = Rect::from_min_max(pos2(chip.right() - 16.0, chip.top()), chip.max);
    let sense = if joint.is_some() { Sense::click_and_drag() } else { Sense::drag() };
    let grip = ui.interact(Rect::from_min_max(chip.min, cross.left_bottom()), id, if ready { sense } else { Sense::hover() });
    if grip.clicked() && ready && joint.is_some() {
        out.action_source = Some(widget_source(&grip, Via::Graph));
        st.joint_focus = if focused { None } else { joint };
        ui_action_from(ui.ctx(), widget_source(&grip, Via::Graph), "graph_joint", "Changed joint focus",
            || serde_json::json!({"slot":p.slot,"cell":s.at,"focused":!focused}));
        ui.ctx().request_repaint();
    }
    if ready && grip.drag_started() {
        let label = match s.cell {
            Cell::Com { .. } | Cell::Joint { .. } => s.cell.saved_name().to_owned(),
            Cell::PlateSum { .. } | Cell::Cop { .. } => cell_name(&s.cell, p),
            _ => about.clone(),
        };
        grip.dnd_set_drag_payload(Payload { label, items: vec![s.cell.clone()], from: Some(s.at) });
    }
    let grip = if ready { grip.on_hover_cursor(egui::CursorIcon::Grab) } else { grip };
    if !about.is_empty() { grip.on_hover_text(about); }
    let close = ui.interact(cross, id.with("close"), Sense::click()).on_hover_text("Close cell");
    painter.text(cross.center(), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), if close.hovered() { theme::TEXT } else { theme::TEXT_DIM });
    if close.clicked() && ready { out.action_source = Some(widget_source(&close, Via::Button)); *edit = Some(Edit::Close(s.at)); }

    // Beside the chip, while there is room.
    let x = std::cell::Cell::new(chip.right() + 4.0);
    let place = |width: f32| (x.get() + width <= right).then(|| {
        let rect = Rect::from_min_size(pos2(x.get(), chip.top()), vec2(width, chip.height()));
        x.set(x.get() + width + 4.0);
        rect
    });
    if let Some(view) = switch {
        let words = !narrow && right - x.get() >= cop::SWITCH_W;
        if let Some(rect) = place(if words { cop::SWITCH_W } else { MARK_W }) {
            #[cfg(test)] st.marks.push((s.at, "view", rect));
            let choice = if words { cop::switch(ui, id, rect, view) } else { cop::menu(ui, st, p, id, rect, view, several.then_some(enlarged)) };
            if let (Some((choice, source)), true) = (choice, ready) {
                out.action_source = Some(source);
                *edit = Some(match choice {
                    cop::Choice::View(view) => Edit::Cop(s.at, view),
                    cop::Choice::Enlarge(on) => Edit::Enlarge(on.then_some(s.at)),
                });
            }
        }
    }
    if enlarges {
        if let Some(rect) = place(MARK_W) {
            #[cfg(test)] st.marks.push((s.at, "enlarge", rect));
            let response = ui.interact(rect, id.with("enlarge"), Sense::click())
                .on_hover_text(if enlarged { "Show all cells (Esc)" } else { "Enlarge this cell" });
            if enlarged { painter.rect_filled(rect, 2.0, theme::ACTIVE_VIEW); }
            enlarge_icon(&painter, rect.center(), if enlarged { Color32::WHITE } else { theme::TEXT });
            if response.clicked() { out.action_source = Some(widget_source(&response, Via::Button)); *edit = Some(Edit::Enlarge((!enlarged).then_some(s.at))); }
        }
    }
    if turned {
        let _rect = auto_dir_tag(ui, &painter, id.with("auto_dir"), right - x.get(), place);
        #[cfg(test)] if let Some(rect) = _rect { st.marks.push((s.at, AUTO_DIR, rect)); }
    }
    if let (Cell::Plate { lanes, .. }, Content::Device { di, .. }, true) = (&s.cell, &s.content, ready) {
        let list_id = id.with("lanes");
        let open = ui.memory(|m| m.is_popup_open(list_id));
        if plate_lines || open {
            let after = if filters { MARK_W + 4.0 } else { 0.0 };
            let word = right - x.get() - after >= 46.0;
            if let Some(rect) = place(if word { 46.0 } else { MARK_W }) {
                let response = small_button(ui, rect, id.with("lanes_button"), if word { "Lanes" } else { "" }, open).on_hover_text("Lines of this plate");
                theme::triangle(&painter, pos2(rect.right() - 8.0, rect.center().y), theme::Arrow::Down, theme::TEXT);
                st.menus.push(list_id);
                if response.clicked() { ui.memory_mut(|m| m.toggle_popup(list_id)); }
                let offer = LaneSet::first(p.data.devices[*di].channels.len());
                let picked = egui::popup::popup_below_widget(ui, list_id, &response, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                    let picked = crate::ui::graph::float::lanes_with_source(ui, *lanes, offer);
                    key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
                    picked
                }).flatten();
                if let Some((set, source)) = picked { out.action_source = Some(source); *edit = Some(Edit::Lanes(s.at, set)); }
            }
        }
    }
    if filters {
        let color = if badge.is_some() { Color32::WHITE } else { theme::TEXT_DIM };
        let text = elided(&painter, &[(badge.unwrap_or("Filter").to_owned(), color)], 9.5, f32::INFINITY);
        let space = right - x.get() - 6.0;
        // The whole word, a cut one when it still says something, else a funnel.
        let text = if text.size().x <= space { Some(text) } else {
            (badge.is_some() && space >= 48.0).then(|| elided(&painter, &[(badge.unwrap_or_default().to_owned(), color)], 9.5, space))
        };
        let Some(rect) = place(text.as_ref().map_or(MARK_W, |t| t.size().x + 6.0)) else { return };
        #[cfg(test)] st.marks.push((s.at, "filter", rect));
        let response = ui.interact(rect, id.with("filter"), Sense::click()).on_hover_text(badge.unwrap_or("Filter this signal"));
        if badge.is_some() { painter.rect_filled(rect, 2.0, BADGE_BG); }
        else if response.hovered() { painter.rect_filled(rect, 2.0, BUTTON_BG); }
        match text {
            Some(text) => { painter.galley(rect.min + vec2(3.0, (rect.height() - text.size().y) / 2.0), text, theme::TEXT); }
            None => {
                let c = rect.center();
                let funnel = [vec2(-4.5, -4.0), vec2(4.5, -4.0), vec2(1.0, 0.5), vec2(1.0, 4.0), vec2(-1.0, 3.0), vec2(-1.0, 0.5)];
                painter.add(egui::Shape::closed_line(funnel.iter().map(|v| c + *v).collect(), Stroke::new(1.0_f32, color)));
            }
        }
        if response.clicked() {
            st.toggle_filter(devices, rect.left_bottom() + vec2(0.0, 2.0));
            ui_action_from(ui.ctx(), widget_source(&response, Via::Button), "graph_filter", "Toggled filter box",
                || serde_json::json!({"slot":p.slot, "devices":devices, "open":st.filter.is_some()}));
        }
    }
}

/// Says that a COM cell shows turned values, as the filter badge does for filtered ones. No room
/// for the words → an arrow. `place` hands out the width it asks for, wherever the tag is to stand.
fn auto_dir_tag(ui: &Ui, painter: &egui::Painter, id: Id, room: f32, place: impl Fn(f32) -> Option<Rect>) -> Option<Rect> {
    let text = elided(painter, &[(AUTO_DIR.to_owned(), Color32::WHITE)], 9.5, f32::INFINITY);
    let word = text.size().x + 6.0 <= room;
    let rect = place(if word { text.size().x + 6.0 } else { MARK_W })?;
    painter.rect_filled(rect, 2.0, BADGE_BG);
    if word {
        painter.galley(rect.min + vec2(3.0, (rect.height() - text.size().y) / 2.0), text, theme::TEXT);
    } else {
        painter.arrow(rect.center() + vec2(0.0, 4.5), vec2(0.0, -9.0), Stroke::new(1.2_f32, Color32::WHITE));
    }
    ui.interact(rect, id, Sense::hover()).on_hover_text("Plus = forward. The way back is turned around the middle of the path:\nits AP and ML are not positions in the lab.");
    Some(rect)
}

fn small_button(ui: &Ui, rect: Rect, id: Id, text: &str, on: bool) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    ui.painter().rect_filled(rect, 2.0, if on { theme::ACTIVE_VIEW } else { ui.style().interact(&response).weak_bg_fill });
    ui.painter().text(pos2(rect.left() + 5.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(10.0), theme::TEXT);
    response
}

/// Two arrows out of the middle.
fn enlarge_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.2_f32, color);
    for sign in [1.0, -1.0] {
        let at = |x: f32, y: f32| center + vec2(x, y) * sign;
        let tip = at(4.5, -4.5);
        painter.line_segment([at(1.0, -1.0), tip], stroke);
        painter.line_segment([tip, at(1.2, -4.5)], stroke);
        painter.line_segment([tip, at(4.5, -1.2)], stroke);
    }
}

/// Motive live2 §6 shows Up left of Down. Returns where they begin.
fn merge_buttons(ui: &mut Ui, st: &mut State, row: Rect, p: &Pane<'_>, out: &mut Out) -> f32 {
    let free_rows = p.selected.iter().take(2).filter_map(|&i| p.data.markers.get(i))
        .filter(|m| m.kind == tak_core::tak::MarkerKind::Unlabeled).count();
    let can_merge = p.enabled && p.selected.len() == 2 && free_rows < 2;
    let builder = egui::UiBuilder::new().id_salt("merge").max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center));
    let mut child = ui.new_child(builder);
    child.spacing_mut().item_spacing.x = TOOL_GAP;
    child.spacing_mut().button_padding.y = 0.0;
    let mut buttons = |ui: &mut Ui| for (title, up) in [("Merge Down", false), ("Merge Up", true)] {
        let merge = ui.add_enabled(can_merge, egui::Button::new(RichText::new(title).size(10.5)).small())
            .on_disabled_hover_text("두 줄을 선택해 주세요. 한 줄 이상은 이름이 있어야 해요.")
            .on_hover_text(match (free_rows, up) {
                (1, true) => "Keep the named track",
                (1, false) => "Keep the free track",
                (_, true) => "Keep the upper track",
                (_, false) => "Keep the lower track",
            });
        if merge.clicked() {
            out.action_source = Some(widget_source(&merge, if row.width() < 210.0 { Via::Menu } else { Via::Button }));
            out.merge = Some(up);
        }
    };
    // Beside the name, or in a menu where they would cover it.
    if row.width() < 210.0 {
        let id = Id::new(("graph_merge_menu", p.slot));
        st.menus.push(id);
        let response = child.add(egui::Button::new(RichText::new("Merge").size(10.5)).small());
        if response.clicked() { child.memory_mut(|m| m.toggle_popup(id)); }
        egui::popup::popup_below_widget(&child, id, &response, egui::popup::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(76.0);
            buttons(ui);
            key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
        });
    } else { buttons(&mut child); }
    child.min_rect().left() - 6.0
}

fn drag_preview(ui: &Ui, payload: &Payload, pointer: egui::Pos2, target: Option<usize>, grid: &Grid, layout: &Layout, p: &Pane<'_>) {
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let places = match (target, payload.from) {
        (None, _) => vec![],
        (Some(at), None) if layout.chosen && grid.alone.is_none() => layout.destinations(at, payload.items.len()),
        (Some(at), _) => vec![at],
    };
    for at in places { mark(ui, grid.rect(at)); }
    if let Some(at) = target {
        let label = match (&layout.cells[at], payload.from) {
            (_, Some(from)) if from == at => None,
            (Some(_), Some(_)) => Some("Swap".to_owned()),
            (None, _) => Some("Drop to place".to_owned()),
            (Some(cell), None) => Some(format!("Replace: {}", cell_name(cell, p))),
        };
        if let Some(label) = label {
            let galley = ui.painter().layout_no_wrap(label, FontId::proportional(11.0), Color32::WHITE);
            let chip = Rect::from_center_size(grid.rect(at).center(), galley.size() + vec2(12.0, 8.0));
            ui.painter().rect_filled(chip, 2.0, BADGE_BG);
            ui.painter().galley(chip.min + vec2(6.0, 4.0), galley, Color32::WHITE);
        }
    }
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.id().with("graph_drag")));
    let galley = painter.layout_no_wrap(format!("● {}", payload.label), FontId::proportional(11.0), theme::TEXT);
    let rect = Rect::from_min_size(pointer + vec2(14.0, 16.0), galley.size() + vec2(10.0, 6.0));
    painter.rect_filled(rect, 2.0, Color32::from_gray(18));
    painter.galley(rect.min + vec2(5.0, 3.0), galley, theme::TEXT);
}

fn dashed(ui: &mut Ui, rect: Rect, color: Color32) {
    let stroke = Stroke::new(1.0_f32, color);
    for [a, b] in [
        [rect.left_top(), rect.right_top()],
        [rect.right_top(), rect.right_bottom()],
        [rect.right_bottom(), rect.left_bottom()],
        [rect.left_bottom(), rect.left_top()],
    ] {
        let delta = b - a;
        let len = delta.length();
        for at in (0..len as usize).step_by(9) {
            let at = at as f32;
            ui.painter().line_segment(
                [
                    a + delta * (at / len),
                    a + delta * ((at + 4.0).min(len) / len),
                ],
                stroke,
            );
        }
    }
}

#[cfg(test)]
mod tests;
