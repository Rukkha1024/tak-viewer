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
use crate::ui::{
    graph::{self, conveniences::ValueZoom, tracks, Lane, Look},
    graph_float::{LaneSet, PLATE_LANES},
    panels::{self, Action, LaneCache, SpanCache},
    theme,
};
use crate::{
    app::input::key_focus::{self, Target},
    body_curves::{Curves, Joints, Source},
    device_filter::{self, Display, SharedFilters},
    graph_cells::{self as model, Axes, Cell, ChannelNames, Clicked, Joint, Layout, MarkerLookup, Open, Side},
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, Ui,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    sync::Arc,
};
use tak_core::{biomech::direction::Horizontal, comments::Comments, view_data::{SignalView, ViewData}};

/// Name row above each plot.
const CHIP_H: f32 = 18.0;
const GAP: egui::Vec2 = vec2(4.0, 3.0);
const LIST_W: f32 = 190.0;
/// A button beside a cell name without its word, and the least a name keeps.
const MARK_W: f32 = 16.0;
const MIN_NAME_W: f32 = 14.0;
/// Holds a whole Band-pass row with its ×.
const FILTER_W: f32 = 356.0;
const ROW_H: f32 = 17.0;
/// Between toolbar buttons.
const TOOL_GAP: f32 = 4.0;
const MARKER_DOT: Color32 = Color32::from_rgb(0x66, 0xd0, 0xf0);
const EMG_DOT: Color32 = Color32::from_rgb(192, 128, 192);
/// The COM ball of the 3D view.
const BODY_DOT: Color32 = Color32::from_rgb(255, 154, 60);
/// Left and right stick colors of the 3D view.
const SIDE_COLORS: [Color32; 2] = [Color32::from_rgb(110, 210, 240), Color32::from_rgb(60, 210, 60)];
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
    /// A visible Body cell has no result yet.
    body_waiting: bool,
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
    spans: SpanCache,
    lookup: MarkerLookup,
    /// Closed groups of the list, and its open plate and device rows.
    closed_groups: [bool; 4],
    expanded: HashSet<usize>,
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
                Cell::Com { .. } | Cell::Joint { .. } => Body::Curves(None),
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
    Enlarge(Option<usize>),
    List(bool),
}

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
    pub focus_joints: bool,
    pub filters: &'a SharedFilters,
    pub names: &'a ChannelNames,
    pub recording: bool,
    /// No held M and no open Comment edit.
    pub enabled: bool,
    pub start: &'a dyn Fn() -> Layout,
    pub presets: &'a dyn Fn() -> Vec<Layout>,
}

#[derive(Default)]
pub struct Out {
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
}

impl State {
    pub fn arrangement(&self) -> Arrangement {
        Arrangement { layout: self.layout.clone(), list_open: self.list_open, enlarged: self.enlarged }
    }
    /// Compared every frame, so without copies.
    pub fn is(&self, a: &Arrangement) -> bool {
        self.layout == a.layout && self.list_open == a.list_open && self.enlarged == a.enlarged
    }
    pub fn restore(&mut self, next: &Arrangement) {
        self.layout = next.layout.clone();
        self.list_open = next.list_open;
        self.enlarged = next.enlarged;
        self.retain_joint_focus();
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
        crate::model::views::drop_later(Some(std::mem::replace(self, next)));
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
            Edit::Enlarge(at) => return self.enlarged = at,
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
            Edit::List(_) | Edit::Enlarge(_) => return,
        };
        if next == *before { return; }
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
                runtime.cell = cell.clone();
            }
            Some(runtime)
        }).collect();
        crate::model::views::drop_later(Some(old));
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

/// What stands in a visible cell.
enum Content<'a> {
    /// Markers in graph order.
    Markers(Vec<usize>),
    Device { di: usize, channels: Vec<usize>, display: Display },
    /// Lanes `places` of a computed value.
    Curves { curves: Arc<Curves>, places: Vec<usize> },
    Tracks,
    Text(&'a str),
    /// Why there are no angles, with a way to pick the static.
    NoStatic(&'a str),
}
impl<'a> Content<'a> {
    fn body(source: Source<'a>, waiting: &'static str, places: impl FnOnce(&Curves) -> Vec<usize>) -> Self {
        match source {
            Source::Waiting => Self::Text(waiting),
            Source::Missing(why) => Self::Text(why),
            Source::NoStatic(why) => Self::NoStatic(why),
            Source::Ready(curves) => Self::Curves { curves: curves.clone(), places: places(curves) },
        }
    }
}

struct Shown<'a> {
    at: usize,
    cell: Cell,
    rect: Rect,
    content: Content<'a>,
}
impl Shown<'_> {
    fn chip_row(&self) -> Rect {
        Rect::from_min_size(self.rect.min, vec2(self.rect.width(), CHIP_H))
    }
    fn body(&self) -> Rect {
        Rect::from_min_max(self.rect.min + vec2(0.0, CHIP_H), self.rect.max)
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
    /// The one cell shown, enlarged.
    alone: Option<usize>,
}
impl Grid {
    fn size(&self) -> egui::Vec2 {
        let (rows, cols) = (self.rows as f32, self.cols as f32);
        vec2(
            ((self.area.width() - GAP.x * (cols - 1.0)) / cols).max(1.0),
            ((self.area.height() - graph::NAV_H - GAP.y * (rows - 1.0)) / rows).max(1.0),
        )
    }
    fn spot(&self, at: usize) -> (usize, usize) {
        if self.alone.is_some() { (0, 0) } else { (at / self.cols, at % self.cols) }
    }
    fn rect(&self, at: usize) -> Rect {
        let (row, col) = self.spot(at);
        let size = self.size();
        Rect::from_min_size(self.area.min + vec2(col as f32 * (size.x + GAP.x), row as f32 * (size.y + GAP.y)), size)
    }
}

/// The GRAPH pane of the view `p` tells about.
pub fn show(ui: &mut Ui, st: &mut State, p: Pane<'_>) -> Out {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.show"));
    let mut out = Out::default();
    if !ui.is_visible() { return out; }
    st.drawn_in = ui.ctx().cumulative_pass_nr();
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
        let width = LIST_W.min((grid_area.width() - 80.0).max(100.0));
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

// ───────────────────────────── Toolbar ─────────────────────────────

fn triangle(painter: &egui::Painter, center: egui::Pos2, right: bool, color: Color32) {
    let points = if right { [vec2(-2.5, -4.0), vec2(3.0, 0.0), vec2(-2.5, 4.0)] } else { [vec2(-4.0, -2.5), vec2(4.0, -2.5), vec2(0.0, 3.0)] };
    painter.add(egui::Shape::convex_polygon(points.map(|v| center + v).to_vec(), color, Stroke::NONE));
}

fn text_color(ui: &Ui) -> Color32 {
    ui.visuals().widgets.inactive.fg_stroke.color
}

/// Cells of a shape, small.
fn shape_icon(painter: &egui::Painter, rect: Rect, rows: usize, cols: usize, color: Color32) {
    let gap = if rows.max(cols) > 2 { 1.0 } else { 1.5 };
    let size = vec2((rect.width() - gap * (cols - 1) as f32) / cols as f32, (rect.height() - gap * (rows - 1) as f32) / rows as f32);
    for row in 0..rows {
        for col in 0..cols {
            let min = rect.min + vec2(col as f32 * (size.x + gap), row as f32 * (size.y + gap));
            painter.rect_filled(Rect::from_min_size(min, size), 0.0, color);
        }
    }
}

fn toolbar(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.toolbar"));
    let row = ui.horizontal(|ui| {
        let open = st.list_open;
        let arrow = ui.add(egui::Button::new(if open { "◀" } else { "▶" }).small().min_size(vec2(20.0, 18.0)))
            .on_hover_text(if open { "Close the list" } else { "Markers, body, force plates and EMG to show" });
        if arrow.clicked() { *edit = Some(Edit::List(!open)); }
        shape_button(ui, st, p, layout, edit, out);
        // The rest from the right; what has no room goes to the menu, the right one first.
        let lockable = layout.cells.iter().flatten().any(|c| matches!(c, Cell::Selected { .. } | Cell::Combined));
        let zoomed = st.zoomed();
        let scales = || serde_json::json!(st.zoom_scales().iter().zip(&layout.cells).filter_map(|(scales, cell)| cell.as_ref().map(|_| scales)).collect::<Vec<_>>());
        let names = ["Float Graph", "Zoom Fit", "Auto Extents", "Lock Selection"];
        let mut auto = false;
        let mut item = |ui: &mut Ui, i: usize| {
            let clicked = match i {
                0 => { let c = panels::over_3d_button(ui); if c { out.action = Some(Action::GraphOver3d); } c }
                1 => { let c = graph::conveniences::fit_button(ui, p.range.is_some()); out.fit |= c; c }
                2 => { let c = graph::conveniences::auto_button(ui, zoomed, scales); auto |= c; c }
                _ => {
                    let c = graph::conveniences::lock_button(ui, p.locked, lockable && !p.graphed.0.is_empty());
                    out.toggle_lock |= c;
                    c
                }
            };
            if clicked { ui.close_menu(); }
        };
        let pad = 2.0 * ui.spacing().button_padding.x;
        let font = egui::TextStyle::Small.resolve(ui.style());
        let width = |name: &str| ui.painter().layout_no_wrap(name.to_owned(), if name == names[0] { font.clone() } else { egui::TextStyle::Body.resolve(ui.style()) }, Color32::WHITE).size().x + pad + TOOL_GAP;
        let widths = names.map(width);
        let room = ui.available_width();
        let fit = if widths.iter().sum::<f32>() <= room { names.len() } else {
            (0..names.len()).rev().find(|&n| widths[..n].iter().sum::<f32>() + 30.0 <= room).unwrap_or(0)
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if fit < names.len() {
                ui.menu_button("···", |ui| for i in fit..names.len() { item(ui, i); });
            }
            for i in (0..fit).rev() { item(ui, i); }
        });
        auto
    });
    if row.inner { st.reset_zoom(); }
}

fn shape_button(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) {
    let id = Id::new(("graph_shape_menu", p.slot));
    st.menus.push(id);
    if matches!(st.open, Some(Open::Shape | Open::Save)) {
        ui.memory_mut(|m| m.open_popup(id));
        if st.open == Some(Open::Save) { st.save_name = Some("Heel TA".into()); }
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    let text = format!("{}×{}", layout.rows, layout.cols);
    let color = if open { Color32::WHITE } else { text_color(ui) };
    let galley = ui.painter().layout_no_wrap(text, egui::TextStyle::Body.resolve(ui.style()), color);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 18.0), Sense::click());
    let response = response.on_hover_text("Rows × columns, ready and saved layouts");
    let fill = if open { theme::ACTIVE_VIEW } else { ui.style().interact(&response).weak_bg_fill };
    ui.painter().rect_filled(rect, 2.0, fill);
    shape_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(12.0, 11.0)), layout.rows, layout.cols, color);
    ui.painter().galley(pos2(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0), galley, color);
    triangle(ui.painter(), pos2(rect.right() - 8.0, rect.center().y), false, color);
    if response.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
    let shown = egui::popup::popup_below_widget(ui, id, &response, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        shape_menu(ui, st, p, layout, edit, out)
    });
    match shown {
        Some(true) => ui.memory_mut(|m| m.close_popup()),
        Some(false) => {}
        None => st.save_name = None,
    }
}

/// Returns whether something was chosen: the menu closes.
fn shape_menu(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) -> bool {
    const CELL: egui::Vec2 = vec2(21.0, 15.0);
    const STEP: egui::Vec2 = vec2(25.0, 18.0);
    ui.set_width(150.0);
    let mut chosen = false;
    let (area, _) = ui.allocate_exact_size(STEP * model::SIDE as f32, Sense::hover());
    let square = |row: usize, col: usize| Rect::from_min_size(area.min + vec2(col as f32 * STEP.x, row as f32 * STEP.y), CELL);
    let mut pointed = None;
    for row in 0..model::SIDE {
        for col in 0..model::SIDE {
            let response = ui.interact(square(row, col).expand2((STEP - CELL) / 2.0), ui.id().with(("shape", row, col)), Sense::click());
            if response.hovered() { pointed = Some((row + 1, col + 1)); }
            if response.clicked() {
                *edit = Some(Edit::Reshape(row + 1, col + 1));
                chosen = true;
            }
        }
    }
    let (rows, cols) = pointed.unwrap_or((layout.rows, layout.cols));
    for row in 0..model::SIDE {
        for col in 0..model::SIDE {
            let on = row < rows && col < cols;
            ui.painter().rect_filled(square(row, col), 2.0, if on { theme::ACTIVE_VIEW } else { BUTTON_BG });
        }
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    ui.label(RichText::new(format!("{rows} row{} × {cols} column{}", s(rows), s(cols))).size(11.0));
    ui.separator();
    let devices = &p.data.devices;
    let plates = devices.iter().any(|d| d.plate.is_some() && !d.channels.is_empty());
    let other = devices.iter().position(|d| d.plate.is_none() && !d.channels.is_empty());
    let mut ready = |ui: &mut Ui, on: bool, name: &str, make: &dyn Fn() -> Option<Edit>| {
        if ui.add_enabled(on, egui::SelectableLabel::new(false, name)).clicked() {
            *edit = make();
            chosen = true;
        }
    };
    ready(ui, true, "Channels", &|| Some(Edit::Load(Layout::channels())));
    ready(ui, true, "Combined", &|| Some(Edit::Load(Layout::stacked(vec![Cell::Combined]))));
    ready(ui, true, "Tracks", &|| Some(Edit::Load(Layout::stacked(vec![Cell::Tracks]))));
    ready(ui, plates, "Force plates", &|| Some(Edit::Load(Layout::plates(p.data))));
    ready(ui, other.is_some(), "EMG", &|| other.map(Edit::Fill));
    ui.separator();
    for (i, preset) in (p.presets)().iter().enumerate() {
        let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
        let cross = Rect::from_min_max(pos2(row.right() - 18.0, row.top()), row.max);
        let delete = ui.interact(cross, ui.id().with(("delete_layout", i)), Sense::click()).on_hover_text("Delete this layout");
        if response.hovered() || delete.hovered() { ui.painter().rect_filled(row, 2.0, BADGE_BG); }
        let name = elided(ui.painter(), &[(preset.name.clone(), text_color(ui))], 11.0 + 1.5, row.width() - 24.0);
        ui.painter().galley(pos2(row.left() + 4.0, row.center().y - name.size().y / 2.0), name, theme::TEXT);
        ui.painter().text(cross.center(), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), if delete.hovered() { theme::TEXT } else { theme::TEXT_DIM });
        if delete.clicked() {
            out.preset = Some(Preset::Delete(i));
        } else if response.clicked() {
            *edit = Some(Edit::Load(preset.loaded(p.data)));
            chosen = true;
        }
    }
    if ui.add_enabled(st.save_name.is_none(), egui::SelectableLabel::new(false, "+ Save layout")).clicked() {
        st.save_name = Some(String::new());
        st.focus_name = true;
    }
    if let Some(name) = &mut st.save_name {
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(88.0).char_limit(64));
            if std::mem::take(&mut st.focus_name) { field.request_focus(); }
            let named = !name.trim().is_empty();
            let save = ui.add_enabled(named, egui::Button::new("Save").fill(theme::ACTIVE_VIEW)).clicked();
            if named && (save || field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                let mut layout = layout.clone();
                layout.name = name.trim().to_owned();
                out.preset = Some(Preset::Save(layout.remembered(p.data, st.front)));
                chosen = true;
            }
        });
    }
    // A click in the menu leaves the keys with GRAPH.
    key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
    chosen
}

// ───────────────────────────── List ─────────────────────────────

/// Colored texts on one line, cut with `…` at `width`.
fn elided(painter: &egui::Painter, parts: &[(String, Color32)], size: f32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in parts {
        job.append(text, 0.0, egui::TextFormat::simple(FontId::proportional(size), *color));
    }
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    painter.layout_job(job)
}

/// Rows of the list, drawn by hand so a row of 190 pt holds a name and four buttons.
struct Rows<'a, 'b> {
    ui: &'a mut Ui,
    layout: &'b Layout,
    edit: &'b mut Option<Edit>,
    /// Lit cell under the pointer.
    outlined: Option<usize>,
}

/// A row being filled from the right.
struct Row {
    rect: Rect,
    right: f32,
}

impl Rows<'_, '_> {
    fn row(&mut self, id: Id) -> Row {
        let (rect, _) = self.ui.allocate_exact_size(vec2(self.ui.available_width(), ROW_H), Sense::hover());
        let hovered = self.ui.rect_contains_pointer(rect) && !self.ui.ctx().is_being_dragged(id);
        if hovered { self.ui.painter().rect_filled(rect, 2.0, theme::ROW_ALT); }
        // The list's scroll bar floats over the last points.
        Row { rect, right: rect.right() - 9.0 }
    }

    fn point(&mut self, response: &egui::Response, control: &Cell) {
        if response.hovered() { self.outlined = self.layout.lit(control).or(self.outlined); }
    }

    /// A small button at the right end of the row.
    fn button(&mut self, row: &mut Row, id: Id, text: &str, width: f32, on: Option<Color32>) -> egui::Response {
        self.button_with(row, id, text, width, on.map(|fill| (fill, Color32::WHITE)))
    }

    /// `on`: fill and text color of a lit one.
    fn button_with(&mut self, row: &mut Row, id: Id, text: &str, width: f32, on: Option<(Color32, Color32)>) -> egui::Response {
        let rect = Rect::from_min_size(pos2(row.right - width, row.rect.center().y - 6.5), vec2(width, 13.0));
        row.right = rect.left() - 2.0;
        let response = self.ui.interact(rect, id, Sense::click());
        let (fill, color) = match on {
            Some(lit) => lit,
            None if response.hovered() => (Color32::from_gray(70), theme::TEXT),
            None => (Color32::from_gray(48), theme::TEXT_DIM),
        };
        self.ui.painter().rect_filled(rect, 2.0, fill);
        self.ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(9.5), color);
        response
    }

    /// Letter that adds or removes a one-line cell, or switches a line of `Selected`.
    fn letter(&mut self, row: &mut Row, id: Id, text: &str, width: f32, color: Color32, control: Cell) {
        self.letter_about(row, id, text, width, (color, Color32::WHITE), control, "");
    }

    /// `about`: what the letter stands for, said first.
    #[allow(clippy::too_many_arguments)]
    fn letter_about(&mut self, row: &mut Row, id: Id, text: &str, width: f32, lit: (Color32, Color32), control: Cell, about: &str) {
        let on = self.layout.lit(&control).is_some();
        let response = self.button_with(row, id, text, width, on.then_some(lit)).on_hover_text(match (&control, on) {
            (Cell::Selected { .. }, _) => format!("Show or hide {text}"),
            (_, on) if !about.is_empty() => format!("{about}\n{} this cell", if on { "Close" } else { "Add" }),
            (_, true) => format!("Close the {text} cell"),
            (_, false) => format!("Add a {text} cell"),
        });
        if !matches!(control, Cell::Selected { .. }) { self.point(&response, &control); }
        if response.clicked() { *self.edit = Some(Edit::Click(control)); }
    }

    /// The name of a row: a click adds or closes `control`, a drag carries `items` to a cell.
    fn name(&mut self, row: &Row, id: Id, left: f32, text: &str, control: Option<Cell>, items: impl FnOnce() -> Vec<Cell>) -> egui::Response {
        let on = control.as_ref().is_some_and(|c| self.layout.lit(c).is_some());
        let response = self.title(row, id, left, text, on, items);
        if let Some(control) = control {
            self.point(&response, &control);
            if response.clicked() { *self.edit = Some(Edit::Click(control)); }
        }
        response
    }

    /// A name that carries `items` when dragged.
    fn title(&mut self, row: &Row, id: Id, left: f32, text: &str, on: bool, items: impl FnOnce() -> Vec<Cell>) -> egui::Response {
        let rect = Rect::from_min_max(pos2(row.rect.left() + left, row.rect.top()), pos2(row.right, row.rect.bottom()));
        let response = self.ui.interact(rect, id, Sense::click_and_drag());
        let color = if on { Color32::WHITE } else if response.hovered() { theme::TEXT } else { theme::TEXT_DIM.gamma_multiply(1.25) };
        let galley = elided(self.ui.painter(), &[(text.to_owned(), color)], 11.0, rect.width());
        self.ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, color);
        if response.drag_started() {
            response.dnd_set_drag_payload(Payload { label: text.to_owned(), items: items(), from: None });
        }
        response
    }

    /// ▶ / ▼ in front of a row. Returns whether it was clicked.
    fn fold(&mut self, row: &Row, id: Id, left: f32, open: bool) -> bool {
        let rect = Rect::from_min_size(row.rect.min + vec2(left, 0.0), vec2(13.0, ROW_H));
        let response = self.ui.interact(rect, id, Sense::click());
        triangle(self.ui.painter(), rect.center(), !open, if response.hovered() { theme::TEXT } else { theme::TEXT_DIM });
        response.clicked()
    }

    /// The filter badge of `devices`, or `Filter`, right of `left`. Clicked: where the box opens.
    fn filter(&mut self, row: &mut Row, id: Id, left: f32, badge: Option<&str>, same: bool) -> Option<egui::Pos2> {
        let text = if same { badge.unwrap_or("Filter") } else { "Mixed" };
        let galley = elided(self.ui.painter(), &[(text.to_owned(), if badge.is_some() { Color32::WHITE } else { theme::TEXT_DIM })], 9.5, (row.right - row.rect.left() - left - 6.0).max(24.0));
        let rect = Rect::from_min_size(pos2(row.right - galley.size().x - 6.0, row.rect.center().y - 7.0), vec2(galley.size().x + 6.0, 14.0));
        row.right = rect.left() - 3.0;
        let response = self.ui.interact(rect, id, Sense::click()).on_hover_text(match badge { Some(badge) => format!("{badge} · Filter these signals"), None => "Filter these signals".into() });
        if badge.is_some() { self.ui.painter().rect_filled(rect, 2.0, BADGE_BG); }
        else if response.hovered() { self.ui.painter().rect_filled(rect, 2.0, BUTTON_BG); }
        self.ui.painter().galley(rect.min + vec2(3.0, (rect.height() - galley.size().y) / 2.0), galley, theme::TEXT);
        response.clicked().then(|| rect.left_bottom())
    }

    fn checkbox(&mut self, id: Id, left: f32, text: &str, control: Cell) -> egui::Response {
        let row = self.row(id);
        let on = self.layout.lit(&control).is_some();
        let tick = Rect::from_center_size(pos2(row.rect.left() + left + 6.0, row.rect.center().y), vec2(11.0, 11.0));
        self.ui.painter().rect_filled(tick, 2.0, if on { theme::ACTIVE_VIEW } else { BUTTON_BG });
        if on {
            let c = tick.center();
            self.ui.painter().add(egui::Shape::line(vec![c + vec2(-3.0, 0.0), c + vec2(-1.0, 2.5), c + vec2(3.5, -2.5)], Stroke::new(1.5_f32, Color32::WHITE)));
        }
        let items = vec![control.clone()];
        // The box is part of the name's click area.
        let whole = Row { rect: row.rect.with_min_x(row.rect.left()), right: row.right };
        let square = self.ui.interact(Rect::from_min_max(pos2(row.rect.left(), row.rect.top()), pos2(tick.right() + 4.0, row.rect.bottom())), id.with("tick"), Sense::click());
        self.point(&square, &control);
        if square.clicked() { *self.edit = Some(Edit::Click(control.clone())); }
        self.name(&whole, id, left + 17.0, text, Some(control), || items)
    }
}

fn display_of(filters: &SharedFilters, di: usize) -> Display {
    filters.lock().unwrap().devices.get(&di).map(|f| f.display()).unwrap_or_default()
}

/// Returns the lit cell under the pointer.
fn list(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) -> Option<usize> {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.list"));
    let data = p.data;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt(("graph_list", p.file_id)).auto_shrink([false, false]).show(ui, |ui| {
        let base = ui.id().with("graph_rows");
        let mut rows = Rows { ui, layout, edit, outlined: None };

        if header(&mut rows, st, base, 0, "Markers", None).0 {
            let marker_row = |rows: &mut Rows<'_, '_>, key: usize, name: &str, cell: &dyn Fn(Axes) -> Cell| {
                let id = base.with(("marker", key));
                let mut row = rows.row(id);
                for (k, (letter, color)) in AXES.into_iter().enumerate().rev() {
                    rows.letter(&mut row, id.with(k), letter, 17.0, color, cell(Axes::only(k)));
                }
                rows.name(&row, id, 16.0, name, Some(cell(Axes::default())), || vec![cell(Axes::default())])
            };
            marker_row(&mut rows, 0, "Selected", &|axes| Cell::Selected { axes }).on_hover_text("Follows the selected markers");
            // Selected markers, then those that only a cell still shows, so every lit row is here.
            let mut offered = p.offered.clone();
            for cell in layout.cells.iter().flatten() {
                if let Some(marker) = st.lookup.find(data, p.file_id, cell).filter(|m| !offered.contains(m)) { offered.push(marker); }
            }
            for marker in offered {
                marker_row(&mut rows, marker + 1, &data.markers[marker].name, &|axes| model::marker_cell(data, marker, axes).unwrap());
            }
            for (key, name, cell) in [("combined", "Combined", Cell::Combined), ("tracks", "Tracks", Cell::Tracks)] {
                let id = base.with(key);
                let row = rows.row(id);
                let items = vec![cell.clone()];
                rows.name(&row, id, 16.0, name, Some(cell), || items);
            }
        }

        body_rows(&mut rows, st, p, base, out);

        let plates: Vec<_> = (0..data.devices.len()).filter(|&di| data.devices[di].plate.is_some() && !data.devices[di].channels.is_empty()).collect();
        let others: Vec<_> = (0..data.devices.len()).filter(|&di| data.devices[di].plate.is_none() && !data.devices[di].channels.is_empty()).collect();
        if data.analog_pending {
            rows.ui.label(RichText::new("Loading force plates…").small().weak());
        }
        if !plates.is_empty() {
            let (open, mut row) = header(&mut rows, st, base, 1, "Force plates", None);
            filter_button(&mut rows, &mut row, st, p, base.with("plate_filter"), &plates);
            for &di in plates.iter().filter(|_| open) {
                let device = &data.devices[di];
                let id = base.with(("device", di));
                let mut row = rows.row(id);
                let unfolded = st.expanded.contains(&di);
                for ci in (0..device.channels.len().min(3)).rev() {
                    let (letter, color) = PLATE_LANES[ci];
                    if let Some(cell) = model::channel(data, di, ci) { rows.letter(&mut row, id.with(ci), letter, 19.0, color, cell); }
                }
                if let Some(plate) = device.plate {
                    let chosen = p.chosen_plate == Some(plate);
                    row.right -= 2.0;
                    if rows.button(&mut row, id.with("3d"), "3D", 21.0, chosen.then_some(theme::ACTIVE_VIEW)).on_hover_text("Graph over the 3D view").clicked() {
                        out.action = Some(Action::ChoosePlate(plate));
                    }
                }
                if rows.fold(&row, id.with("fold"), 4.0, unfolded) { toggle(&mut st.expanded, di); }
                rows.name(&row, id, 18.0, &device_title(data, di), model::items(data, di).into_iter().next(), || model::items(data, di));
                if unfolded {
                    let id = id.with("filter");
                    let mut row = rows.row(id);
                    filter_button(&mut rows, &mut row, st, p, id, &[di]);
                    for ci in 3..device.channels.len() {
                        let name = if ci < 6 { PLATE_LANES[ci].0 } else { model::display_name(p.names, data, di, ci) };
                        if let Some(cell) = model::channel(data, di, ci) { rows.checkbox(base.with(("channel", di, ci)), 18.0, name, cell); }
                    }
                }
            }
        }
        if !others.is_empty() {
            let one = (others.len() == 1).then(|| others[0]);
            // One device has no row of its own: its title carries all its channels.
            let all = one.map(|di| move || model::items(data, di));
            let (open, mut row) = header(&mut rows, st, base, 2, "EMG", all.as_ref().map(|items| items as &dyn Fn() -> Vec<Cell>));
            filter_button(&mut rows, &mut row, st, p, base.with("emg_filter"), &others);
            if let Some(di) = one { fill_channels(&mut rows, base, row.rect.left() + 48.0, row.rect, di); }
            for &di in others.iter().filter(|_| open) {
                let id = base.with(("device", di));
                if one.is_none() {
                    let mut row = rows.row(id);
                    row.right -= 48.0;
                    let left = row.right + 2.0;
                    fill_channels(&mut rows, id, left, row.rect, di);
                    let unfolded = st.expanded.contains(&di);
                    if rows.fold(&row, id.with("fold"), 4.0, unfolded) { toggle(&mut st.expanded, di); }
                    if rows.name(&row, id, 18.0, &device_title(data, di), None, || model::items(data, di)).clicked() { toggle(&mut st.expanded, di); }
                    if !unfolded { continue; }
                    let id = id.with("filter");
                    let mut row = rows.row(id);
                    filter_button(&mut rows, &mut row, st, p, id, &[di]);
                }
                for ci in 0..data.devices[di].channels.len() {
                    if let Some(cell) = model::channel(data, di, ci) {
                        rows.checkbox(base.with(("channel", di, ci)), 16.0, model::display_name(p.names, data, di, ci), cell).on_hover_text(format!("ch {ci}"));
                    }
                }
            }
        }
        rows.outlined
    }).inner
}

/// `auto dir` of the COM cell, at the right end of `row`. Blue like its tag in the cell while on.
fn auto_dir_button(rows: &mut Rows<'_, '_>, row: &mut Row, id: Id, on: bool, out: &mut Out) {
    let response = rows.button(row, id, AUTO_DIR, 40.0, on.then_some(BADGE_BG));
    if response.on_hover_text("Center of Mass follows the walking direction.\nWalk both ways: AP plus = forward, ML plus = one side of the body. Gray = turning.\nOne way only: nothing is turned.").clicked() {
        out.auto_dir = Some(!on);
    }
}

/// Values computed from the markers: center of mass, then the joint angles.
fn body_rows(rows: &mut Rows<'_, '_>, st: &mut State, p: &Pane<'_>, base: Id, out: &mut Out) {
    let (open, mut head) = header(rows, st, base, 3, "Body", None);
    auto_dir_button(rows, &mut head, base.with("auto_dir"), p.auto_dir, out);
    // `Fill grid` gives way in a narrow list.
    let left = head.rect.left() + 48.0;
    let fits = [("Fill grid", 44.0), ("Fill", 20.0)].into_iter().find(|(_, width)| left + width <= head.right);
    if let Some((text, width)) = fits {
        let fill = rows.button(&mut Row { rect: head.rect, right: left + width }, base.with("body").with("fill"), text, width, None);
        if fill.on_hover_text("All cells become the six joint angles").clicked() { *rows.edit = Some(Edit::FillJoints); }
    }
    if !open { return; }
    // Its lanes have their names once the result is there.
    let named = if let Source::Ready(curves) = p.com { Some(&**curves) } else { None };
    let front = named.and_then(|curves| curves.front);
    let lanes = named.map_or([0, 1, 2].map(|k| (AXES[k].0, k, "")), |curves| curves.lanes.each_ref().map(|l| (l.letter, l.axis, l.about)));
    let id = base.with("com");
    let mut row = rows.row(id);
    for (letter, axis, about) in lanes.into_iter().rev() {
        let width = if front.is_some() { 19.0 } else { 17.0 };
        rows.letter_about(&mut row, id.with(axis), letter, width, (AXES[axis].1, Color32::WHITE), Cell::com(Axes::only(axis), front), about);
    }
    let whole = Cell::com(Axes::default(), None);
    rows.name(&row, id, 16.0, model::COM, Some(whole.clone()), || vec![whole]);
    for joint in Joint::ALL {
        let id = base.with(("joint", joint.name()));
        let mut row = rows.row(id);
        let sides = joint.sides();
        for (side, color) in Side::ALL.into_iter().zip(SIDE_COLORS).rev() {
            rows.letter_about(&mut row, id.with(side.letter()), side.letter(), 17.0, (color, Color32::BLACK),
                Cell::Joint { joint, side }, &model::joint_about(joint, side));
        }
        let both = sides.iter().all(|cell| rows.layout.lit(cell).is_some());
        if rows.title(&row, id, 16.0, joint.name(), both, || sides.to_vec()).clicked() { *rows.edit = Some(Edit::Joint(joint)); }
    }
}

fn toggle(set: &mut HashSet<usize>, di: usize) {
    if !set.remove(&di) { set.insert(di); }
}

/// Group title. Returns whether the group is open.
/// `items`: what dragging the title carries.
fn header(rows: &mut Rows<'_, '_>, st: &mut State, base: Id, group: usize, title: &str, items: Option<&dyn Fn() -> Vec<Cell>>) -> (bool, Row) {
    let id = base.with(("group", group));
    let row = rows.row(id);
    let open = !st.closed_groups[group];
    let clicked = rows.fold(&row, id.with("fold"), 2.0, open);
    let rect = Rect::from_min_size(row.rect.min + vec2(16.0, 0.0), vec2(if group >= 2 { 30.0 } else { 80.0 }, ROW_H));
    let response = rows.ui.interact(rect, id, if items.is_some() { Sense::click_and_drag() } else { Sense::click() });
    rows.ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, title, FontId::proportional(11.5), theme::TEXT);
    if let Some(items) = items.filter(|_| response.drag_started()) {
        response.dnd_set_drag_payload(Payload { label: title.to_owned(), items: items(), from: None });
    }
    if clicked || response.clicked() { st.closed_groups[group] = open; }
    (open, row)
}

fn fill_button(rows: &mut Rows<'_, '_>, id: Id, left: f32, row: Rect) -> egui::Response {
    let mut place = Row { rect: row, right: left + 44.0 };
    rows.button(&mut place, id.with("fill"), "Fill grid", 44.0, None)
}

fn fill_channels(rows: &mut Rows<'_, '_>, id: Id, left: f32, row: Rect, di: usize) {
    let response = fill_button(rows, id, left, row).on_hover_text("All cells become these channels");
    if response.clicked() { *rows.edit = Some(Edit::Fill(di)); }
}

fn filter_button(rows: &mut Rows<'_, '_>, row: &mut Row, st: &mut State, p: &Pane<'_>, id: Id, devices: &[usize]) {
    let badges: Vec<_> = devices.iter().map(|&di| display_badge(&display_of(p.filters, di)).map(str::to_owned)).collect();
    let same = badges.iter().all(|b| *b == badges[0]);
    // Right of the title and, for EMG, of `Fill grid`.
    if let Some(at) = rows.filter(row, id, 95.0, badges[0].as_deref().filter(|_| same), same) { st.toggle_filter(devices, at); }
}

impl State {
    fn toggle_filter(&mut self, devices: &[usize], at: egui::Pos2) {
        let open = self.filter.as_ref().is_some_and(|f| f.devices == devices);
        self.filter = (!open).then(|| FilterBox { devices: devices.to_vec(), shown: devices[0], at, busy: false });
    }
}

/// The chain of one device, over the pane. Esc first ends a field or list in it, then closes it.
fn filter_box(ui: &Ui, st: &mut State, p: &Pane<'_>) {
    let Some(mut open) = st.filter.take() else { return };
    if open.devices.iter().any(|&di| di >= p.data.devices.len()) { return; }
    let mut close = false;
    let id = Id::new(("graph_filter", p.slot));
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(open.at).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            if !p.enabled { ui.disable(); }
            ui.set_width(FILTER_W);
            ui.horizontal(|ui| {
                for &di in &open.devices {
                    if open.devices.len() == 1 { ui.label(RichText::new(device_title(p.data, di)).strong()); }
                    else { ui.selectable_value(&mut open.shown, di, device_title(p.data, di)); }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| close = ui.small_button("×").clicked());
            });
            let mut guard = p.filters.lock().unwrap();
            let filter = guard.devices.entry(open.shown).or_default();
            ui.push_id(open.shown, |ui| device_filter::controls(ui, filter, device_filter::sample_rate(p.data, open.shown), p.recording));
            // A click in the box leaves the keys with GRAPH.
            key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
        });
    });
    let busy = std::mem::replace(&mut open.busy, key_focus::text_input_focused(ui.ctx()) || crate::app::other_popup_open(ui.ctx(), id));
    if !busy && ui.input(|i| i.key_pressed(egui::Key::Escape)) { close = true; }
    // Also after a click in a list of the box, which lies on a layer of its own.
    if close { key_focus::give(ui.ctx(), Target::GraphTools(p.slot)); } else { st.filter = Some(open); }
}

// ───────────────────────────── Cells ─────────────────────────────

#[allow(clippy::too_many_arguments)]
fn cells(ui: &mut Ui, st: &mut State, p: Pane<'_>, layout: &Layout, ready: bool, area: Rect, outlined: Option<usize>, edit: &mut Option<Edit>, out: &mut Out) {
    let Pane { data, frame, file_id, slot, .. } = p;
    let filled = layout.cells.iter().flatten().count();
    let alone = st.enlarged.filter(|&at| filled > 1 && layout.cells.get(at).is_some_and(Option::is_some));
    let grid = Grid {
        area, alone,
        rows: if alone.is_some() { 1 } else { layout.rows },
        cols: if alone.is_some() { 1 } else { layout.cols },
    };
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
            _ => match cell.resolve(data) {
                None => Content::Text("Not in this file"),
                Some((di, _)) if data.devices[di].plate.is_none() && data.emg_pending => {
                    if p.emg_failure.is_none() && drawing { st.request_emg = true; }
                    Content::Text(if p.emg_failure.is_some() { "장치 자료를 읽지 못했어요." } else { "Loading EMG…" })
                }
                Some((di, channels)) => Content::Device { di, channels, display: displays.entry(di).or_insert_with(|| {
                    let mut guard = p.filters.lock().unwrap();
                    let filter = guard.devices.entry(di).or_default();
                    if drawing { filter.update(data, di, ui.ctx()); }
                    filter.display()
                }).clone() },
            },
        };
        if drawing { st.prepare(ui, &p, at, cell, &content); }
        shown.push(Shown { at, cell: cell.clone(), rect, content });
    }
    st.visible = shown.iter().map(|s| s.at).collect();
    if drawing {
        // The app starts the workers in its next frame.
        if com_shown && !st.com_shown || angles_shown && !st.angles_shown { ui.ctx().request_repaint(); }
        (st.com_shown, st.angles_shown, st.body_waiting) = (com_shown, angles_shown, body_waiting);
    }

    let columns = columns(&grid, &shown);
    // A drag of a name or a chip over the cells: no plot takes the mouse.
    let probe = model::PROBE.get().and_then(|p| p.drag).filter(|(di, at)| *di < p.data.devices.len() && places.contains(at));
    let payload = egui::DragAndDrop::payload::<Payload>(ui.ctx())
        .or_else(|| probe.map(|(di, _)| Arc::new(Payload { label: device_title(p.data, di), items: model::items(p.data, di), from: None })));
    let pointer = probe.map(|(_, at)| grid.rect(at).center()).or_else(|| ui.input(|i| i.pointer.hover_pos()));
    let target = payload.as_ref().and(pointer).and_then(|p| places.iter().copied().find(|&at| grid.rect(at).contains(p)));

    // 1. The mouse in every cell and strip: one extent, one range.
    let mut goto = None;
    let mut inputs = Vec::new();
    for s in &shown {
        let column = &columns[grid.spot(s.at).1];
        let mut rows = None;
        let place = match &s.content {
            Content::Text(_) | Content::NoStatic(_) => None,
            Content::Tracks => {
                let (body, band) = tracks_rects(s, &grid);
                rows = ui.add_enabled_ui(p.enabled && payload.is_none(), |ui| {
                    tracks::input(ui, tracks::Place { rows: body, band, gutter: column.gutter }, p.tracks, data, file_id, frame, p.primary, p.range)
                }).inner;
                None
            }
            Content::Markers(_) | Content::Device { .. } | Content::Curves { .. } => Some(graph::Place::cell(
                s.body().with_max_x(s.body().right() - column.inset), column.gutter, st.lane_count(s),
            )),
        };
        let input = place.map(|place| {
            let keep_out = if payload.is_some() { s.rect } else { Rect::NOTHING };
            let zoom = st.runtimes[s.at].as_mut().map(|r| &mut r.zoom);
            let input = graph::input(ui, extent, cell_id(extent, s.at), &place, keep_out, take, Some(frame), Some(p.range), zoom);
            goto = goto.or(input.goto);
            (place, input)
        });
        inputs.push((input, rows));
    }
    let bottom_tracks = columns.iter().any(|c| c.bottom_tracks);
    let bottom = area.bottom() - if grid.cols == 1 && bottom_tracks { panels::BAND_H } else { 0.0 };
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
    graph::follow(ui.ctx(), extent, take, frame);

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
            if rows.click.is_some() { out.click = rows.click; }
            tracks::paint(ui, p.tracks, rows, data, file_id, frame, p.selected, *p.range, p.comments, p.picked);
        } else if let Content::Text(text) = s.content {
            ui.painter().rect_filled(s.body(), 0.0, theme::GRAPH_BG);
            message(ui, s.body(), text);
        } else if let Content::NoStatic(text) = s.content {
            ui.painter().rect_filled(s.body(), 0.0, theme::GRAPH_BG);
            let id = ui.id().with(("pick static", s.at));
            out.pick_static |= ui.add_enabled_ui(p.enabled && payload.is_none(), |ui| no_static(ui, s.body(), id, text)).inner;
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
                *edit = match payload.from {
                    Some(from) => (from != at).then_some(Edit::Move(from, at)),
                    None => Some(Edit::Drop(at, payload.items.clone())),
                };
            }
        }
    }
    if st.open == Some(Open::Filter) {
        let devices: Vec<_> = shown.iter().filter_map(|s| match s.content { Content::Device { di, .. } => Some(di), _ => None }).take(1).collect();
        if !devices.is_empty() { st.toggle_filter(&devices, area.min + vec2(20.0, 24.0)); }
    }
    // Opened by an option, not by a click on a badge.
    if let Some(open) = st.filter.as_mut().filter(|open| open.at == egui::Pos2::ZERO) { open.at = area.min + vec2(20.0, 24.0); }
    filter_box(ui, st, &p);
    st.close_lost_menu(ui.ctx());
    if out.action.is_none() { out.action = goto.map(Action::GotoFrame); }
}

/// Key of a cell's own drags. The first one's is the extent's (benchmarks look it up).
fn cell_id(extent: Id, at: usize) -> Id {
    if at == 0 { extent } else { extent.with(("cell", at)) }
}

fn columns(grid: &Grid, shown: &[Shown<'_>]) -> Vec<Column> {
    let size = grid.size();
    (0..grid.cols).map(|col| {
        let mut inside = shown.iter().filter(|s| grid.spot(s.at).1 == col && matches!(s.content, Content::Tracks)).peekable();
        let tracks = inside.peek().is_some();
        Column {
            gutter: if tracks { tracks::name_width(size.x) } else { graph::gutter(size.x) },
            inset: if tracks { tracks::scroll_width() } else { 0.0 },
            bottom_tracks: inside.any(|s| grid.spot(s.at).0 + 1 == grid.rows),
        }
    }).collect()
}

/// Rows and band of a Tracks cell.
fn tracks_rects(s: &Shown<'_>, grid: &Grid) -> (Rect, Rect) {
    let body = s.body();
    let split = pos2(body.right(), body.bottom() - panels::BAND_H);
    let rows = Rect::from_min_max(body.min, split);
    // Only a single column can put its bottom band below the time strip.
    let bottom = if grid.cols == 1 && grid.spot(s.at).0 + 1 == grid.rows { grid.area.bottom() } else { body.bottom() };
    let band = Rect::from_x_y_ranges(body.x_range(), bottom - panels::BAND_H..=bottom);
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
fn no_static(ui: &Ui, rect: Rect, id: Id, text: &str) -> bool {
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
    if both { response.on_hover_text(hover) } else { response.on_hover_text(format!("{text}\n{hover}")) }.clicked()
}

/// A cell the list or a drag points at.
fn mark(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, 0.0, theme::ACCENT.gamma_multiply(0.10));
    ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5_f32, theme::ACCENT));
}

impl State {
    /// Curves of a visible cell, prepared on workers.
    fn prepare(&mut self, ui: &Ui, p: &Pane<'_>, at: usize, cell: &Cell, content: &Content<'_>) {
        let Some(runtime) = &mut self.runtimes[at] else { return };
        match (&mut runtime.body, content) {
            (Body::Markers(cache), Content::Markers(markers)) => {
                let combined = *cell == Cell::Combined;
                if let Cell::Selected { axes } | Cell::Marker { axes, .. } = cell {
                    cache.set_axes([0, 1, 2].map(|k| axes.has(k)));
                }
                cache.prepare_arc(p.data, p.file_id, markers, p.overlays, p.shown, ui.ctx(), combined);
                cache.hover_at = self.hover.and_then(|m| markers.iter().position(|&k| k == m));
            }
            (Body::Device(graph), Content::Device { di, channels, display }) => {
                let key = graph_key(p.data, cell, display, p.file_id);
                if graph.as_ref().is_none_or(|g| g.key != key) {
                    let mut next = CellGraph::new(p.data, cell, *di, channels, display, p.file_id);
                    // Nothing of the old curves stays: the name beside them is the new filter's already.
                    if let Some(old) = graph.as_mut().filter(|old| old.key.0 == key.0 && old.key.1 == key.1) {
                        let mut drawn = std::mem::take(&mut old.drawn);
                        drawn.retarget_background(std::mem::take(&mut next.drawn));
                        next.drawn = drawn;
                    }
                    crate::model::views::drop_later(graph.replace(Box::new(next)));
                }
                let graph = graph.as_mut().unwrap();
                let device = &p.data.devices[*di];
                if device.plate.is_none() {
                    let name = model::display_name(p.names, p.data, *di, channels[0]);
                    if graph.lanes[0].letter != name { graph.lanes[0].letter = name.to_owned(); }
                    graph.drawn.set_signal_name(name);
                } else {
                    graph.drawn.set_signal_name(&device_title(p.data, *di));
                }
            }
            (Body::Curves(graph), Content::Curves { curves, places }) => {
                if graph.as_ref().is_some_and(|g| Arc::ptr_eq(&g.curves, curves) && g.places == *places) { return; }
                let mut next = CurveGraph::new(curves, places, cell.saved_name());
                if let Some(old) = graph.as_mut() {
                    let mut drawn = std::mem::take(&mut old.drawn);
                    drawn.retarget_background(std::mem::take(&mut next.drawn));
                    next.drawn = drawn;
                }
                crate::model::views::drop_later(graph.replace(Box::new(next)));
            }
            (Body::Curves(graph), Content::Text(_) | Content::NoStatic(_)) => crate::model::views::drop_later(graph.take()),
            _ => {}
        }
    }

    fn lane_count(&self, s: &Shown<'_>) -> usize {
        match &s.content {
            Content::Device { channels, .. } => channels.len(),
            Content::Curves { places, .. } => places.len(),
            Content::Markers(_) => if s.cell == Cell::Combined { 1 } else { s.cell.lines().len() },
            _ => 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(&mut self, ui: &mut Ui, s: &Shown<'_>, place: &graph::Place, input: &graph::Input, p: &Pane<'_>, extent: Id, spans: &[graph::Span]) -> graph::Parts {
        let Some(runtime) = &mut self.runtimes[s.at] else { return Vec::new() };
        let zoom = &runtime.zoom;
        let mut nameless;
        let (lanes, gaps, drawn) = match (&mut runtime.body, &s.content) {
            (Body::Markers(cache), Content::Markers(markers)) => {
                let (lanes, gaps, drawn) = cache.get(p.data, p.file_id, markers);
                // A locked cell may not hold the picked marker: then the first one, named beside its value.
                drawn.set_value_marker(p.primary.and_then(|m| markers.iter().position(|&k| k == m)).unwrap_or(0), s.cell == Cell::Combined);
                (lanes, gaps, drawn)
            }
            (Body::Device(Some(graph)), Content::Device { .. }) => {
                let graph = &mut **graph;
                (&graph.lanes[..], &graph.signal.gaps[..], &mut graph.drawn)
            }
            // A missing frame is a gap in the line, without a mark.
            (Body::Curves(Some(graph)), Content::Curves { .. }) => (&graph.lanes[..], &[][..], &mut graph.drawn),
            _ => return Vec::new(),
        };
        // Without a gutter the letter would lie on the curve; a one-line cell has it in its chip.
        let lanes = if place.gutter() == 0.0 && lanes.len() == 1 && !lanes[0].letter.is_empty() {
            nameless = lanes.to_vec();
            nameless[0].letter.clear();
            &nameless
        } else { lanes };
        let turns = if let Content::Curves { curves, .. } = &s.content { &curves.turns[..] } else { &[] };
        graph::paint(ui, place, input, Some(drawn), &graph::Picture {
            extent, take: (p.data.start_frame, p.data.end_frame), frame: p.frame, lanes, gaps, turns, look: &Look::pane(),
            spans, range: Some(*p.range), zoom: Some(zoom), value_outside: true, flow: Some(p.flow),
        })
    }
}

/// Head (may be cut) and tail (stays) of a cell's name, and what pointing at it says.
fn chip_text(s: &Shown<'_>, p: &Pane<'_>) -> (Vec<(String, Color32)>, Vec<(String, Color32)>, String) {
    let data = p.data;
    let dim = |text: &str| (text.to_owned(), theme::TEXT_DIM);
    let plain = |text: &str| (text.to_owned(), theme::TEXT);
    let name = |marker: usize| {
        let marker = &data.markers[marker];
        (marker.name.clone(), if marker.present(p.frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED })
    };
    let lines = |axes: Axes| {
        let letters: String = axes.iter().map(|k| ["X", "Y", "Z"][k]).collect();
        if axes == Axes::default() { vec![] } else { vec![dim(" · "), plain(&letters)] }
    };
    let markers = |title: &str| {
        let mut head = vec![plain(title)];
        for &marker in &p.graphed.0 {
            head.push(dim(" · "));
            head.push(name(marker));
        }
        let all: Vec<_> = p.graphed.0.iter().map(|&m| data.markers[m].name.as_str()).collect();
        (head, all.join(" · "))
    };
    let more = |tail: &mut Vec<_>| if p.graphed.1 > p.graphed.0.len() {
        tail.push(dim(&format!("  {}", panels::left_out_text(p.graphed.0.len(), p.graphed.1))));
    };
    match (&s.cell, &s.content) {
        (Cell::Selected { axes }, _) => {
            let (head, all) = markers("Selected");
            let mut tail = lines(*axes);
            more(&mut tail);
            (head, tail, all)
        }
        (Cell::Combined, _) => {
            let (head, all) = markers("Combined");
            let mut tail = vec![];
            more(&mut tail);
            (head, tail, all)
        }
        (Cell::Marker { axes, .. }, Content::Markers(marker)) => {
            let group = &data.groups[data.markers[marker[0]].group].title;
            (vec![name(marker[0])], lines(*axes), format!("{} · {group}", data.markers[marker[0]].name))
        }
        (Cell::Marker { axes, name, .. }, _) => (vec![plain(name)], lines(*axes), name.clone()),
        (cell @ Cell::Com { axes, .. }, content) => {
            let (letters, mut about): (Vec<_>, Vec<_>) = if let Content::Curves { curves, places } = content {
                places.iter().map(|&at| (curves.lanes[at].letter, curves.lanes[at].about)).unzip()
            } else { axes.iter().map(|k| (AXES[k].0, "")).unzip() };
            about.insert(0, cell.saved_name());
            about.retain(|line| !line.is_empty());
            let tail = if letters.len() < 3 { vec![dim(" · "), plain(&letters.join(" "))] } else { vec![] };
            (vec![plain(cell.saved_name())], tail, about.join("\n"))
        }
        (cell @ Cell::Joint { joint, side }, _) => (vec![plain(cell.saved_name())], vec![], model::joint_about(*joint, *side)),
        (cell, _) => {
            let Some((di, channels)) = cell.resolve(data) else {
                let name = if let Cell::Channel { channel, .. } = cell { channel } else { cell.saved_name() };
                return (vec![plain(name)], vec![], name.to_owned());
            };
            let title = cell_title(data, cell, di, &channels, p.names);
            let about = match data.devices[di].plate.and_then(|plate| data.plates.get(plate)) {
                Some(plate) => format!("{title} · max |Fz|: {:.1}", plate.fz_abs_max),
                None => format!("{title} · ch {}", channels[0]),
            };
            match title.rsplit_once(" · ") {
                Some((device, line)) if channels.len() == 1 && data.devices[di].plate.is_some() => (vec![plain(device)], vec![dim(" · "), plain(line)], about),
                _ => (vec![plain(&title)], vec![], about),
            }
        }
    }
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
    let badge = if let Content::Device { display, .. } = &s.content { display_badge(display) } else { None };
    let device = matches!(s.content, Content::Device { .. });
    let enlarges = ready && several && (hovered || enlarged);
    let filters = badge.is_some() || device && hovered;
    let plate_lines = ready && hovered && matches!(&s.content, Content::Device { di, .. } if p.data.devices[*di].plate.is_some() && p.data.devices[*di].channels.len() > 1);
    let turned = matches!(&s.content, Content::Curves { curves, .. } if curves.turned);
    let marks = [enlarges, filters, plate_lines, turned].iter().filter(|on| **on).count() as f32 * (MARK_W + 4.0);
    let mut right = row.right() - 4.0;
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
    let room = right - row.left() - 13.0 - 16.0 - marks;
    if let ([(name, color)], true, Cell::Channel { .. } | Cell::ChannelIndex { .. }) = (&mut head[..], tail.is_empty(), &s.cell) {
        // `AnalogChannel12` in a narrow cell: its number tells it from the others.
        let number = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        if number < name.len() && elided(&painter, &[(name.clone(), *color)], 10.5, f32::INFINITY).size().x > room {
            tail.push((name.split_off(number), *color));
        }
    }
    let tail = elided(&painter, &tail, 10.5, f32::INFINITY);
    let room = room - tail.size().x;
    // The number alone when nothing of the name fits.
    let head = if room < 12.0 && !tail.is_empty() { elided(&painter, &[], 10.5, 0.0) } else { elided(&painter, &head, 10.5, room.max(12.0)) };
    let chip = Rect::from_min_size(row.min + vec2(0.0, 0.5), vec2((13.0 + head.size().x + tail.size().x + 16.0).min(row.width()), CHIP_H - 1.5));
    let joint = match &s.cell {
        Cell::Joint { joint, side } if p.focus_joints => Some((*joint, *side)),
        _ => None,
    };
    let focused = joint.is_some() && joint == st.joint_focus;
    painter.rect_filled(chip, 2.0, if focused { theme::ACTIVE_VIEW } else { Color32::from_gray(18) });
    let dot = match &s.cell {
        Cell::Plate { .. } => theme::ACCENT,
        Cell::Channel { .. } | Cell::ChannelIndex { .. } => EMG_DOT,
        Cell::Com { .. } | Cell::Joint { .. } => BODY_DOT,
        _ => MARKER_DOT,
    };
    painter.circle_filled(chip.left_center() + vec2(6.0, 0.0), 2.5, dot);
    let text_y = |galley: &egui::Galley| chip.center().y - galley.size().y / 2.0;
    let head_w = head.size().x;
    painter.galley(pos2(chip.left() + 12.0, text_y(&head)), head, theme::TEXT);
    painter.galley(pos2(chip.left() + 12.0 + head_w, text_y(&tail)), tail, theme::TEXT);
    let cross = Rect::from_min_max(pos2(chip.right() - 16.0, chip.top()), chip.max);
    let sense = if joint.is_some() { Sense::click_and_drag() } else { Sense::drag() };
    let grip = ui.interact(Rect::from_min_max(chip.min, cross.left_bottom()), id, if ready { sense } else { Sense::hover() });
    if grip.clicked() && ready && joint.is_some() {
        st.joint_focus = if focused { None } else { joint };
        ui.ctx().request_repaint();
    }
    if ready && grip.drag_started() {
        let label = if matches!(s.cell, Cell::Com { .. } | Cell::Joint { .. }) { s.cell.saved_name().to_owned() } else { about.clone() };
        grip.dnd_set_drag_payload(Payload { label, items: vec![s.cell.clone()], from: Some(s.at) });
    }
    let grip = if ready { grip.on_hover_cursor(egui::CursorIcon::Grab) } else { grip };
    if !about.is_empty() { grip.on_hover_text(about); }
    let close = ui.interact(cross, id.with("close"), Sense::click()).on_hover_text("Close cell");
    painter.text(cross.center(), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), if close.hovered() { theme::TEXT } else { theme::TEXT_DIM });
    if close.clicked() && ready { *edit = Some(Edit::Close(s.at)); }

    // Beside the chip, while there is room.
    let x = std::cell::Cell::new(chip.right() + 4.0);
    let place = |width: f32| (x.get() + width <= right).then(|| {
        let rect = Rect::from_min_size(pos2(x.get(), chip.top()), vec2(width, chip.height()));
        x.set(x.get() + width + 4.0);
        rect
    });
    if enlarges {
        if let Some(rect) = place(MARK_W) {
            #[cfg(test)] st.marks.push((s.at, "enlarge", rect));
            let response = ui.interact(rect, id.with("enlarge"), Sense::click())
                .on_hover_text(if enlarged { "Show all cells (Esc)" } else { "Enlarge this cell" });
            if enlarged { painter.rect_filled(rect, 2.0, theme::ACTIVE_VIEW); }
            enlarge_icon(&painter, rect.center(), if enlarged { Color32::WHITE } else { theme::TEXT });
            if response.clicked() { *edit = Some(Edit::Enlarge((!enlarged).then_some(s.at))); }
        }
    }
    if turned {
        let _rect = auto_dir_tag(ui, &painter, id.with("auto_dir"), right - x.get(), place);
        #[cfg(test)] if let Some(rect) = _rect { st.marks.push((s.at, AUTO_DIR, rect)); }
    }
    let Content::Device { di, .. } = &s.content else { return };
    if let (Cell::Plate { lanes, .. }, true) = (&s.cell, ready) {
        let list_id = id.with("lanes");
        let open = ui.memory(|m| m.is_popup_open(list_id));
        if plate_lines || open {
            let after = if filters { MARK_W + 4.0 } else { 0.0 };
            let word = right - x.get() - after >= 46.0;
            if let Some(rect) = place(if word { 46.0 } else { MARK_W }) {
                let response = small_button(ui, rect, id.with("lanes_button"), if word { "Lanes" } else { "" }, open).on_hover_text("Lines of this plate");
                triangle(&painter, pos2(rect.right() - 8.0, rect.center().y), false, theme::TEXT);
                st.menus.push(list_id);
                if response.clicked() { ui.memory_mut(|m| m.toggle_popup(list_id)); }
                let offer = LaneSet::first(p.data.devices[*di].channels.len());
                let picked = egui::popup::popup_below_widget(ui, list_id, &response, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                    let picked = crate::ui::graph::float::lanes_list(ui, *lanes, offer);
                    key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
                    picked
                }).flatten();
                if let Some(set) = picked { *edit = Some(Edit::Lanes(s.at, set)); }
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
        if response.clicked() { st.toggle_filter(&[*di], rect.left_bottom() + vec2(0.0, 2.0)); }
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
        if ui.add_enabled(can_merge, egui::Button::new(RichText::new(title).size(10.5)).small())
            .on_disabled_hover_text("두 줄을 선택해 주세요. 한 줄 이상은 이름이 있어야 해요.")
            .on_hover_text(match (free_rows, up) {
                (1, true) => "Keep the named track",
                (1, false) => "Keep the free track",
                (_, true) => "Keep the upper track",
                (_, false) => "Keep the lower track",
            })
            .clicked()
        {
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

fn cell_name(cell: &Cell, p: &Pane<'_>) -> String {
    match cell.resolve(p.data) {
        Some((di, channels)) => cell_title(p.data, cell, di, &channels, p.names),
        None => cell.saved_name().to_owned(),
    }
}

// ───────────────────────────── Body curves ─────────────────────────────

/// Drawing state of a Body cell. Its curves come finished (`model/body/curves.rs`).
struct CurveGraph {
    curves: Arc<Curves>,
    places: Vec<usize>,
    lanes: Vec<Lane>,
    drawn: graph::Drawn,
}
impl CurveGraph {
    fn new(curves: &Arc<Curves>, places: &[usize], name: &str) -> Self {
        let lanes = places.iter().map(|&at| {
            let lane = &curves.lanes[at];
            Lane { letter: lane.letter.to_owned(), color: AXES[lane.axis].1, runs: lane.runs.clone(), unit: curves.unit }
        }).collect();
        let mut drawn = graph::Drawn::background();
        drawn.set_signal(0);
        drawn.set_signal_name(name);
        Self { curves: curves.clone(), places: places.to_vec(), lanes, drawn }
    }
}

// ───────────────────────────── Device curves ─────────────────────────────

pub(super) struct CellGraph {
    pub(super) key: (usize, Cell, usize, bool, u64),
    // Retain sources so pointer cache keys cannot be reused after a result is evicted.
    pub(super) _display: Display,
    pub(super) signal: Arc<SignalView>,
    pub(super) lanes: Vec<Lane>,
    pub(super) drawn: graph::Drawn,
}
impl CellGraph {
    fn new(
        data: &ViewData,
        cell: &Cell,
        di: usize,
        channels: &[usize],
        display: &Display,
        file_id: usize,
    ) -> Self {
        let d = &data.devices[di];
        let processed = display.output.is_some();
        let raw = processed && display.show_raw;
        let make = |ci: usize, signal: &Arc<SignalView>, shade: f32| {
            let (letter, color) = if d.plate.is_some() && ci < 6 {
                (PLATE_LANES[ci].0.to_owned(), PLATE_LANES[ci].1)
            } else {
                (
                    d.channels[ci]
                        .name
                        .trim_start_matches("AnalogChannel")
                        .to_owned(),
                    Color32::from_rgb(200, 200, 200),
                )
            };
            Lane {
                letter,
                color: color.gamma_multiply(shade),
                runs: signal.runs.clone(),
                unit: "",
            }
        };
        let output = |ci: usize| {
            display
                .output
                .as_ref()
                .and_then(|o| o.channels.get(ci))
                .unwrap_or(&d.channels[ci].signal)
        };
        let lanes = channels
            .iter()
            .map(|&ci| {
                if raw {
                    make(ci, &d.channels[ci].signal, 0.22)
                } else {
                    make(ci, output(ci), 1.0)
                }
            })
            .collect();
        let mut drawn = graph::Drawn::background();
        if d.plate.is_none() && (!processed || raw) {
            let shade = if raw { 0.14 } else { 0.35 };
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, &d.channels[ci].raw_min, shade))
                    .collect(),
            );
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, &d.channels[ci].raw_max, shade))
                    .collect(),
            );
        }
        if raw {
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, output(ci), 1.0))
                    .collect(),
            );
        }
        if d.plate.is_none() && processed {
            for upper in [false, true] {
                drawn.push_more(
                    channels
                        .iter()
                        .map(|&ci| {
                            let band = display
                                .output
                                .as_ref()
                                .and_then(|o| o.bands.get(ci))
                                .and_then(Option::as_ref);
                            make(
                                ci,
                                band.map_or(output(ci), |b| if upper { &b.1 } else { &b.0 }),
                                0.35,
                            )
                        })
                        .collect(),
                );
            }
        }
        // Raw curves lie under the signal: one set, or with the raw envelope three.
        drawn.set_signal(if !raw { 0 } else if d.plate.is_none() { 3 } else { 1 });
        Self {
            key: graph_key(data, cell, display, file_id),
            _display: display.clone(),
            signal: output(channels[0]).clone(),
            lanes,
            drawn,
        }
    }
}
fn graph_key(
    data: &ViewData,
    cell: &Cell,
    display: &Display,
    file: usize,
) -> (usize, Cell, usize, bool, u64) {
    (
        file,
        cell.clone(),
        display
            .output
            .as_ref()
            .map_or(0, |o| Arc::as_ptr(o) as usize),
        display.show_raw,
        data.analog_generation(),
    )
}

fn device_title(data: &ViewData, di: usize) -> String {
    let d = &data.devices[di];
    d.plate
        .and_then(|pi| data.plates.get(pi))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| {
            data.take
                .device_names
                .get(di)
                .and_then(Option::as_ref)
                .map_or_else(
                    || format!("Analog device {} ({} ch)", di + 1, d.channels.len()),
                    |name| format!("{name} ({} ch)", d.channels.len()),
                )
        })
}
fn cell_title(
    data: &ViewData,
    cell: &Cell,
    di: usize,
    channels: &[usize],
    names: &ChannelNames,
) -> String {
    match cell {
        Cell::Plate { .. } if channels.len() == 1 => format!(
            "{} · {}",
            device_title(data, di),
            PLATE_LANES[channels[0]].0
        ),
        Cell::Plate { .. } => device_title(data, di),
        _ => model::display_name(names, data, di, channels[0]).to_owned(),
    }
}
fn display_badge(display: &Display) -> Option<&str> {
    display
        .output
        .as_ref()
        .map(|o| o.badge.as_str())
        .filter(|s| !s.is_empty())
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
