//! What an action holds, the two stacks, the action log entries and the snapshots of tabs.
use super::*;
use crate::ui::action_queue::path_text;
use crate::app::edit::PanelSetting;
use crate::model::action_source::ActionSource;
use crate::ui::labeling::LabelingMode;
use serde_json::{json, Value};
use tak_core::edit::{EditSelection, Revision};

/// At most this many actions are kept (the oldest go first). Not a limit on comments.
pub(in crate::app) const MAX_UNDO: usize = 500;

/// The pane layout with the file of each view slot (what an open / close / move puts back).
#[derive(Clone)]
pub(in crate::app) struct LayoutSnap {
    /// Stable owner; swapping whole layouts must never apply this to another tab.
    pub(super) tab: Option<layout_tabs::TabId>,
    pub(super) dock: DockState<Pane>,
    pub(super) shape: u64,
    pub(super) hidden: dock::Hidden,
    /// Where the closed panels open again in this arrangement.
    pub(super) panel_places: Option<dock::Places>,
    /// File shown or being read in each view slot.
    pub(super) files: [Option<PathBuf>; MAX_VIEWS],
    /// The particular closed view, so a reused same-file slot cannot consume an old item.
    pub(super) file_ids: [usize; MAX_VIEWS],
    /// Each layout owns its viewing position; later opens must not replace it in file memory.
    pub(super) spots: [Option<Spot>; MAX_VIEWS],
    pub(super) picked: [Option<u64>; MAX_VIEWS],
    pub(super) comments: [crate::model::comment_selection::CommentSelection; MAX_VIEWS],
    pub(super) list_anchors: [[panels::ListSelectionState; 2]; MAX_VIEWS],
    pub(super) linked_picks: [panels::LinkedLabelPick; MAX_VIEWS],
    /// Keep editable state across reversible layout changes without sharing ViewData.
    pub(super) documents: [Option<crate::model::views::EditSession>; MAX_VIEWS],
    /// Kept with the document even after heavy close-history runtimes are evicted.
    /// A fallback disk read may reuse that identity only after its worker verifies freshness.
    pub(super) source_stamps: [Option<crate::model::views::SourceStamp>; MAX_VIEWS],
    pub(super) edit_selections: [Option<EditSelection>; MAX_VIEWS],
    /// The range each of those files had (a file read again gets it back).
    pub(super) ranges: [Range; MAX_VIEWS],
    pub(super) playback_controls: [PlaybackControls; MAX_VIEWS],
    /// The active view then (put back with the layout; choosing a view is no action itself).
    pub(super) active: usize,
    /// The file laid over each view slot (plan step 7; only once it is on screen) and whose
    /// markers were shown there ([own file, overlay]; both true without an overlay).
    pub(super) overlays: [[Option<PathBuf>; views::OVERLAY_LIMIT]; MAX_VIEWS],
    pub(super) shown: [[bool; views::FILE_SLOTS]; MAX_VIEWS],
    /// List selection travels with the existing layout action; plain row activation does
    /// not gain a separate undo step.
    pub(super) editor_selection: crate::ui::explorer::open_editors::EditorSelection,
}

impl LayoutSnap {
    fn changes_primary(&self, to: &Self, slot: usize) -> bool {
        self.files[slot] != to.files[slot] || self.file_ids[slot] != to.file_ids[slot]
    }

    pub(super) fn changes_overlay(&self, to: &Self, slot: usize, index: usize) -> bool {
        self.changes_primary(to, slot) || self.overlays[slot][index] != to.overlays[slot][index]
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
struct PanelPlace {
    surface: usize,
    node: usize,
    tab: usize,
    visible: bool,
    position: Option<[f32; 2]>,
    size: Option<[f32; 2]>,
}

impl PanelPlace {
    fn of(dock: &DockState<Pane>, pane: Pane) -> Option<Self> {
        let (surface, node, tab) = dock.find_tab(&pane)?;
        let leaf = &dock[surface][node];
        let window = match dock.iter_surfaces().nth(surface.0) {
            Some(egui_dock::Surface::Window(_, state)) => Some(state.rect()),
            _ => None,
        };
        let rect = window.or_else(|| leaf.rect())
            .filter(|r| r.is_finite() && r.is_positive());
        let visible = matches!(leaf, egui_dock::Node::Leaf { active, .. } if *active == tab);
        Some(Self {
            surface: surface.0, node: node.0, tab: tab.0, visible,
            position: rect.map(|r| [r.min.x, r.min.y]),
            size: rect.map(|r| [r.width(), r.height()]),
        })
    }

    fn change(before: Option<Self>, after: Option<Self>) -> Option<&'static str> {
        match (before, after) {
            (None, None) => None,
            (None, Some(_)) => Some("Opened"),
            (Some(_), None) => Some("Closed"),
            (Some(a), Some(b)) if a.surface == 0 && b.surface != 0 => Some("Floated"),
            (Some(a), Some(b)) if a.surface != 0 && b.surface == 0 => Some("Docked"),
            (Some(a), Some(b)) if (a.surface, a.node, a.tab) != (b.surface, b.node, b.tab) => Some("Moved"),
            (Some(a), Some(b)) if a.size != b.size => Some("Resized"),
            (Some(a), Some(b)) if a.position != b.position => Some("Moved"),
            (Some(a), Some(b)) if a.visible != b.visible && b.visible => Some("Activated"),
            _ => None,
        }
    }
}

fn log_layout(before: &LayoutSnap, after: &LayoutSnap) -> (String, Value, Value) {
    let mut changes = Vec::new();
    let mut old = Vec::new();
    let mut new = Vec::new();
    for pane in Pane::PANELS.into_iter().chain((0..MAX_VIEWS).map(|slot| Pane::View(slot as u8))) {
        let name = match pane {
            Pane::View(slot) => format!("3D View {}", slot + 1),
            _ => pane.title().to_owned(),
        };
        let a = PanelPlace::of(&before.dock, pane);
        let b = PanelPlace::of(&after.dock, pane);
        if let Some(change) = PanelPlace::change(a, b) {
            changes.push(format!("{change} {name}"));
        }
        if a.is_some() { old.push(json!({"panel": name, "place": a})); }
        if b.is_some() { new.push(json!({"panel": name, "place": b})); }
    }
    let text = if changes.is_empty() {
        let names: Vec<_> = new.iter().filter_map(|pane| pane["panel"].as_str()).collect();
        format!("Resized layout for {}", names.join(", "))
    } else {
        changes.join(", ")
    };
    let details = |snap: &LayoutSnap, panels: Vec<Value>| json!({
        "files": snap.files.each_ref().map(|p| p.as_deref().map(path_text)),
        "overlays": snap.overlays.each_ref().map(|slots| slots.each_ref().map(|p| p.as_deref().map(path_text))),
        "shown": snap.shown, "active_view": snap.active + 1,
        "shape": snap.shape, "panels": panels, "hidden": snap.hidden,
    });
    (text, details(before, old), details(after, new))
}

fn comment_json(c: &Comment) -> Value {
    json!({"id": c.id, "frames": [c.start, c.end], "markers": c.markers,
        "type": c.comment_type, "meaning": c.type_meaning, "text": c.text})
}

enum LoggedPart {
    Marker(&'static str, String, Value, Arc<EditPatch>),
    Ready(&'static str, String, Value),
    DeletedComments {
        file: PathBuf,
        rows: Arc<Vec<Comment>>,
        owner: Option<(Option<layout_tabs::TabId>, usize)>,
    },
}

impl LoggedPart {
    fn kind_text(&self) -> (&'static str, &str) {
        match self {
            Self::Ready(kind, text, _) | Self::Marker(kind, text, ..) => (kind, text),
            Self::DeletedComments { .. } => ("comment_delete", "Deleted Comments"),
        }
    }

    fn into_json(self, undo: bool) -> Value {
        match self {
            Self::Marker(kind, text, mut data, patch) => {
                let part = if data.get("data").is_some() { &mut data["data"] } else { &mut data };
                part["marker_start"] = super::action_log::ActionLog::marker_start(&patch, undo);
                json!({"kind": kind, "text": text, "data": data})
            }
            Self::Ready(kind, text, data) => json!({"kind": kind, "text": text, "data": data}),
            Self::DeletedComments { file, rows, owner } => {
                let mut data = json!({"file": path_text(&file),
                    "change": {"before": rows.iter().map(comment_json).collect::<Vec<_>>()}});
                if let Some((tab, slot)) = owner {
                    data = json!({"layout_tab": tab, "view": slot + 1, "data": data});
                }
                json!({"kind": "comment_delete", "text": "Deleted Comments", "data": data})
            }
        }
    }
}

#[derive(Clone)]
pub(in crate::app) struct EditorBatchArchive {
    pub(in crate::app) id: u64,
    pub(super) open: Vec<Box<TabSnapshot>>,
    pub(super) closed: Vec<Box<TabSnapshot>>,
    pub(super) selection: crate::ui::explorer::open_editors::EditorSelection,
    pub(super) open_active: Option<u64>,
    pub(in crate::app) rows: Vec<crate::ui::explorer::open_editors::EditorRowId>,
}

impl EditorBatchArchive {
    pub(in crate::app) fn reopen_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.open.iter().flat_map(|tab| tab.layout.files.iter().flatten().chain(tab.layout.overlays.iter().flatten().flatten()))
    }

    pub(in crate::app) fn new(id: u64, open: Vec<Box<TabSnapshot>>, closed: Vec<Box<TabSnapshot>>,
        selection: crate::ui::explorer::open_editors::EditorSelection, open_active: Option<u64>,
        rows: Vec<crate::ui::explorer::open_editors::EditorRowId>) -> Self {
        Self { id, open, closed, selection, open_active, rows }
    }
    pub(in crate::app) fn rebind(&mut self, old: &Path, new: &Path) {
        for tab in self.open.iter_mut().chain(&mut self.closed) {
            let snap = &mut tab.layout;
            snap.editor_selection.rebind(old, new);
            for slot in 0..MAX_VIEWS {
                if snap.files[slot].as_deref() == Some(old) { snap.files[slot] = Some(new.into()); }
                for path in &mut snap.overlays[slot] { if path.as_deref() == Some(old) { *path = Some(new.into()); } }
                if let Some(spot) = &mut snap.spots[slot] { if Path::new(&spot.path) == old { spot.path = new.to_string_lossy().into_owned(); } }
            }
        }
        self.selection.rebind(old, new);
        for row in &mut self.rows { if row.path == old { row.path = new.into(); } }
    }
}

/// The small restore state of one tab, kept with a closed batch of OPEN EDITORS rows.
/// Heavy ViewData stays only in live/recently closed runtimes.
#[derive(Clone)]
pub(in crate::app) struct TabSnapshot {
    pub(super) name: String,
    pub(super) index: usize,
    pub(super) layout: LayoutSnap,
    pub(super) graph_boxes: Vec<GraphBox>,
    pub(super) plate_boxes: Vec<GraphBox>,
    pub(super) plate_channels: Vec<LaneSet>,
}

/// As in View::take_restore, use the incoming state until the target is on screen.
/// Its first pose has already consumed Restore while the full read is still pending.
pub(super) fn pending_view(v: &View) -> bool {
    v.path() != v.target()
}

fn layout_spot(v: &View) -> Option<Spot> {
    if pending_view(v) { v.restore.spot.clone() } else { v.spot() }
}

pub(super) fn layout_overlays(v: &View) -> [Option<&Path>; views::OVERLAY_LIMIT] {
    std::array::from_fn(|i| v.overlay_loads[i].as_ref().filter(|load| load.quiet)
        .map(|load| load.path.as_path()).or_else(|| v.overlay_path_at(i)))
}

pub(super) fn layout_document(v: &View) -> Option<crate::model::views::EditSession> {
    if pending_view(v) { v.restore.edit_document.clone().or_else(|| v.fresh_open_document()) } else { v.edit_document.clone() }
}

fn layout_source_stamp(v: &View) -> Option<crate::model::views::SourceStamp> {
    if pending_view(v) { v.fresh_open_source_stamp().or_else(|| v.source_stamp.clone()) } else { v.source_stamp.clone() }
}

fn layout_edit_selection(v: &View) -> Option<EditSelection> {
    if pending_view(v) { v.restore.edit_selection.clone() } else { v.data.as_ref().map(|_| v.edit_selection_state()) }
}

fn layout_picked(v: &View) -> Option<u64> {
    if pending_view(v) { v.restore.picked.flatten() } else { v.picked }
}

fn layout_comments(v: &View) -> crate::model::comment_selection::CommentSelection {
    if pending_view(v) { v.restore.comment_selection.clone().unwrap_or_default() } else { v.comment_selection.clone() }
}

fn layout_list_anchors(v: &View) -> [crate::ui::panels::ListSelectionState; 2] {
    if pending_view(v) { v.restore.list_anchors.clone().unwrap_or_default() } else { v.labels.list_selection.clone() }
}

fn layout_linked_pick(v: &View) -> crate::ui::panels::LinkedLabelPick {
    if pending_view(v) { v.restore.linked_pick.unwrap_or_default() } else { v.labels.linked_pick }
}

fn layout_range(v: &View) -> Range {
    if pending_view(v) { v.restore.range.unwrap_or(None) } else { v.range }
}

fn layout_playback_controls(v: &View) -> PlaybackControls {
    if pending_view(v) { v.restore.playback_controls.unwrap_or_default() } else { v.pb.controls() }
}

/// Display options and floating graph places (saved in the settings).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct Options {
    scene: SceneOptions,
    graph_float: bool,
    pub(super) graph_layouts: Option<Vec<crate::model::graph_cells::Layout>>,
    opacity: u8,
    graph_boxes: Vec<GraphBox>,
    plate_boxes: Vec<GraphBox>,
    plate_channels: Vec<LaneSet>,
    pub(super) channel_names: crate::model::graph_cells::ChannelNames,
    pub(super) emg_bindings: crate::model::activity::Bindings,
    labeling_increment: crate::model::label_increment::IncrementMode,
    labeling_link: bool,
    pub(super) marker_order: Vec<String>,
    pub(super) marker_orders: BTreeMap<String, Vec<String>>,
}

impl Options {
    pub(super) fn of(s: &Settings) -> Options {
        Options {
            scene: s.scene.clone(),
            graph_float: s.graph_float,
            graph_layouts: s.graph_layouts.clone(),
            opacity: s.graph_opacity,
            graph_boxes: s.graph_boxes.clone(),
            plate_boxes: s.plate_boxes.clone(),
            plate_channels: s.plate_channels.clone(),
            channel_names: s.channel_names.clone(),
            emg_bindings: s.emg_bindings.clone(),
            labeling_increment: s.labeling_increment,
            labeling_link: s.labeling_link,
            marker_order: s.marker_order.clone(),
            marker_orders: s.marker_orders.clone(),
        }
    }

    pub(super) fn same(&self, s: &Settings) -> bool {
        self.scene == s.scene
            && self.graph_float == s.graph_float
            && self.graph_layouts == s.graph_layouts
            && self.opacity == s.graph_opacity
            && self.graph_boxes == s.graph_boxes
            && self.plate_boxes == s.plate_boxes
            && self.plate_channels == s.plate_channels
            && self.channel_names == s.channel_names
            && self.emg_bindings == s.emg_bindings
            && self.labeling_increment == s.labeling_increment
            && self.labeling_link == s.labeling_link
            && self.marker_order == s.marker_order
            && self.marker_orders == s.marker_orders
    }

    /// `self` with everything that is only shown taken from `to`: what is left to go back to is
    /// names and lists the person made. `None` = nothing of that kind changed.
    fn content_before(&self, to: &Options) -> Option<Options> {
        let before = Options {
            graph_layouts: self.graph_layouts.clone(),
            channel_names: self.channel_names.clone(),
            emg_bindings: self.emg_bindings.clone(),
            marker_order: self.marker_order.clone(),
            marker_orders: self.marker_orders.clone(),
            ..to.clone()
        };
        (before != *to).then_some(before)
    }

    /// Status bar word for going from `self` to `to`.
    pub(super) fn words(&self, to: &Options) -> String {
        if self.marker_order != to.marker_order || self.marker_orders != to.marker_orders {
            "Marker order".into()
        } else if self.emg_bindings != to.emg_bindings {
            "EMG channels".into()
        } else if self.channel_names != to.channel_names {
            "Channel names".into()
        } else if self.graph_layouts != to.graph_layouts {
            "Saved layouts".into()
        } else if self.labeling_increment != to.labeling_increment || self.labeling_link != to.labeling_link {
            "Labeling".into()
        } else if self.scene != to.scene {
            "Display".into()
        } else if self.opacity != to.opacity {
            format!("Opacity {}%", to.opacity)
        } else if self.plate_channels != to.plate_channels {
            "Plate lanes".into()
        } else {
            "Graph".into()
        }
    }
}

/// Saved folders, their names and what is expanded in the Explorer.
#[derive(Clone, PartialEq)]
pub(in crate::app) struct Folders {
    pub(super) roots: Vec<PathBuf>,
    pub(super) names: HashMap<PathBuf, String>,
    pub(super) expanded: HashSet<PathBuf>,
    section_collapsed: bool,
    /// The OPEN EDITORS section folded (v0.26.0).
    editors_collapsed: bool,
}

impl Folders {
    pub(super) fn of(ws: &Workspace, ex: &ExplorerState) -> Folders {
        let (expanded, section_collapsed) = ex.folds();
        Folders { roots: ws.roots().to_vec(), names: ws.name_map().clone(), expanded: expanded.clone(), section_collapsed, editors_collapsed: ex.editors_collapsed }
    }

    pub(super) fn same(&self, ws: &Workspace, ex: &ExplorerState) -> bool {
        let (expanded, collapsed) = ex.folds();
        self.roots == ws.roots() && &self.names == ws.name_map() && &self.expanded == expanded && self.section_collapsed == collapsed && self.editors_collapsed == ex.editors_collapsed
    }
}

/// One change inside an action. Viewing actions carry a stable tab + slot in `View`;
/// the nested file path validates the slot. Marker changes still identify one shared document.
#[derive(Clone)]
pub(in crate::app) enum Part {
    Progress(crate::storage::take_progress::Pick),
    /// A recording deleted from its file. A worker takes it out and puts it back.
    /// `file` is the TAKM with the recording, also for a view of the TAK beside it. `real` is its
    /// address on the disk, since a file opened again can go by another spelling.
    Recording { file: PathBuf, real: PathBuf, deletion: Arc<crate::app::history::watch::delete::Deletion> },
    /// An EXPLORER file change; undoing it runs `file_ops::undo` on this record.
    Files(Arc<crate::app::files::file_ops::Change>),
    CommentTypes(crate::model::comment_types::Change),
    View { tab: Option<layout_tabs::TabId>, slot: usize, part: Box<Part> },
    Frame { file: PathBuf, before: i64, after: i64 },
    Camera { file: PathBuf, before: Camera, after: Camera },
    Selection { file: PathBuf, before: Selection, after: Selection },
    PanelSetting { file: PathBuf, before: PanelSetting, after: PanelSetting },
    /// QuickLabel on or off, for the whole window.
    LabelingMode { before: LabelingMode, after: LabelingMode },
    Range { file: PathBuf, before: Range, after: Range },
    PlaybackControls { file: PathBuf, before: PlaybackControls, after: PlaybackControls },
    Plate { file: PathBuf, before: Option<usize>, after: Option<usize> },
    GraphLock {
        file: PathBuf,
        before: Option<crate::ui::graph::conveniences::LockedSelection>,
        after: Option<crate::ui::graph::conveniences::LockedSelection>,
    },
    Speed { file: PathBuf, before: f64, after: f64 },
    Folds { file: PathBuf, before: HashSet<FoldKey>, after: HashSet<FoldKey> },
    /// Cells of the GRAPH pane, its list and the enlarged cell.
    GraphCells { file: PathBuf, before: crate::ui::graph::cells::Arrangement, after: crate::ui::graph::cells::Arrangement },
    /// A comment added or deleted; `cleared` = the picked range adding it cleared.
    Comment { file: PathBuf, change: Change, cleared: Range },
    /// One entire marker command, including selection / armed label, in global order.
    MarkerEdit { file: PathBuf, patch: Arc<EditPatch>, by_command: bool },
    Layout { before: Box<LayoutSnap>, after: Box<LayoutSnap> },
    ViewTransfer(Box<crate::app::layout::controller::ViewTransfer>),
    /// One atomic primary-file conversion across active and hidden layout tabs.
    TakmSwitch { batch: takm_save::SharedBatch },
    Options { before: Box<Options>, after: Box<Options> },
    EditorBatch { archive: Arc<EditorBatchArchive>, close_after: bool },
    EditorSelection { before: crate::ui::explorer::open_editors::EditorSelection, after: crate::ui::explorer::open_editors::EditorSelection },
    WorkspaceSelection { before: explorer::Selection, after: explorer::Selection },
    FileClipboard { before: Option<explorer::Clipboard>, after: Option<explorer::Clipboard> },
    FolderScope { before: Option<PathBuf>, after: Option<PathBuf> },
    Folders { before: Box<Folders>, after: Box<Folders> },
    /// How the COMMENTS pane is sorted (v0.17.0; not saved in the settings).
    Sort { before: comment_list::Sort, after: comment_list::Sort },
    TabSwitch { before: layout_tabs::TabId, after: layout_tabs::TabId },
    TabRename { id: layout_tabs::TabId, before: String, after: String },
    TabMove { id: layout_tabs::TabId, before: usize, after: usize },
    TabLifecycle {
        id: layout_tabs::TabId,
        before_open: bool,
        after_open: bool,
        name: String,
    },
}

/// An action split into what Ctrl+Z can take back and what only changed the view or a pick.
/// A marker edit or a Comment keeps its companions (selection, range, frame).
fn split_content(parts: Vec<Part>) -> (Vec<Part>, Vec<Part>) {
    if parts.iter().any(Part::changes_file_content) { return (parts, Vec::new()); }
    let content = |part: &mut Part| match part {
        Part::Progress(_) | Part::Files(_) | Part::CommentTypes(_) | Part::TakmSwitch { .. } | Part::TabRename { .. } => true,
        Part::Folders { before, after } => before.roots != after.roots || before.names != after.names,
        Part::Options { before, after } => match before.content_before(after) {
            Some(content) => { **before = content; true }
            None => false,
        },
        _ => false,
    };
    let (mut kept, mut shown) = (Vec::new(), Vec::new());
    for mut part in parts {
        if content(&mut part) { kept.push(part); } else { shown.push(part); }
    }
    (kept, shown)
}

impl Part {
    /// Marker data, a Comment or a recording: the change belongs to a file, whichever view shows it.
    pub(super) fn changes_file_content(&self) -> bool { matches!(self.inner(), Part::MarkerEdit { .. } | Part::Comment { .. } | Part::Recording { .. }) }

    fn action_log(&self, app: &TakViewerApp) -> LoggedPart {
        if let Part::Comment { file, change: Change::DeletedMany(rows), .. } = self.inner() {
            let owner = match self {
                Part::View { tab, slot, .. } => Some((*tab, *slot)),
                _ => None,
            };
            return LoggedPart::DeletedComments { file: file.clone(), rows: Arc::clone(rows), owner };
        }
        let ready = |kind, text, data| match self.inner() {
            Part::MarkerEdit { patch, .. } => LoggedPart::Marker(kind, text, data, patch.clone()),
            _ => LoggedPart::Ready(kind, text, data),
        };
        if let Part::View { tab, slot, part } = self {
            let (kind, text, data) = part.action_log_at(app.views.get(*slot));
            return ready(kind, text, json!({"layout_tab": tab, "view": slot + 1, "data": data}));
        }
        let (kind, text, data) = self.action_log_at(Some(app.view()));
        ready(kind, text, data)
    }

    // Exhaustive: a new undo part must name its recorded action and choose safe details.
    fn action_log_at(&self, view: Option<&View>) -> (&'static str, String, Value) {
        use super::action_log::{camera_json, selection_json};
        let values = |before, after| json!({"before": before, "after": after});
        let pair = |kind, text: &str, data| (kind, text.to_owned(), data);
        let result = match self {
            Part::View { part, .. } => return part.action_log_at(view),
            Part::Frame { before, after, .. } => pair("frame", &format!("Go to frame {after}"), values(json!(before), json!(after))),
            Part::Camera { before, after, .. } => pair("camera", "Changed camera", values(camera_json(*before), camera_json(*after))),
            Part::Selection { before, after, .. } => {
                let selection = |s: &Selection| view.map_or_else(|| json!(s.order), |v| selection_json(v, s));
                let summary = |s: &Selection| {
                    let comments: BTreeSet<_> = s.comments.ids().chain(s.comment).collect();
                    if !comments.is_empty() {
                        let ids = comments.iter().take(4).filter_map(|&id| view.map(|v| format!("#{}", v.comments.list.number(id)))).collect::<Vec<_>>().join(", ");
                        return format!("Comments {ids} ({})", comments.len());
                    }
                    let markers = s.order.iter().take(4).filter_map(|&i| {
                        view?.data.as_ref()?.markers.get(i).map(|m| m.name.as_str())
                    }).collect::<Vec<_>>().join(", ");
                    if s.order.is_empty() { "none".into() } else { format!("markers {markers} ({})", s.order.len()) }
                };
                pair("selection", &format!("Selection: {} → {}", summary(before), summary(after)),
                    values(selection(before), selection(after)))
            }
            Part::PanelSetting { before, after, .. } => pair("tool_setting", "Changed marker tool settings", values(json!(format!("{before:?}")), json!(format!("{after:?}")))),
            Part::LabelingMode { before, after } => pair("tool_setting", "Changed marker tool settings", values(json!(format!("Mode({before:?})")), json!(format!("Mode({after:?})")))),
            Part::Range { before, after, .. } => pair("range", "Changed frame range", values(json!(before), json!(after))),
            Part::PlaybackControls { before, after, .. } => pair("playback_controls", "Changed working range or direction",
                values(json!({"range": before.bounds(), "reverse": before.reverse()}),
                    json!({"range": after.bounds(), "reverse": after.reverse()}))),
            Part::Plate { before, after, .. } => pair("plate", "Changed force plate", values(json!(before), json!(after))),
            Part::GraphLock { before, after, .. } => pair("graph_lock", "Changed graph selection lock", values(json!(before.is_some()), json!(after.is_some()))),
            Part::Speed { before, after, .. } => pair("speed", "Changed playback speed", values(json!(before), json!(after))),
            Part::Folds { before, after, .. } => pair("marker_fold", "Changed marker group folds", json!({
                "folded": after.difference(before).map(|key| format!("{key:?}")).collect::<Vec<_>>(),
                "opened": before.difference(after).map(|key| format!("{key:?}")).collect::<Vec<_>>(),
            })),
            Part::GraphCells { before, after, .. } => {
                let cells = |a: &crate::ui::graph::cells::Arrangement| json!({"layout": a.layout, "list_open": a.list_open, "enlarged": a.enlarged});
                pair("graph_cells", "Changed graph cells", values(cells(before), cells(after)))
            }
            Part::Comment { change, cleared, .. } => {
                let (kind, text, data) = match change {
                    Change::Added(c) => ("comment_add", "Added Comment", json!({"after": comment_json(c), "cleared_range": cleared})),
                    Change::Deleted(c) => ("comment_delete", "Deleted Comment", json!({"before": comment_json(c)})),
                    Change::DeletedMany(rows) => ("comment_delete", "Deleted Comments", json!({"count": rows.len()})),
                    Change::Edited { before, after } => ("comment_edit", "Edited Comment", values(comment_json(before), comment_json(after))),
                };
                pair(kind, text, data)
            }
            Part::MarkerEdit { patch, .. } => {
                let result = &patch.result;
                let kind = match result.message.split(' ').next() {
                    Some("Label") => "label_assign",
                    Some("Unlabel") => "unlabel",
                    Some("Delete") => "marker_delete",
                    Some("Fill") => "fill",
                    Some("Smooth") => "smooth",
                    _ => "marker_edit",
                };
                pair(kind, &result.message, json!({
                    "frames": [patch.affected.first, patch.affected.last], "samples": result.samples,
                    "skipped": result.skipped, "changes": patch.changes.iter().map(|change| json!({
                        "uid": tak_core::tak::uid_hex(&change.uid),
                        "before": change.before.as_ref().map(|track| &track.name),
                        "after": change.after.as_ref().map(|track| &track.name),
                    })).collect::<Vec<_>>(),
                }))
            }
            Part::Progress(pick) => pair("progress", "Changed take progress", json!({
                "file": path_text(pick.target.path()), "before": pick.before.label(), "after": pick.after.label(),
            })),
            // The number only: the id would bring something of it back into the file.
            Part::Recording { deletion, .. } => pair("recordings", "Deleted a recording", json!({"recordings": deletion.number()})),
            Part::Files(change) => pair("explorer_file", &change.log_label(), change.log_details()),
            Part::CommentTypes(change) => pair("comment_types", "Changed Comment type settings", values(json!(change.before.rows()), json!(change.after.rows()))),
            Part::Layout { before, after } => {
                let (panels, old, new) = log_layout(before, after);
                let opened = before.files.iter().zip(&after.files).any(|(a,b)| a != b && b.is_some());
                let closed = before.files.iter().zip(&after.files).any(|(a,b)| a.is_some() && a != b);
                let overlay = before.overlays != after.overlays || before.shown != after.shown;
                let (kind, text) = match (opened, closed, overlay) {
                    (true, true, _) => ("file_replace", "Replaced an open take"),
                    (true, false, _) => ("file_open", "Opened take"),
                    (false, true, _) => ("file_close", "Closed take"),
                    (false, false, true) => ("overlay", "Changed overlay"),
                    (false, false, false) => ("panel_layout", panels.as_str()),
                };
                pair(kind, text, values(old, new))
            }
            Part::ViewTransfer(transfer) => pair("view_transfer", "Moved view to another tab", json!({
                "before": transfer.source, "after": transfer.destination, "view": transfer.slot + 1,
            })),
            Part::TakmSwitch { .. } => pair("convert", "Switched to converted TAKM", Value::Null),
            Part::EditorSelection { before, after } => pair("editor_selection", "Changed open editors selection", values(
                json!(format!("{:?}", before.selected)), json!(format!("{:?}", after.selected)))),
            Part::WorkspaceSelection { before, after } => {
                let files = |s: &explorer::Selection| json!(s.selected.iter().map(|p| path_text(p)).collect::<Vec<_>>());
                pair("workspace_selection", "Changed workspace selection", values(files(before), files(after)))
            }
            Part::FileClipboard { before, after } => {
                let clip = |c: &Option<explorer::Clipboard>| c.as_ref().map(|c| json!({
                    "files": c.paths.iter().map(|p| path_text(p)).collect::<Vec<_>>(), "cut": c.cut}));
                pair("file_clipboard", "Changed file clipboard", values(json!(clip(before)), json!(clip(after))))
            }
            Part::FolderScope { before, after } => pair("folder_scope", "Changed Find in Folder scope",
                values(json!(before.is_some()), json!(after.is_some()))),
            Part::EditorBatch { archive, close_after } => pair("editor_batch", if *close_after { "Closed open editors" } else { "Reopened closed editors" },
                json!({"batch": archive.id, "count": archive.rows.len()})),
            Part::Options { before, after } => {
                let (mut old, mut new) = (serde_json::Map::new(), serde_json::Map::new());
                macro_rules! changed {
                    ($field:ident) => { if before.$field != after.$field {
                        old.insert(stringify!($field).into(), json!(before.$field));
                        new.insert(stringify!($field).into(), json!(after.$field));
                    } };
                }
                changed!(scene); changed!(graph_float); changed!(graph_layouts); changed!(opacity);
                changed!(graph_boxes); changed!(plate_boxes); changed!(plate_channels);
                // The screen snapshot carries the effective rows. Bindings contain other people's tables.
                changed!(channel_names); changed!(labeling_increment);
                changed!(labeling_link); changed!(marker_order); changed!(marker_orders);
                let mut layout_changes = Vec::new();
                if before.graph_float != after.graph_float {
                    layout_changes.push(if after.graph_float { "Floated GRAPH".into() } else { "Docked GRAPH".into() });
                }
                for (name, a, b) in [
                    ("marker graph", &before.graph_boxes, &after.graph_boxes),
                    ("force plate graph", &before.plate_boxes, &after.plate_boxes),
                ] {
                    for (slot, (a, b)) in a.iter().zip(b).enumerate() {
                        if a == b { continue; }
                        let verb = if a.size != b.size { "Resized" } else if a.pos != b.pos { "Moved" }
                            else if b.collapsed { "Collapsed" } else { "Expanded" };
                        layout_changes.push(format!("{verb} {name} in 3D View {}", slot + 1));
                    }
                }
                let data = values(json!(old), json!(new));
                if layout_changes.is_empty() {
                    pair("view_options", &format!("Changed {}", before.words(after)), data)
                } else {
                    pair("panel_layout", &layout_changes.join(", "), data)
                }
            }
            Part::Folders { before, after } => {
                let folders = |s: &Folders| json!({"root_count": s.roots.len(),
                    "name_count": s.names.len(), "expanded_count": s.expanded.len(),
                    "workspace_folded": s.section_collapsed, "editors_folded": s.editors_collapsed});
                pair("workspace_folders", "Changed workspace folders or folds", values(folders(before), folders(after)))
            }
            Part::Sort { before, after } => pair("comment_sort", "Sorted Comments", values(json!(format!("{before:?}")), json!(format!("{after:?}")))),
            Part::TabSwitch { before, after } => pair("tab_switch", "Switched layout tab", values(json!(before), json!(after))),
            Part::TabRename { id, before, after } => pair("tab_rename", "Renamed layout tab", json!({"layout_tab": id, "before": before, "after": after})),
            Part::TabMove { id, before, after } => pair("tab_move", "Moved layout tab", json!({"layout_tab": id, "before": before, "after": after})),
            Part::TabLifecycle { id, before_open, after_open, name } => pair("tab_lifecycle", if *after_open { "Opened layout tab" } else { "Closed layout tab" },
                json!({"layout_tab": id, "before": before_open, "after": after_open, "name": name})),
        };
        let (kind, text, data) = result;
        let data = match self.file() {
            Some(file) => json!({"file": path_text(file), "change": data}),
            None => data,
        };
        (kind, text, data)
    }

    pub(in crate::app) fn inner(&self) -> &Part {
        match self { Part::View { part, .. } => part.inner(), _ => self }
    }

    pub(super) fn inner_mut(&mut self) -> &mut Part {
        match self { Part::View { part, .. } => part.inner_mut(), _ => self }
    }

    /// The layout tab this part was made in.
    pub(super) fn owner(&self) -> Option<layout_tabs::TabId> {
        match self { Part::View { tab, .. } => *tab, _ => None }
    }

    pub(super) fn file(&self) -> Option<&Path> {
        match self.inner() {
            Part::Frame { file, .. }
            | Part::Camera { file, .. }
            | Part::Selection { file, .. }
            | Part::PanelSetting { file, .. }
            | Part::Range { file, .. }
            | Part::PlaybackControls { file, .. }
            | Part::Plate { file, .. }
            | Part::GraphLock { file, .. }
            | Part::Speed { file, .. }
            | Part::Folds { file, .. }
            | Part::GraphCells { file, .. }
            | Part::Comment { file, .. }
            | Part::Recording { file, .. }
            | Part::MarkerEdit { file, .. } => Some(file),
            _ => None,
        }
    }

    /// `next` continues `self` (type changes of one Comment in a row): the two as one part.
    /// None = not merged.
    fn merged(&self, next: &Part) -> Option<Part> {
        match (self, next) {
            (Part::View { tab, slot, part }, Part::View { tab: t, slot: s, part: n }) if tab == t && slot == s => {
                part.merged(n).map(|merged| Part::View { tab: *tab, slot: *slot, part: Box::new(merged) })
            }
            // Type changes of one comment in a row (step 5: `T` pressed again and again, the
            // strip, the tab's type edit): one action from the first type to the last.
            (
                Part::Comment { file, change: Change::Edited { before, after: mid }, cleared: None },
                Part::Comment { file: f, change: Change::Edited { before: mid2, after }, cleared: None },
            ) if file == f && mid == mid2 && only_type(before, mid) && only_type(mid2, after) => {
                Some(Part::Comment { file: file.clone(), change: Change::Edited { before: before.clone(), after: after.clone() }, cleared: None })
            }
            _ => None,
        }
    }

    /// Before and after are the same (a merge came back to where it started).
    fn is_noop(&self) -> bool {
        match self.inner() {
            Part::Frame { before, after, .. } => before == after,
            Part::Camera { before, after, .. } => before == after,
            Part::PanelSetting { before, after, .. } => before == after,
            Part::LabelingMode { before, after } => before == after,
            Part::TabSwitch { before, after } => before == after,
            Part::TabRename { before, after, .. } => before == after,
            Part::TabMove { before, after, .. } => before == after,
            Part::TabLifecycle { before_open, after_open, .. } => before_open == after_open,
            Part::Comment { change: Change::Edited { before, after }, cleared: None, .. } => before == after,
            _ => false,
        }
    }
}

/// `a` and `b` are the same comment but for its type.
fn only_type(a: &Comment, b: &Comment) -> bool {
    a.comment_type != b.comment_type && Comment { comment_type: b.comment_type.clone(), type_meaning: b.type_meaning.clone(), ..a.clone() } == *b
}

/// Slot reuse, duplicated files and layout tabs must not borrow one another's input.
type SourceTarget = (Option<layout_tabs::TabId>, usize, usize);
pub(in crate::app) type SourceKey = (Option<SourceTarget>, &'static str);

#[derive(Clone, PartialEq)]
pub(in crate::app) struct Origin {
    source: ActionSource,
    control: Option<&'static str>,
    already_logged: bool,
}

impl Part {
    fn source_key(&self, app: &TakViewerApp) -> SourceKey {
        let target = match self {
            Part::View { tab, slot, .. } => Some((*tab, *slot, app.views[*slot].file_id)),
            _ => None,
        };
        let name = match self.inner() {
            Part::Frame { .. } => "frame",
            Part::Camera { .. } => "camera",
            Part::Selection { .. } => "selection",
            Part::PanelSetting { .. } => "panel_setting",
            Part::LabelingMode { .. } => "labeling_mode",
            Part::Range { .. } => "range",
            Part::PlaybackControls { .. } => "playback_controls",
            Part::Plate { .. } => "plate",
            Part::GraphLock { .. } => "graph_lock",
            Part::Speed { .. } => "speed",
            Part::Folds { .. } => "folds",
            Part::GraphCells { .. } => "graph_cells",
            Part::Comment { .. } => "comment",
            Part::MarkerEdit { .. } => "marker_edit",
            Part::Progress(_) => "progress",
            Part::Recording { .. } => "recording",
            Part::Files(_) => "files",
            Part::CommentTypes(_) => "comment_types",
            Part::Layout { .. } | Part::ViewTransfer(_) => "layout",
            Part::TakmSwitch { .. } => "takm_switch",
            Part::EditorSelection { .. } => "editor_selection",
            Part::WorkspaceSelection { .. } => "workspace_selection",
            Part::FileClipboard { .. } => "file_clipboard",
            Part::FolderScope { .. } => "folder_scope",
            Part::EditorBatch { .. } => "editor_batch",
            Part::Options { .. } => "options",
            Part::Folders { .. } => "folders",
            Part::Sort { .. } => "sort",
            Part::TabSwitch { .. } => "tab_switch",
            Part::TabRename { .. } => "tab_rename",
            Part::TabMove { .. } => "tab_move",
            Part::TabLifecycle { .. } => "tab_lifecycle",
            Part::View { .. } => unreachable!("inner removes the view wrapper"),
        };
        (target, name)
    }
}

/// The app's undo / redo history (never saved).
#[derive(Default)]
pub(in crate::app) struct History {
    /// Actions, newest last (Ctrl+Z takes the last one); at most `MAX_UNDO`.
    pub(in crate::app) undo: Vec<Vec<Part>>,
    /// Actions undone, newest last (Ctrl+Y takes the last one); emptied by a new action.
    pub(in crate::app) redo: Vec<Vec<Part>>,
    /// Short status bar note after a delete, undo or redo: (English text, `egui` input time).
    pub(in crate::app) note: Option<(String, f64)>,
    /// The newest action may still take a following type change of its Comment (false after an
    /// undo or redo).
    pub(in crate::app) merge_open: bool,
    /// How many new actions were pushed so far (a merge into the newest one does not count):
    /// tells whether the newest action is the one a COMMENTS row click made (v0.27.3).
    pub(in crate::app) pushed: u64,
    /// The same count with the actions that are only logged.
    pub(in crate::app) seen: u64,
    /// The newest action seen moved panels or files.
    pub(super) seen_layout: bool,
    /// Tests: the kinds of every action seen, also the ones that are no undo step.
    #[cfg(test)]
    pub(in crate::app) actions: Vec<String>,
    pub(super) base: Option<Box<Base>>,
    /// Steps the last Ctrl+Z or Ctrl+Y passed over. Kept here because a worker can end it.
    pub(super) skipped: usize,
    /// The app changed the layout on its own (a file could not be read): no action for it.
    pub(in crate::app) quiet_layout: bool,
    /// Take everything as it is (a capture ended).
    pub(in crate::app) quiet_all: bool,
}

impl History {
    /// Conflicted edits no longer describe the reloaded row and cannot safely be replayed. The
    /// whole step goes: the frame and the selection beside a Comment are no step of their own.
    pub(in crate::app) fn forget_comment(&mut self, path: &Path, id: u64) {
        let of_it = |part: &Part| matches!(part.inner(), Part::Comment { file, change, .. } if file == path && match change {
            Change::Added(c) | Change::Deleted(c) | Change::Edited { before: c, .. } => c.id == id,
            Change::DeletedMany(items) => items.iter().any(|c| c.id == id),
        });
        for stack in [&mut self.undo, &mut self.redo] { stack.retain(|action| !action.iter().any(of_it)); }
        self.merge_open = false;
    }
    /// A new action (none if empty). A lone type change continues the newest action when that
    /// is one of the same Comment; coming back to the start removes it.
    pub(in crate::app) fn push(&mut self, parts: Vec<Part>) {
        let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_noop()).collect();
        if parts.is_empty() {
            return;
        }
        if self.merge_open && parts.len() == 1 {
            if let Some(top) = self.undo.last_mut().filter(|t| t.len() == 1) {
                if let Some(m) = top[0].merged(&parts[0]) {
                    if m.is_noop() {
                        self.undo.pop();
                    } else {
                        top[0] = m;
                    }
                    return;
                }
            }
        }
        // After new work the reason of an older refusal is said again.
        for part in self.undo.iter().flatten() { if let Part::Recording { deletion, .. } = part { deletion.try_again(); } }
        self.undo.push(parts);
        if self.undo.len() > MAX_UNDO {
            drop_later(Some(self.undo.remove(0)));
        }
        if !self.redo.is_empty() { drop_later(Some(std::mem::take(&mut self.redo))); }
        self.merge_open = true;
        self.pushed += 1;
    }

    /// The actions Ctrl+Z (`redo` false) or Ctrl+Y takes from, newest last.
    pub(in crate::app) fn stack(&self, redo: bool) -> &Vec<Vec<Part>> { if redo { &self.redo } else { &self.undo } }

    /// The stack a replayed action leaves and the one it goes to.
    pub(super) fn stacks(&mut self, redo: bool) -> (&mut Vec<Vec<Part>>, &mut Vec<Vec<Part>>) {
        if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) }
    }

    /// Background work of one replayed action is done: it changes sides. An undone action that got
    /// a newer one above it meanwhile goes: a new change clears redo.
    pub(super) fn finish_replay(&mut self, redo: bool, is_it: impl Fn(&[Part]) -> bool) {
        let (from, to) = self.stacks(redo);
        let Some(index) = from.iter().rposition(|action| is_it(action)) else { return };
        let action = from.remove(index);
        if redo || index == from.len() { to.push(action); }
    }

    /// " · 1 skipped" for the note of the step taken instead.
    pub(in crate::app) fn skipped_words(&self) -> String {
        match self.skipped { 0 => String::new(), n => format!(" · {n} skipped") }
    }

    /// The file `old` goes by `new` now. `edits_of`: marker edits of this document only.
    pub(super) fn rename(&mut self, old: &Path, new: &Path, edits_of: Option<DocumentId>) {
        for part in self.undo.iter_mut().chain(&mut self.redo).flatten() {
            match part.inner_mut() {
                Part::Frame { file, .. } | Part::Selection { file, .. } | Part::Comment { file, .. } if file == old => *file = new.to_path_buf(),
                Part::Recording { file, real, .. } if file == old || (edits_of.is_some() && real == old) => {
                    *file = new.to_path_buf();
                    // Save As. Another spelling is the same file.
                    if edits_of.is_some() { *real = new.to_path_buf(); }
                }
                Part::MarkerEdit { file, patch, .. } if file == old && edits_of.is_none_or(|id| patch.document_id() == id) => *file = new.to_path_buf(),
                _ => {}
            }
        }
    }

    /// Discarded marker states cannot be reached again; unrelated files and other parts stay.
    pub(super) fn forget_marker_document(&mut self, id: DocumentId, saved: Revision) {
        // Keep the still-applied chain ending at the saved state. Redo and descendants of
        // that state can contain discarded changes, so remove those for this document.
        let mut keep = HashSet::new();
        let mut cursor = saved;
        for action in self.undo.iter().rev() {
            for part in action.iter().rev() {
                if let Part::MarkerEdit { patch, .. } = part.inner() {
                    if patch.document_id() == id && patch.after_revision() == cursor {
                        keep.insert(cursor);
                        cursor = patch.before_revision();
                    }
                }
            }
        }
        let mut retired = Vec::new();
        for (is_redo, stack) in [(false, &mut self.undo), (true, &mut self.redo)] {
            for action in stack.iter_mut() {
                for part in std::mem::take(action) {
                    if matches!(part.inner(), Part::MarkerEdit { patch, .. } if patch.document_id() == id && (is_redo || !keep.contains(&patch.after_revision()))) { retired.push(part); }
                    else { action.push(part); }
                }
            }
            stack.retain(|action| !action.is_empty());
        }
        self.merge_open = false;
        if !retired.is_empty() { drop_later(Some(retired)); }
    }

    /// Folders the Explorer expanded on its own (revealing the open file): taken into the
    /// base, no action.
    pub(in crate::app) fn absorb_expanded(&mut self, added: Vec<PathBuf>) {
        if let Some(b) = self.base.as_mut() {
            b.folders.expanded.extend(added);
        }
    }

    /// Tests: the kinds of the parts of each undo action, oldest first ("Files", "Comment", …).
    #[cfg(test)]
    pub(in crate::app) fn kinds(&self) -> Vec<String> { self.undo.iter().map(|action| Self::kind(action)).collect() }

    #[cfg(test)]
    fn kind(action: &[Part]) -> String {
        action.iter().map(|p| match p.inner() {
            Part::Frame { .. } => "Frame",
            Part::Camera { .. } => "Camera",
            Part::Selection { .. } => "Selection",
            Part::PanelSetting { .. } => "PanelSetting",
            Part::LabelingMode { .. } => "LabelingMode",
            Part::Range { .. } => "Range",
            Part::PlaybackControls { .. } => "PlaybackControls",
            Part::Plate { .. } => "Plate",
            Part::GraphLock { .. } => "GraphLock",
            Part::Speed { .. } => "Speed",
            Part::Folds { .. } => "Folds",
            Part::GraphCells { .. } => "GraphCells",
            Part::Comment { .. } => "Comment",
            Part::MarkerEdit { .. } => "MarkerEdit",
            Part::Progress(_) => "Progress",
            Part::Recording { .. } => "Recording",
            Part::Files(_) => "Files",
            Part::CommentTypes(_) => "Comment types",
            Part::Layout { .. } => "Layout",
            Part::ViewTransfer(_) => "Layout",
            Part::TakmSwitch { .. } => "TakmSwitch",
            Part::EditorSelection { .. } => "EditorSelection",
            Part::WorkspaceSelection { .. } => "WorkspaceSelection",
            Part::FileClipboard { .. } => "FileClipboard",
            Part::FolderScope { .. } => "FolderScope",
            Part::EditorBatch { .. } => "EditorBatch",
            Part::Options { .. } => "Options",
            Part::Folders { .. } => "Folders",
            Part::Sort { .. } => "Sort",
            Part::TabSwitch { .. } => "TabSwitch",
            Part::TabRename { .. } => "TabRename",
            Part::TabMove { .. } => "TabMove",
            Part::TabLifecycle { .. } => "TabLifecycle",
            Part::View { .. } => unreachable!("inner removes the view wrapper"),
        }).collect::<Vec<_>>().join("+")
    }
}

impl TakViewerApp {
    pub(in crate::app) fn remember_app_source(&mut self, part: &'static str, source: ActionSource) {
        if self.action_log.on() {
            self.action_log.origins.insert((None, part), Origin { source, control: None, already_logged: false });
        }
    }

    pub(in crate::app) fn remember_view_source(&mut self, slot: usize, part: &'static str, source: ActionSource) {
        if self.action_log.on() {
            self.action_log.mark_motion(slot, part, source);
            let target = (self.layout_tabs.active_id(), slot, self.views[slot].file_id);
            self.action_log.origins.insert((Some(target), part), Origin { source, control: None, already_logged: false });
        }
    }

    /// An agent can report its change immediately, even during playback. Keep it
    /// in the same undo step when the comparison finally runs, without logging twice.
    pub(in crate::app) fn remember_logged_source(&mut self, slot: usize, part: &'static str, source: ActionSource) {
        if self.action_log.on() {
            self.action_log.mark_motion(slot, part, source);
            let target = (self.layout_tabs.active_id(), slot, self.views[slot].file_id);
            self.action_log.origins.insert((Some(target), part), Origin { source, control: None, already_logged: true });
        }
    }

    pub(in crate::app) fn remember_logged_app_source(&mut self, part: &'static str, source: ActionSource) {
        if self.action_log.on() {
            self.action_log.origins.insert((None, part), Origin { source, control: None, already_logged: true });
        }
    }

    pub(in crate::app) fn remember_frame_source(&mut self, slot: usize, control: &'static str, source: ActionSource) {
        if self.action_log.on() {
            self.action_log.mark_motion(slot, "frame", source);
            let target = (self.layout_tabs.active_id(), slot, self.views[slot].file_id);
            self.action_log.origins.insert((Some(target), "frame"), Origin { source, control: Some(control), already_logged: false });
        }
    }

    pub(in crate::app) fn clear_history_sources(&mut self) {
        self.action_log.origins.clear();
    }

    pub(super) fn shortcut_pending(&self) -> bool {
        self.action_log.origins.values().any(|origin| origin.source.named_shortcut())
    }

    pub(super) fn expire_compared_sources(&mut self) {
        if self.action_log.origins.is_empty() { return; }
        let tab = self.layout_tabs.active_id();
        let frame_edit = self.frame_edit();
        let marker_edit = self.marker_edit();
        self.action_log.origins.retain(|(target, part), origin| {
            let Some((owner, slot, id)) = *target else { return false };
            let view = &self.views[slot];
            owner == tab && id == view.file_id && (view.loading.is_some()
                || (*part == "frame" && ((view.pb.playing && origin.already_logged) || frame_edit == Some((slot, id))))
                || (*part == "selection" && marker_edit == Some((slot, id))))
        });
    }

    pub(in crate::app) fn push_history_from(&mut self, source: ActionSource, parts: Vec<Part>) {
        self.record_history(parts, Some(source), false);
    }

    pub(in crate::app) fn push_history(&mut self, parts: Vec<Part>) {
        self.record_history(parts, None, false);
    }

    fn record_history(&mut self, parts: Vec<Part>, explicit: Option<ActionSource>, observed: bool) {
        self.log_parts(&parts, explicit, observed);
        self.keep_history(parts);
    }

    pub(super) fn log_parts(&mut self, parts: &[Part], explicit: Option<ActionSource>, observed: bool) {
        if self.action_log.on() {
            // Keep the undo step intact. Split only its output, preserving part order.
            let mut groups: Vec<(Origin, Vec<LoggedPart>)> = Vec::new();
            for part in parts {
                let key = part.source_key(self);
                let pending = self.action_log.origins.remove(&key);
                if part.is_noop() || self.log_gesture_covers(part) { continue; }
                if observed && pending.is_none() && matches!(part.inner(), Part::Frame { .. })
                    && key.0.is_some_and(|(_, slot, _)| self.action_log.playback_moved(slot)) { continue; }
                if observed && pending.as_ref().is_some_and(|origin| origin.already_logged) { continue; }
                let origin = explicit.map(|source| Origin { source, control: None, already_logged: false }).or(pending)
                    .unwrap_or_else(|| Origin {
                        source: if observed { crate::model::action_source::unknown_source() } else { self.action_source() },
                        control: None,
                        already_logged: false,
                    });
                if groups.last().is_none_or(|(last, _)| *last != origin) {
                    groups.push((origin, Vec::new()));
                }
                groups.last_mut().unwrap().1.push(part.action_log(self));
            }
            for (origin, logged) in groups {
                let (kind, label) = logged[0].kind_text();
                let text = origin.control.map_or_else(|| label.to_owned(), |name| format!("{name}: {label}"));
                self.log_history_parts(origin.source, kind, text, logged);
            }
        }
    }

    pub(super) fn keep_history(&mut self, parts: Vec<Part>) {
        if parts.iter().all(Part::is_noop) { return; }
        self.history.seen += 1;
        #[cfg(test)]
        self.history.actions.push(History::kind(&parts));
        self.history.seen_layout = parts.iter().any(|part| matches!(part, Part::Layout { .. }));
        let (content, shown) = split_content(parts);
        // A layout can own the last copy of a closed file.
        if shown.iter().any(|part| matches!(part, Part::Layout { .. } | Part::EditorBatch { .. } | Part::ViewTransfer(_))) {
            drop_later(Some(shown));
        }
        if content.is_empty() { self.history.merge_open = false; } else { self.history.push(content); }
    }

    fn log_gesture_covers(&self, part: &Part) -> bool {
        use super::action_log::MotionKind;
        let Part::View { slot, part, .. } = part else { return false };
        let kind = match part.inner() {
            Part::Frame { after, .. } => return self.action_log.covers_frame(*slot, *after),
            Part::Camera { .. } => MotionKind::Camera,
            Part::Range { .. } => MotionKind::Range,
            Part::PlaybackControls { before, after, .. } if before.reverse() == after.reverse() => MotionKind::WorkingRange,
            _ => return false,
        };
        self.action_log.tracks(*slot, kind)
    }

    /// The newest action runs on a worker: it is logged when that starts.
    pub(super) fn log_newest_replay(&self, redo: bool) {
        if let Some(action) = self.history.stack(redo).last() { self.log_history_replay(action, redo); }
    }

    pub(super) fn log_history_replay(&self, parts: &[Part], redo: bool) {
        if self.action_log.on() {
            self.action_log.replay_rows.set(self.action_log.replay_rows.get().wrapping_add(1));
            self.log_history_parts(self.action_source(), if redo { "redo" } else { "undo" }, if redo { "Redo" } else { "Undo" }.into(),
                parts.iter().map(|part| part.action_log(self)).collect());
        }
    }

    fn log_history_parts(&self, source: ActionSource, kind: &'static str, text: String, parts: Vec<LoggedPart>) {
        let defer = parts.iter().any(|p| !matches!(p, LoggedPart::Ready(..)));
        let details = move || json!({"parts": parts.into_iter().map(|p| p.into_json(kind == "undo")).collect::<Vec<_>>()});
        if defer {
            self.log_deferred_action(source, kind, text, details);
        } else {
            self.log_action_from(source, kind, text, details);
        }
    }

    /// Explicitly pushed controls use the same per-view identity as observed changes.
    pub(in crate::app) fn view_undo_part(&self, slot: usize, part: Part) -> Part {
        Part::View { tab: self.layout_tabs.active_id(), slot, part: Box::new(part) }
    }

    /// Capture after create/reopen, before close. The controller makes this tab active first.
    pub(in crate::app) fn tab_undo_snapshot(&self, id: layout_tabs::TabId) -> Option<Box<TabSnapshot>> {
        if self.layout_tabs.active_id() != Some(id) { return None; }
        let tab = self.layout_tabs.tab(id)?;
        Some(Box::new(TabSnapshot {
            name: tab.name.clone(),
            index: self.layout_tabs.tabs().iter().position(|tab| tab.id == id)?,
            layout: self.layout_now(),
            graph_boxes: self.settings.graph_boxes.clone(),
            plate_boxes: self.settings.plate_boxes.clone(),
            plate_channels: self.settings.plate_channels.clone(),
        }))
    }

    pub(super) fn layout_now(&self) -> LayoutSnap {
        LayoutSnap {
            tab: self.layout_tabs.active_id(),
            dock: self.dock.clone(),
            shape: dock::shape(&self.dock),
            hidden: self.hidden.clone(),
            panel_places: self.settings.panel_places.clone(),
            files: std::array::from_fn(|k| self.views[k].target().map(Path::to_path_buf)),
            file_ids: std::array::from_fn(|k| self.views[k].file_id),
            spots: std::array::from_fn(|k| layout_spot(&self.views[k])),
            picked: std::array::from_fn(|k| layout_picked(&self.views[k])),
            comments: std::array::from_fn(|k| layout_comments(&self.views[k])),
            list_anchors: std::array::from_fn(|k| layout_list_anchors(&self.views[k])),
            linked_picks: std::array::from_fn(|k| layout_linked_pick(&self.views[k])),
            documents: std::array::from_fn(|k| layout_document(&self.views[k])),
            source_stamps: std::array::from_fn(|k| layout_source_stamp(&self.views[k])),
            edit_selections: std::array::from_fn(|k| layout_edit_selection(&self.views[k])),
            ranges: std::array::from_fn(|k| layout_range(&self.views[k])),
            playback_controls: std::array::from_fn(|k| layout_playback_controls(&self.views[k])),
            active: self.active,
            overlays: std::array::from_fn(|k| layout_overlays(&self.views[k]).map(|path| path.map(Path::to_path_buf))),
            shown: std::array::from_fn(|k| self.views[k].shown),
            editor_selection: self.editor_selection.clone(),
        }
    }

    /// Only explicit gestures traverse affected hidden runtimes; idle frames keep the tab cache.
    pub(in crate::app) fn editor_batch_snapshot(&mut self, tabs: &BTreeSet<u64>) -> Vec<Box<TabSnapshot>> {
        let original = self.layout_tabs.active_id();
        let mut snapshots = Vec::new();
        for &tab in tabs {
            if self.layout_tabs.tab(tab).is_none() { continue; }
            if self.layout_tabs.active_id() != Some(tab) { self.switch_layout_tab_internal(tab); self.observe(false); }
            if let Some(snapshot) = self.tab_undo_snapshot(tab) { snapshots.push(snapshot); }
        }
        if let Some(tab) = original { if self.layout_tabs.active_id() != Some(tab) { self.switch_layout_tab_internal(tab); self.observe(false); } }
        snapshots.sort_by_key(|tab| tab.index);
        snapshots
    }

    pub(in crate::app) fn prune_editor_batch_archives(&mut self) {
        let retained = self.layout_tabs.recent_batch_ids();
        let gone: Vec<_> = self.editor_batch.archives.keys().filter(|id| !retained.contains(id)).copied().collect();
        for id in gone { drop_later(self.editor_batch.archives.remove(&id)); }
    }

    pub(in crate::app) fn push_editor_batch_history(&mut self, archive: Arc<EditorBatchArchive>, close_after: bool) {
        self.push_history(vec![Part::EditorBatch { archive, close_after }]);
        self.history.merge_open = false;
        self.prune_editor_batch_archives();
    }
}
