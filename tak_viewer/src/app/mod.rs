//! Application shell: menu bar with the side toggles, keyboard, pane layout (VS Code
//! arrangement; every pane can still be dragged anywhere, `ui/dock.rs`) and status bar. Up to
//! `MAX_VIEWS` 3D views, one file each (`views.rs`), each with its own playback bar under it;
//! the side panes, status bar, title, keys and captures follow the active view.
mod comment;
mod files;
mod graphs;
pub(crate) mod history;
pub(crate) mod input;
pub(crate) mod layout;

use crate::model::camera::Camera;
use crate::MAX_OPEN_FILES;
use crate::pictures::capture::{self, CapturePlan, CaptureRun, Fit, FrameSpec, ViewPreset};
use crate::platform::instances::Registration;
use crate::pictures::shot::{self, AutoShot};
use crate::ui::comment_list::{self, Field, ListAction};
use crate::ui::dock::{self, Pane, Side};
use crate::ui::explorer::{self, ExplorerState, WsAction};
use crate::ui::graph;
use crate::ui::graph::float::{self as graph_float, GraphBox, Kind, LaneSet};
use crate::ui::panels::{self, Action, CommentBar, DeckAction};
use crate::ui::scene::{self, SceneOptions};
use crate::ui::theme;
use crate::model::views::{self, Change, Spot, View, MAX_VIEWS};
use crate::command::window::{self as window_command, StartupTab};

use self::input::escape;
pub(crate) use escape::other_popup_open;
use self::input::key_focus;
use self::graphs::conveniences as graph_conveniences;

use self::history::undo;
use undo::History;
use self::history::action_log_writer;
use self::history::action_log;
mod overlay;
use self::overlay::dirty as overlay_dirty;
use self::files::takm as takm_save;
use self::comment::types as comment_types_ui;
use self::input::hotkeys;
#[cfg(windows)]
pub(crate) use hotkeys::install_keypad_message_hook;
use self::files::progress as progress_edit;
use self::files::file_ops as file_ops_app;
use self::files::menu as explorer_menu_app;
use self::files::takm_batch;
use self::files::progress_batch;
use self::files::editors;
use self::comment::multi as comment_multi;
use self::files::editor_batch;
mod ssh;
use self::ssh as remote_ui;
pub(crate) mod edit;
use self::edit as marker_edit;
pub(crate) use edit::bench as edit_bench;
use self::edit::label_shot;
use self::edit::scene_menu as scene_marker_menu;
use self::layout::tabs as layout_tabs;
use self::layout::controller as layout_controller;
use self::comment::note as comment_note;
use self::layout::hidden_work;
#[cfg(test)]
use self::input::desktop_drop;
use self::layout::window_launch;
use self::input::scene_modes;
mod anatomy;
use crate::storage::workspace::{self, AddRoot, Workspace, MAX_ROOTS};
use eframe::egui::{self, Key, Modifiers, RichText};
use egui_dock::{DockArea, DockState};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tak_core::comments::{self, Comment, Event, Kind as EventKind};
use tak_core::geom::v3;

const MAX_RECENT: usize = 10;
/// Periodic settings save while this is the only open window (eframe's default).
const AUTO_SAVE: Duration = Duration::from_secs(30);
/// How often a window looks for other open windows (`instances.rs`).
const OTHERS_CHECK: Duration = Duration::from_secs(5);
/// Settings-file key that changes on every save, so every save writes the file (eframe writes
/// only changed files). With several windows the last one to close then always wins.
const SAVED_KEY: &str = "tak_viewer_saved";
/// A window opened while another is open moves this far (points) from the saved place,
/// so it does not sit exactly on top of the first one.
const NEW_WINDOW_SHIFT: f32 = 40.0;
/// Filters of the "파일 열기" dialog: the first (shown at start) holds both kinds the viewer
/// opens, then each kind alone, then everything.
const OPEN_FILTERS: [(&str, &[&str]); 4] =
    [("TAK · TAKM (.tak, .takm)", &["tak", "takm"]), ("TAK (.tak)", &["tak"]), ("TAKM (.takm)", &["takm"]), ("All Files", &["*"])];

/// The persistent, small part of a layout tab. Remote file paths are never saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct SavedLayoutTab {
    name: String,
    layout: dock::EditorLayout,
    views: Vec<SavedLayoutView>,
    active: u8,
    graph_boxes: Vec<GraphBox>,
    plate_boxes: Vec<GraphBox>,
    plate_channels: Vec<LaneSet>,
}

impl Default for SavedLayoutTab {
    fn default() -> Self {
        Self {
            name: String::new(), layout: dock::EditorLayout::Empty, views: Vec::new(), active: 0,
            graph_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_channels: vec![LaneSet::default(); MAX_VIEWS],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedLayoutView {
    slot: u8,
    path: String,
    spot: Option<Spot>,
}

/// Hidden tabs own live views, not copies of the underlying file data.
struct LayoutRuntime {
    views: [View; MAX_VIEWS],
    marker_ui: [marker_edit::MarkerUi; MAX_VIEWS],
    layout: dock::EditorLayout,
    active: usize,
    graph_boxes: Vec<GraphBox>,
    plate_boxes: Vec<GraphBox>,
    plate_channels: Vec<LaneSet>,
}

/// A recently closed view retains its controls and any unfinished worker. Shared files still
/// point at one document and one underlying data buffer.
struct ClosedLayoutView {
    view: View,
    marker_ui: marker_edit::MarkerUi,
    slot: usize,
    layout: dock::EditorLayout,
}

impl Default for LayoutRuntime {
    fn default() -> Self {
        Self {
            views: std::array::from_fn(|_| View::default()),
            marker_ui: std::array::from_fn(|_| marker_edit::MarkerUi::default()),
            layout: dock::EditorLayout::Empty,
            active: 0,
            graph_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_channels: vec![LaneSet::default(); MAX_VIEWS],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub scene: SceneOptions,
    pub recent: Vec<String>,
    /// SSH platform/Python settings; saved WORKSPACE addresses live in workspace_roots only.
    pub ssh_platforms: BTreeMap<String, String>,
    pub ssh_python: BTreeMap<String, crate::storage::ssh::PythonSetting>,
    /// Old single workspace folder (before 2026-11-10). Moved into `workspace_roots` once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Saved workspace folders (at most `MAX_ROOTS`), in screen order.
    pub workspace_roots: Vec<String>,
    /// Saved folders that were expanded (only these are read at start).
    pub workspace_open: Vec<String>,
    /// Display names the user gave saved folders (folder path -> name).
    pub workspace_names: BTreeMap<String, String>,
    pub recent_workspaces: Vec<String>,
    /// Pane layout (dragged tabs). None = default layout.
    pub layout: Option<DockState<Pane>>,
    /// `dock::LAYOUT_VERSION` the layout was saved with (0 = before v0.7.0).
    pub layout_version: u32,
    /// Named share of the two marker lists, shared by layout tabs.
    pub label_split: f32,
    /// Panes hidden by the side toggles (they come back where they were).
    pub hidden: dock::Hidden,
    /// Files in the 3D views at the last save: (view slot, path). Opened again at start.
    pub views: Vec<(u8, String)>,
    /// The view that was active (side panes, keys, status bar).
    pub active_view: u8,
    /// `None` is the old single-layout schema. `Some([])` means every tab was closed.
    layout_tabs: Option<Vec<SavedLayoutTab>>,
    active_layout_tab: usize,
    /// Where each file was being viewed, newest first (at most `views::MAX_SPOTS`).
    pub file_memory: Vec<Spot>,
    pub speed: f64,
    /// The selected marker's graph floats over its 3D view (`ui/graph/float.rs`) while GRAPH is not
    /// in front; false = it is in the GRAPH pane only (or nowhere, when that pane is closed).
    pub graph_float: bool,
    /// AP and ML of the COM cell follow the walking direction (`auto dir`).
    pub com_auto_dir: bool,
    /// Where each closed panel was; it opens there again. Not in settings before v0.104.1.
    #[serde(with = "crate::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub panel_places: Option<dock::Places>,
    /// GRAPH's part of `panel_places`, for v0.101.0 to v0.104.0. Only written and read with the file.
    #[serde(with = "crate::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    graph_place: Option<dock::PanelPlace>,
    /// How dark the floating graph's background is, in percent: 0 = lines only, 100 = nothing
    /// shows through (menu "보기 → 설정…").
    pub graph_opacity: u8,
    /// The choices of the last `Export to C3D…`.
    #[serde(with = "crate::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub c3d_export: Option<tak_core::c3d::Options>,
    /// Folders of the last exports, newest first. The window opens in the first one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub c3d_folders: Vec<String>,
    /// Place, size and folded state of each view's floating graph, by view slot.
    pub graph_boxes: Vec<GraphBox>,
    /// The same for each view's floating force plate graph (the chosen plate). Not in
    /// settings saved before v0.11.0.
    pub plate_boxes: Vec<GraphBox>,
    /// Lanes (Fx … Mz) each view's force plate graph shows, by view slot (its "줄" list). Not
    /// in settings saved before v0.12.0 (then Fx · Fy · Fz).
    pub plate_channels: Vec<LaneSet>,
    /// Layouts of the Devices grid of v0.100.0 and older, which still read this: only their three device cell
    /// kinds may be in it, or they lose every setting.
    pub device_layouts: Vec<crate::model::graph_cells::Layout>,
    /// Saved graph layouts; `None` = still `device_layouts`. Use `graph_layouts()` and
    /// `graph_layouts_mut()`.
    #[serde(with = "crate::graph_cells::layouts_text", skip_serializing_if = "Option::is_none")]
    graph_layouts: Option<Vec<crate::model::graph_cells::Layout>>,
    /// The graph arrangement last in use; `None` = still `graph_layout`. Use `graph_start()`.
    #[serde(with = "crate::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub graph_start: Option<crate::model::graph_cells::Layout>,
    pub channel_names: crate::model::graph_cells::ChannelNames,
    pub(crate) labeling_increment: crate::model::label_increment::IncrementMode,
    pub(crate) labeling_link: bool,
    /// Before the graph cells: the one GRAPH layout. Read when `graph_start` is absent, and
    /// saved as it is for older versions.
    pub graph_layout: graph::tracks::Layout,
    /// Legacy app-wide fallback. New edits go into marker_orders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marker_order: Vec<String>,
    /// Names put first in each Labeling scope. An empty list overrides the legacy fallback.
    pub marker_orders: BTreeMap<String, Vec<String>>,
    /// Comment type name → key combination. An empty value represents Clear.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    comment_hotkeys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scene: SceneOptions::default(),
            recent: vec![],
            ssh_platforms: BTreeMap::new(),
            ssh_python: BTreeMap::new(),
            workspace: None,
            workspace_roots: vec![],
            workspace_open: vec![],
            workspace_names: BTreeMap::new(),
            recent_workspaces: vec![],
            layout: None,
            layout_version: 0,
            label_split: crate::ui::labeling::DEFAULT_SPLIT,
            hidden: dock::Hidden::default(),
            views: vec![],
            active_view: 0,
            layout_tabs: None,
            active_layout_tab: 0,
            file_memory: vec![],
            speed: 1.0,
            graph_float: true,
            com_auto_dir: false,
            panel_places: None,
            graph_place: None,
            graph_opacity: graph_float::DEFAULT_OPACITY,
            c3d_export: None,
            c3d_folders: vec![],
            graph_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_channels: vec![LaneSet::default(); MAX_VIEWS],
            device_layouts: Vec::new(),
            graph_layouts: None,
            graph_start: None,
            channel_names: Default::default(),
            labeling_increment: Default::default(),
            labeling_link: false,
            graph_layout: graph::tracks::Layout::default(),
            marker_order: Vec::new(),
            marker_orders: BTreeMap::new(),
            comment_hotkeys: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Start panels and the list divider fresh. Keep the editor split and other preferences.
    fn reset_panels(&mut self, dock: &mut DockState<Pane>, hidden: &mut dock::Hidden) {
        let editor = dock::editor_layout(dock);
        *dock = dock::default_layout_for(&[]);
        dock::set_editor_layout(dock, &editor);
        *hidden = dock::Hidden::default();
        self.graph_place = None;
        self.panel_places = None;
        self.label_split = crate::ui::labeling::DEFAULT_SPLIT;
    }

    /// The pane layout and hidden sides to start with. Older valid layouts migrate in place:
    /// rename the marker list, merge its duplicates, and add Edit Tools before version 3.
    /// Before version 5 an open GRAPH pane meant that the graph does not float.
    pub fn take_layout(&mut self) -> (DockState<Pane>, dock::Hidden) {
        let old = self.layout_version < 2;
        let needs_labeling = self.layout_version < 3;
        let one_place = self.layout_version < 5;
        let mut had_graph = false;
        self.layout_version = dock::LAYOUT_VERSION;
        let mut hidden = std::mem::take(&mut self.hidden);
        let saved = self.layout.take().map(|mut d| {
            dock::merge_label_panels(&mut d, &mut hidden);
            had_graph = dock::has(&d, Pane::Graph);
            dock::sanitize(d)
        });
        let mut dock = match saved {
            Some(mut d) => {
                if needs_labeling { dock::migrate_labeling(&mut d, &mut hidden); }
                d
            },
            None => dock::default_layout(),
        };
        dock::merge_label_panels(&mut dock, &mut hidden);
        hidden.clean(&dock);
        let mut places = self.panel_places.take().unwrap_or_default();
        // The file may come from a version that knows only GRAPH's place.
        let mut graph = places.take(Pane::Graph).or(self.graph_place.take());
        dock::merge_devices(&mut dock, &mut hidden, &mut graph);
        if let Some(place) = graph { places.set(Pane::Graph, place); }
        places.clean(&dock, &hidden);
        self.panel_places = Some(places);
        if one_place && had_graph {
            self.graph_float = false;
        } else if old {
            self.graph_float = true;
        }
        (dock, hidden)
    }

    /// Settings saved before multi-folder workspaces: the one folder becomes the first
    /// saved folder (expanded, as it was). Every view slot has a place for each floating graph.
    pub fn migrate(&mut self) {
        if let Some(old) = self.workspace.take() {
            if self.workspace_roots.is_empty() {
                self.workspace_roots = vec![old.clone()];
                self.workspace_open = vec![old];
            }
        }
        self.graph_boxes.resize(MAX_VIEWS, GraphBox::default());
        self.plate_boxes.resize(MAX_VIEWS, GraphBox::default());
        self.plate_channels.resize(MAX_VIEWS, LaneSet::default());
        self.graph_opacity = self.graph_opacity.min(100);
        crate::model::marker_order::remove_old_defaults(self);
        crate::model::marker_order::clean(&mut self.marker_order);
        for names in self.marker_orders.values_mut() {
            crate::model::marker_order::clean(names);
        }
        crate::model::marker_order::migrate_columns(self);
    }

    /// Saved graph layouts. Until the first change they are the Devices ones, so what an
    /// older version saves there is never missed.
    pub(crate) fn graph_layouts(&self) -> Vec<crate::model::graph_cells::Layout> {
        self.graph_layouts.clone().unwrap_or_else(|| {
            let chosen = |l: &crate::model::graph_cells::Layout| crate::model::graph_cells::Layout { chosen: true, ..l.clone() };
            self.device_layouts.iter().map(chosen).collect()
        })
    }

    /// Only for saving, replacing or deleting one: from here on `device_layouts` stays as it is.
    pub(crate) fn graph_layouts_mut(&mut self) -> &mut Vec<crate::model::graph_cells::Layout> {
        let now = self.graph_layouts();
        self.graph_layouts.get_or_insert(now)
    }

    /// The arrangement for `graph_cells::Layout::first`.
    pub(crate) fn graph_start(&self) -> crate::model::graph_cells::Layout {
        self.graph_start.clone().unwrap_or_else(|| crate::model::graph_cells::Layout::of(self.graph_layout))
    }

    pub(crate) fn marker_order_for(&self, scope: &str) -> &[String] {
        crate::model::marker_order::effective_order(&self.marker_orders, &self.marker_order, scope)
    }
}

/// Height of the status bar at the bottom of the window.
const STATUS_H: f32 = 22.0;
/// Kept free for the version text at its right end.
const VERSION_ROOM: f32 = 130.0;
/// The status bar says "saved" this long after a comment was written (seconds).
const SAVED_NOTE_S: f64 = 3.0;
/// The note after a delete, undo or redo stays this long in the status bar (seconds).
const CHANGE_NOTE_S: f64 = 4.0;

/// A comment being made by holding `M` (v0.15.0): which view and file, the frame and the
/// selected markers when `M` went down, and the view's `Playback::wraps` then.
#[derive(Clone, Debug, PartialEq)]
struct Hold {
    slot: usize,
    file_id: usize,
    start: i64,
    markers: Vec<String>,
    wraps: u64,
}

/// Right after a Comment is made, the type buttons float by the `Comment` button of its view's
/// bar. A click on one gives the
/// comment that type; the next action elsewhere (a key other than `T`, a press outside it, the
/// wheel) closes it and still does what it always did. Mouse moves and playback leave it.
/// Enter opens a text field in it (`app/comment/note.rs`).
#[derive(Clone, Debug, PartialEq)]
struct TypeStrip {
    slot: usize,
    file_id: usize,
    id: u64,
    /// The number last shown for it, for a message after the Comment or its file is gone.
    number: usize,
    /// Where it was drawn last (presses inside it do not close it).
    rect: egui::Rect,
    /// The Comment's text while it is typed here.
    note: Option<comment_note::StripNote>,
    /// Its buttons as drawn last (tests click them).
    #[cfg(test)]
    buttons: Vec<egui::Rect>,
    /// Shown for a picture only (`--type-strip`, a command run that writes nothing).
    shot: bool,
}

/// The side toggles in screen order, with their menu text.
const SIDE_TOGGLES: [(Side, &str); 3] =
    [(Side::Left, "Left Panels (Ctrl+B)"), (Side::Bottom, "Bottom Panels (Ctrl+J)"), (Side::Right, "Right Panels (Ctrl+Alt+B)")];

/// Toggle button of one side (VS Code layout control): a small window outline whose left /
/// bottom / right part is filled while panes are docked on that side.
fn side_toggle(ui: &mut egui::Ui, side: Side, on: bool) -> egui::Response {
    use egui::{pos2, Rect, Stroke};
    let (r, resp) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 3.0, egui::Color32::from_white_alpha(28));
    }
    let b = Rect::from_center_size(r.center(), egui::vec2(15.0, 12.0));
    let color = if on { theme::TAB_TEXT_ACTIVE } else { theme::TAB_TEXT_DIM };
    let part = match side {
        Side::Left => Rect::from_min_max(b.min, pos2(b.left() + 5.0, b.bottom())),
        Side::Right => Rect::from_min_max(pos2(b.right() - 5.0, b.top()), b.max),
        Side::Bottom => Rect::from_min_max(pos2(b.left(), b.bottom() - 4.5), b.max),
    };
    if on {
        p.rect_filled(part, 1.0, color);
    } else {
        let edge = match side {
            Side::Left => [part.right_top(), part.right_bottom()],
            Side::Right => [part.left_top(), part.left_bottom()],
            Side::Bottom => [part.left_top(), part.right_top()],
        };
        p.line_segment(edge, Stroke::new(1.0_f32, color));
    }
    p.rect_stroke(b, 1.5, Stroke::new(1.0_f32, color));
    resp
}

/// Use up presses of Ctrl + `key` with no Shift or Alt (exact, unlike egui's `consume_key`,
/// which also takes Ctrl+Shift + `key`). True when there was one.
fn ctrl_key(ctx: &egui::Context, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut found = false;
        i.events.retain(|e| match e {
            egui::Event::Key { key: k, pressed: true, modifiers: m, .. } if *k == key && m.command && !m.shift && !m.alt => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

/// Consume a pressed key only when all shortcut modifiers match exactly.
fn exact_key(ctx: &egui::Context, key: Key, control: bool, shift: bool, alt: bool) -> bool {
    ctx.input_mut(|input| {
        let mut found = false;
        input.events.retain(|event| match event {
            egui::Event::Key { key: actual, pressed: true, modifiers, .. }
                if *actual == key
                    && (modifiers.command || modifiers.ctrl) == control
                    && modifiers.shift == shift
                    && modifiers.alt == alt => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

/// Ctrl+W uses physical Ctrl alone; egui's platform `command` also accepts Cmd/Meta.
fn close_view_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| {
        let mut found = false;
        input.events.retain(|event| match event {
            egui::Event::Key { key: Key::W, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift && !modifiers.alt && !modifiers.mac_cmd => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

fn push_recent(list: &mut Vec<String>, s: String) {
    list.retain(|r| r != &s);
    list.insert(0, s);
    list.truncate(MAX_RECENT);
}

use views::drop_later;

// During a paused right drag only one scene changes. Keep the rest of the paint
// lists, including shapes in front of that scene (tags, graphs, and selection border).
struct OrbitFrame {
    slot: usize,
    owner: egui::Id,
    layer: egui::LayerId,
    scene: std::ops::Range<usize>,
    screen: egui::Rect,
    scale: f32,
    rect: egui::Rect,
    tag: egui::Vec2,
    covers: Vec<egui::Rect>,
    background: Option<egui::layers::GraphicLayers>,
    foreground: Vec<egui::epaint::ClippedShape>,
}

impl OrbitFrame {
    fn capture(&mut self, ctx: &egui::Context) {
        let mut layers = ctx.graphics(Clone::clone);
        let list = layers.entry(self.layer);
        let original = std::mem::take(list);
        for (i, item) in original.all_entries().enumerate() {
            if i < self.scene.start {
                list.add(item.clip_rect, item.shape.clone());
            } else if i >= self.scene.end {
                self.foreground.push(item.clone());
            }
        }
        self.background = Some(layers);
    }

    fn accepts(&self, ctx: &egui::Context) -> bool {
        ctx.is_being_dragged(self.owner) && ctx.pixels_per_point() == self.scale
            && ctx.screen_rect() == self.screen && ctx.input(|input| {
                input.focused && !input.viewport().close_requested()
                    && input.pointer.secondary_down()
                    && !input.pointer.primary_down() && !input.pointer.middle_down()
                    && !input.events.is_empty() && input.events.iter().all(|event| {
                        matches!(event, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_))
                    })
            })
    }
}

/// Lines from markers to the body surface. They belong to the turning scene, and stay away while
/// the anatomy picture is not on screen.
#[allow(clippy::too_many_arguments)]
fn draw_marker_gaps(driver: Option<&crate::anatomy::driver::Driver>, v: &View, opts: &scene::SceneOptions,
    frame: i64, follow: Option<tak_core::geom::Vec3>, rect: egui::Rect, export: bool, painter: &egui::Painter) {
    if !opts.anatomy || !opts.anatomy_display.gap_lines || !v.anatomy.as_ref().is_some_and(|scene| {
        scene.frame.layer_visible.iter().any(|&layer| layer) && scene.frame_index == frame
            && (export || scene.status().shown)
    }) { return; }
    let Some(driver) = driver else { return };
    let mut camera = v.cam;
    camera.pivot = follow.unwrap_or(camera.pivot);
    driver.draw_gaps(v, frame, &camera.view(rect), &painter.with_clip_rect(rect));
}

pub struct TakViewerApp {
    orbit: Option<OrbitFrame>,
    anatomy_driver: Option<crate::anatomy::driver::Driver>,
    anatomy_panel: crate::anatomy::panel::Panel,
    anatomy_cli_pick: Option<String>,
    anatomy_cli_hide: Option<&'static str>,
    anatomy_cli_expand: bool,
    show_anatomy_about: bool,
    /// The 3D views by slot; the ones on screen are the `Pane::View` tabs in `dock`.
    views: [View; MAX_VIEWS],
    marker_ui: [marker_edit::MarkerUi; MAX_VIEWS],
    /// The active tab's runtime is in `views` / `marker_ui`; its model payload is None.
    /// Hidden tabs own their payload and are never drawn or ticked.
    layout_tabs: layout_tabs::TabModel<Option<LayoutRuntime>, ClosedLayoutView>,
    hidden_work: hidden_work::HiddenWork,
    editor_cache: std::cell::RefCell<editors::EditorCache>,
    layout_strip: layout_tabs::TabStrip,
    layout_time: f64,
    pending_shared_promotions: Vec<PathBuf>,
    /// Only the newest admitted request. Existing views own their identities independently.
    identity_candidate: std::cell::RefCell<Option<(PathBuf, PathBuf)>>,
    marker_sessions: std::collections::HashMap<tak_core::edit::DocumentId, marker_edit::PreparedSession>,
    pattern_cache: marker_edit::PatternCache,
    bench_pattern_trace: Option<crate::platform::bench_timing::PatternTrace>,
    pattern_edit_tools_slot: Option<usize>,
    marker_click: Option<(usize, tak_core::tak::Uid)>,
    scene_marker_menu: scene_marker_menu::Menu,
    dirty_prompt: Option<marker_edit::DirtyPrompt>,
    updater: crate::platform::update::Updater,
    overlay_dirty: Option<overlay_dirty::OverlayDirty>,
    overlay_marker_ui: std::collections::HashMap<tak_core::edit::DocumentId, marker_edit::MarkerUi>,
    overlay_owner_scope: bool,
    layout_restore_files: Vec<overlay_dirty::LayoutRestoreFile>,
    tab_close_origin: Option<(u64, Option<u64>)>,
    exit_approved: bool,
    restoring_layout: bool,
    /// Slot of the active view (blue edge; side panes, keys, status bar, captures).
    active: usize,
    /// Counter for `View::file_id` (unique across views).
    next_file_id: usize,
    /// Tab that had the dock focus last frame: a click on a view's tab makes it active.
    focused_tab: Option<Pane>,
    /// Dock tab (pane) being dragged right now; read when it is let go over the layout tab row.
    dock_drag: Option<Pane>,
    /// An Explorer file let go over a 3D view this frame: (view, where in it, file).
    file_drop: Option<(usize, dock::DropZone, PathBuf)>,
    desktop_hover: crate::platform::desktop_drop::Hover,
    /// Window title last sent.
    title_shown: String,
    /// Pane area of the last frame (where new views are placed).
    dock_area: egui::Rect,
    settings: Settings,
    error: Option<String>,
    show_help: bool,
    show_warnings: bool,
    /// "설정" window (menu "보기 → 설정…").
    show_settings: bool,
    hotkey_window: hotkeys::Window,
    labeling_reorder: bool,
    /// Tests: the opened file changes before `keep_rest_of_source` could read it.
    #[cfg(test)]
    keep_source_paused: bool,
    /// Who gets this frame's Esc (`app/input/escape.rs`).
    escape: escape::Escape,
    /// QuickLabel on or off for every view, tab and file of this window. Never saved.
    labeling_mode: crate::ui::labeling::LabelingMode,
    comment_types: comment_types_ui::State,
    /// A view's floating graph asked for the GRAPH pane this frame (applied after drawing).
    graph_to_panel: bool,
    auto: Option<AutoShot>,
    shot_regions: Option<crate::pictures::shot_output::Regions>,
    command_output: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    label_shot: label_shot::Progress,
    workspace: Workspace,
    ssh: crate::storage::ssh::SshManager,
    ssh_sources: std::collections::HashMap<PathBuf, crate::storage::ssh::RemoteLocation>,
    ssh_cache: std::collections::VecDeque<remote_ui::Cached>,
    ssh_reads: std::collections::HashMap<u64, remote_ui::RemoteRead>,
    ssh_next_frame: Vec<crate::storage::ssh::SshEvent>,
    remote_edits: std::collections::HashMap<tak_core::edit::DocumentId, remote_ui::RemoteEdits>,
    remote_write_probe: bool,
    ssh_note: Option<(String, f64)>,
    ssh_probe_row: Option<crate::storage::ssh::SshAction>,
    ssh_probe_frame: Option<i64>,
    ssh_demo_applied: bool,
    explorer: ExplorerState,
    /// Pane layout (saved into `settings.layout` on save).
    dock: DockState<Pane>,
    /// Panes taken off the screen by the side toggles (saved into `settings.hidden`).
    hidden: dock::Hidden,
    /// Short message window ("알림"), e.g. the saved-folder list is full.
    notice: Option<String>,
    /// "경로 입력" dialog text; Some = dialog open.
    path_input: Option<String>,
    /// "경로 입력" dialog: optional display name for a folder, and focus-once flag.
    path_name: String,
    path_focus: bool,
    /// Running capture (`--capture` or menu "화면 캡처 저장").
    capture: Option<CaptureRun>,
    /// Finished menu capture: (folder, report lines) shown in a small window.
    capture_done: Option<(Option<PathBuf>, Vec<String>)>,
    /// Command line runs (`--screenshot`, `--capture`, `--bench`) never save settings and never
    /// write comment files (they still read them).
    no_persist: bool,
    edit_benchmark: Option<edit_bench::Active>,
    /// At most two marker publications per visible view. Release after the completed frame.
    painted_markers: Vec<std::sync::Arc<views::FirstPaint>>,
    com: crate::model::body::com::Worker,
    angles: crate::model::body::angles::Worker,
    /// What the static dialog answers next.
    #[cfg(test)]
    test_static_answer: Option<PathBuf>,
    /// Appends comment events on its own thread (started with the first comment).
    comment_writer: Option<comments::Writer>,
    comment_registration: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    comment_registration_error: Option<String>,
    comment_waiting: Vec<(usize, PathBuf, Vec<Event>)>,
    comment_failed: Vec<(usize, PathBuf, Event)>,
    comment_batches: Vec<comment_multi::PendingBatch>,
    editor_selection: crate::ui::explorer::open_editors::EditorSelection,
    editor_batch: editor_batch::EditorBatchState,
    comment_outstanding: usize,
    exit_waiting_comments: bool,
    /// A playback bar's comment request this frame: (view, what), applied after drawing.
    deck_action: Option<(usize, DeckAction)>,
    /// `M` is being held: a comment from its start frame to the frame where it goes up.
    hold: Option<Hold>,
    /// Ctrl+Z / Ctrl+Y for every action, one history for the whole app (`app/history/undo.rs`, v0.16.0).
    history: History,
    /// Which open file `Settings::graph_start` was made in, to follow its marker names.
    graph_source: Option<graph_conveniences::GraphSource>,
    /// The view whose cells GRAPH drew last.
    graph_drawn: Option<usize>,
    clicked_cell: Option<key_focus::ClickedCell>,
    /// Per view, the cell clicked last, also after clicks elsewhere (`strip_cell`).
    last_cell: [Option<key_focus::ClickedCell>; MAX_VIEWS],
    action_log: action_log::ActionLog,
    /// COMMENTS pane (v0.17.0): how it is sorted (one for the app, this session only; an undo
    /// action), its row order (made again only on change), the cell being edited (a double
    /// click, v0.17.1; Enter saves, Esc cancels), the comment to scroll to ((file, id): just
    /// made or its band block clicked), and what a click in it asked this frame (applied after
    /// drawing).
    comment_sort: comment_list::Sort,
    comment_order: comment_list::Order,
    comment_edit: Option<comment_list::Edit>,
    /// Where the COMMENTS pane was last drawn. A press elsewhere leaves the cell being edited.
    comment_area: Option<(egui::Rect, egui::LayerId)>,
    comment_scroll: Option<(usize, u64)>,
    comment_out: comment_list::ListOut,
    /// The type strip after a new comment: configured choices by the `Comment`
    /// button until the next action elsewhere; and the type clicked on it this frame (applied
    /// after drawing).
    type_strip: Option<TypeStrip>,
    strip_pick: Option<String>,
    /// Why a file could not be laid over a view (plan step 7, plain Korean) and when: shown in
    /// the status bar for a few seconds (`app/overlay/mod.rs`).
    overlay_note: Option<(String, f64)>,
    /// A click on a view's overlay name tag this frame: (view, which file, ✕), applied after
    /// drawing.
    overlay_click: Option<(usize, usize, bool)>,
    view_picks: overlay::ViewPicks,
    apply_view_overlays: bool,
    overlay_menu_shot: Option<egui::Pos2>,
    /// "`.takm`으로 저장" running in the background (`app/files/takm.rs`), one at a time.
    takm_job: Option<takm_save::Job>,
    progress_job: Option<progress_edit::Job>,
    /// EXPLORER file change (new folder, rename, paste, trash) or its undo, one at a time.
    file_job: Option<file_ops_app::Job>,
    /// `Find in Folder…` search and its results (`app/files/file_ops.rs`).
    folder_find: Option<file_ops_app::FolderFind>,
    explorer_progress_read: Option<explorer_menu_app::ProgressRead>,
    explorer_remote_saves: std::collections::VecDeque<crate::storage::ssh::RemoteLocation>,
    explorer_paste_seen: bool,
    /// Many TAK files saved as `.takm` one after another (`app/files/takm_batch.rs`).
    takm_batch: Option<takm_batch::Batch>,
    /// `Export to C3D…`: its window and the files being written (`app/files/c3d.rs`).
    c3d_window: Option<files::c3d::Window>,
    c3d_job: Option<files::c3d::Job>,
    remote_convert: Option<takm_batch::RemoteConvert>,
    /// Progress set on many TAKM files as one undo step (`app/files/progress_batch.rs`).
    progress_batch: Option<progress_batch::Batch>,
    /// Its result, or why it or a Comment on a TAK cannot be done (plain Korean) and when:
    /// shown in the status bar for a few seconds.
    takm_note: Option<(String, f64)>,
    /// A GRAPH refusal may arrive after the footer has drawn. Keep it through the next poll.
    pending_graph_refusal: Option<(String, f64)>,
    /// The note it belongs to and what that edit left out, line by line, for the hover.
    note_detail: Option<(String, String)>,
    /// Tests: the next conversion thread waits until this is sent to (or dropped).
    #[cfg(test)]
    takm_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// Tests: the COMMENTS rows drawn in the last frame (comment id, row).
    #[cfg(test)]
    comment_rows: Vec<(u64, egui::Rect)>,
    /// Tests: the items of the open type list drawn in the last frame (value, item).
    #[cfg(test)]
    type_items: Vec<(String, egui::Rect)>,
    /// Tests: files are not read by a thread; the test hands each one in (`tests::arrive`), so
    /// nothing arrives at a time the test does not choose.
    #[cfg(test)]
    hold_loads: bool,
    /// A command line run failed (load, capture or PNG save); `--headless` exits with 1.
    pub failed: bool,
    pub(crate) native_command_result: Option<std::rc::Rc<std::cell::Cell<Option<bool>>>>,
    /// v0.27.0 speed fix: graph work was put off to later frames in the frame before
    /// (`graph::start_frame`), so a graph on screen is not complete yet; `--screenshot` waits.
    pub graph_put_off: bool,
    /// This window in the open-window list (`instances.rs`). None for command line runs.
    registration: Option<Registration>,
    registry_checked: Option<Instant>,
    /// Named-file launches read settings but never write back their temporary layout.
    only: bool,
    launch: Option<window_launch::LaunchProgress>,
    window_failures: BTreeMap<(layout_tabs::TabId, usize), crate::platform::instances::WindowView>,
    /// Another viewer window is open: no periodic save; the last window to close saves.
    others_open: bool,
    /// When `others_open` was last checked.
    others_checked: Option<Instant>,
    /// Move the window a little once it exists (another window was open at start).
    shift_window: bool,
    /// Counts saves; part of the value under `SAVED_KEY`.
    saves: u64,
}

impl TakViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Vec<PathBuf>, auto: Option<AutoShot>, capture_plan: Option<CapturePlan>, startup: Option<Vec<StartupTab>>) -> Self {
        #[cfg(windows)]
        if cc.gl.is_some() && auto.is_none() && capture_plan.is_none() {
            crate::anatomy::device_started();
        }
        let mut app = Self::build_window(&cc.egui_ctx, cc.storage, initial, auto, capture_plan, startup);
        #[cfg(windows)] app.desktop_hover.set_window(cc);
        app
    }

    /// A window the user works in (not a command line run): remember its open-window entry.
    /// `others_at_start` = another window was already open (this one moves aside once).
    pub fn set_registration(&mut self, registration: Option<Registration>, others_at_start: bool) {
        self.registration = registration;
        self.others_open = others_at_start;
        self.others_checked = Some(Instant::now());
        self.shift_window = others_at_start;
    }

    /// The window the user works in: WORKSPACE follows the disk (folder watcher thread,
    /// `workspace.rs`). Command runs never call this.
    pub fn start_folder_watch(&mut self) {
        self.workspace.start_watch();
        self.ssh.discover_hosts();
    }

    #[cfg(test)]
    pub fn workspace_watching(&self) -> bool {
        self.workspace.is_watching()
    }

    /// A run that only reads (`--bench`): no settings, no comment files written.
    pub fn set_command_run(&mut self) {
        self.no_persist = true;
    }

    pub(crate) fn show_help_for_shot(&mut self) {
        self.set_command_run();
        self.show_help = true;
    }

    /// Look for other open windows every few seconds; move a new window off the first one.
    fn watch_other_windows(&mut self, ctx: &egui::Context) {
        if let Some(r) = &self.registration {
            let now = Instant::now();
            if self.others_checked.map_or(true, |t| now.duration_since(t) >= OTHERS_CHECK) {
                self.others_open = r.others_alive();
                self.others_checked = Some(now);
            }
        }
        if self.shift_window {
            if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
                let to = rect.min + egui::vec2(NEW_WINDOW_SHIFT, NEW_WINDOW_SHIFT);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(to));
                self.shift_window = false;
            }
        }
    }

    /// Shared by the window (`new`) and `--headless` (`headless.rs`, no storage).
    pub fn build(
        ctx: &egui::Context,
        storage: Option<&dyn eframe::Storage>,
        initial: Vec<PathBuf>,
        auto: Option<AutoShot>,
        capture_plan: Option<CapturePlan>,
    ) -> Self {
        Self::build_window(ctx, storage, initial, auto, capture_plan, None)
    }

    fn build_window(
        ctx: &egui::Context,
        storage: Option<&dyn eframe::Storage>,
        initial: Vec<PathBuf>,
        mut auto: Option<AutoShot>,
        capture_plan: Option<CapturePlan>,
        startup: Option<Vec<StartupTab>>,
    ) -> Self {
        let launch_started = startup.as_ref().map(|_| Instant::now());
        theme::install_fonts(ctx);
        theme::apply(ctx);
        // Only an explicit headless screenshot copy can override fresh settings.
        let no_persist = auto.is_some() || capture_plan.is_some();
        let mut settings: Settings = if no_persist {
            auto.as_mut().and_then(|shot| shot.output.settings.take()).map(|s| *s).unwrap_or_default()
        } else {
            storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default()
        };
        settings.migrate();
        if crate::anatomy::driver::enabled() {
            settings.scene.anatomy = true;
            if let Some(display) = crate::anatomy::driver::display() { settings.scene.anatomy_display = display; }
        }
        settings.scene.center_of_mass |= crate::model::body::com::command_enabled();
        if no_persist {
            // A settings copy supplies preferences, never additional input files.
            settings.layout_tabs = None;
            settings.views.clear();
            settings.workspace_open.clear();
            settings.workspace_roots.clear();
            settings.workspace_names.clear();
        }
        let (mut dock, mut hidden) = settings.take_layout();
        const RESET_PANELS_ON_START: bool = true;
        if RESET_PANELS_ON_START { settings.reset_panels(&mut dock, &mut hidden); }
        let settings_python = settings.ssh_python.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        let settings_ssh = settings.ssh_platforms.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        let mut app = TakViewerApp {
            orbit: None,
            anatomy_driver: None,
            anatomy_panel: Default::default(),
            anatomy_cli_pick: None,
            anatomy_cli_hide: crate::anatomy::driver::hide(),
            anatomy_cli_expand: crate::anatomy::driver::expand().is_some(),
            show_anatomy_about: crate::anatomy::driver::about_open(),
            views: std::array::from_fn(|_| View::default()),
            marker_ui: std::array::from_fn(|_| marker_edit::MarkerUi::default()),
            layout_tabs: layout_tabs::TabModel::new(None),
            hidden_work: hidden_work::HiddenWork::default(),
            editor_cache: Default::default(),
            layout_strip: layout_tabs::TabStrip::default(),
            layout_time: 0.0,
            pending_shared_promotions: Vec::new(),
            identity_candidate: Default::default(),
            marker_sessions: Default::default(),
            pattern_cache: Default::default(),
            bench_pattern_trace: None,
            pattern_edit_tools_slot: None,
            marker_click: None,
            scene_marker_menu: scene_marker_menu::Menu::default(),
            dirty_prompt: None,
            updater: Default::default(),
            overlay_dirty: None,
            overlay_marker_ui: Default::default(),
            overlay_owner_scope: false,
            layout_restore_files: Vec::new(),
            tab_close_origin: None,
            exit_approved: false,
            restoring_layout: false,
            active: 0,
            next_file_id: 0,
            focused_tab: None,
            dock_drag: None,
            file_drop: None,
            desktop_hover: Default::default(),
            title_shown: String::new(),
            dock_area: dock::NOMINAL_AREA,
            settings,
            error: None,
            show_help: false,
            show_warnings: false,
            show_settings: auto.as_ref().is_some_and(|shot| shot.comment_types),
            hotkey_window: Default::default(),
            labeling_reorder: false,
            #[cfg(test)]
            keep_source_paused: false,
            escape: Default::default(),
            labeling_mode: Default::default(),
            comment_types: Default::default(),
            graph_to_panel: false,
            auto,
            shot_regions: None,
            command_output: None,
            label_shot: label_shot::Progress::default(),
            workspace: Workspace::new(ctx.clone()),
            ssh: { let mut ssh = crate::storage::ssh::SshManager::new(ctx, settings_ssh); ssh.python_settings = settings_python; ssh },
            ssh_sources: Default::default(),
            ssh_cache: Default::default(),
            ssh_reads: Default::default(),
            ssh_next_frame: Vec::new(),
            remote_edits: Default::default(),
            remote_write_probe: false,
            ssh_note: None,
            ssh_probe_row: None,
            ssh_probe_frame: None,
            ssh_demo_applied: false,
            explorer: ExplorerState::default(),
            dock,
            hidden,
            notice: None,
            path_input: None,
            path_name: String::new(),
            path_focus: false,
            capture: capture_plan.map(CaptureRun::new),
            capture_done: None,
            no_persist,
            edit_benchmark: None,
            painted_markers: Vec::new(),
            com: Default::default(),
            angles: Default::default(),
            #[cfg(test)]
            test_static_answer: None,
            comment_writer: None,
            comment_registration: None,
            comment_registration_error: None,
            comment_waiting: Vec::new(),
            comment_failed: Vec::new(),
            comment_batches: Vec::new(),
            editor_selection: Default::default(),
            editor_batch: Default::default(),
            comment_outstanding: 0,
            exit_waiting_comments: false,
            deck_action: None,
            hold: None,
            history: History::default(),
            graph_source: None,
            graph_drawn: None,
            clicked_cell: None,
            last_cell: Default::default(),
            action_log: Default::default(),
            comment_sort: comment_list::Sort::default(),
            comment_order: comment_list::Order::default(),
            comment_edit: None,
            comment_area: None,
            comment_scroll: None,
            comment_out: comment_list::ListOut::default(),
            type_strip: None,
            strip_pick: None,
            overlay_note: None,
            overlay_click: None,
            view_picks: Default::default(),
            apply_view_overlays: false,
            overlay_menu_shot: None,
            takm_job: None,
            progress_job: None,
            file_job: None,
            folder_find: None,
            explorer_progress_read: None,
            explorer_remote_saves: Default::default(),
            explorer_paste_seen: false,
            takm_batch: None,
            remote_convert: None,
            progress_batch: None,
            takm_note: None,
            c3d_window: None,
            c3d_job: None,
            pending_graph_refusal: None,
            note_detail: None,
            #[cfg(test)]
            takm_gate: None,
            #[cfg(test)]
            comment_rows: Vec::new(),
            #[cfg(test)]
            type_items: Vec::new(),
            #[cfg(test)]
            hold_loads: startup.is_some(),
            failed: false,
            native_command_result: None,
            graph_put_off: false,
            registration: None,
            registry_checked: None,
            only: startup.is_some(),
            launch: None,
            window_failures: BTreeMap::new(),
            others_open: false,
            others_checked: None,
            shift_window: false,
            saves: 0,
        };
        // Saved folders come back; only the ones that were expanded are read (one level).
        for r in app.settings.workspace_roots.clone() {
            app.workspace.add_root(PathBuf::from(r));
        }
        for (r, name) in app.settings.workspace_names.clone() {
            app.workspace.set_name(Path::new(&r), &name);
        }
        for r in app.settings.workspace_open.clone() {
            let r = PathBuf::from(r);
            if app.workspace.roots().contains(&r) && !workspace::is_remote_root_key(&r) {
                app.explorer.expand(&mut app.workspace, &r);
            }
        }
        if let Some((tabs, started)) = startup.zip(launch_started) {
            app.prepare_launch_tabs(ctx, tabs, started);
            if app.capture.is_none() { dock::ensure_layout_strip(&mut app.dock, app.active as u8); }
        } else {
            app.restore_layout_tabs(ctx);
            if app.capture.is_none() { dock::ensure_layout_strip(&mut app.dock, app.active as u8); }
            // A folder joins the saved workspace. Open other arguments as files beside it.
            let mut args: Vec<_> = initial.iter().map(|p| workspace::resolve_path(&p.to_string_lossy())).collect();
            if let Some(d) = args.iter().find(|p| p.is_dir()).cloned() {
                app.open_workspace(d);
            }
            args.retain(|p| !p.is_dir());
            for (k, f) in args.into_iter().enumerate() {
                if k == 0 { app.open(ctx, f); } else { app.open_side(ctx, f); }
            }
        }
        // `--screenshot … --overlay <b.tak>`: the n-th one laid over the n-th view.
        if let Some(list) = app.auto.as_ref().map(|a| a.overlays.clone()).filter(|l| !l.is_empty()) {
            app.overlay_args(ctx, &list);
        }
        if crate::anatomy::driver::panel_open() { app.show_pane(Pane::Anatomy); }
        app
    }

    /// Views of the last session: each saved file opens again in its view (at its remembered
    /// spot). Views whose file is gone are taken out; an explicitly empty editor stays empty.
    fn restore_views(&mut self, ctx: &egui::Context) {
        let had_saved_files = !self.settings.views.is_empty();
        let saved: Vec<(u8, PathBuf)> = std::mem::take(&mut self.settings.views)
            .into_iter()
            .map(|(k, p)| (k, PathBuf::from(p)))
            .filter(|(k, p)| !remote_ui::is_remote_key(p) && dock::views(&self.dock).contains(k) && p.is_file())
            .collect();
        for k in dock::views(&self.dock) {
            if !saved.iter().any(|(s, _)| *s == k) && (had_saved_files || dock::views(&self.dock).len() > 1) {
                dock::remove_view(&mut self.dock, k);
            }
        }
        let open = dock::views(&self.dock);
        let want = self.settings.active_view;
        self.active = usize::from(if open.contains(&want) { want } else { open.first().copied().unwrap_or(0) });
        for (k, p) in saved {
            self.open_in(ctx, usize::from(k), p);
        }
        if !open.is_empty() { self.activate(self.active); }
    }

    /// Slots of the views on screen.
    fn open_views(&self) -> Vec<usize> {
        dock::views(&self.dock).into_iter().map(usize::from).collect()
    }

    fn view(&self) -> &View {
        &self.views[self.active]
    }

    fn view_mut(&mut self) -> &mut View {
        &mut self.views[self.active]
    }

    /// What the body values of a view are computed from: its data and the Skeleton shown in Labeling.
    fn body_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi) -> Option<(&'a std::sync::Arc<tak_core::view_data::ViewData>, Option<tak_core::tak::Uid>)> {
        let data = view.data.as_ref()?;
        if data.is_first_pose() || data.is_preview() {
            return None;
        }
        Some((data, (data.take.assets.len() > 1).then(|| marker_ui.labeling.shown_asset()).flatten()))
    }

    fn com_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi) -> Option<crate::model::body::com::Input<'a>> {
        let (data, selected) = Self::body_input(view, marker_ui)?;
        Some(crate::model::body::com::Input { file: view.file_id, data, selected })
    }

    fn angle_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi) -> Option<crate::model::body::angles::Input<'a>> {
        let (data, selected) = Self::body_input(view, marker_ui)?;
        Some(crate::model::body::angles::Input { file: view.file_id, data, selected, remote: view.remote.is_some() })
    }

    /// The 3D ball of this view needs a result.
    fn com_ball_wanted(scene: &SceneOptions, view: &View) -> bool {
        scene.center_of_mass && (view.shown[0] || !view.has_overlays())
    }

    /// One COM result for the ball and the GRAPH cell of a view, and its joint angles. What is not
    /// on screen is not computed.
    fn update_body_values(&mut self, ctx: &egui::Context) {
        let ball_on = self.settings.scene.center_of_mass;
        let com_on = ball_on || self.views.iter().any(|view| view.graph.com_shown);
        let angles_on = self.views.iter().any(|view| view.graph.angles_shown);
        let shown = if (com_on || angles_on) && !ctx.input(|input| input.viewport().minimized.unwrap_or(false)) {
            dock::shown_tabs(&self.dock)
        } else {
            Vec::new()
        };
        let in_3d = |slot: usize| shown.contains(&Pane::View(slot as u8));
        let painted = |slot: usize| self.marker_ui[slot].pattern_painted_file == Some(self.views[slot].file_id);
        // The markers of a view on screen come first for a cell too.
        let cell_due = |slot: usize| !shown.is_empty() && (painted(slot) || !in_3d(slot) || !self.views[slot].shown[0]);
        // An edit on its way: its own data comes in a moment.
        let current = |slot: usize, data: &tak_core::view_data::ViewData| self.views[slot].edit_refresh.is_none_or(|revision| data.edit_revision == Some(revision));
        let com = std::array::from_fn(|slot| {
            let view = &self.views[slot];
            let ball = in_3d(slot) && painted(slot) && Self::com_ball_wanted(&self.settings.scene, view);
            (ball || view.graph.com_shown && cell_due(slot)).then(|| Self::com_input(view, &self.marker_ui[slot])).flatten()
                .filter(|input| current(slot, input.data))
        });
        let angles = std::array::from_fn(|slot| {
            let view = &self.views[slot];
            (view.graph.angles_shown && cell_due(slot)).then(|| Self::angle_input(view, &self.marker_ui[slot])).flatten()
                .filter(|input| current(slot, input.data))
        });
        self.com.update(ctx, com_on, com);
        self.angles.update(ctx, angles);
    }

    fn body_waiting_for(&self, slot: usize) -> bool {
        let (view, ui) = (&self.views[slot], &self.marker_ui[slot]);
        let late = |data: &tak_core::view_data::ViewData| view.edit_refresh.is_some_and(|revision| data.edit_revision != Some(revision));
        let com = Self::com_ball_wanted(&self.settings.scene, view) || view.graph.com_shown;
        com && Self::com_input(view, ui).is_some_and(|input| late(input.data) || !self.com.ready(slot, &input))
            || view.graph.angles_shown && Self::angle_input(view, ui).is_some_and(|input| late(input.data) || !self.angles.ready(slot, &input))
    }

    /// A body value on screen is still being computed.
    pub(crate) fn body_waiting(&self) -> bool {
        let graph = &self.views[self.active].graph;
        dock::shown_tabs(&self.dock).iter().any(|pane| matches!(pane, Pane::View(slot) if self.body_waiting_for(usize::from(*slot))))
            || (graph.com_shown || graph.angles_shown) && self.body_waiting_for(self.active)
    }

    /// `Pick Static…` of a joint-angle cell.
    fn pick_static(&mut self, slot: usize) {
        let Some(take) = self.views[slot].data.as_ref().map(|data| data.take.path.clone()) else { return };
        let mut dialog = rfd::FileDialog::new();
        for (name, exts) in OPEN_FILTERS {
            dialog = dialog.add_filter(name, exts);
        }
        if let Some(folder) = take.parent().filter(|_| self.views[slot].remote.is_none()) {
            dialog = dialog.set_directory(folder);
        }
        if let Some(still) = self.ask_for_static(dialog) {
            self.log_action("static_pick", "Picked a static", || serde_json::json!({ "view": slot + 1, "file": take, "static": still }));
            self.choose_body_static(slot, still);
        }
    }

    #[cfg(not(test))]
    fn ask_for_static(&mut self, dialog: rfd::FileDialog) -> Option<PathBuf> {
        dialog.pick_file()
    }

    /// No system dialog in a test.
    #[cfg(test)]
    fn ask_for_static(&mut self, _dialog: rfd::FileDialog) -> Option<PathBuf> {
        self.test_static_answer.take()
    }

    pub(crate) fn bench_com_times(&self) -> Vec<(usize, Duration)> {
        self.open_views().into_iter().filter_map(|slot| self.com.elapsed(slot).map(|time| (slot + 1, time))).collect()
    }

    pub(crate) fn bench_angle_times(&self) -> Vec<(usize, Duration)> {
        self.open_views().into_iter().filter_map(|slot| self.angles.elapsed(slot).map(|time| (slot + 1, time))).collect()
    }

    /// Make a view the active one (and its tab the focused one, so both agree).
    fn activate(&mut self, slot: usize) {
        if self.active != slot {
            self.log_action("active_view", "Changed active view", || serde_json::json!({
                "before": self.active + 1, "after": slot + 1, "file": self.views[slot].target(),
            }));
            self.active = slot;
            self.explorer.reveal = self.views[slot].target().map(Path::to_path_buf);
        }
        dock::focus_view(&mut self.dock, slot as u8);
        self.focused_tab = Some(Pane::View(slot as u8));
    }

    fn view_label(&self, slot: usize, open: &[usize]) -> Option<String> {
        let name = |p: &Path| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some((_, location, _)) = &self.views[slot].remote_loading {
            return Some(format!("{} · {}", remote_ui::remote_name(location), location.host));
        }
        if let Some(location) = &self.views[slot].remote {
            return Some(format!("{} · {}", remote_ui::remote_name(location), location.host));
        }
        let path = self.views[slot].target()?;
        let same = open.iter().any(|&k| k != slot && self.views[k].target().is_some_and(|q| q != path && name(q) == name(path)));
        let folder = path.parent().and_then(Path::file_name).map(|s| s.to_string_lossy().into_owned());
        let mut label = match folder {
            Some(f) if same => format!("{} · {f}", name(path)),
            _ => name(path),
        };
        if self.views[slot].marker_dirty() || (self.views[slot].remote.is_some() && self.views[slot].comments.pending > 0) { label.push('*'); }
        Some(label)
    }

    /// The view showing or reading this file, as its own file or laid over it (plan step 7: no
    /// file twice, overlays included).
    fn view_of(&self, path: &Path) -> Option<usize> {
        self.open_views().into_iter().find(|&k| self.views[k].target() == Some(path) || self.views[k].overlay_paths().any(|p| p == path))
    }

    /// Add a folder to the saved folders (at most `MAX_ROOTS`) and expand it.
    /// Returns false when the list is full (nothing changed, a notice is shown).
    pub(crate) fn open_workspace(&mut self, root: PathBuf) -> bool {
        if self.dirty_prompt.is_some() { return false; }
        if self.workspace.add_root(root.clone()) == AddRoot::Full {
            self.notice = Some(format!(
                "저장 폴더는 {MAX_ROOTS}개까지예요.\n왼쪽 Explorer에서 폴더 줄에 마우스를 올리고 ✕로 하나 뺀 뒤 다시 추가하세요.\n\n추가하려던 폴더:\n{}",
                root.display()
            ));
            return false;
        }
        if !workspace::is_remote_root_key(&root) {
            push_recent(&mut self.settings.recent_workspaces, root.to_string_lossy().into_owned());
        }
        if !dock::has(&self.dock, Pane::Explorer) {
            self.show_pane(Pane::Explorer);
        }
        self.explorer.filter.clear();
        // Lists that folder only; sub-folders are read when expanded.
        self.explorer.expand(&mut self.workspace, &root);
        self.explorer.reveal = self.current_path().map(Path::to_path_buf);
        true
    }

    /// Show a pane (top bar, a folder was added): at its first place unless it is open.
    /// It opens where it was closed or hidden. GRAPH the first time beside EXPLORER.
    fn show_pane(&mut self, pane: Pane) {
        self.settings.panel_places.get_or_insert_default().open(&mut self.dock, &mut self.hidden, pane, self.dock_area);
        self.activate(self.active);
        // A tab of the active 3D view's own place: that view came to the front just now.
        if let Some(at) = self.dock.find_tab(&pane) { self.dock.set_active_tab(at); }
    }

    fn start_labeling_reorder(&mut self) {
        self.show_pane(Pane::Labeling);
        if let Some((surface, node, _)) = self.dock.find_tab(&Pane::Labeling) {
            self.dock.set_focused_node_and_surface((surface, node));
        }
        self.log_action("label_reorder", "Started label order editing", || serde_json::json!({"enabled": true}));
        self.labeling_reorder = true;
    }

    /// Close a pane (top bar).
    fn hide_pane(&mut self, pane: Pane) {
        let before = self.dock.clone();
        dock::hide(&mut self.dock, pane);
        self.panels_closed(&before);
    }

    /// Panels were closed since `before`: remember where, and leave the others where they are.
    fn panels_closed(&mut self, before: &DockState<Pane>) {
        self.settings.panel_places.get_or_insert_default().closed(before, &mut self.dock, &mut self.hidden, self.dock_area);
    }

    /// Where the selected marker's graph is: floating over the 3D views (GRAPH goes behind the
    /// other tabs of its place, or closes when it is alone there) or in GRAPH, brought to the front.
    fn set_graph_float(&mut self, float: bool) {
        self.settings.graph_float = float;
        if !float {
            self.show_pane(Pane::Graph);
        } else if dock::has(&self.dock, Pane::Graph) && !dock::put_graph_behind(&mut self.dock) {
            self.hide_pane(Pane::Graph);
        }
    }

    /// The graph is in one place: it floats only while GRAPH is not in front.
    fn graph_floats(&self) -> bool {
        self.settings.graph_float && !dock::graph_in_front(&self.dock)
    }

    /// Side toggle (menu bar buttons, Ctrl+B / Ctrl+J / Ctrl+Alt+B): hide everything docked on
    /// that side of the 3D views, or bring it back. The active view keeps the keyboard.
    fn toggle_side(&mut self, side: Side) {
        let nothing = !dock::side_open(&self.dock, self.dock_area, side) && self.hidden.is_empty(side);
        // Only closed panels of that side: they come back where they were closed.
        let closed: Vec<Pane> = self.settings.panel_places.iter().filter(|_| nothing).flat_map(|p| p.closed_on(side))
            .filter(|p| dock::brings(&self.dock, &self.hidden, side).contains(p)).collect();
        for pane in &closed { self.show_pane(*pane); }
        if closed.is_empty() { dock::toggle_side(&mut self.dock, &mut self.hidden, self.dock_area, side); }
        self.activate(self.active);
    }

    /// Open whatever a path points to: folder -> saved folders, file -> take.
    fn open_any(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if path.is_dir() {
            self.open_workspace(path);
        } else {
            self.open(ctx, path);
        }
    }

    /// "경로로 열기" window (Ctrl+L): empty path and name boxes, path box focused.
    fn open_path_dialog(&mut self) {
        self.path_input = Some(String::new());
        self.path_name.clear();
        self.path_focus = true;
    }

    fn pick_folder(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(last) = self.workspace.roots().last() {
            dialog = dialog.set_directory(last);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.open_workspace(dir);
        }
    }

    /// File of the active view.
    fn current_path(&self) -> Option<&Path> {
        self.view().path()
    }

    /// PageDown / PageUp: next / previous .tak or .takm in the same folder as the open file
    /// (the Explorer's name order: `a.tak`, `a.takm`, `b.tak`).
    fn step_file(&mut self, ctx: &egui::Context, delta: i64) {
        if self.view().remote.is_some() {
            self.ssh_note = Some(("원격 파일은 SSH 목록에서 골라 여세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let Some(cur) = self.current_path() else { return };
        let Some(files) = self.workspace.siblings(cur) else { return };
        let Some(k) = files.iter().position(|f| f.path == cur) else { return };
        let next = (k as i64 + delta).clamp(0, files.len() as i64 - 1) as usize;
        if next != k {
            let p = files[next].path.clone();
            self.open(ctx, p);
        }
    }

    /// Open a file in the active view. Another view may already show the same shared document.
    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        self.open_in(ctx, self.active, path);
    }

    /// Open a file in a new view next to the others (Ctrl+click, "옆 화면에 열기").
    fn open_side(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if !self.allow_open_file(&path, None) { return; }
        // The first file goes into a default view, including after every view was closed.
        if self.open_views().is_empty() || (self.open_views().len() == 1 && self.view().target().is_none()) {
            self.open_in(ctx, self.active, path);
            return;
        }
        let Some(slot) = dock::free_slot(&self.dock) else {
            self.full_notice(&path);
            self.discard_identity_candidate();
            return;
        };
        dock::add_view(&mut self.dock, slot, self.dock_area);
        self.activate(usize::from(slot));
        self.open_in(ctx, usize::from(slot), path);
    }

    fn full_notice(&mut self, path: &Path) {
        self.notice = Some(format!(
            "한 탭에는 3D 화면을 {MAX_VIEWS}개까지 열 수 있어요.\n화면 이름표의 ✕로 하나 닫거나 화면 가운데에 놓아서 파일을 바꾸세요.\n\n열려던 파일:\n{}",
            path.display()
        ));
    }

    /// An Explorer file dropped on 3D view `slot`: its middle = open the file there, an edge =
    /// a new view on that side (VS Code editor drop). A file already open in a view is not
    /// opened twice: that view is chosen.
    fn drop_file(&mut self, ctx: &egui::Context, slot: usize, zone: dock::DropZone, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        let replacing = (zone == dock::DropZone::Center).then_some(slot);
        if !self.allow_open_file(&path, replacing) { return; }
        if self.open_views().is_empty() {
            self.open_in(ctx, slot, path);
            return;
        }
        let empty_start = self.open_views().len() == 1 && self.views[slot].target().is_none();
        if zone == dock::DropZone::Center || empty_start {
            self.activate(slot);
            self.open_in(ctx, slot, path);
            return;
        }
        let Some(new) = dock::free_slot(&self.dock) else {
            self.full_notice(&path);
            self.discard_identity_candidate();
            return;
        };
        if dock::add_view_at(&mut self.dock, new, slot as u8, zone) {
            self.activate(usize::from(new));
            self.open_in(ctx, usize::from(new), path);
        } else {
            self.discard_identity_candidate();
        }
    }

    /// Read a file into a view on a background thread (markers first, `views.rs`). The file
    /// the view showed is remembered where it was; the new one comes back to its own spot.
    fn open_in(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        let creating_tab = self.layout_tabs.active_id().is_none();
        let view = &self.views[slot];
        if view.target() == Some(path.as_path()) && (view.loading.is_some() || !view.local_stage_incomplete()) {
            self.discard_identity_candidate();
            return;
        }
        if self.comment_edit.as_ref().is_some_and(|e| e.slot == slot) && !self.leave_comment_edit(ctx) { return; }
        if self.type_strip.as_ref().is_some_and(|s| s.slot == slot) && !self.finish_strip_note(ctx) { return; }
        if !self.allow_open_file(&path, Some(slot)) { return; }
        if self.save_destination_reserved(&path) || self.progress_writing(&path) {
            self.discard_identity_candidate();
            self.takm_note = Some(("Save in progress for this file.".into(), ctx.input(|i| i.time)));
            return;
        }
        let shared_elsewhere = self.views[slot].target().is_some_and(|old| self.file_has_other_view(slot, old));
        if !self.restoring_layout && self.guard_view_removal(slot, marker_edit::PendingTransition::Open { slot, path: path.clone() }) {
            self.discard_identity_candidate();
            return;
        }
        if shared_elsewhere {
            if self.comments_unsaved(slot) && self.views[slot].remote.is_none() {
                self.discard_identity_candidate();
                self.notice = Some("Comment 저장을 마친 뒤 다시 열어 주세요.".into());
                return;
            }
            let needs_handoff = self.views[slot].owns_shared_file_work() || self.marker_ui[slot].has_pending_work();
            if !self.handoff_shared_owner(slot, false) && needs_handoff {
                self.discard_identity_candidate();
                self.notice = Some("읽기나 편집을 마친 뒤 다시 열어 주세요.".into());
                return;
            }
        }
        if self.views[slot].owns_shared_file_work() && self.has_other_overlay_for_primary(slot, false)
            && !self.handoff_primary_to_overlay(slot, false) {
            self.discard_identity_candidate();
            self.notice = Some("겹쳐 본 파일의 읽기나 저장을 마친 뒤 다시 열어 주세요.".into());
            return;
        }
        if self.views[slot].overlay_owners().any(View::owns_shared_file_work)
            && self.has_other_reference_for_overlay(slot, false) && !self.handoff_overlay_file_work(slot) {
            self.discard_identity_candidate();
            self.notice = Some("겹쳐 본 파일의 읽기를 마친 뒤 다시 열어 주세요.".into());
            return;
        }
        let previous_load = self.views[slot].loading.as_ref().map(|(path, _)| path.clone());
        let shared = self.find_shared_file(&path, slot);
        let wait_for_shared = shared.is_none() && self.file_is_loading_elsewhere(&path, slot);
        let retained = if shared.is_none() && !wait_for_shared { self.find_retained_document(&path) } else { None };
        self.cancel_pending_marker_job(slot);
        self.prepare_close_remote_view(slot);
        if let Some(location) = self.ssh_sources.get(&path).cloned() {
            self.discard_identity_candidate();
            self.open_remote_in(ctx, slot, location, true);
            return;
        }
        if remote_ui::is_remote_key(&path) {
            self.discard_identity_candidate();
            self.ssh_note = Some(("이 원격 파일은 SSH 목록에서 다시 여세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let pending_identity = self.known_identity(&path);
        if let Some(tab) = self.layout_tabs.active_id() { self.window_failures.remove(&(tab, slot)); }
        if creating_tab { self.observe(true); }
        self.ensure_open_view(slot);
        self.remember(slot);
        // A file laid over this view goes with the file it was laid over (plan step 7).
        self.remove_view_overlays(slot);
        let restore = if self.no_persist { None } else { views::recall(&self.settings.file_memory, &path).cloned() };
        if let Some(shared) = shared {
            self.next_file_id += 1;
            self.views[slot].restore = restore;
            drop_later(self.views[slot].show_shared_file(shared, self.next_file_id, self.settings.speed, ctx.input(|i| i.time)));
            self.handoff_closed_file_work(slot);
            if let Some(old) = previous_load { self.promote_shared_waiter(ctx, &old); }
            self.error = None;
            self.record_implicit_file_open(creating_tab);
            self.discard_identity_candidate_for(&path);
            return;
        }
        if wait_for_shared {
            self.views[slot].wait_for_shared(path, restore);
            self.views[slot].set_pending_identity(pending_identity);
            if let Some(old) = previous_load { self.promote_shared_waiter(ctx, &old); }
            self.error = None;
            self.record_implicit_file_open(creating_tab);
            return;
        }
        #[cfg(test)]
        if self.hold_loads {
            self.views[slot].hold_load(path, restore);
            self.views[slot].set_pending_identity(pending_identity);
            self.views[slot].set_fresh_open_candidate(retained);
            self.error = None;
            self.record_implicit_file_open(creating_tab);
            return;
        }
        self.explorer.progress.pause();
        self.views[slot].start_primary_load(ctx, path, restore);
        self.views[slot].set_pending_identity(pending_identity);
        self.views[slot].set_fresh_open_candidate(retained);
        if let Some(old) = previous_load { self.promote_shared_waiter(ctx, &old); }
        self.error = None;
        self.record_implicit_file_open(creating_tab);
    }

    /// A first file after closing every view starts with the default panel arrangement.
    /// Undo restoring an old layout already supplied its own views and never resets it here.
    fn ensure_open_view(&mut self, slot: usize) {
        if self.layout_tabs.active_id().is_none() { self.layout_tabs.add(None); }
        if self.open_views().is_empty() {
            dock::set_editor_layout(&mut self.dock, &dock::EditorLayout::Leaf { slots: vec![slot as u8], active: slot as u8 });
            self.activate(slot);
        }
    }

    /// Keep where a view is looking (files opened from the command line are not remembered).
    fn remember(&mut self, slot: usize) {
        self.cache_remote(slot);
        if !self.no_persist && self.views[slot].remote.is_none() {
            if let Some(spot) = self.views[slot].spot() {
                views::remember(&mut self.settings.file_memory, spot);
            }
        }
    }

    /// A 3D view dragged onto the layout tab row: a new tab with just that view (same loaded file,
    /// frame and camera), and the view leaves its first tab. A tab's only view already is a
    /// one-view tab and stays. Two undo steps: the first puts the view back, the second removes
    /// the new tab.
    fn move_view_to_new_tab(&mut self, _ctx: &egui::Context, slot: usize) {
        let open = self.open_views();
        if self.dirty_prompt.is_some() || !open.contains(&slot) || open.len() < 2 { return; }
        let Some(source) = self.layout_tabs.active_id() else { return };
        if self.views[slot].target().is_none() { return; }
        let original = dock::editor_layout(&self.dock);
        let active = self.active;
        let mut split = self.dock.clone();
        dock::remove_view(&mut split, slot as u8);
        let remaining = dock::editor_layout(&split);
        let remaining_active = if active == slot { open.into_iter().find(|&other| other != slot).unwrap() } else { active };
        let destination = self.new_layout_tab();
        let transfer = layout_controller::ViewTransfer { source, destination, slot, original, remaining, active, remaining_active };
        if self.transfer_layout_view(&transfer, true) && !self.no_persist {
            self.push_history(vec![undo::Part::ViewTransfer(Box::new(transfer))]);
        }
    }

    /// Close a view (tab ✕): remember its spot, stop its load, free its file.
    fn close_view(&mut self, slot: usize) {
        if self.dirty_prompt.is_some() { return; }
        let open_before = self.open_views();
        if !open_before.contains(&slot) { return; }
        if !self.restoring_layout && open_before.len() == 1 {
            if let Some(id) = self.layout_tabs.active_id() { self.close_layout_tab(id); }
            return;
        }
        let shared_elsewhere = self.views[slot].target().is_some_and(|path| self.file_has_other_view(slot, path));
        if !self.restoring_layout && self.guard_view_removal(slot, marker_edit::PendingTransition::CloseView { slot }) { return; }
        if !self.restoring_layout && shared_elsewhere {
            if self.comments_unsaved(slot) && self.views[slot].remote.is_none() {
                self.notice = Some("Comment 저장을 마친 뒤 다시 닫아 주세요.".into());
                return;
            }
            let needs_handoff = self.views[slot].owns_shared_file_work() || self.marker_ui[slot].has_pending_work();
            if !self.handoff_shared_owner(slot, false) && needs_handoff {
                self.notice = Some("읽기나 편집을 마친 뒤 다시 닫아 주세요.".into());
                return;
            }
        }
        if !self.restoring_layout && self.views[slot].owns_shared_file_work()
            && self.has_other_overlay_for_primary(slot, false) && !self.handoff_primary_to_overlay(slot, false) {
            self.notice = Some("겹쳐 본 파일의 읽기나 저장을 마친 뒤 다시 닫아 주세요.".into());
            return;
        }
        if !self.restoring_layout && self.views[slot].overlay_owners().any(View::owns_shared_file_work)
            && self.has_other_reference_for_overlay(slot, false) && !self.handoff_overlay_file_work(slot) {
            self.notice = Some("겹쳐 본 파일의 읽기를 마친 뒤 다시 닫아 주세요.".into());
            return;
        }
        let previous_layout = dock::editor_layout(&self.dock);
        let previous_load = self.views[slot].loading.as_ref().map(|(path, _)| path.clone());
        self.cancel_pending_marker_job(slot);
        self.remember_layout_spot(slot);
        self.remember(slot);
        let previous_remote = self.views[slot].remote_loading.as_ref().map(|(_, _, path)| path.clone());
        self.prepare_close_remote_view(slot);
        if let Some(path) = previous_remote { self.pending_shared_promotions.push(path); }
        let mut view = std::mem::take(&mut self.views[slot]);
        views::drop_later(view.anatomy.take());
        Self::park_overlay_readers(&mut view, &mut self.pending_shared_promotions);
        if let Some(path) = &previous_load {
            let restore = view.restore.clone();
            view.wait_for_shared(path.clone(), restore);
        }
        let marker_ui = std::mem::take(&mut self.marker_ui[slot]);
        if !self.restoring_layout {
            if let Some(id) = self.layout_tabs.active_id() {
                let closed = ClosedLayoutView { view, marker_ui, slot, layout: previous_layout };
                let evicted = self.layout_tabs.record_closed_view(id, slot, closed);
                drop_later(evicted);
            } else {
                drop_later(Some((view, marker_ui)));
            }
        } else {
            drop_later(Some((view, marker_ui)));
        }
        if let Some(path) = previous_load { self.pending_shared_promotions.push(path); }
        dock::remove_view(&mut self.dock, slot as u8);
        let open = self.open_views();
        if open.is_empty() {
            // Keep a valid empty slot for panel code; it is not an open 3D view.
            self.active = 0;
            self.focused_tab = self.dock.find_active_focused().map(|(_, pane)| *pane);
            self.explorer.reveal = None;
        } else if self.active == slot || !open.contains(&self.active) {
            let next = open[0];
            self.active = usize::MAX;
            self.activate(next);
        }
    }

    /// Markers, comment files or force plates arrived in any view; comment writes finished.
    fn poll_loads(&mut self, ctx: &egui::Context) {
        self.refresh_graph_start();
        for slot in self.open_views() {
            let _span=crate::platform::bench_timing::span_view("view.load",Some(slot));
            if let Some((path, result)) = self.views[slot].poll_local_open(ctx, self.settings.speed, &mut self.next_file_id) {
                self.finish_load(ctx, slot, path, result);
            }
            self.views[slot].poll_comments();
            self.views[slot].poll_analog();
            if !self.marker_saving(slot) { self.views[slot].request_emg(ctx); }
        }
        self.poll_comment_ids(ctx);
        self.poll_overlays(ctx);
        self.poll_remote_writes(ctx);
        self.poll_comment_writes(ctx);
        self.poll_takm(ctx);
        self.poll_c3d(ctx);
        self.advance_takm_batch(ctx);
        self.poll_remote_convert(ctx);
        // Keep the same SSH stage through every sizing pass of one painted frame.
        if ctx.output(|output| output.num_completed_passes == 0) {
            self.poll_ssh(ctx);
        }
        self.poll_progress_write(ctx);
        self.advance_progress_batch(ctx);
        self.poll_file_job(ctx);
        self.poll_folder_find();
        self.poll_explorer_saves(ctx);
        self.poll_remote_emg(ctx);
    }

    fn finish_load(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, result: Result<(), String>) {
        match result {
            Ok(()) => {}
            Err(e) => {
                // The view keeps what it showed, with that file's comments.
                self.views[slot].set_fresh_open_candidate(None);
                self.views[slot].comments_rx = None;
                self.error = Some(format!("{}\n\n{}", path.display(), e));
                if let Some(tab) = self.layout_tabs.active_id() { self.record_window_failure(tab, slot, &path, &e); }
                self.fail_shared_waiters(&path);
                // A new view whose file cannot be read closes again. (Not an action: the undo
                // history takes the layout as it is.)
                if self.views[slot].data.is_none() && self.open_views().len() > 1 {
                    self.close_view(slot);
                }
                self.history.quiet_layout = true;
                return;
            }
        };
        push_recent(&mut self.settings.recent, path.to_string_lossy().into_owned());
        if slot == self.active {
            self.explorer.reveal = Some(path.clone());
        }
        self.attach_shared_waiters(ctx, &path);
    }

    fn waiting_for_anatomy_picture(&self, ctx: &egui::Context) -> bool {
        if !self.settings.scene.anatomy { return false; }
        let v = self.view();
        let display = &self.settings.scene.anatomy_display;
        let lines = display.gap_lines && display.layers.iter().any(|&on| on);
        if !self.anatomy_driver.as_ref().is_some_and(|d| d.ready(v) && (!lines || d.gaps_ready(v))) { return true; }
        !crate::anatomy::cpu_capture(ctx) && (v.shown[0] || !v.has_overlays())
            && v.anatomy.as_ref().is_some_and(|a| a.frame.layer_visible.iter().any(|&on| on) && !a.status().exact)
    }

    /// `--screenshot`: go to frame, select marker, wait a few frames, capture, save, close.
    fn drive_auto_shot(&mut self, ctx: &egui::Context, now: f64) {
        let Some(auto) = self.auto.clone() else { return };
        if let Some(e) = &self.error {
            eprintln!("screenshot: load failed: {e}");
            self.finish_command(ctx, false);
            return;
        }
        let shot_image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let (Some(img), true) = (shot_image, auto.stage >= 7) {
            let regions = self.shot_regions.take().unwrap_or_default();
            let ppp = ctx.pixels_per_point();
            self.command_output = Some(crate::pictures::shot_output::spawn(ctx, move || {
                crate::pictures::shot_output::write(&auto, &img, ppp, regions)
            }));
            return;
        }
        // Pictures are taken with every view's file and force plates loaded, and every graph
        // complete (v0.27.0 speed fix: markers past a frame's work come in the next frames).
        let open = self.open_views();
        let settings_only = auto.comment_types && open.iter().all(|&k| self.views[k].target().is_none());
        let waiting = open.iter().any(|&k| self.views[k].busy()) || (self.view().data.is_none() && !settings_only) || self.graph_put_off;
        let processing_wait=auto.stage>0 && open.iter().any(|&k|{
            let v=&self.views[k]; v.analog_work_pending() || (v.emg_requested && v.data.as_ref().is_some_and(|d|d.emg_pending))
                || v.lanes.preparing() || v.graph.preparing() || v.filters.lock().unwrap().devices.values().any(|device|device.pending())
        });
        let anatomy_wait = auto.stage > 0 && self.waiting_for_anatomy_picture(ctx);
        if waiting || processing_wait || anatomy_wait || (auto.stage > 0 && self.body_waiting())
            || self.workspace.is_loading() || self.explorer.progress.has_work()
            || self.c3d_window.as_ref().is_some_and(|window| window.view.browser.is_waiting())
        {
            ctx.request_repaint();
            return;
        }
        let mut next = auto.clone();
        match auto.stage {
            0 => {
                let mut show_devices=false;
                for &k in &open { if let Some(data) = &self.views[k].data { crate::model::graph_cells::apply_names(data,&mut self.settings.channel_names); } show_devices |= crate::model::device_filter::apply_probe(&mut self.views[k],ctx,true);show_devices |= crate::model::graph_cells::apply_probe(&mut self.views[k]);}
                // `--graph-cells` shows the devices itself.
                show_devices &= crate::model::graph_cells::GRAPH_PROBE.get().is_none();
                if show_devices{
                    // Agent picture: a wide GRAPH, so each complete filter sentence and graph
                    // can be inspected in one image.
                    self.graph_for_devices();
                }
                if auto.c3d_export {
                    if let Some(path) = self.current_path().map(Path::to_path_buf) { self.open_c3d_export(ctx, vec![path]); }
                }
                self.open_c3d_sample(ctx);
                // `--frame` / `--select` / `--plate` / `--range` apply to every view (several
                // files compared side by side).
                for &k in &open {
                    let v = &mut self.views[k];
                    // `--pick-comment` (v0.17.1): as a click on its band block (= since v0.27.3 a
                    // double click on the `#` of its row: selected, first frame, its markers);
                    // `--frame` still wins.
                    if let Some(id) = auto.pick_comment {
                        v.goto_comment(id, now);
                    }
                    if let Some(f) = auto.frame {
                        v.pb.set_frame(f, now);
                    }
                    if let Some((a, b)) = auto.range {
                        v.set_range(a, b);
                    }
                    if let Some((a, b)) = auto.working_range {
                        v.pb.set_working_range(a, b, now);
                    }
                    if auto.reverse_playing {
                        v.pb.set_reverse(true, now);
                        v.pb.play(now);
                    }
                    // `--select A,B,C` (v0.27.0, agent pictures): several markers, the last one
                    // found the primary (as Ctrl+click one after another).
                    if let Some(shot::ShotSelection::Names(names)) = &auto.select {
                        window_command::select_markers(v, Some(names));
                    }
                    if let Some(preset) = auto.scene_view {
                        v.cam.preset = preset;
                    }
                    if self.settings.scene.anatomy {
                        if let Some(bounds)=v.data.as_ref().and_then(|data| capture::fit_bounds(data,v.pb.frame,capture::Fit::Frame,&[])) {
                            let aspect=v.scene_rect.width()/v.scene_rect.height().max(1.0);
                            v.cam.frame_box(bounds.0,bounds.1,aspect.max(0.1));
                            v.fit_pending=false;
                        }
                    }
                    v.cam.follow = auto.scene_follow;
                    v.link_labeling_to_scene(auto.labeling_link);
                    if let Some(want) = &auto.plate {
                        if let Some(p) = v.data.as_ref().and_then(|d| shot::find_plate(&d.plates, want)) {
                            v.plate = Some(p);
                        }
                    }
                    // `--hover NAME` (v0.29.0, agent pictures): the marker graph drawn as if the
                    // mouse were on that graphed marker's curve.
                    if let (Some(want), Some(d), Some(p)) = (&auto.hover, v.data.as_ref(), v.primary) {
                        let (graphed, _) = panels::graphed(d, &v.selected, p);
                        v.lanes.hover_at = graphed.iter().position(|&m| d.markers[m].name == *want);
                        v.graph.hover = d.markers.iter().position(|m| m.name == *want);
                        if v.lanes.hover_at.is_none() && v.graph.hover.is_none() {
                            eprintln!("--hover: '{want}' is not among the graphed markers");
                        }
                    }
                    // `--hide 1|2` (plan step 7): that file's markers hidden where a file is laid over.
                    if v.has_overlays() {
                        for &h in &auto.hide {
                            if h == 0 || v.overlays[h - 1].is_some() { v.shown[h] = false; }
                        }
                    }
                }
                if auto.comments {
                    self.show_pane(Pane::Comments);
                }
                if auto.edit_tools { self.show_pane(Pane::EditTools); }
                if auto.labeling_link {
                    self.settings.labeling_link = true;
                    self.show_pane(Pane::Labeling);
                }
                if let Some(order) = &auto.output.marker_order {
                    let names = order.names.clone();
                    use crate::pictures::shot_output::MarkerOrderPane;
                    let pane = order.pane;
                    self.refresh_marker_ui(self.active);
                    self.settings.marker_order.clear();
                    self.settings.marker_orders = crate::model::marker_order::preview(
                        &self.marker_ui[self.active].labeling.groups, &names,
                    );
                    if pane == MarkerOrderPane::Settings {
                        self.show_settings = true;
                    } else {
                        for pane in [Pane::Labeling, Pane::EditTools, Pane::Selected, Pane::Graph, Pane::Comments] {
                            dock::hide(&mut self.dock, pane);
                        }
                        self.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.67, vec![Pane::Labeling, Pane::EditTools]);
                        if pane == MarkerOrderPane::Off {
                            self.show_pane(Pane::Labeling);
                        } else {
                            self.start_labeling_reorder();
                        }
                    }
                }
                if auto.edit_pattern { self.select_pattern_for_capture(self.active); }
                if auto.edit_layout != 0 {
                    dock::hide(&mut self.dock, Pane::Selected);
                    if let Some(loc) = self.dock.find_tab(&Pane::EditTools) {
                        self.dock.remove_tab(loc);
                    }
                    if auto.edit_layout == 2 {
                        self.set_graph_float(false);
                        if let Some((node, _)) = self.dock.main_surface().find_tab(&Pane::Labeling) {
                            self.dock.main_surface_mut().split_below(node, 0.55, vec![Pane::EditTools]);
                        }
                    } else if auto.edit_layout == 3 {
                        self.settings.graph_float = false;
                        dock::hide(&mut self.dock, Pane::Graph);
                        if let Some((node, _)) = self.dock.main_surface().find_tab(&Pane::View(self.active as u8)) {
                            let [_, graph] = self.dock.main_surface_mut().split_below(node, 0.58, vec![Pane::Graph]);
                            self.dock.main_surface_mut().split_above(graph, 0.32, vec![Pane::EditTools]);
                        }
                    }
                }
                // `--edit-comment` (agent pictures): the edit of that cell shown in the active
                // view. A command run writes nothing, so it is only looked at.
                if let Some((id, field)) = auto.edit_comment {
                    let v = &self.views[self.active];
                    if let Some(c) = v.comments.list.get(id) {
                        self.comment_edit = Some(comment_list::Edit::new(self.active, v.file_id, c, v.comments.list.number(id), field, v.selection()));
                    }
                }
                // `--type-strip` (agent pictures, step 5): the strip of that comment shown as
                // right after it was made; only looked at.
                if let Some(id) = auto.type_strip {
                    let slot = self.active;
                    let file_id = self.views[slot].file_id;
                    if self.views[slot].comments.list.get(id).is_some() {
                        let number = self.views[slot].comments.list.number(id);
                        self.type_strip = Some(TypeStrip { slot, file_id, id, number, rect: egui::Rect::NOTHING, note: None, #[cfg(test)] buttons: Vec::new(), shot: true });
                    }
                }
                if auto.menu_capture {
                    self.start_menu_capture();
                }
                if auto.output.overlay_picks {
                    ctx.style_mut(|style| style.animation_time = 0.0);
                    self.pick_views_for_shot(&open);
                }
                self.apply_graph_probe(ctx);
                // Text drawn while several files load depends on timing and decides where later
                // glyphs sit in the font atlas, which moves edge pixels of text by 1/255. Now that
                // every file is in, the atlas is made again (plain fonts for one frame, then ours),
                // so the same command always gives the same picture.
                ctx.set_fonts(egui::FontDefinitions::default());
                next.stage = 1;
            }
            1 => {
                theme::install_fonts(ctx);
                if auto.select == Some(shot::ShotSelection::Visible) {
                    for &slot in &open {
                        key_focus::select_visible(&mut self.views[slot], &self.settings.scene);
                    }
                }
                next.stage = 2;
            }
            2..=5 => next.stage += 1,
            // Verification of the menu capture: wait until it has finished.
            6 if self.capture.is_some() => {}
            6 if self.drive_label_shot(ctx) => {}
            6 if self.wait_for_scene_menu_shot(ctx) => {}
            6 => {
                if crate::ui::explorer::menu::preview_missing(ctx) {
                    eprintln!("screenshot: 탐색기에서 지정한 행을 찾지 못했어요.");
                    self.finish_command(ctx, false);
                    return;
                }
                if auto.output.needs_regions() || auto.output.size.is_some() {
                    self.shot_regions = Some(crate::pictures::shot_output::Regions::begin(ctx.pixels_per_point()));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                next.stage = 7;
            }
            _ => {}
        }
        self.auto = Some(next);
        ctx.request_repaint();
    }

    /// Menu "화면 캡처 저장": current frame from the current angle + top, side, front.
    fn start_menu_capture(&mut self) {
        if self.view().remote.is_some() {
            self.notice = Some("원격 파일의 캡처 저장은 아직 지원하지 않아요.".into());
            return;
        }
        let Some(d) = &self.view().data else { return };
        if self.capture.is_some() {
            return;
        }
        self.log_action("capture_request", "Save Captures", || serde_json::Value::Null);
        self.capture = Some(CaptureRun::new(CapturePlan {
            tak: d.take.path.clone(),
            out: None,
            frames: FrameSpec::List(vec![self.view().pb.frame]),
            views: vec![ViewPreset::Current, ViewPreset::Top, ViewPreset::Side, ViewPreset::Front],
            select: vec![],
            fit: Fit::Frame,
            names: self.settings.scene.names,
            trail: None,
            full_ui: false,
            sheet: true,
            size: [0.0, 0.0],
            exit_when_done: false,
        }));
    }

    fn finish_command(&mut self, ctx: &egui::Context, success: bool) {
        self.failed = !success;
        if let Some(result) = &self.native_command_result {
            result.set(Some(success));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn poll_command_output(&mut self, ctx: &egui::Context) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(worker) = &self.command_output else { return false };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => Err("그림 저장 작업이 멈췄어요.".into()),
        };
        if let Err(error) = &result {
            eprintln!("{error}");
        }
        self.command_output = None;
        self.finish_command(ctx, result.is_ok());
        true
    }

    fn fail_capture(&mut self, ctx: &egui::Context, run: &CaptureRun, msg: String) {
        if run.plan.exit_when_done {
            eprintln!("capture: {msg}");
            self.finish_command(ctx, false);
        } else {
            self.error = Some(format!("캡처하지 못했어요.\n\n{msg}"));
        }
    }

    /// `--capture` / menu capture, one shot per (frame, view); see `capture.rs`.
    fn drive_capture(&mut self, ctx: &egui::Context, now: f64) {
        let Some(mut run) = self.capture.take() else { return };
        if let Some(pending) = run.pending_image.take() {
            use std::sync::mpsc::TryRecvError;
            let result = match pending.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    run.pending_image = Some(pending);
                    self.capture = Some(run);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err("캡처 그림 저장 작업이 멈췄어요.".into()),
            };
            run.image_result(result, pending.record);
        }
        if run.plan.exit_when_done {
            if let Some(e) = self.error.clone() {
                let reason = if run.plan.exit_when_done { format!("load failed: {e}") } else { format!("파일을 읽지 못했어요. {e}") };
                self.fail_capture(ctx, &run, reason);
                return;
            }
        }
        if self.view().data.is_none() || self.view().loading.is_some() {
            if run.plan.exit_when_done {
                self.capture = Some(run);
                ctx.request_repaint();
            }
            return;
        }
        if self.view().analog_rx.is_some() {
            // Wait for force plates / EMG so captures show them.
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        let shot_image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let (Some(img), 5) = (shot_image, run.stage) {
            self.store_capture_shot(ctx, &mut run, img);
            run.index += 1;
            run.stage = 0;
            if run.pending_image.is_some() {
                self.capture = Some(run);
                return;
            }
        }
        if !run.started {
            if let Err(msg) = self.start_capture(&mut run) {
                self.fail_capture(ctx, &run, msg);
                return;
            }
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        if self.body_waiting_for(self.active) || (run.stage > 0 && self.waiting_for_anatomy_picture(ctx)) {
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        if run.index >= run.shots.len() {
            self.finish_capture(ctx, run, now);
            return;
        }
        match run.stage {
            0 => {
                self.setup_capture_shot(&run, now);
                run.stage = 1;
            }
            1..=3 => run.stage += 1,
            4 => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                run.stage = 5;
            }
            _ => {}
        }
        self.capture = Some(run);
        ctx.request_repaint();
    }

    fn start_capture(&mut self, run: &mut CaptureRun) -> Result<(), String> {
        let slot = self.active;
        let d = self.views[slot].data.as_ref().ok_or("파일이 없어요")?;
        run.started = true;
        run.tak_before = capture::stat_key(&d.take.path);
        let tak = capture::absolute(&d.take.path);
        let out = match &run.plan.out {
            Some(o) => {
                // A folder the caller chose is used as given (may already exist).
                let out = capture::absolute(&workspace::resolve_path(&o.to_string_lossy()));
                capture::check_out_dir(&out, &tak)?;
                std::fs::create_dir_all(&out).map_err(|e| format!("폴더를 만들 수 없어요: {} ({e})", out.display()))?;
                out
            }
            None => {
                // Default folder: always a new one, even when another viewer captures the
                // same file in the same second.
                let base = capture::default_out_dir(&tak, &capture::local_stamp())?;
                capture::check_out_dir(&base, &tak)?;
                capture::new_dir(&base)?
            }
        };
        run.out_dir = Some(out);
        if run.plan.exit_when_done {
            let mut found = BTreeSet::new();
            let mut last = None;
            for name in &run.plan.select {
                match d.markers.iter().position(|m| &m.name == name) {
                    Some(i) => {
                        found.insert(i);
                        last = Some(i);
                    }
                    None => run.notes.push(format!("No marker named {name}")),
                }
            }
            let v = &mut self.views[slot];
            v.selected = found;
            v.primary = last;
            let s = &mut self.settings;
            s.scene.names = run.plan.names;
            if let Some(n) = run.plan.trail {
                s.scene.history = true;
                s.scene.trail_frames = n;
                s.scene.trail_all = true;
            }
            if run.plan.full_ui {
                // GRAPH waiting behind Explorer does not take its place in the picture.
                if !dock::graph_in_front(&self.dock) { dock::hide(&mut self.dock, Pane::Graph); }
                dock::hide(&mut self.dock, Pane::Explorer);
            } else {
                self.dock = dock::scene_only(slot as u8);
            }
        }
        // The 3D view must be on screen to be captured.
        dock::focus_view(&mut self.dock, slot as u8);
        let v = &self.views[slot];
        let Some(d) = &v.data else { return Err("파일이 없어요".into()) };
        run.selected = v.selected.iter().copied().collect();
        run.restore_cam = Some(v.cam);
        run.restore_frame = Some(v.pb.frame);
        let (first, last) = (d.start_frame, d.end_frame);
        run.plan_shots(first, last);
        if run.shots.is_empty() {
            return Err("찍을 프레임이 없어요(--frames 범위 확인)".into());
        }
        Ok(())
    }

    fn setup_capture_shot(&mut self, run: &CaptureRun, now: f64) {
        let (frame, view) = run.shots[run.index];
        let v = &mut self.views[self.active];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
        let Some(d) = &v.data else { return };
        let aspect = v.scene_rect.width() / v.scene_rect.height().max(1.0);
        let bounds = capture::fit_bounds(d, frame, run.plan.fit, &run.selected);
        let cam = &mut v.cam;
        cam.preset = crate::model::camera::Preset::Perspective;
        match view.angles(capture::walk_along_x(d)) {
            Some((yaw, pitch, fov)) => {
                cam.yaw = yaw;
                cam.pitch = pitch;
                cam.fov_y = fov;
                if let Some((lo, hi)) = bounds {
                    cam.fit_box(lo, hi, aspect);
                }
            }
            None if view == ViewPreset::Persp => {
                cam.fov_y = Camera::default().fov_y;
                if let Some((lo, hi)) = bounds {
                    cam.frame_box(lo, hi, aspect);
                }
            }
            None => {
                if let Some(c) = run.restore_cam {
                    *cam = c;
                    if !run.plan.exit_when_done && cam.follow {
                        cam.pivot = v.follow_target.unwrap_or(cam.pivot);
                    }
                }
            }
        }
    }

    fn store_capture_shot(&mut self, ctx: &egui::Context, run: &mut CaptureRun, img: std::sync::Arc<egui::ColorImage>) {
        let [w, h] = img.size;
        let crop = (!run.plan.full_ui).then(|| {
            // Keep the 3D view only.
            let ppp = ctx.pixels_per_point();
            let r = self.view().scene_rect;
            let px = |v: f32| (v * ppp).round().max(0.0) as usize;
            [px(r.min.x), px(r.min.y), px(r.width()), px(r.height())]
        });
        let (Some((frame, view)), Some(out)) = (run.shots.get(run.index).copied(), run.out_dir.clone()) else { return };
        let name = run.file_name(frame, view);
        let v = self.view();
        let record = v.data.as_ref().map(|d| capture::shot_record(d, frame, view, &name, &v.cam, &run.selected));
        let command = run.plan.exit_when_done;
        let save = move || {
            let mut image = capture::Image { w, h, rgba: img.pixels.iter().flat_map(|p| p.to_array()).collect() };
            if let Some([x, y, w, h]) = crop {
                image = image.crop(x, y, w, h);
            }
            capture::save_image(&out.join(name), &image, command)?;
            Ok(image.shrink(capture::SHEET_CELL_W))
        };
        if command {
            run.pending_image = Some(capture::PendingImage { record, result: crate::pictures::shot_output::spawn(ctx, save) });
        } else {
            run.image_result(save(), record);
        }
    }

    fn finish_capture(&mut self, ctx: &egui::Context, mut run: CaptureRun, now: f64) {
        // Frames and camera come back to where they were: no action.
        self.history.quiet_all = true;
        let data = self.view().data.clone();
        if run.plan.exit_when_done {
            self.command_output = Some(crate::pictures::shot_output::spawn(ctx, move || {
                let d = data.ok_or("캡처한 파일을 찾지 못했어요.")?;
                for line in run.finish(&d, workspace::to_wsl_path(&capture::absolute(&d.take.path))) {
                    println!("{line}");
                }
                if run.output_failed || run.records.len() != run.shots.len() {
                    return Err("캡처 파일을 모두 저장하지 못했어요.".into());
                }
                Ok(())
            }));
            return;
        }
        let lines = match data {
            Some(d) => run.finish(&d, workspace::to_wsl_path(&capture::absolute(&d.take.path))),
            None => vec![],
        };
        self.log_action("capture", "Finished saving captures", || serde_json::json!({
            "folder": run.out_dir.as_deref().map(action_log::path_text), "saved": !run.output_failed, "pictures": run.records.len(),
        }));
        let v = self.view_mut();
        if let Some(c) = run.restore_cam {
            v.cam = c;
        }
        if let Some(f) = run.restore_frame {
            v.pb.set_frame(f, now);
        }
        self.capture_done = Some((run.out_dir.clone(), lines));
    }

    /// Whether view `slot` can take a new comment now: Ok(hover text of the `Comment` button)
    /// or Err(why not, plain Korean).
    fn comment_ready(&self, slot: usize) -> Result<String, String> {
        let path = self.comment_writable(slot)?;
        if self.views[slot].remote.is_none() && self.views[slot].comments.id_pool.as_ref().is_none_or(|ids| ids.is_empty()) {
            return Err(self.views[slot].comments.id_error.clone().unwrap_or_else(|| "Comment 번호를 준비 중이에요. 잠시 뒤 다시 눌러 주세요.".into()));
        }
        if let Some(e) = &self.comment_edit {
            if e.field == Field::Type {
                return Err(format!("Comment {}의 유형 목록이 열려 있어요. 고르거나 Esc로 닫은 뒤에 새로 만들 수 있어요.", e.number));
            }
            return Err(format!("Comment {}을 고치는 중이에요. Enter = 저장, Esc = 취소 뒤에 새로 만들 수 있어요.", e.number));
        }
        let v = &self.views[slot];
        let frames = match v.range {
            Some((a, b)) if a != b => format!("Frames {a}–{b}"),
            Some((a, _)) => format!("Frame {a}"),
            None => format!("Frame {}", v.pb.frame),
        };
        let markers = match v.selected.len() {
            0 => "no markers".to_owned(),
            1 => "1 marker".to_owned(),
            n => format!("{n} markers"),
        };
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let save_note=if v.remote.as_ref().is_some_and(|r|r.path.to_ascii_lowercase().ends_with(".tak")) {"Ctrl+S saves to the server."} else {"Saves in this file."};
        Ok(format!(
            "Tap M: {frames} + {markers}.\nHold M during play to mark those frames.\nCtrl+click in 3D or Labeling to pick more markers.\n{name} · {save_note} Ctrl+Z to undo."
        ))
    }

    /// Whether view `slot`'s comments can be written now (new ones, notes, deletes): Ok(the
    /// comment file) or Err(why not, plain Korean; the `Comment` button and the COMMENTS pane
    /// show it).
    fn comment_writable(&self, slot: usize) -> Result<&Path, String> {
        let v = &self.views[slot];
        if self.marker_saving(slot) || self.exit_waiting_comments { return Err("저장이 끝날 때까지 기다려 주세요.".into()); }
        if v.data.is_none() {
            return Err("파일을 열면 Comment를 남길 수 있어요.".into());
        }
        if v.remote.is_some() {
            if v.is_ssh_preview() { return Err("전체 마커를 읽은 뒤 Comment를 고칠 수 있어요.".into()); }
            if self.no_persist && !self.remote_write_probe { return Err("명령 실행은 서버에 쓰지 않아요.".into()); }
            if v.remote.as_ref().and_then(|location|self.ssh.documents.get(location)).is_some_and(|document|document.next_comment_id==0) {
                return Err("서버의 Comment 번호를 준비하는 중이에요. 잠시 뒤 다시 눌러 주세요.".into());
            }
            return v.comments.target.as_ref().ok_or("Comment를 읽는 중이에요.")?.as_ref().map(|p| p.as_path()).map_err(Clone::clone);
        }
        // A TAK takes no Comments (`.takm` step ③), also in a command run.
        if self.shows_tak(slot) {
            return Err(views::TAK_NO_COMMENTS.into());
        }
        if self.no_persist {
            return Err("명령 실행(--screenshot · --capture · --headless · --bench)은 Comment 파일을 쓰지 않아요.".into());
        }
        match &v.comments.target {
            None => Err("Comment 파일을 읽는 중이에요. 잠깐 뒤에 다시 누르세요.".into()),
            Some(Err(why)) => Err(why.clone()),
            Some(Ok(p)) => Ok(p),
        }
    }

    /// Names of view `slot`'s selected markers, in Labels order.
    fn selected_names(&self, slot: usize) -> Vec<String> {
        self.views[slot].selected_names()
    }

    /// Where changes of view `slot`'s comments are written: (comment file, `file_a` label).
    /// None when nothing may be written (command run, no file, its comment file still being read
    /// or refused).
    fn comment_target(&self, slot: usize) -> Option<(PathBuf, String)> {
        if (self.no_persist && !(self.remote_write_probe && self.views[slot].remote.is_some())) || self.marker_saving(slot) || self.exit_waiting_comments {
            return None;
        }
        let v = &self.views[slot];
        if v.is_ssh_preview() { return None; }
        match (&v.data, &v.comments.target) {
            (Some(d), Some(Ok(p))) => {
                let remote_label=v.remote.as_ref().and_then(|location|self.ssh.documents.get(location)
                    .map(|document|remote_ui::remote_comment_label(location,document.fixed_len,d.take.file_size)));
                Some((p.clone(),remote_label.or_else(||v.comments.label.clone()).unwrap_or_else(||comments::file_label(&d.take.path,d.take.file_size))))
            },
            _ => None,
        }
    }

    /// View `slot` shows a file that is not a `.takm` (a TAK: no Comments).
    fn shows_tak(&self, slot: usize) -> bool {
        self.views[slot].remote.is_none() && self.views[slot].path().is_some_and(|p| !tak_core::takm::is_takm_path(p))
    }

    /// `M`, the `Comment` button or `T` on a TAK: why nothing happens, in the status bar.
    fn say_no_comments(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views[slot].remote.is_some() {
            let reason=self.comment_writable(slot).err().unwrap_or_else(||"진행 중인 작업을 마친 뒤 다시 눌러 주세요.".into());
            self.ssh_note = Some((reason, ctx.input(|i| i.time)));
            return;
        }
        if self.shows_tak(slot) {
            self.takm_note = Some((views::TAK_NO_COMMENTS.to_owned(), ctx.input(|i| i.time)));
        }
    }

    /// Append one line about comment `c` (`add` = new or brought back, `delete`) for view
    /// `slot`: the list changes at once, the writer thread writes. False when nothing may be
    /// written there (then nothing changes).
    fn write_change(&mut self, ctx: &egui::Context, slot: usize, kind: EventKind, c: &Comment) -> bool {
        if self.dirty_prompt.is_some() { return false; }
        self.views[slot].sync_shared();
        if kind != EventKind::Add && self.views[slot].comments.list.id_is_ambiguous(c.id) {
            self.notice = Some("Comment 번호가 겹쳐서 고칠 수 없어요.".into());
            return false;
        }
        let Some((path, file_a)) = self.comment_target(slot) else { return false };
        let mut event = Event::of(kind, c, capture::local_iso_time(), file_a);
        if kind != EventKind::Add {
            event.expected = self.views[slot].comments.list.get(c.id).cloned();
        }
        let v = &self.views[slot];
        Self::record_comment_files(v, &mut event);
        self.views[slot].comments.list.apply(&event);
        self.send_comment(ctx, slot, path, event);
        self.views[slot].publish_shared_file();
        true
    }

    fn record_comment_files(v: &View, event: &mut Event) {
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        event.shown_a = flag(!v.has_overlays() || v.shown[0]);
        if let Some(o) = &v.overlays[0] {
            event.shown_b = flag(v.shown[1]);
            event.file_b = comments::file_label(&o.path, o.data.take.file_size);
        }
        if let Some(o) = &v.overlays[1] {
            event.shown_c = flag(v.shown[2]);
            event.file_c = comments::file_label(&o.path, o.data.take.file_size);
        }
    }

    /// A short press of `M` / `Comment` button / ⋯ item: a comment of view `slot`'s selected
    /// markers and its range (no range = the current frame). Nothing happens when
    /// `comment_ready` says no.
    fn make_comment(&mut self, ctx: &egui::Context, slot: usize) {
        self.make_typed_comment(ctx, slot, "", None);
    }

    fn make_typed_comment(&mut self, ctx: &egui::Context, slot: usize, name: &str, meaning: Option<String>) {
        if self.comment_ready(slot).is_err() {
            self.retry_comment_ids(ctx, slot);
            self.say_no_comments(ctx, slot);
            return;
        }
        let v = &self.views[slot];
        let (start, end) = v.range.unwrap_or((v.pb.frame, v.pb.frame));
        let markers = self.selected_names(slot);
        self.add_typed_comment(ctx, slot, markers, (start, end), name.to_owned(), meaning);
    }

    /// A new comment in view `slot`: shown at once, appended by the writer thread, kept for
    /// Ctrl+Z (the redo part goes). The range is cleared, the selection stays; the cleared range
    /// is part of the same undo action (v0.15.1).
    fn add_comment(&mut self, ctx: &egui::Context, slot: usize, markers: Vec<String>, start: i64, end: i64) {
        self.add_typed_comment(ctx, slot, markers, (start, end), String::new(), None);
    }

    fn add_typed_comment(
        &mut self, ctx: &egui::Context, slot: usize, markers: Vec<String>, (start, end): (i64, i64),
        comment_type: String, type_meaning: Option<String>,
    ) {
        self.views[slot].sync_shared();
        let next = if let Some(location)=&self.views[slot].remote { Some(self.views[slot].comments.list.next_id().max(self.ssh.documents.get(location).map_or(1,|doc|doc.next_comment_id))) }
            else { self.views[slot].comments.id_pool.as_mut().and_then(Iterator::next) };
        let Some(id) = next else {
            self.notice = Some("Comment 번호를 준비 중이에요. 잠시 뒤 다시 눌러 주세요.".into());
            return;
        };
        let c = Comment { id, markers, start, end, comment_type, type_meaning, text: String::new() };
        // What changed before it (e.g. frames moved while `M` was held) comes first.
        self.observe(true);
        if !self.write_change(ctx, slot, EventKind::Add, &c) {
            return;
        }
        let cleared = self.views[slot].range.take();
        // The new comment is the selected one (v0.17.1), in the same action.
        self.views[slot].picked = Some(c.id);
        self.views[slot].comment_selection.single(c.id);
        self.comment_scroll = Some((self.views[slot].file_id, c.id));
        // The type strip for it (step 5; only here, where it was written).
        let file_id = self.views[slot].file_id;
        self.type_strip = Some(TypeStrip { slot, file_id, id: c.id, number: self.views[slot].comments.list.number(c.id), rect: egui::Rect::NOTHING, note: None, #[cfg(test)] buttons: Vec::new(), shot: false });
        self.push_comment(slot, Change::Added(c), cleared);
    }

    /// View `slot`'s comment `id` gets type `t`: one `edit` line and one undo
    /// action (consecutive type changes of one comment are one action, `app/history/undo.rs`); the same
    /// type = nothing. A short note in the status bar says what it is now.
    fn set_comment_type(&mut self, ctx: &egui::Context, slot: usize, id: u64, t: &str) -> bool {
        let Some(c) = self.views[slot].comments.list.get(id).cloned() else { return false };
        if c.comment_type == t || !self.comment_types.ready() { return false; }
        let type_meaning = self.comment_types.types.meaning(t).map(str::to_owned);
        if !t.is_empty() && type_meaning.is_none() { return false; }
        self.observe(true);
        if !self.edit_comment(ctx, slot, Comment { comment_type: t.to_owned(), type_meaning, ..c }) {
            return false;
        }
        let shown = if t.is_empty() { "no type" } else { t };
        self.history.note = Some((format!("Comment {} · {shown}", self.views[slot].comments.list.number(id)), ctx.input(|i| i.time)));
        true
    }

    /// `T`: the selected Comment of the active view goes to its next type. Nothing with no Comment
    /// selected, during a cell edit or with the type list open, while `M` is held, or where
    /// comments cannot be written (the key
    /// is used up either way; while a text field has the keys it never gets here). The strip
    /// stays open when it is this comment's.
    fn cycle_type(&mut self, ctx: &egui::Context) {
        let slot = self.active;
        let v = &self.views[slot];
        let target = v.picked.filter(|_| self.hold.is_none() && self.comment_edit.is_none() && self.comment_writable(slot).is_ok());
        let Some((id, now)) = target.and_then(|id| Some((id, v.comments.list.get(id)?.comment_type.clone()))) else {
            self.type_strip = None;
            self.say_no_comments(ctx, slot);
            return;
        };
        let file_id = v.file_id;
        let next = self.comment_types.types.next(&now).to_owned();
        self.set_comment_type(ctx, slot, id, &next);
        if !self.type_strip.as_ref().is_some_and(|s| (s.slot, s.file_id, s.id) == (slot, file_id, id)) {
            self.type_strip = None;
        }
    }

    /// Start of every frame (before any key or click is used): the type strip closes when its
    /// comment, file or the right to write is gone, a capture runs, or on the next action
    /// elsewhere: a key press (not a plain `T`, which `cycle_type` handles), a mouse button
    /// pressed outside it, the wheel. Nothing is used up: that key or click still does what it
    /// always did.
    fn type_strip_input(&mut self, ctx: &egui::Context) {
        if let Some(s) = &mut self.type_strip {
            let v = &self.views[s.slot];
            if v.file_id == s.file_id && v.comments.list.get(s.id).is_some() { s.number = v.comments.list.number(s.id); }
        }
        let Some(s) = &self.type_strip else { return };
        let v = &self.views[s.slot];
        let gone = v.file_id != s.file_id || v.data.is_none() || v.comments.list.get(s.id).is_none() || self.capture.is_some();
        let unwritable = !s.shot && self.comment_target(s.slot).is_none();
        let typing = self.typing(ctx);
        let rect = s.rect;
        let elsewhere = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => !(*key == Key::T && modifiers.is_none() && !typing),
                egui::Event::PointerButton { pos, pressed: true, .. } => !rect.contains(*pos),
                egui::Event::MouseWheel { .. } => true,
                _ => false,
            })
        });
        if gone {
            self.drop_strip_note();
        } else if unwritable && !self.strip_writing() {
            self.type_strip = None;
        } else if !self.strip_note_input(ctx) && elsewhere {
            self.type_strip = None;
        }
    }

    /// View `slot`'s comment becomes `after` (an edit of the COMMENTS pane): an `edit` line and
    /// one undo action, with the selection change it brings (`push_comment`). Call
    /// `observe(true)` first. False (nothing written) when it is the same, gone, or nothing may
    /// be written.
    fn edit_comment(&mut self, ctx: &egui::Context, slot: usize, after: Comment) -> bool {
        let Some(before) = self.views[slot].comments.list.get(after.id).cloned() else { return false };
        if after == before || !self.write_change(ctx, slot, EventKind::Edit, &after) {
            return false;
        }
        self.push_comment(slot, Change::Edited { before, after }, None);
        true
    }

    /// The view and file of a marker edit going on (its selection is the draft: the undo
    /// history does not compare it meanwhile).
    pub(super) fn marker_edit(&self) -> Option<(usize, usize)> {
        self.comment_edit.as_ref().filter(|e| e.field == Field::Markers).map(|e| (e.slot, e.file_id))
    }

    /// A double click on a cell of the active view's comment `id` (v0.17.1): edit it. Only
    /// where comments can be written; another edit going on is cancelled first.
    fn start_comment_edit(&mut self, id: u64, field: Field) {
        self.cancel_comment_edit();
        let slot = self.active;
        if self.comment_writable(slot).is_err() {
            return;
        }
        let v = &self.views[slot];
        let Some(c) = v.comments.list.get(id) else { return };
        // What changed so far is recorded first (the first click of the double click).
        let e = comment_list::Edit::new(slot, v.file_id, c, v.comments.list.number(id), field, v.selection());
        self.observe(true);
        self.views[slot].comment_selection.single(id);
        self.views[slot].picked = Some(id);
        self.views[slot].comment_marker_draft = field == Field::Markers;
        self.comment_edit = Some(e);
    }

    /// Esc (or the edit cannot go on: another row clicked, its list not drawn, a delete): the
    /// edit ends with nothing written. A marker edit puts the selection from its start back, so
    /// nothing of it is left in the undo history.
    fn cancel_comment_edit(&mut self) {
        let Some(e) = self.comment_edit.take() else { return };
        let v = &mut self.views[e.slot];
        v.comment_marker_draft = false;
        if e.field == Field::Markers && v.file_id == e.file_id && v.data.is_some() {
            v.set_selection(e.before);
        }
        // A Frames edit whose boxes were dragged: the frame goes back to where it was before the
        // first drag (v0.17.3), so nothing of it is left to undo.
        if let (Some(f), true) = (e.frame_before, v.file_id == e.file_id && v.data.is_some()) {
            v.pb.playing = false;
            v.pb.set_frame(f, 0.0);
        }
    }

    /// The view and file of a Frames edit whose boxes have moved the view's frame (v0.17.3):
    /// that frame is the edit's draft until Enter (one action with the comment) or Esc (put
    /// back), so the undo history does not compare it meanwhile.
    pub(super) fn frame_edit(&self) -> Option<(usize, usize)> {
        self.comment_edit.as_ref().filter(|e| e.field == Field::Frames && e.frame_before.is_some()).map(|e| (e.slot, e.file_id))
    }

    /// The comment of a Frames edit in view `slot` and the frames in its boxes now, for the band
    /// (v0.17.3: its block follows the typing and the dragging; saved as `typed_frames`).
    fn frames_draft(&self, slot: usize) -> Option<(u64, i64, i64)> {
        let e = self.comment_edit.as_ref().filter(|e| e.slot == slot && e.field == Field::Frames)?;
        let v = &self.views[slot];
        let c = v.comments.list.get(e.id).filter(|_| v.file_id == e.file_id)?;
        let (start, end) = comment_list::typed_frames(&e.start, &e.end, c, v.pb.first, v.pb.last);
        Some((e.id, start, end))
    }

    /// A frame box of the Frames edit is dragged to `frame` (v0.17.3): the view goes there
    /// (paused), so the 3D shows that frame. The first drag of the edit records what changed
    /// before it and keeps the frame it started from (Esc goes back there).
    fn scrub_comment_frame(&mut self, frame: i64, now: f64) {
        let Some(e) = self.comment_edit.as_ref().filter(|e| e.field == Field::Frames) else { return };
        let slot = e.slot;
        if self.views[slot].file_id != e.file_id {
            return;
        }
        if e.frame_before.is_none() {
            self.observe(true);
            let before = self.views[slot].pb.frame;
            if let Some(e) = self.comment_edit.as_mut() {
                e.frame_before = Some(before);
            }
        }
        let v = &mut self.views[slot];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
    }

    /// Whether the draft holds something the Comment did not have when the edit began.
    fn comment_edit_touched(&self, e: &comment_list::Edit) -> bool {
        match e.field {
            Field::Text => e.text != e.base.text,
            Field::Frames => (&e.start, &e.end) != (&e.base.start.to_string(), &e.base.end.to_string()),
            Field::Markers => self.views[e.slot].file_id == e.file_id && self.views[e.slot].selection() != e.before,
            Field::Type => false,
        }
    }

    /// The cell being edited is left (another row or panel, file, tab, closing): stored like
    /// Enter. False when it could not be written: it stays open and a Notice says so.
    /// An open type list only closes.
    pub(super) fn leave_comment_edit(&mut self, ctx: &egui::Context) -> bool {
        match &self.comment_edit {
            None => return true,
            Some(e) if e.field == Field::Type => self.cancel_comment_edit(),
            Some(_) => self.save_comment_edit(ctx),
        }
        self.comment_edit.is_none()
    }

    /// The cell cannot stay open. Typed text that nothing took is shown, not dropped.
    fn drop_comment_edit(&mut self) {
        if let Some(e) = self.comment_edit.as_ref().filter(|e| e.field == Field::Text && self.comment_edit_touched(e)) {
            self.notice = Some(format!("Comment {}에 쓰던 글을 저장하지 못했어요. 필요하면 복사해 두세요.\n{}", e.number, e.text));
        }
        self.cancel_comment_edit();
    }

    fn keep_comment_edit(&mut self, e: comment_list::Edit, reason: String) {
        self.views[e.slot].comment_marker_draft = e.field == Field::Markers;
        self.notice = Some(reason);
        self.comment_edit = Some(comment_list::Edit { fresh: true, ..e });
    }

    /// A press that leaves the cell: outside the COMMENTS pane. Markers are picked in the other
    /// panels, so a Markers edit goes on there and ends only outside them (files, tabs, menus).
    fn press_leaves_comment_edit(&self, ctx: &egui::Context, e: &comment_list::Edit) -> bool {
        let presses: Vec<_> = ctx.input(|i| i.events.iter().filter_map(|event| match event {
            egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
            _ => None,
        }).collect());
        presses.into_iter().any(|pos| {
            let own = self.comment_area.is_some_and(|(rect, layer)| rect.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l == layer));
            let picking = e.field == Field::Markers && self.dock.iter_all_nodes().any(|(_, node)| match node {
                egui_dock::Node::Leaf { viewport, tabs, active, .. } => viewport.contains(pos)
                    && matches!(tabs.get(active.0), Some(Pane::View(_) | Pane::Graph | Pane::Labeling | Pane::Selected)),
                _ => false,
            });
            !own && !picking
        })
    }

    /// Enter: the cell being edited is saved (one `edit` line, one undo action). Markers = the
    /// selection now (Labels order, names this file does not have stay; empty = a comment
    /// without markers), Frames = the typed boxes (`typed_frames`), Comment = the note
    /// (`clean_text`). No change = nothing written and no action (a marker edit then puts the
    /// selection from its start back, like Esc).
    fn save_comment_edit(&mut self, ctx: &egui::Context) {
        let Some(e) = self.comment_edit.clone() else { return };
        // Frame moves etc. before Enter are their own actions; the draft selection (and the
        // frame a dragged frame box moved, v0.17.3) is not compared while the edit is still on:
        // `push_comment` takes it into the edit's action.
        self.observe(true);
        self.comment_edit = None;
        self.views[e.slot].comment_marker_draft = false;
        let v = &self.views[e.slot];
        let Some(c) = v.comments.list.get(e.id).cloned().filter(|_| v.file_id == e.file_id) else {
            self.comment_edit = Some(e);
            self.drop_comment_edit();
            return;
        };
        if c != e.base {
            let number = v.comments.list.number(e.id);
            if self.comment_edit_touched(&e) {
                let message = format!("Comment {} changed in another window. Yours is not saved yet. Enter saves yours. Esc drops it.", number);
                self.keep_comment_edit(comment_list::Edit { base: c, ..e }, message);
            } else {
                let message = format!("Comment {} changed in another window · reloaded", number);
                self.history.note = Some((message.clone(), ctx.input(|i| i.time)));
                self.notice = Some(message);
            }
            return;
        }
        // A type picked in the list (type-combo): the same path as the strip and `T` (one
        // `edit` line, one action that merges with type changes of this comment in a row, the
        // short note `Comment 2 · File bad`; the same type = nothing).
        if e.field == Field::Type {
            self.set_comment_type(ctx, e.slot, e.id, &e.choice);
            return;
        }
        let after = match e.field {
            Field::Markers => match v.markers_for(&c) {
                Some(markers) => Comment { markers, ..c.clone() },
                None => c.clone(),
            },
            Field::Frames => {
                let (start, end) = comment_list::typed_frames(&e.start, &e.end, &c, v.pb.first, v.pb.last);
                Comment { start, end, ..c.clone() }
            }
            Field::Text if e.text == c.text => c.clone(),
            Field::Text => Comment { text: comments::clean_text(&e.text), ..c.clone() },
            Field::Type => unreachable!("handled above"),
        };
        if self.views[e.slot].comments.list.get(e.id) == Some(&after) {
            if e.field == Field::Markers { self.views[e.slot].set_selection(e.before); }
        } else {
            let slot = e.slot;
            let refused = self.comment_writable(slot).err();
            let notice = self.notice.take();
            if !self.edit_comment(ctx, slot, after) {
                let reason = refused.or(self.notice.take()).unwrap_or_else(|| "지금은 저장할 수 없어요.".into());
                self.keep_comment_edit(e, format!("Comment를 저장하지 못했어요. 쓰던 내용은 칸에 그대로 있어요.\n{reason}"));
            } else if self.notice.is_none() {
                self.notice = notice;
            }
        }
    }

    /// Every frame, before the other keys: an edit whose comment or file went away is
    /// cancelled; Enter saves it, Esc cancels it (also while its box has the keyboard: egui
    /// lets go of a box on Esc before the app sees the key).
    fn comment_edit_keys(&mut self, ctx: &egui::Context) {
        let Some(e) = &self.comment_edit else { return };
        let v = &self.views[e.slot];
        if v.file_id != e.file_id || v.data.is_none() || v.comments.list.get(e.id).is_none() {
            self.drop_comment_edit();
            return;
        }
        let number = v.comments.list.number(e.id);
        if let Some(e) = &mut self.comment_edit { e.number = number; }
        let Some(e) = &self.comment_edit else { return };
        if e.field != Field::Type && self.press_leaves_comment_edit(ctx, e) {
            self.leave_comment_edit(ctx);
            return;
        }
        // The type list (type-combo): a mouse button pressed outside the list and its box, or
        // the wheel, closes it with nothing changed. Nothing is used up: that click or wheel
        // still does what it always does (like the type strip). A press on its own box is left
        // to the box (a click there closes it).
        if e.field == Field::Type {
            let (list, anchor) = (e.list, e.anchor);
            let elsewhere = ctx.input(|i| {
                i.events.iter().any(|ev| match ev {
                    egui::Event::PointerButton { pos, pressed: true, .. } => !list.contains(*pos) && !anchor.contains(*pos),
                    egui::Event::MouseWheel { .. } => true,
                    _ => false,
                })
            });
            if elsewhere {
                self.cancel_comment_edit();
                return;
            }
        }
        // Another text field with the keyboard (e.g. the Labels search) keeps its keys.
        let own = |f: egui::Id| (0..3).any(|w| f == comment_list::box_id(e.file_id, e.id, w));
        if ctx.memory(|m| m.focused()).is_some_and(|f| !own(f)) {
            return;
        }
        // The type list: ↑ ↓ move its highlight (then they do not step frames).
        if e.field == Field::Type {
            let (up, down) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown)));
            if let Some(e) = self.comment_edit.as_mut().filter(|_| up != down) {
                e.choice = comment_list::step_item(&self.comment_types.types, &e.choice, up).to_owned();
            }
        }
        let (enter, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        if enter {
            self.save_comment_edit(ctx);
        } else if esc {
            self.cancel_comment_edit();
        }
        if enter || esc {
            // Its boxes are gone: they let go of the keyboard.
            ctx.memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
        }
    }

    /// Only actual text editors own typing shortcuts; focused buttons/menus do not.
    fn typing(&self, ctx: &egui::Context) -> bool {
        self.layout_strip.is_renaming() || self.strip_writing() || key_focus::text_input_focused(ctx)
            || crate::ui::working_range::owns_escape(ctx, self.active, self.view().file_id)
    }

    /// Right click on a block: a delete line (with the comment's fields, for people reading the
    /// file) is appended, the block goes, Ctrl+Z can bring it back; a note in the status bar.
    fn delete_comment(&mut self, ctx: &egui::Context, slot: usize, id: u64) {
        self.delete_comments(ctx, slot, &[id], true);
    }

    /// `M` held (v0.15.0), run every frame before the other keys. Cancels first (the window lost
    /// focus, so its fake key-up saves nothing; a capture runs; the active view or its file
    /// changed; Esc, which is then used up), closes at the outgoing frame when playback wrapped,
    /// then takes the `M` key events in order: a real press (not an auto-repeat, no text field
    /// focused, a comment possible) starts, a release ends and saves (`end_hold`).
    fn handle_hold(&mut self, ctx: &egui::Context) {
        let lost = ctx.input(|i| !i.focused || i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))));
        if let Some(h) = &self.hold {
            let v = &self.views[h.slot];
            if lost || self.capture.is_some() || self.active != h.slot || v.file_id != h.file_id || v.data.is_none() {
                self.hold = None;
            }
        }
        self.close_hold_on_wrap(ctx);
        let typing = self.typing(ctx);
        if self.hold.is_some() && !typing && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.hold = None;
        }
        // (pressed, repeat) of each M event. Presses with Ctrl / Alt or into a text field stay
        // for others; releases are always taken (they matter only to a hold).
        let keys: Vec<(bool, bool)> = ctx.input_mut(|i| {
            let mut out = Vec::new();
            i.events.retain(|e| match e {
                egui::Event::Key { key: Key::M, pressed, repeat, modifiers, .. } => {
                    let plain = !(modifiers.ctrl || modifiers.command || modifiers.alt || modifiers.mac_cmd);
                    if *pressed && (typing || !plain) {
                        return true;
                    }
                    out.push((*pressed, *repeat));
                    false
                }
                _ => true,
            });
            out
        });
        for (pressed, repeat) in keys {
            match (pressed, repeat) {
                (true, false) if self.hold.is_none() && !lost && self.capture.is_none() => {
                    if !self.edit_key_refused(ctx, "Comment") { self.start_hold(ctx); }
                }
                (true, _) => {}
                (false, _) => self.end_hold(ctx, false),
            }
        }
    }

    /// `M` went down in the active view: remember the frame and the selected markers (none is
    /// fine since v0.15.2; nothing when `comment_ready` says no, e.g. a command run).
    fn start_hold(&mut self, ctx: &egui::Context) {
        let slot = self.active;
        if self.comment_ready(slot).is_err() {
            self.retry_comment_ids(ctx, slot);
            self.say_no_comments(ctx, slot);
            return;
        }
        let markers = self.selected_names(slot);
        let v = &self.views[slot];
        self.hold = Some(Hold { slot, file_id: v.file_id, start: v.pb.frame, markers, wraps: v.pb.wraps });
    }

    /// The hold ends: `M` went up (`wrapped` false) at the current frame, or playback wrapped
    /// (`wrapped` true) and the range closes at the outgoing endpoint. A short press (same frame up as
    /// down) is the v0.14.0 comment: the picked range, else that frame. Otherwise the held range
    /// (in order) with the markers selected at key down, and a picked range is dropped.
    fn end_hold(&mut self, ctx: &egui::Context, wrapped: bool) {
        let Some(h) = self.hold.take() else { return };
        let v = &self.views[h.slot];
        if v.file_id != h.file_id || v.data.is_none() {
            return;
        }
        let end = if wrapped { v.pb.outgoing_endpoint() } else { v.pb.frame };
        let (start, end) = if !wrapped && end == h.start { v.range.unwrap_or((end, end)) } else { panels::ordered_range(h.start, end, v.pb.first, v.pb.last) };
        self.add_comment(ctx, h.slot, h.markers, start, end);
    }

    /// Playback wrapped while `M` is held: close at the outgoing endpoint once.
    fn close_hold_on_wrap(&mut self, ctx: &egui::Context) {
        if self.hold.as_ref().is_some_and(|h| self.views[h.slot].pb.wraps != h.wraps) {
            self.end_hold(ctx, true);
        }
    }

    /// Hand an event to the writer thread (started on the first comment).
    fn send_comment(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, event: Event) {
        if self.views[slot].remote.is_some() { self.queue_remote_comments(ctx, slot, vec![event]); return; }
        self.ensure_comment_writer(ctx);
        let tag = self.views[slot].file_id;
        if let Some(reason) = self.comment_registration_error.clone() {
            if event.kind == EventKind::Edit { self.notice = Some(comment_write_failed(&reason)); }
            self.views[slot].comments.failed = Some(reason);
            self.comment_failed.push((tag, path, event));
        } else if self.comment_registration.is_some() {
            self.comment_waiting.push((tag, path, vec![event]));
            self.views[slot].comments.pending_since.get_or_insert_with(Instant::now);
            self.views[slot].comments.pending += 1;
            self.comment_outstanding += 1;
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if self.comment_writer.as_ref().is_some_and(|writer| writer.send(tag, path.clone(), event.clone())) {
            self.views[slot].comments.pending_since.get_or_insert_with(Instant::now);
            self.views[slot].comments.pending += 1;
            self.comment_outstanding += 1;
        } else {
            self.views[slot].comments.failed = Some("저장 작업이 멈췄어요.".into());
            self.comment_failed.push((tag, path, event));
        }
    }

    fn ensure_comment_writer(&mut self, ctx: &egui::Context) {
        if self.comment_writer.is_some() || self.comment_registration_error.is_some() { return; }
        let wake = ctx.clone();
        let writer = comments::Writer::spawn(Box::new(move || wake.request_repaint()));
        match writer.barrier() {
            Ok(rx) => self.comment_registration = Some(rx),
            Err(error) => self.comment_registration_error = Some(error.to_string()),
        }
        self.comment_writer = Some(writer);
    }

    /// Reserve ids off the drawing thread; the on-disk reservation also covers other windows.
    fn poll_comment_ids(&mut self, ctx: &egui::Context) {
        if self.no_persist { return; }
        for slot in self.open_views() {
            if self.views[slot].remote.is_some() { continue; }
            let state = &mut self.views[slot].comments;
            if let Some(rx) = &state.id_rx {
                match rx.try_recv() {
                    Ok(Ok(ids)) => { state.id_pool = Some(ids); state.id_error = None; state.id_rx = None; }
                    Ok(Err(reason)) => { state.id_error = Some(reason); state.id_rx = None; }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        state.id_error = Some("Comment ID preparation stopped.".into()); state.id_rx = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                }
            }
            if state.id_rx.is_some() || state.id_error.is_some() || state.id_pool.as_ref().is_some_and(|ids| !ids.is_empty()) { continue; }
            let Some(Ok(path)) = state.target.clone() else { continue };
            if !tak_core::takm::is_takm_path(&path) { continue; }
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(comments::reserve_takm_ids(&path, 1024).map_err(|e| e.to_string()));
                wake.request_repaint();
            });
            state.id_rx = Some(rx);
        }
    }

    fn retry_comment_ids(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views.get(slot).is_some_and(|v| v.comments.id_error.is_some()) {
            self.views[slot].comments.id_error = None;
            self.poll_comment_ids(ctx);
        }
    }

    /// Writes the writer thread finished: "saved" or the failure, in the view still showing
    /// that file (its `file_id` is the tag).
    fn poll_comment_writes(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.comment_registration {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                result => {
                    self.comment_registration = None;
                    let status = result.unwrap_or_else(|_| Err("Comment 저장 준비가 중단됐어요.".into()));
                    if let Err(reason) = status { self.comment_registration_error = Some(reason); }
                    for (tag, path, events) in std::mem::take(&mut self.comment_waiting) {
                        let submitted = self.comment_registration_error.is_none() && self.comment_writer.as_ref().is_some_and(|w| w.send_batch(tag, path.clone(), events.clone()));
                        if !submitted {
                            self.comment_failed.extend(events.iter().cloned().map(|event| (tag, path.clone(), event)));
                            self.comment_outstanding = self.comment_outstanding.saturating_sub(events.len());
                            let hidden = self.layout_tabs.tabs_mut().iter_mut().filter_map(|tab| tab.layout.as_mut()).flat_map(|runtime| runtime.views.iter_mut());
                            for host in self.views.iter_mut().chain(hidden) {
                                let view = if host.file_id == tag { host } else if let Some(owner) = host.overlay_owners_mut().find(|owner| owner.file_id == tag) { owner } else { continue };
                                view.sync_shared();
                                view.comments.pending = view.comments.pending.saturating_sub(events.len());
                                if view.comments.pending == 0 { view.comments.pending_since = None; }
                                view.comments.failed = Some(self.comment_registration_error.clone().unwrap_or_else(|| "Comment 저장이 중단됐어요.".into()));
                                view.publish_shared_file();
                            }
                        }
                    }
                }
            }
        }
        let Some(w) = &self.comment_writer else { return };
        let done = w.poll();
        let now = ctx.input(|i| i.time);
        for d in done {
            self.finish_comment_batch_event(&d);
            self.comment_outstanding = self.comment_outstanding.saturating_sub(1);
            if d.result.is_err() && d.conflict.is_none() && !d.cancelled {
                self.comment_failed.push((d.tag, d.path.clone(), d.event.clone()));
            }
            if let Some(conflict) = &d.conflict {
                self.history.forget_comment(&d.path, conflict.id);
            }
            let hidden = self.layout_tabs.tabs_mut().iter_mut().filter_map(|tab| tab.layout.as_mut()).flat_map(|runtime| runtime.views.iter_mut());
            for host in self.views.iter_mut().chain(hidden) {
                let v = if host.file_id == d.tag && host.data.is_some() { host } else if let Some(owner) = host.overlay_owners_mut().find(|owner| owner.file_id == d.tag && owner.data.is_some()) { owner } else { continue };
                v.sync_shared();
                v.comments.pending = v.comments.pending.saturating_sub(1);
                if v.comments.pending == 0 { v.comments.pending_since = None; }
                if d.cancelled { v.publish_shared_file(); continue; }
                if let Some(conflict) = &d.conflict {
                    v.comments.list.reload_one(conflict.id, conflict.latest.clone());
                    if conflict.latest.is_none() {
                        let ids: Vec<_> = v.comments.list.list().iter().map(|c| c.id).collect();
                        v.comment_selection.remove(conflict.id, &ids);
                        v.picked = v.comment_selection.representative;
                    }
                    let mut message = d.result.as_ref().err().filter(|reason| reason.contains("저장된 Comment를 다시 읽지 못")).cloned().unwrap_or_else(|| format!("Comment {} changed in another window · reloaded", v.comments.list.number(conflict.id)));
                    let was = d.event.expected.as_ref().map_or("", |c| c.text.as_str());
                    if d.event.kind == EventKind::Edit && d.event.text != was && conflict.latest.as_ref().is_none_or(|c| c.text != d.event.text) {
                        message += &format!("\nNot saved: {}", d.event.text);
                    }
                    self.history.note = Some((message.clone(), now));
                    self.notice = Some(message);
                    v.publish_shared_file();
                    continue;
                }
                if d.result.is_ok() {
                    if let (Some(change), Some(stamp)) = (&d.source_stamp, &v.source_stamp) {
                        if let Ok(mut known) = stamp.lock() {
                            if known.as_ref() == Some(&change.before) { *known = Some(change.after.clone()); }
                        }
                    }
                }
                match d.result {
                    Ok(()) => v.comments.saved_at = Some(now),
                    Err(ref e) => {
                        v.comments.failed = Some(e.clone());
                        if d.event.kind == EventKind::Edit { self.notice = Some(comment_write_failed(e)); }
                    }
                }
                v.publish_shared_file();
            }
        }
        self.poll_comment_retry_transition(ctx);
    }

    /// Status bar item of view `slot`'s comments: text, hover text, and whether it is a warning.
    /// None while the comment file is still being read.
    fn comment_status(&self, slot: usize, now: f64) -> Option<(String, String, bool)> {
        let c = &self.views[slot].comments;
        let target = c.target.as_ref()?;
        let mut text = format!("Comments {}", c.list.len());
        let mut tip = match target {
            Ok(p) => format!("Comment file: {}", p.display()),
            Err(why) => format!("Comment는 저장하지 않아요: {why}"),
        };
        if self.no_persist {
            tip = "명령 실행은 Comment 파일을 읽기만 해요.".into();
        }
        if c.skipped > 0 {
            tip += &format!("\nSkipped {} unreadable lines.", c.skipped);
        }
        let warn = c.failed.is_some();
        if let Some(e) = &c.failed {
            text += " · 저장 못 함";
            tip += &format!("\n\n새 Comment를 파일에 저장하지 못했어요. 화면에는 있지만 뷰어를 끄면 사라져요.\n이유: {e}");
        } else if c.pending > 0 {
            if self.views[slot].remote.as_ref().is_some_and(|r|r.path.to_ascii_lowercase().ends_with(".tak")) && !self.remote_saving(slot) {text += " · Ctrl+S";} else {text += " · saving…";}
        } else if c.saved_at.is_some_and(|t| now - t < SAVED_NOTE_S) {
            text += " · saved";
        }
        Some((text, tip, warn))
    }

    /// The COMMENTS pane (v0.17.0): the active view's comments (`ui/comment_list.rs`); during an
    /// edit, the edited view's (v0.17.1). What a click asks is kept in `comment_out` and done
    /// after drawing (`after_comments_tab`).
    fn comments_tab(&mut self, ui: &mut egui::Ui) {
        self.comment_area = Some((ui.clip_rect(), ui.layer_id()));
        let slot = self.comment_edit.as_ref().map_or(self.active, |e| e.slot);
        let write = self.comment_writable(slot).map(|_| ());
        if self.views[slot].remote.as_ref().is_some_and(|r| !r.path.to_ascii_lowercase().ends_with(".takm")) {
            ui.label(RichText::new("Ctrl+S saves Comments to the server.").size(11.0).color(theme::TEXT_DIM));
        }
        if self.shows_tak(slot) {
            self.tak_comments_tab(ui, slot);
            return;
        }
        if let Some(reason) = self.views[slot].comments.id_error.clone() {
            ui.label(RichText::new(format!("Comment 번호를 준비하지 못했어요. {reason}")).color(theme::WARN));
            if ui.button("Retry Comment IDs").clicked() {
                let ctx = ui.ctx().clone();
                self.retry_comment_ids(&ctx, slot);
            }
        }
        let v = &self.views[slot];
        let waiting = match (&v.data, &v.comments.target) {
            (None, _) => Some("Open a take to start."),
            (Some(_), None) => Some("Loading Comments…"),
            _ => None,
        };
        if let Some(t) = waiting {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(t).color(theme::TEXT_DIM));
            });
            return;
        }
        let scroll_to = self.comment_scroll.filter(|(f, _)| *f == v.file_id).map(|(_, id)| id);
        // During a marker edit its cell shows the selection now.
        let live_markers = (self.marker_edit() == Some((slot, v.file_id))).then(|| v.selected_names().join(", "));
        let (first, last) = (v.pb.first, v.pb.last);
        let input = comment_list::ListIn { list: &v.comments.list, types: &self.comment_types.types, file_id: v.file_id, frame: v.pb.frame, sort: self.comment_sort, write, scroll_to, picked: v.picked, selection: &v.comment_selection, live_markers, first, last };
        let show = comment_list::show;
        let mut out = show(ui, input, &mut self.comment_order, &mut self.comment_edit);
        #[cfg(test)]
        {
            self.comment_rows = out.rows.clone();
            self.type_items = out.items.clone();
        }
        if scroll_to.is_some() {
            self.comment_scroll = None;
        }
        out.slot = slot;
        self.comment_out = out;
    }

    /// The COMMENTS pane for a TAK (no Comments): why, and the `.takm으로 저장` button (dim with
    /// the reason under it when it cannot be used now). No hover text.
    fn tak_comments_tab(&mut self, ui: &mut egui::Ui, slot: usize) {
        let tak = self.views[slot].path().map(Path::to_path_buf);
        let allowed = self.takm_allowed(tak.as_deref());
        let line = |ui: &mut egui::Ui, t: String, color| {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t).size(comment_list::LINE_FONT).color(color)).wrap());
            });
        };
        ui.add_space(6.0);
        line(ui, views::TAK_NO_COMMENTS.to_owned(), theme::WARN);
        ui.add_space(4.0);
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            clicked = ui.add_enabled(allowed.is_ok(), egui::Button::new("Save as .takm")).clicked();
        });
        match (&allowed, self.takm_working()) {
            (_, Some(w)) => line(ui, w, theme::TEXT_DIM),
            (Err(why), None) => line(ui, why.clone(), theme::TEXT_DIM),
            (Ok(_), None) => line(ui, "Save and open a .takm copy.".to_owned(), theme::TEXT_DIM),
        }
        if let (true, Ok(tak)) = (clicked, allowed) {
            let ctx = ui.ctx().clone();
            self.save_takm(&ctx, tak);
        }
    }

    fn after_comments_tab(&mut self, now: f64, ctx: &egui::Context) {
        let out = std::mem::take(&mut self.comment_out);
        if !out.drawn && !self.leave_comment_edit(ctx) {
            self.drop_comment_edit();
        }
        if let Some(frame) = out.scrub {
            self.scrub_comment_frame(frame, now);
        }
        let slot = out.slot;
        let editing = self.comment_edit.as_ref().map(|e| e.id);
        match out.action {
            Some(ListAction::Select(id) | ListAction::Goto(id) | ListAction::Edit(id, _)) if editing == Some(id) => {}
            // Another row leaves the cell first. One that could not be stored stays open instead.
            Some(ListAction::MultiSelect { .. } | ListAction::Select(_) | ListAction::Goto(_) | ListAction::Edit(..))
                if !self.leave_comment_edit(ctx) => {}
            Some(ListAction::MultiSelect { id, ctrl, shift }) => {
                self.comment_gesture(slot, id, ctrl, shift);
            }
            Some(ListAction::Select(id)) => {
                self.select_row(slot, id);
            }
            Some(ListAction::Goto(id)) => {
                self.views[slot].goto_comment(id, now);
            }
            Some(ListAction::Delete(id)) => self.delete_comment(ctx, slot, id),
            Some(ListAction::Sort(key)) => self.set_comment_sort(self.comment_sort.clicked(key)),
            Some(ListAction::Edit(id, field)) => {
                if slot == self.active {
                    self.start_comment_edit(id, field);
                }
            }
            // A click on a Type box (type-combo): a row's single click (select, no frame move
            // since v0.27.3; another edit going on is cancelled first) and its list opens. A
            // single click on the box whose list is open closes it; the second click of a
            // double click keeps it open (and does not move either).
            Some(ListAction::TypeBox(id, double)) => {
                let open = self.comment_edit.as_ref().is_some_and(|e| e.id == id && e.field == Field::Type);
                if open && double {
                    return; // (the last thing here)
                }
                if !self.leave_comment_edit(ctx) { return; }
                self.select_row(slot, id);
                if !open && slot == self.active {
                    self.start_comment_edit(id, Field::Type);
                }
            }
            Some(ListAction::SetType(id, index)) => {
                if let Some(row) = self.comment_types.types.rows().get(index) {
                    let name = row.name.clone();
                    self.set_comment_type(ctx, slot, id, &name);
                }
            }
            // A click on an item of the type list (it is in the edit already): saved at once.
            Some(ListAction::SaveEdit) => self.save_comment_edit(ctx),
            None => {}
        }
    }

    /// A single click on comment `id`'s row (or Type box) in view `slot` (v0.27.3): the comment
    /// and its markers are selected, the frame and playback stay (`View::select_comment`).
    fn select_row(&mut self, slot: usize, id: u64) {
        self.views[slot].select_comment(id);
    }

    /// Motive Shift+F: zoom to fit all (applied when the 3D view size is known).
    fn fit_all(&mut self) {
        self.view_mut().fit_pending = true;
    }

    /// Keys act on the active view.
    fn handle_keys(&mut self, ctx: &egui::Context, now: f64) {
        if self.typing(ctx) || self.dirty_prompt.is_some() || self.scene_marker_menu.is_open()
            || crate::ui::explorer::menu::is_open(ctx) || ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        // Ctrl+Z / Ctrl+Y work on the whole app (v0.16.0), also with no file in the active view.
        self.undo_keys(ctx);
        // A focused 3D tab takes precedence, including the final view;
        // a panel keeps the last chosen 3D view as the shortcut's target.
        if self.hold.is_none() && self.comment_edit.is_none() && !ctx.input(|i| i.key_down(Key::M))
            && close_view_key(ctx)
        {
            let open = self.open_views();
            if !open.is_empty() {
                let slot = match self.dock.find_active_focused().map(|(_, tab)| *tab) {
                    Some(Pane::View(slot)) => usize::from(slot),
                    _ => self.active,
                };
                if open.contains(&slot) {
                    self.close_view(slot);
                }
            }
            return;
        }
        if self.view().data.is_none() {
            return;
        }
        self.marker_keys(ctx);
        // `T` (step 5): the selected comment's next type. A real press only (an auto-repeat
        // of a held T is used up and does nothing more).
        let t = ctx.input_mut(|i| {
            let mut hit = false;
            i.events.retain(|e| match e {
                egui::Event::Key { key: Key::T, pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
                    hit |= !repeat;
                    false
                }
                _ => true,
            });
            hit
        });
        if t {
            self.cycle_type(ctx);
        }
        let edit_keys_allowed = self.hold.is_none() && self.comment_edit.is_none();
        if edit_keys_allowed && !key_focus::keys_blocked(ctx) && scene_modes::plain_scene_press(ctx, Key::L) {
            self.settings.scene.names = !self.settings.scene.names;
        }
        let slot = self.active;
        // Consume keys before widgets so a focused button/slider never steals Space or arrows.
        let pressed = |key: Key| exact_key(ctx, key, false, false, false);
        if pressed(Key::Space) {
            self.views[slot].pb.toggle(now);
        }
        for (key, delta) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1), (Key::ArrowUp, 10),
            (Key::ArrowDown, -10), (Key::Home, i64::MIN / 2), (Key::End, i64::MAX / 2)] {
            if pressed(key) {
                let before = self.views[slot].pb.frame;
                self.views[slot].pb.step(delta, now);
                self.log_step_key(slot, key, before);
            }
        }
        let v = &mut self.views[slot];
        // Motive live2 §2: replace both flags and seek to the earlier middle frame.
        let shift_z = edit_keys_allowed && exact_key(ctx, Key::Z, false, true, false);
        let z = edit_keys_allowed && pressed(Key::Z);
        let mut no_gap = false;
        if z || shift_z {
            if let Some((first, last)) = v.next_selected_gap(z) {
                v.set_range(first, last);
                let middle = first + (last - first) / 2;
                v.pb.step(middle - v.pb.frame, now);
            } else {
                if !v.selected.is_empty() {
                    v.range = None;
                }
                no_gap = true;
            }
        }
        if edit_keys_allowed && pressed(Key::V) { v.range_start_here(); }
        if edit_keys_allowed && pressed(Key::B) { v.range_end_here(); }
        if edit_keys_allowed && exact_key(ctx, Key::B, false, true, false) { v.range = None; }
        if edit_keys_allowed && exact_key(ctx, Key::V, false, true, false) {
            if let Some(data) = &v.data { v.range = Some((data.start_frame, data.end_frame)); }
        }
        // Keys and file tags toggle the same numbered slots.
        for (key, which) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
            if pressed(key) && v.has_overlays() && (which == 0 || v.overlays[which - 1].is_some()) {
                v.shown[which] = !v.shown[which];
            }
        }
        if no_gap {
            self.takm_note = Some(("빈 구간을 찾지 못했어요.".into(), now));
        }
        if edit_keys_allowed && !ctx.input(|i| i.key_down(Key::M)) {
            self.working_range_keys(ctx, now);
        }
    }

    fn working_range_keys(&mut self, ctx: &egui::Context, now: f64) {
        let presses = ctx.input_mut(|input| {
            let mut presses = Vec::new();
            input.events.retain(|event| {
                let egui::Event::Key { key, modifiers, pressed: true, repeat, .. } = event else {
                    return true;
                };
                if !matches!(key, Key::OpenBracket | Key::CloseBracket)
                    || !matches!(*modifiers, Modifiers::NONE | Modifiers::SHIFT)
                {
                    return true;
                }
                if !repeat {
                    presses.push((*key, modifiers.shift));
                }
                false
            });
            presses
        });
        if presses.is_empty() {
            return;
        }
        // Two presses can arrive in one UI frame. Record each changed range separately.
        self.observe(true);
        for (key, reset) in presses {
            let pb = &mut self.views[self.active].pb;
            let (start, end) = pb.working_range();
            let bounds = if reset {
                (pb.first, pb.last)
            } else if key == Key::OpenBracket {
                (pb.frame, end)
            } else {
                (start, pb.frame)
            };
            pb.set_working_range(bounds.0, bounds.1, now);
            if pb.working_range() != (start, end) {
                self.observe(true);
            }
        }
    }

    /// Exact modifiers separate global history shortcuts from gap jumps.
    fn undo_keys(&mut self, ctx: &egui::Context) {
        let redo = exact_key(ctx, Key::Z, true, true, false) | ctrl_key(ctx, Key::Y);
        let undo = ctrl_key(ctx, Key::Z) || exact_key(ctx, Key::Z, true, false, true);
        // Not while a cell of the COMMENTS pane is edited (Enter / Esc first; its line at the
        // top says so).
        if self.hold.is_none() && self.comment_edit.is_none() {
            if undo {
                self.undo_redo(ctx, false);
            }
            if redo {
                self.undo_redo(ctx, true);
            }
        }
    }

    fn apply(&mut self, action: Option<Action>, now: f64) {
        if self.dirty_prompt.is_some() { return; }
        match action {
            Some(Action::Select { marker, additive }) => {
                self.view_mut().select(marker, additive);
            }
            Some(Action::GotoFrame(f)) => {
                let v = self.view_mut();
                v.pb.playing = false;
                v.pb.set_frame(f, now);
            }
            Some(Action::GraphOver3d) => self.set_graph_float(true),
            Some(Action::ChoosePlate(p)) => self.view_mut().toggle_plate(p),
            None => {}
        }
    }

    fn update_preview(&self) -> Option<crate::platform::update::Preview> {
        self.auto.as_ref().and_then(|shot| shot.output.update_preview)
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(theme::MENU_BG);
        egui::TopBottomPanel::top("menu").frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    let command = |mac, other| if cfg!(target_os = "macos") { mac } else { other };
                    if ui.button(command("Open File… (Cmd+O)", "Open File… (Ctrl+O)")).clicked() {
                        self.log_menu("File", "Open File…");
                        ui.close_menu();
                        self.pick_file(ctx, false);
                    }
                    if ui
                        .button(format!("Open Beside… (Max {MAX_VIEWS})"))
                        .on_hover_text("Ctrl+Enter in Explorer opens beside. Ctrl+click only picks files.")
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Open Beside…");
                        self.pick_file(ctx, true);
                    }
                    if ui
                        .add_enabled(!self.workspace.is_full(), egui::Button::new(format!("{} · Max {MAX_ROOTS}", command("Add Folder… (Cmd+Shift+O)", "Add Folder… (Ctrl+Shift+O)"))))
                        .on_disabled_hover_text(format!("저장 폴더 {MAX_ROOTS}개가 다 찼어요. Explorer에서 ✕로 하나 빼세요."))
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Add Folder…");
                        self.pick_folder();
                    }
                    if ui.button(command("Open by Path… (Cmd+L)", "Open by Path… (Ctrl+L)")).clicked() {
                        self.log_menu("File", "Open by Path…");
                        ui.close_menu();
                        self.open_path_dialog();
                    }
                    if ui.add_enabled(self.view().data.is_some(), egui::Button::new(command("Save (Cmd+S)", "Save (Ctrl+S)"))).clicked() {
                        self.log_menu("File", "Save");
                        ui.close_menu();
                        self.save_markers(ctx, self.active, false, false);
                    }
                    if ui.add_enabled(self.view().data.is_some(), egui::Button::new("Save As…")).clicked() {
                        self.log_menu("File", "Save As…");
                        ui.close_menu();
                        self.save_markers(ctx, self.active, true, false);
                    }
                    // `.takm` step ③: the active view's TAK as `.takm` (dim, with the reason).
                    let takm = self.takm_allowed(self.current_path());
                    if ui.add_enabled(takm.is_ok(), egui::Button::new("Save as .takm")).clicked() {
                        self.log_menu("File", "Save as .takm");
                        ui.close_menu();
                        if let Ok(t) = takm.clone() {
                            self.save_takm(ctx, t);
                        }
                    }
                    if let Err(why) = &takm {
                        self.log_notice("File menu", Some(why));
                        ui.label(RichText::new(why).size(11.5).color(theme::TEXT_DIM));
                    }
                    let file = self.view().path().filter(|_| self.view().data.is_some() && self.view().remote.is_none()).map(Path::to_path_buf);
                    if ui.add_enabled(file.is_some(), egui::Button::new("Export to C3D…")).clicked() {
                        self.log_menu("File", "Export to C3D…");
                        ui.close_menu();
                        self.open_c3d_export(ctx, file.into_iter().collect());
                    }
                    ui.separator();
                    ui.menu_button("Recent Folders", |ui| {
                        if self.settings.recent_workspaces.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent_workspaces.clone() {
                            if ui.button(&r).on_hover_text("Add to Workspace").clicked() {
                                self.log_menu("File → Recent Folders", &r);
                                ui.close_menu();
                                self.open_workspace(PathBuf::from(r));
                            }
                        }
                    });
                    ui.menu_button("Recent Files", |ui| {
                        if self.settings.recent.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent.clone() {
                            if ui.button(&r).clicked() {
                                self.log_menu("File → Recent Files", &r);
                                ui.close_menu();
                                self.open(ctx, PathBuf::from(r));
                            }
                        }
                    });
                    if ui
                        .add_enabled(self.view().data.is_some() && self.capture.is_none(), egui::Button::new(command("Save Captures (Cmd+Shift+S)", "Save Captures (Ctrl+Shift+S)")))
                        .on_hover_text("Save images to experiments/tak_captures/.")
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Save Captures");
                        self.start_menu_capture();
                    }
                    if let Some(p) = self.current_path().and_then(workspace::to_wsl_path) {
                        if ui.button("Copy WSL Path").on_hover_text(&p).clicked() {
                            self.log_menu("File", "Copy WSL Path");
                            ui.close_menu();
                            ctx.output_mut(|o| o.copied_text = p);
                        }
                    }
                    ui.separator();
                    if ui.button("Exit").clicked() {
                        self.log_menu("File", "Exit");
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                let view_menu = ui.menu_button("View", |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let mut recording = self.action_log.elapsed().is_some();
                    if ui.checkbox(&mut recording, action_log_writer::LABEL).changed() {
                        self.toggle_action_log(ctx);
                    }
                    ui.separator();
                    ui.label(RichText::new("Panel Groups").color(theme::TEXT_DIM));
                    for (side, label) in SIDE_TOGGLES {
                        let mut on = dock::side_open(&self.dock, self.dock_area, side);
                        if ui.checkbox(&mut on, label).changed() {
                            self.log_menu("View", label);
                            self.toggle_side(side);
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Layout").color(theme::TEXT_DIM));
                    let mut float = self.graph_floats();
                    if ui.checkbox(&mut float, "Float Graph").on_hover_text("Turn off to use the Graph panel.").changed() {
                        self.log_menu("View", "Float Graph");
                        self.set_graph_float(float);
                    }
                    if ui.button("Reset Layout").clicked() {
                        self.log_menu("View", "Reset Layout");
                        ui.close_menu();
                        self.settings.reset_panels(&mut self.dock, &mut self.hidden);
                        self.settings.graph_float = true;
                        self.activate(self.active);
                    }
                    ui.separator();
                    ui.label(RichText::new("3D View").color(theme::TEXT_DIM));
                    self.camera_menu(ui);
                    let s = &mut self.settings.scene;
                    ui.checkbox(&mut s.grid, "Floor Grid");
                    ui.checkbox(&mut s.axes, "Origin Axes");
                    ui.checkbox(&mut s.names, "Marker Names (L)");
                    ui.checkbox(&mut s.unlabeled, "Unlabeled Markers");
                    ui.checkbox(&mut s.sticks, "Marker Sticks");
                    ui.add_enabled_ui(s.sticks, |ui| ui.checkbox(&mut s.standard_sticks, "  Use Standard Sticks"));
                    ui.checkbox(&mut s.plates, "Force plate");
                    ui.checkbox(&mut s.asset_names, "Asset Names");
                    ui.checkbox(&mut s.history, "Marker Trails (250 Frames)");
                    ui.checkbox(&mut s.measurements, "Distance / Angle");
                    ui.checkbox(&mut s.marker_colors, "Marker Colors");
                    if ui.checkbox(&mut s.center_of_mass, "Center of Mass (COM)").changed() {
                        ui.ctx().request_repaint();
                    }
                    ui.checkbox(&mut s.anatomy, "Anatomy");
                    ui.separator();
                    if ui.button("Fit View (Shift+F)").clicked() {
                        self.log_menu("View", "Fit View (Shift+F)");
                        ui.close_menu();
                        self.fit_all();
                    }
                    ui.separator();
                    if ui.button("Settings…").clicked() {
                        self.log_menu("View", "Settings…");
                        ui.close_menu();
                        self.hotkey_window.close();
                        self.show_settings = true;
                    }
                });
                if self.no_persist && crate::anatomy::driver::view_menu_open() {
                    let mut bar = egui::menu::BarState::load(ui.ctx(), ui.id());
                    if bar.as_ref().is_none_or(|root| root.id != view_menu.response.id) {
                        let position = view_menu.response.rect.left_bottom() + egui::vec2(0., ui.spacing().menu_spacing);
                        **bar = Some(egui::menu::MenuRoot::new(position, view_menu.response.id));
                        bar.store(ui.ctx(), ui.id());
                        ui.ctx().request_repaint();
                    }
                }
                let update_preview = self.update_preview();
                let menu = crate::platform::update::help_menu(ui, !self.no_persist, update_preview);
                if menu.controls { self.log_menu("Help", "Controls"); self.show_help = true; }
                if menu.check { self.log_menu("Help", "Check for Updates"); self.updater.open(ctx); }
                if menu.about { self.show_anatomy_about = true; }
                self.panel_bar(ui);
                // Side toggles at the right end (VS Code layout controls): left, bottom, right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    for (side, label) in SIDE_TOGGLES.into_iter().rev() {
                        let on = dock::side_open(&self.dock, self.dock_area, side);
                        let tip = format!("{label}\n{}", if on { "Click to hide." } else { "Click to show." });
                        if side_toggle(ui, side, on).on_hover_text(tip).clicked() && self.capture.is_none() {
                            self.toggle_side(side);
                        }
                    }
                });
            });
        });
    }

    /// Bottom line of the window (VS Code status bar): the active view's file, its Progress,
    /// frame rate, the unit note and the read warnings.
    fn status_bar(&mut self, ctx: &egui::Context) {
        self.pending_graph_refusal = None;
        let now = ctx.input(|i| i.time);
        let frame = egui::Frame::none().fill(theme::STATUS_BG).inner_margin(egui::Margin::symmetric(10.0, 0.0));
        let mut show_warnings = false;
        let mut open_comments = false;
        let footer = egui::TopBottomPanel::bottom("status").exact_height(STATUS_H).frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let text = |s: String| RichText::new(s).size(12.0).color(theme::STATUS_TEXT);
                if let Some((note, since)) = &self.action_log.note {
                    const NOTE_S: f64 = 12.0;
                    if now - since < NOTE_S {
                        ui.label(text(note.clone()).strong()).on_hover_text(note);
                        ctx.request_repaint_after(Duration::from_secs_f64(NOTE_S - (now - since) + 0.05));
                    }
                }
                if self.updater.updating(self.update_preview()) {
                    ui.label(text("Updating…".into()).strong());
                }
                if !self.ssh_status(ui) {
                match &self.views[self.active].data {
                    Some(d) => {
                        let open = self.open_views();
                        ui.label(text(self.view_label(self.active, &open).unwrap_or_else(|| d.file_name())).strong());
                        if let Some(state) = self.view().take_progress() {
                            ui.label(text(state.label().into_owned()));
                        }
                        ui.label(text(format!("{:.0} Hz", d.take.frame_rate)));
                        if (d.unit_scale - 1.0).abs() > f32::EPSILON {
                            ui.label(text("Scale: mm to m".to_owned()));
                        }
                        if !d.take.warnings.is_empty() {
                            let warn = egui::Label::new(text(format!("⚠ Warnings {}", d.take.warnings.len())).strong()).sense(egui::Sense::click());
                            if ui.add(warn).on_hover_text("Show read warnings").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                show_warnings = true;
                            }
                        }
                        // Comments of this file, and how saving them went.
                        if let Some((s, tip, warn)) = self.comment_status(self.active, now) {
                            let label = if warn { text(format!("⚠ {s}")).strong() } else { text(s) };
                            let item = ui.add(egui::Label::new(label).sense(egui::Sense::click())).on_hover_text(format!("{tip}\nClick to show Comments.")).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if item.clicked() {
                                open_comments = true;
                            }
                        }
                        if let Some(t) = self.views[self.active].comments.saved_at {
                            if now - t < SAVED_NOTE_S {
                                ctx.request_repaint_after(Duration::from_secs_f64(SAVED_NOTE_S - (now - t) + 0.05));
                            }
                        }
                    }
                    None => {
                        ui.label(text("Open a take to see its details.".to_owned()));
                    }
                }
                }
                if let Some((note, t)) = &self.history.note {
                    if now - t < CHANGE_NOTE_S {
                        ui.label(text(note.clone()));
                        ctx.request_repaint_after(Duration::from_secs_f64(CHANGE_NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.view().preview_status() {
                    ui.label(text(status.to_owned()).strong());
                }
                if let Some((note, t)) = &self.ssh_note {
                    if now - t < 8.0 && self.view().remote_warning.as_ref() != Some(note) {
                        ui.label(text(note.clone()).strong());
                        ctx.request_repaint_after(Duration::from_secs_f64(8.0 - (now - t) + 0.05));
                    }
                }
                // "`.takm`으로 저장" running, then its result; or why a TAK takes no Comment.
                if let Some(w) = self.takm_working().or_else(|| self.c3d_working()) {
                    ui.label(text(w).strong());
                } else if let Some((note, t)) = &self.takm_note {
                    if now - t < takm_save::NOTE_S {
                        // Ends before the version text. egui shows a cut line in full on hover.
                        let room = (ui.available_width() - VERSION_ROOM).max(80.0);
                        let line = ui.scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(text(note.clone()).strong()).truncate())
                        }).inner;
                        if let Some((_, detail)) = self.note_detail.as_ref().filter(|(of, _)| of == note) {
                            line.on_hover_text(detail);
                        }
                        ctx.request_repaint_after(Duration::from_secs_f64(takm_save::NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.pattern_status() {
                    ui.label(text(status.to_owned()));
                }
                // Why a file could not be laid over a view (plan step 7), for a few seconds.
                if let Some((note, t)) = &self.overlay_note {
                    if now - t < overlay::NOTE_S {
                        ui.label(text(note.clone()).strong());
                        ctx.request_repaint_after(Duration::from_secs_f64(overlay::NOTE_S - (now - t) + 0.05));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(text(format!("TAK Viewer v{}", crate::platform::version::VERSION)));
                });
            });
        });
        if let Some(regions) = &mut self.shot_regions {
            regions.record("footer", footer.response.rect);
        }
        open_comments |= ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("ssh_open_comments"))).unwrap_or(false);
        if open_comments {
            self.show_pane(Pane::Comments);
        }
        if show_warnings {
            self.show_warnings = true;
        }
    }

    /// What a click in the Explorer asked for (applied after drawing).
    fn explorer_action(&mut self, ctx: &egui::Context, a: WsAction) {
        if self.dirty_prompt.is_some() { return; }
        let remote = match &a {
            WsAction::Open(p) | WsAction::OpenSide(p) | WsAction::OpenNewTab(p) | WsAction::Overlay(p) | WsAction::ToTakm(p) => workspace::remote_address(p),
            _ => None,
        };
        if let Some((root, location)) = remote {
            match a {
                WsAction::Open(_) | WsAction::OpenSide(_) | WsAction::OpenNewTab(_) => {
                    if !self.ssh.is_connected(&root.alias) {
                        self.ssh_note = Some(("SSH 폴더를 펼쳐 연결한 뒤 열어 주세요.".into(), ctx.input(|i| i.time)));
                        return;
                    }
                    let side = matches!(a, WsAction::OpenSide(_));
                    let tab = if matches!(a, WsAction::OpenNewTab(_)) {
                        if !self.allow_open_file(&location.memory_key(), None) { return; }
                        self.new_layout_tab();
                        true
                    } else { false };
                    self.remote_workspace_open(ctx, location, side);
                    if tab { self.observe(false); }
                }
                _ => { self.ssh_note = Some(("원격 파일은 눌러서 열어 주세요.".into(), ctx.input(|i| i.time))); }
            }
            return;
        }
        match a {
            WsAction::Open(p) => self.open(ctx, p),
            WsAction::OpenSide(p) => self.open_side(ctx, p),
            WsAction::OpenNewTab(p) => {
                if self.allow_open_file(&p, None) {
                    self.new_layout_tab();
                    self.open(ctx, p);
                    // The context-menu command creates the tab and opens its file: one logged
                    // action, no second one when the view appears.
                    self.observe(false);
                }
            }
            WsAction::PickFolder => self.pick_folder(),
            WsAction::EnterPath => self.open_path_dialog(),
            WsAction::Overlay(p) => self.overlay_on(ctx, p),
            WsAction::OverlayOff => self.overlay_off(self.active),
            WsAction::ToTakm(p) => self.save_takm(ctx, p),
            WsAction::Progress(pick) => self.pick_progress(ctx, pick),
            WsAction::Select { path, ctrl, shift, open, plain } => self.workspace_pick(ctx, path, ctrl, shift, open, plain),
            WsAction::Command(command, paths) => self.workspace_menu_command(ctx, command, paths),
            WsAction::CommitName(op) => {
                if self.file_op(ctx, op) {
                    self.file_job.as_mut().unwrap().name_edit = true;
                } else {
                    self.explorer.disk_edit_result(self.takm_note.as_ref().map(|(why, _)| why.clone()));
                }
            }
            WsAction::Scope(folder) => self.change_folder_scope(folder),
            WsAction::Search(dir, needle) => self.find_in_folder(ctx, dir, needle),
        }
    }

    /// File dialog. `side` opens beside the other views.
    fn pick_file(&mut self, ctx: &egui::Context, side: bool) {
        let mut dialog = rfd::FileDialog::new();
        for (name, exts) in OPEN_FILTERS {
            dialog = dialog.add_filter(name, exts);
        }
        if let Some(dir) = self.settings.recent.first().and_then(|r| PathBuf::from(r).parent().map(|p| p.to_path_buf())) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            if side {
                self.open_side(ctx, path);
            } else {
                self.open(ctx, path);
            }
        } else {
            self.log_action("open_cancelled", "Canceled Open dialog", || serde_json::json!({"beside": side}));
        }
    }

    /// One 3D view tab: the 3D (framing, picking, click / box selection, click on a force plate)
    /// with its own playback bar under it and, floating over the 3D (`ui/graph/float.rs`), the
    /// selected marker's X / Y / Z graph (not while the graph is in the GRAPH pane) and the
    /// chosen plate's graph (the lanes Fx … Mz chosen for this view slot, once the forces are
    /// in). With `tag` (a view alone in its place)
    /// the 3D also covers the tab row and the tab is painted on it as a name tag; the real tab
    /// underneath still takes the drag, ✕ and click, the rest of the row is 3D (mouse and
    /// floating graphs) like the space below it.
    /// Pressing anywhere in it makes it the active view; with several views the
    /// active one has a blue edge around the 3D and its bar.
    fn scene_tab(&mut self, ui: &mut egui::Ui, slot: usize, several: bool, tag: Option<dock::ViewTag>) -> bool {
        let body = ui.available_rect_before_wrap();
        let deck_top = (body.bottom() - panels::deck_height(body.width(), &self.views[slot].pb)).max(body.top());
        let deck_rect = egui::Rect::from_min_max(egui::pos2(body.left(), deck_top), body.max);
        let top = if tag.is_some() { body.top() - dock::TAB_H } else { body.top() };
        // The 3D on screen. It takes the mouse below the tab row (`input`) and in the row right
        // of the name tag (`row`); on the name tag the tab under it keeps the mouse.
        let rect = egui::Rect::from_min_max(egui::pos2(body.left(), top), egui::pos2(body.right(), deck_top));
        if let Some(regions) = &mut self.shot_regions {
            regions.record(format!("3D view {}", slot + 1), rect);
            regions.record(format!("timeline {}", slot + 1), deck_rect);
            if slot == self.active {
                regions.record("timeline", deck_rect);
            }
        }
        let input = egui::Rect::from_min_max(body.min, rect.max);
        let name_tag = tag.as_ref().map_or(egui::Rect::NOTHING, |t| t.rect);
        let row = tag.as_ref().map_or(egui::Rect::NOTHING, |t| egui::Rect::from_min_max(egui::pos2(t.rect.right(), rect.top()), egui::pos2(rect.right(), body.top())));
        let whole = rect.union(deck_rect);
        let capturing = self.capture.is_some();
        // Pictures show the 3D only: no name tag or blue edge while capturing.
        let tag = tag.filter(|t| !capturing && !t.dragged);
        let mut tag_size = tag.as_ref().map_or(egui::Vec2::ZERO, |t| t.rect.max - rect.min);
        // A file laid over this view (plan step 7): name tags 1 / 2 next to the file name tag (not
        // in pictures of a capture). The HUD and the floating graphs' tags keep clear of them.
        let overlay_tags = if capturing { None } else { self.overlay_tags(ui.ctx(), slot, rect, tag.as_ref().map(|t| t.rect)) };
        let mut name_tag = name_tag;
        if let Some(t) = &overlay_tags {
            tag_size = tag_size.max(t.area().max - rect.min);
            name_tag = if name_tag.is_positive() { name_tag.union(t.area()) } else { t.area() };
        }
        key_focus::region(ui, input, key_focus::Target::Scene(slot));
        key_focus::region(ui, row, key_focus::Target::Scene(slot));
        key_focus::region(ui, name_tag, key_focus::Target::Blocked);
        let chosen = several && slot == self.active && !capturing;
        let hud = self.capture.as_ref().filter(|_| slot == self.active).map(|c| c.hud_label());
        let legacy_capture = self.capture.as_ref().is_some_and(|c| c.plan.exit_when_done);
        let now = ui.input(|i| i.time);
        let make = self.comment_ready(slot);
        let can_delete = self.comment_target(slot).is_some();
        let held = self.hold.as_ref().filter(|h| h.slot == slot).map(|h| h.start);
        let editing = self.comment_edit.is_some();
        let working_enabled = !editing && self.hold.is_none() && !ui.input(|i| i.key_down(Key::M))
            && !capturing && self.dirty_prompt.is_none();
        let draft = self.frames_draft(slot);
        // The type strip of a comment just made in this view (not in pictures of a capture).
        let file_now = self.views[slot].file_id;
        let strip = self.type_strip.as_ref().filter(|s| s.slot == slot && s.file_id == file_now && !capturing).map(|s| {
            let buttons = panels::type_strip_rects(ui.ctx(), deck_rect, &self.comment_types.types);
            let note = panels::strip_note_rect(ui.ctx(), deck_rect, &buttons, s.note.is_some());
            (s.id, buttons, note)
        });
        let quick_available = self.quick_label_available(ui.ctx(), slot);
        let float = self.graph_floats() && !capturing;
        let v = &mut self.views[slot];
        if v.fit_pending {
            if let Some((lo, hi)) = v.data.as_ref().and_then(|d| d.bounds) {
                v.cam.frame_box(v3(lo.x, 0.0_f32.min(lo.y), lo.z), hi, rect.width() / rect.height().max(1.0));
            }
            v.fit_pending = false;
            v.preview_fit = (v.remote.is_none() && v.data.as_ref().is_some_and(|d| d.is_preview() || d.bounds.is_none())).then_some(v.cam);
        }
        v.scene_rect = rect;
        // A press on this view (3D, bar or name tag), not on a menu or list popped over it.
        let press = ui.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        let pressed = press.is_some_and(|p| whole.contains(p) && ui.ctx().layer_id_at(p).map_or(true, |l| l == ui.layer_id()));
        let scene_opts = &self.settings.scene;
        // The selected marker's graph and the chosen plate's graph float over this 3D (not in
        // pictures), anywhere in the 3D as drawn (tab row too, under the name tag).
        let gbox = &self.settings.graph_boxes[slot];
        let pbox = &self.settings.plate_boxes[slot];
        let pset = &self.settings.plate_channels[slot];
        let graph_marker = v.data.as_ref().and_then(|d| v.primary.filter(|m| float && *m < d.markers.len()));
        // No plate graph (and no note) while the forces are still loading. Its lanes: those
        // chosen for this view slot that the plate's device has.
        let graph_plate = v.data.as_ref().and_then(|d| {
            let pi = v.plate.filter(|p| !capturing && !d.is_preview() && !d.analog_pending && *p < d.plates.len())?;
            let offer = panels::plate_offer(d, pi);
            Some((pi, Kind::Plate { shown: pset.shown(offer), offer }))
        });
        v.graph_rect = graph_marker.filter(|_| !gbox.collapsed).map(|_| graph_float::open_rect(Kind::Marker, gbox, rect));
        v.plate_rect = graph_plate.filter(|_| !pbox.collapsed).map(|(_, kind)| graph_float::open_rect(kind, pbox, rect));
        let strip_rect = strip.as_ref().map(|(_, b, note)| panels::type_strip_rect(b).union(panels::type_strip_rect(&[*note])));
        let covers: Vec<egui::Rect> = v.graph_rect.into_iter().chain(v.plate_rect).chain(strip_rect).collect();
        // Plan step 7: whose markers are drawn (the laid-over file at the same place from the
        // first frame, `View::overlay_frame`).
        let follow_target = if capturing { None } else { v.update_follow_target() };
        let overlay_frames = std::array::from_fn::<_, { views::OVERLAY_LIMIT }, _>(|i| v.overlay_frame_at(i));
        let export = capturing || self.auto.is_some();
        let layers = scene::Layers {
            playing: v.pb.playing,
            export,
            own: v.shown[0] || !v.has_overlays(),
            anatomy: v.anatomy.as_ref().filter(|a| scene_opts.anatomy && a.file_id == v.file_id && {
                let index = v.data.as_ref().map_or(v.pb.frame, |d| d.display_frame(v.pb.frame));
                // A jump shows the nearest pose at once. The exact one follows. Files get only that.
                a.frame_index == index || (!export &&
                    crate::anatomy::nearby(a.file_id, a.frame_index, v.file_id, index, v.pb.rate))
            }),
            overlays: std::array::from_fn(|i| {
                let (o, f) = v.overlays[i].as_ref().zip(overlay_frames[i])?;
                v.shown[i + 1].then_some((o.data.as_ref(), f))
            }),
        };
        let own_shown = layers.own && v.data.is_some();
        let overlay_shown = layers.overlays.iter().any(Option::is_some) && v.data.is_some();
        let measurement = v.measurement(layers.own && scene_opts.measurements && !v.is_ssh_preview());
        let display_frame = v.data.as_ref().map_or(v.pb.frame, |data| data.display_frame(v.pb.frame));
        let com = (scene_opts.center_of_mass && own_shown).then(|| self.com.frame(slot, v.file_id, display_frame)).flatten();
        for &cover in &covers {
            key_focus::region(ui, cover, key_focus::Target::Markers(slot));
        }
        let out = ui
            .allocate_new_ui(egui::UiBuilder::new().max_rect(input), |ui| {
                let _span=crate::platform::bench_timing::span_view("scene.build",Some(slot));
                scene::show(ui, rect, row, tag_size, &covers, v.data.as_deref(), display_frame, &mut v.cam, scene_opts, &v.selected, v.primary, measurement, v.plate, hud.as_deref(), legacy_capture, follow_target, layers, com)
            })
            .inner;
        if own_shown {
            draw_marker_gaps(self.anatomy_driver.as_ref(), v, scene_opts, display_frame, follow_target, rect, export, ui.painter());
        }
        if let Some((owner, start)) = out.orbit.filter(|_| slot == self.active && !capturing
            && !v.has_overlays() && v.data.is_some() && !v.cam.follow
            && self.dirty_prompt.is_none() && self.auto.is_none()
            && (!scene_opts.anatomy || layers.anatomy.is_some())
            // Drawing the scene alone does not ask for a pose or lines that are still being worked out.
            && !(scene_opts.anatomy && self.anatomy_driver.as_ref().is_some_and(|d|
                !d.ready(v) || (scene_opts.anatomy_display.gap_lines && !d.gaps_ready(v))))) {
            let end = ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(start, |l| l.next_idx().0));
            self.orbit = Some(OrbitFrame {
                slot, owner, layer: ui.layer_id(), scene: start..end, rect, tag: tag_size,
                screen: ui.ctx().screen_rect(), scale: ui.ctx().pixels_per_point(),
                covers: covers.clone(), background: None, foreground: Vec::new(),
            });
        }
        if scene_opts.anatomy && slot == self.active {
            if let Some(reason)=self.anatomy_driver.as_ref().and_then(|driver|driver.error.as_deref()) {
                ui.painter().text(rect.left_top()+egui::vec2(12.,40.),egui::Align2::LEFT_TOP,reason,egui::FontId::proportional(13.),theme::TEXT);
            } else if v.anatomy.as_ref().is_some_and(|a| a.frame.lower_only) {
                ui.painter().text(rect.left_top()+egui::vec2(12.,40.),egui::Align2::LEFT_TOP,"윗몸 마커가 없어 다리와 골반만 그립니다.",egui::FontId::proportional(13.),theme::TEXT_DIM);
            }
        }
        if (own_shown || overlay_shown) && !ui.is_sizing_pass() && ui.is_visible()
            && rect.intersect(ui.clip_rect()).is_positive()
            && !ui.input(|input| input.viewport().minimized.unwrap_or(false))
        {
            if own_shown && self.marker_ui[slot].pattern_painted_file != Some(v.file_id) {
                self.marker_ui[slot].pattern_painted_file = Some(v.file_id);
                ui.ctx().request_repaint();
            }
            if let Some(paint) = own_shown.then(|| v.pending_first_paint()).flatten() {
                self.painted_markers.push(paint);
            }
            for (i, overlay) in v.overlays.iter().enumerate() {
                if let Some(paint) = overlay.as_ref().filter(|_| v.shown[i + 1]).and_then(|o| o.owner().pending_first_paint()) {
                    self.painted_markers.push(paint);
                }
            }
        }
        let quick = quick_available && !self.labeling_reorder && self.labeling_mode == crate::ui::labeling::LabelingMode::QuickLabel && v.armed_label.is_some();
        if let Some(response) = out.marker_menu {
            self.draw_scene_marker_menu(slot, &response, out.context_clicked);
        }
        use scene::MarkerClick::{Add, Inspect, Plain, Toggle};
        let v = &mut self.views[slot];
        if let Some(id) = out.anatomy_pick {
            if let Some(anatomy) = &v.anatomy {
                self.anatomy_panel.click(&anatomy.renderer.catalog, &id);
                ui.ctx().request_repaint();
            }
        }
        let quick_edit = quick && (out.clicked.flatten().is_some() || out.double_clicked.is_some())
            && ui.input(|input| input.modifiers == Modifiers::NONE) && !key_focus::keys_blocked(ui.ctx());
        let quick_click = out.clicked.flatten().filter(|_| quick_edit);
        let selection_click = match (out.clicked, out.marker_click) {
            (Some(Some(_)), Plain | Inspect | Toggle) => quick_click.is_none(),
            (Some(Some(index)), Add) => !v.selected.contains(&index),
            (Some(None), Plain) => out.plate.is_none(),
            _ => false,
        };
        let scene_selection = (out.context_clicked.is_some() && self.scene_marker_menu.is_open())
            || selection_click || out.box_selected.is_some()
            || (out.double_clicked.is_some() && !quick_edit);
        if let Some(index) = quick_click.filter(|_| out.double_clicked.is_none()) {
            if let Some(marker) = v.data.as_ref().and_then(|data| data.markers.get(index)) { self.marker_click = Some((slot, marker.uid)); }
        }
        match (out.clicked.filter(|_| quick_click.is_none()), out.plate, out.marker_click) {
            (Some(Some(m)), _, Plain | Inspect) => v.select(m, false),
            (Some(Some(m)), _, Toggle) => v.select(m, true),
            (Some(Some(m)), _, Add) if !v.selected.contains(&m) => v.select(m, true),
            // On a plate: choose / un-choose it; the marker selection stays (both graphs can be up).
            (Some(None), Some(p), Plain) => v.toggle_plate(p),
            (Some(None), None, Plain) => v.clear_selection(),
            _ => {}
        }
        if let Some((markers, primary)) = out.box_selected {
            v.select_many(markers, primary, out.ctrl);
        }
        if let Some(m) = out.double_clicked.filter(|_| !quick_edit) {
            v.select(m, false);
            v.focus_selected();
        }
        if scene_selection && !editing && self.hold.is_none() {
            v.link_labeling_to_scene(self.settings.labeling_link);
        }
        if quick {
            if let (Some(key), Some(pointer)) = (v.armed_label, ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p))) {
                if let Some(name) = self.marker_ui[slot].labeling.groups.iter().flat_map(|g| &g.labels).find(|row| row.key == Some(key)).map(|row| &row.name) {
                    ui.painter().text(pointer + egui::vec2(14.0, 16.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), theme::ACCENT);
                }
            }
        }
        if let Some((path, _)) = v.loading.as_ref().filter(|_| !v.local_stage_visible()) {
            // Reading a file into this view: a small note in its middle.
            let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let box_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width().min(360.0), 34.0));
            ui.painter().rect_filled(box_rect, 4.0, theme::PANEL_BG);
            let spin = egui::Rect::from_center_size(box_rect.left_center() + egui::vec2(18.0, 0.0), egui::vec2(16.0, 16.0));
            ui.put(spin, egui::Spinner::new());
            ui.painter().with_clip_rect(box_rect).text(
                box_rect.left_center() + egui::vec2(34.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("Loading {name}…"),
                egui::FontId::proportional(14.0),
                theme::TEXT,
            );
        }
        let bar = CommentBar { list: &v.comments.list, blocks: &mut v.comments.blocks, make, can_delete, held, picked: v.picked, draft };
        // (Undo: a band drag, like any drag, is one action when the mouse is let go, `app/history/undo.rs`.)
        let deck = panels::deck(ui, deck_rect, slot, v.data.as_deref(), &mut v.pb, &mut v.range, v.primary, &mut v.heat, v.file_id, now, bar, working_enabled);
        if let Some(reason) = deck.working_range_error {
            self.takm_note = Some((reason.into(), now));
        }
        match deck.action {
            // During an edit of the COMMENTS pane a block click only moves the frame (the
            // selection is the edit's).
            Some(DeckAction::GotoComment(id)) if editing => {
                if let Some(c) = v.comments.list.get(id) {
                    v.pb.playing = false;
                    v.pb.set_frame(c.start, now);
                }
            }
            Some(DeckAction::GotoComment(id)) => {
                v.goto_comment(id, now);
                self.comment_scroll = Some((v.file_id, id));
            }
            Some(other) => self.deck_action = Some((slot, other)),
            None => {}
        }
        // Last, so they are on top of the 3D for the mouse and no other widget's id moves (the
        // plate graph after the marker graph: on top where they overlap). Own child ui each,
        // whose clip rect holds the tab row (egui clips the mouse to the clip rect).
        let opacity = self.settings.graph_opacity;
        let gbox = &mut self.settings.graph_boxes[slot];
        let pbox = &mut self.settings.plate_boxes[slot];
        let pset = &mut self.settings.plate_channels[slot];
        let frame = v.pb.frame;
        let mut goto = None;
        if v.is_ssh_preview() {
            if let Some(area) = v.graph_rect {
                let paint = ui.painter().with_clip_rect(rect);
                paint.rect_filled(area, 3.0, theme::PANEL_BG);
                paint.text(area.center(), egui::Align2::CENTER_CENTER, v.preview_graph_status(),
                    egui::FontId::proportional(13.0), theme::TEXT_DIM);
            }
        } else if let (Some(mi), Some(d)) = (graph_marker, v.data.as_ref()) {
            let m = &d.markers[mi];
            // v0.27.0: every selected marker (up to `panels::GRAPH_MAX`) in the same lanes.
            let (graphed, total) = panels::graphed(d, &v.selected, mi);
            // Plan step 9: the file laid over the view, dashed in the same lanes.
            v.lanes.prepare_arc(d, v.file_id, &graphed, v.overlays.each_ref().map(|o| o.as_ref().map(|o| (o.path.as_path(), &o.data))), v.shown, ui.ctx(), false);
            let (lanes, gaps, drawn) = v.lanes.get(d, v.file_id, &graphed);
            let names: Vec<&str> = graphed.iter().map(|&k| d.markers[k].name.as_str()).collect();
            let spans = v.comments.spans.get_many(&v.comments.list, v.file_id, &names, v.picked);
            let keys = panels::graph_keys(d, &graphed, frame);
            let g = graph_float::Graph {
                badge: None,
                name: &m.name,
                name_color: if m.present(frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED },
                mark: theme::color(m.color),
                lanes,
                drawn,
                gaps,
                plot_id: egui::Id::new(("sel_graph", v.file_id)),
                first: d.start_frame,
                last: d.end_frame,
                frame,
                selection: v.range,
                spans,
                keys: &keys,
                left_out: total - graphed.len(),
            };
            let mut over_row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            over_row.set_clip_rect(rect);
            let out = graph_float::show(&mut over_row, rect, name_tag, slot, Kind::Marker, gbox, opacity, g);
            goto = out.goto;
            self.graph_to_panel |= out.to_panel;
        }
        if let (Some((pi, kind @ Kind::Plate { shown, .. })), Some(d)) = (graph_plate, v.data.as_ref()) {
            let display = if let Some(di)=d.devices.iter().position(|device|device.plate==Some(pi)) {
                let mut filters=v.filters.lock().unwrap();let filter=filters.devices.entry(di).or_default();filter.update(d,di,ui.ctx());filter.display()
            } else {crate::model::device_filter::Display::default()};
            let (lanes, gaps, drawn) = v.plate_lanes.get_processed(d, v.file_id, pi, shown, &display);
            let g = graph_float::Graph {
                badge: display.output.as_ref().map(|o|o.badge.as_str()),
                name: &d.plates[pi].name,
                name_color: theme::LABEL_TRACKED,
                mark: theme::PLATE_CHOSEN,
                lanes,
                drawn,
                gaps,
                plot_id: egui::Id::new(("plate_graph", v.file_id, pi)),
                first: d.start_frame,
                last: d.end_frame,
                frame,
                selection: None,
                spans: &[],
                keys: &[],
                left_out: 0,
            };
            let mut over_row = ui.new_child(egui::UiBuilder::new().id_salt("plate_float").max_rect(rect));
            over_row.set_clip_rect(rect);
            let out = graph_float::show(&mut over_row, rect, name_tag, slot, kind, pbox, opacity, g);
            goto = goto.or(out.goto);
            if out.close {
                v.plate = None;
            }
            if let Some(chosen) = out.lanes {
                *pset = chosen;
            }
        }
        if let Some(f) = goto {
            v.pb.playing = false;
            v.pb.set_frame(f, now);
        }
        // The type strip, over the 3D above the bar (after the graphs: on top for the mouse;
        // nothing moves for it).
        if let (Some((id, buttons, note)), Some(r)) = (strip, strip_rect) {
            key_focus::region(ui, r, key_focus::Target::Blocked);
            let type_now = v.comments.list.get(id).map(|c| c.comment_type.clone()).unwrap_or_default();
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("type_strip", slot)).max_rect(r));
            if let Some(t) = panels::type_strip(&mut child, r, &buttons, &type_now, &self.comment_types.types) {
                self.strip_pick = Some(t.to_owned());
            }
            if let Some(s) = self.type_strip.as_mut() {
                let typing = s.note.as_mut().map(|note| (&mut note.text, !note.store));
                if panels::strip_note(&mut child, note, (file_now, id), typing) && !s.shot {
                    s.note = Some(Default::default());
                }
                s.rect = r;
                #[cfg(test)]
                { s.buttons = buttons; }
            }
        }
        // Name tag and blue edge may reach over the tab row: own clip rect. Painted after the
        // floating graphs, so the name tag is on top of them.
        let mut over = ui.painter().clone();
        over.set_clip_rect(whole);
        // An Explorer file dragged over this view: where it would go; let go = open it there.
        if let Some(file) = egui::DragAndDrop::payload::<explorer::FileDrag>(ui.ctx()) {
            let at = ui.ctx().pointer_hover_pos().filter(|&p| whole.contains(p) && ui.ctx().layer_id_at(p).map_or(true, |l| l == ui.layer_id()));
            if let Some(p) = at {
                let zone = dock::drop_zone(whole, p);
                let r = dock::drop_preview(whole, zone);
                over.rect_filled(r, 0.0, theme::DROP_FILL);
                over.rect_stroke(r.shrink(1.0), 0.0, egui::Stroke::new(1.5_f32, theme::ACTIVE_VIEW));
                if ui.input(|i| i.pointer.any_released()) {
                    self.file_drop = Some((slot, zone, file.0.clone()));
                }
            }
        }
        if let Some(t) = &tag {
            dock::paint_view_tag(ui, &over, t, chosen, true);
            if let Some(order) = self.view_pick_order(slot) { dock::paint_view_pick(&over, t.rect, order); }
        }
        if let Some(t) = &overlay_tags {
            self.overlay_tags_ui(ui, &over, slot, rect, t);
        }
        if chosen {
            over.rect_stroke(whole.shrink(1.0), 0.0, egui::Stroke::new(2.0_f32, theme::ACTIVE_VIEW));
        }
        pressed
    }

}

/// Draws each pane inside its dock tab (the layout itself is in `ui/dock.rs`).
struct Tabs<'a> {
    title_family: egui::FontFamily,
    app: &'a mut TakViewerApp,
    ssh_actions: Vec<crate::storage::ssh::SshAction>,
    action: Option<Action>,
    ws_action: Option<WsAction>,
    /// View pressed this frame (becomes the active one).
    pressed_view: Option<usize>,
    /// View whose tab ✕ was pressed this frame.
    closed_view: Option<usize>,
    /// Slots of the views on screen (the layout itself is out of the app while drawing).
    open: Vec<usize>,
    /// Views alone in their place: drawn over their tab row, the tab as a name tag.
    lone: [bool; MAX_VIEWS],
    /// Where egui_dock put those views' tabs this frame (`on_tab_button`, before the view).
    tags: [Option<dock::ViewTag>; MAX_VIEWS],
    /// The tab shown in each place, read before drawing: these get the underline.
    shown: Vec<Pane>,
    /// The views on screen in reading order (OPEN EDITORS groups) and what a click there asked.
    order: Vec<usize>,
    ed_action: Option<crate::ui::explorer::open_editors::EditorAction>,
}

impl Tabs<'_> {
    /// A 3D view's tab text: its file name ("…" while reading).
    fn view_title(&self, k: usize) -> Option<String> {
        let label = self.app.view_label(k, &self.open)?;
        Some(if self.app.views[k].loading.is_some() { format!("{label} …") } else { label })
    }
}

impl egui_dock::TabViewer for Tabs<'_> {
    type Tab = Pane;

    /// A 3D view's tab shows its file name ("…" while reading).
    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        let Pane::View(k) = *tab else { return RichText::new(tab.title()).family(self.title_family.clone()).size(11.5).into() };
        self.view_title(usize::from(k)).unwrap_or_else(|| tab.title().to_owned()).into()
    }

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        egui::Id::new(("pane", *tab))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
        let app = &mut *self.app;
        if let Some(regions) = &mut app.shot_regions {
            if Pane::PANELS.contains(tab) {
                let name = if *tab == Pane::Selected { "Selected Marker" } else { tab.title() };
                regions.record(name, ui.available_rect_before_wrap().intersect(ui.clip_rect()));
            }
        }
        let _span=crate::platform::bench_timing::span_view(match *tab {
            Pane::View(_) => "3D 화면",
            Pane::Selected => "선택 마커",
            _ => tab.title(),
        },Some(if let Pane::View(k)=*tab{usize::from(k)}else{app.active}));
        if app.dirty_prompt.is_some() { ui.disable(); }
        let key_target = match *tab {
            Pane::View(slot) => key_focus::Target::Markers(usize::from(slot)),
            Pane::Graph => key_focus::Target::GraphTools(app.active),
            Pane::Comments => key_focus::Target::Comments,
            _ => key_focus::Target::Blocked,
        };
        key_focus::region(ui, ui.available_rect_before_wrap(), key_target);
        if *tab == Pane::Anatomy {
            app.anatomy_tab(ui);
            return;
        }
        if self.open.is_empty() && !matches!(tab, Pane::Empty | Pane::LayoutTabs | Pane::Explorer) {
            crate::ui::empty::panel(ui, *tab);
            return;
        }
        match tab {
            Pane::LayoutTabs => return,
            Pane::Empty => {
                let body = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_min_max(body.min - egui::vec2(0.0, dock::TAB_H), body.max);
                crate::ui::empty::editor_at(ui, rect);
                if let Some(file) = egui::DragAndDrop::payload::<explorer::FileDrag>(ui.ctx()) {
                    let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p)
                        && ui.ctx().layer_id_at(p).map_or(true, |layer| layer == ui.layer_id()));
                    if hovered {
                        ui.painter().rect_filled(rect, 0.0, theme::DROP_FILL);
                        ui.painter().rect_stroke(rect.shrink(1.0), 0.0, egui::Stroke::new(1.5, theme::ACTIVE_VIEW));
                        if ui.input(|i| i.pointer.any_released()) {
                            app.file_drop = Some((app.active, dock::DropZone::Center, file.0.clone()));
                        }
                    }
                }
                return;
            }
            Pane::View(k) => {
                let k = usize::from(*k);
                if !self.lone[k] {
                    // File tab row: its bottom line runs past the last tab to the row's end.
                    let body = ui.max_rect();
                    let mut row = ui.painter().clone();
                    row.set_clip_rect(egui::Rect::from_min_max(egui::pos2(body.left(), body.top() - 1.0), egui::pos2(body.right(), body.top())));
                    dock::paint_file_row_line(&row, body);
                }
                let tag = self.tags[k].take();
                if app.scene_tab(ui, k, self.open.len() > 1, tag) {
                    self.pressed_view = Some(k);
                }
                return;
            }
            Pane::Explorer => {
                // OPEN EDITORS on top (`ui/explorer/open_editors.rs`), the WORKSPACE tree under it.
                let groups = app.editor_groups(&self.order);
                app.editor_selection.retain(&crate::ui::explorer::open_editors::displayed_rows(&groups));
                if let Some(a) = crate::ui::explorer::open_editors::show(ui, &groups, app.workspace.is_full(), &mut app.explorer.editors_collapsed, &app.editor_selection) {
                    self.ed_action = Some(a);
                }
                let current = app.view().remote.as_ref().and_then(|l| app.workspace.key_for_remote(l)).or_else(|| app.view().target().map(Path::to_path_buf));
                // Other open files: the other views' files and every laid-over file.
                let mut others: Vec<PathBuf> = self
                    .open
                    .iter()
                    .copied()
                    .filter(|&k| k != app.active)
                    .filter_map(|k| app.views[k].remote.as_ref().and_then(|l| app.workspace.key_for_remote(l)).or_else(|| app.views[k].target().map(Path::to_path_buf)))
                    .collect();
                others.extend(self.open.iter().flat_map(|&k| app.views[k].overlay_paths().map(Path::to_path_buf).collect::<Vec<_>>()));
                let revealing = app.explorer.reveal.is_some().then(|| app.explorer.folds().0.clone());
                let open_files: Vec<_> = groups.iter().flat_map(|g| &g.entries).map(|e| e.path.clone()).collect();
                let scoped = app.folder_find.as_ref().map(|f| explorer::ScopedRows { dir: &f.dir,
                    needle: &f.needle, found: &f.found, running: app.folder_find_running(), capped: f.cut });
                let options = explorer::MenuOptions {
                    overlay: app.view().data.is_some(),
                    beside: self.open.len() < MAX_VIEWS,
                    open_files: &open_files,
                    scoped,
                };
                // WORKSPACE keeps its existing height when short; a long tree reserves room
                // for the SSH section, so all three section headers remain reachable.
                let available = ui.available_height();
                let reserve = crate::ui::explorer::ssh::desired_height(&app.ssh).min((available * 0.7).max(22.0));
                let workspace_h = (available - reserve).max(26.0);
                let max = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), workspace_h));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(max), |ui| {
                    if let Some(a) = explorer::show(ui, &mut app.workspace, current.as_deref(), &others, &mut app.explorer, &mut app.ssh, options) {
                        self.ws_action = Some(a);
                    }
                });
                self.ssh_actions = app.ssh_section(ui);
                // Folders the Explorer expanded to show the open file are no action of their own
                // (a folder added in the same frame still is).
                if let Some(before) = revealing.filter(|_| app.explorer.reveal.is_none()) {
                    let added: Vec<PathBuf> = app.explorer.folds().0.difference(&before).cloned().collect();
                    app.history.absorb_expanded(added);
                }
                return;
            }
            Pane::Comments => {
                // Leave enough room for the toolbar and list inside a short dock.
                if ui.available_height() < 200. {
                    egui::ScrollArea::vertical().id_salt("compact_comments").show(ui, |ui| {
                        ui.set_height(200.);
                        app.comments_tab(ui);
                    });
                } else {
                    app.comments_tab(ui);
                }
                return;
            }
            Pane::Markersets => {
                app.markersets_tab(ui);
                return;
            }
            Pane::Labels | Pane::Labeling => {
                app.labeling_tab(ui);
                return;
            }
            Pane::EditTools => {
                app.edit_tools_tab(ui);
                return;
            }
            _ => {}
        }
        let v = &mut app.views[app.active];
        let Some(d) = &v.data else {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Open a take to start.").color(theme::TEXT_DIM));
            });
            return;
        };
        let frame = v.pb.frame;
        let action = match tab {
            Pane::Selected => {
                ui.add_space(4.0);
                panels::selected_pane(ui, d, frame, &v.selected, v.primary, v.measurement(app.settings.scene.measurements))
            }
            Pane::Graph => {
                // `--device-pane-size`: only this much of the pane.
                let action = if let Some(size) = crate::model::graph_cells::PROBE.get().and_then(|p| p.pane) {
                    let rect = egui::Rect::from_min_size(ui.cursor().min, size.into());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| app.graph_tab(ui)).inner
                } else {
                    app.graph_tab(ui)
                };
                if let Some(action) = action {
                    self.action = Some(action);
                }
                return;
            }
            Pane::Empty | Pane::LayoutTabs | Pane::View(_) | Pane::Explorer | Pane::Comments | Pane::Labels | Pane::Labeling | Pane::Markersets | Pane::EditTools | Pane::Devices | Pane::Anatomy => None,
        };
        if action.is_some() {
            self.action = action;
        }
    }

    /// Every 3D view can close; the empty editor is a permanent layout placeholder.
    fn closeable(&mut self, tab: &mut Pane) -> bool {
        self.app.dirty_prompt.is_none() && !matches!(tab, Pane::Empty | Pane::LayoutTabs)
    }

    fn on_close(&mut self, tab: &mut Pane) -> bool {
        if self.app.dirty_prompt.is_some() { return false; }
        if let Pane::View(k) = tab {
            // The app closes it after drawing (remember spot, free the file).
            self.closed_view = Some(usize::from(*k));
            return false;
        }
        true
    }

    /// 3D views stay in the main window.
    fn allowed_in_windows(&self, tab: &mut Pane) -> bool {
        !matches!(tab, Pane::View(_) | Pane::Empty | Pane::LayoutTabs)
    }

    /// 3D view and Explorer paint their own background.
    fn clear_background(&self, tab: &Pane) -> bool {
        !matches!(tab, Pane::View(_) | Pane::Empty | Pane::Explorer)
    }

    /// 3D views have file tabs (the active view's is bright), the other panes a plain title.
    /// 3D view and Explorer fill their tab edge to edge (no margin).
    fn tab_style_override(&self, tab: &Pane, global: &egui_dock::TabStyle) -> Option<egui_dock::TabStyle> {
        let mut s = match tab {
            Pane::View(k) => dock::view_tab_style(global, usize::from(*k) == self.app.active),
            _ => dock::panel_tab_style(global),
        };
        if matches!(tab, Pane::View(_) | Pane::Empty | Pane::Explorer) {
            s.tab_body.inner_margin = egui::Margin::ZERO;
        }
        Some(s)
    }

    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
        let shown = self.shown.contains(tab);
        let closeable = self.closeable(tab);
        // Clipped to the visible part of the tab (the row scrolls when tabs do not fit).
        let edge = response.ctx.layer_painter(response.layer_id).with_clip_rect(response.interact_rect);
        let Pane::View(k) = *tab else {
            if Pane::PANELS.contains(tab) {
                dock::paint_pane_title_edge(&edge, response.rect, shown, closeable);
            }
            return;
        };
        let k = usize::from(k);
        self.app.view_tag_input(k, response);
        self.app.record_overlay_menu_shot(k, response.rect.center());
        if self.lone[k] {
            let label = self.view_title(k).unwrap_or_else(|| tab.title().to_owned());
            self.tags[k] = Some(dock::ViewTag { rect: response.rect, label, hovered: response.hovered(), dragged: response.dragged() });
        } else {
            dock::paint_file_tab_edge(&edge, response.rect, shown, closeable);
        }
        if !self.lone[k] {
            if let Some(order) = self.app.view_pick_order(k) {
                dock::paint_view_pick(&response.ctx.layer_painter(response.layer_id), response.rect, order);
            }
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Pane,
        _surface: egui_dock::SurfaceIndex, _node: egui_dock::NodeIndex) {
        if let Pane::View(slot) = *tab {
            self.app.view_overlay_menu(ui, usize::from(slot));
        }
    }

    fn scroll_bars(&self, tab: &Pane) -> [bool; 2] {
        match tab {
            Pane::Selected => [false, true],
            _ => [false, false],
        }
    }
}

/// Ends the graphs' work budget of a frame (`graph::end_frame`) however `frame` returns.
struct GraphFrame;

impl Drop for GraphFrame {
    fn drop(&mut self) {
        graph::end_frame();
    }
}

fn comment_write_failed(reason: &str) -> String {
    format!("Comment를 파일에 저장하지 못했어요. 쓴 내용은 화면에 남아 있어요.\n파일을 닫을 때 Save를 누르면 다시 저장해요.\n이유: {reason}")
}

impl TakViewerApp {
    fn orbit_frame(&mut self, ctx: &egui::Context) -> bool {
        let Some(drag) = self.orbit.as_ref() else { return false; };
        if drag.slot != self.active || self.views.iter().any(|v| v.pb.playing)
            || !drag.accepts(ctx) { return false; }
        let Some(background) = &drag.background else { return false; };
        let slot = drag.slot;
        let view = &mut self.views[slot];
        let Some(data) = view.data.as_deref() else { return false; };
        let frame = data.display_frame(view.pb.frame);
        let scene = &self.settings.scene;
        let measurement = view.measurement(scene.measurements && !view.is_ssh_preview());
        let layers = scene::Layers {
            anatomy: view.anatomy.as_ref().filter(|a| scene.anatomy && a.file_id == view.file_id
                && a.frame_index == frame),
            ..Default::default()
        };
        let com = scene.center_of_mass.then(|| self.com.frame(slot, view.file_id, frame)).flatten();
        ctx.graphics_mut(|layers| *layers = background.clone());
        let mut ui = egui::Ui::new(ctx.clone(), drag.layer, drag.owner.with("orbit"),
            egui::UiBuilder::new().max_rect(drag.rect));
        let response = ui.interact(drag.rect, drag.owner, egui::Sense::click_and_drag());
        scene::show_response(&mut ui, response, drag.rect, drag.tag, &drag.covers,
            Some(data), frame, &mut view.cam, scene, &view.selected, view.primary, measurement,
            view.plate, None, false, None, layers, com);
        draw_marker_gaps(self.anatomy_driver.as_ref(), view, scene, frame, None, drag.rect, false, ui.painter());
        ctx.graphics_mut(|layers| {
            let list = layers.entry(drag.layer);
            for item in &drag.foreground { list.add(item.clip_rect, item.shape.clone()); }
        });
        true
    }

    /// One UI frame. Called by the window backend (`eframe::App::update`) and by `--headless`.
    pub fn frame(&mut self, ctx: &egui::Context) {
        self.log_frame_begin(ctx);
        if self.orbit_frame(ctx) {
            self.log_frame_end(ctx);
            return;
        }
        self.orbit = None;
        if self.updater.poll() {
            self.exit_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.updater.restarting() {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            self.updater.show(ctx, self.others_open, false, None);
            return;
        }
        // A subsequent frame starts only after the preceding frame was handed to the
        // renderer. A repeated sizing pass instead replaces the previous pass's candidates.
        if ctx.output(|output| output.num_completed_passes == 0) {
            for paint in self.painted_markers.drain(..) {
                if let Some(request) = paint.finish() { self.ssh.markers_painted(request); }
            }
        } else {
            self.painted_markers.clear();
        }
        self.route_escape(ctx);
        self.poll_comment_types(ctx);
        // Clip rectangles still constrain every painter. Avoid rescanning all vertices of
        // already-built graph meshes in egui's additional coarse tessellation culling.
        ctx.tessellation_options_mut(|options| options.coarse_tessellation_culling = false);
        for (slot, view) in self.views.iter_mut().enumerate() {
            view.comment_marker_draft = self.comment_edit.as_ref().is_some_and(|edit|
                edit.field == Field::Markers && edit.slot == slot && edit.file_id == view.file_id);
        }
        let initial_focus = match self.dock.find_active_focused().map(|(_, pane)| *pane) {
            Some(Pane::View(slot)) => key_focus::Target::Scene(usize::from(slot)),
            Some(Pane::Graph) => key_focus::Target::Markers(self.active),
            Some(Pane::Comments) => key_focus::Target::Comments,
            _ => key_focus::Target::Blocked,
        };
        let hotkey_open = self.hotkey_window.open;
        if hotkey_open && self.dirty_prompt.is_none() {
            self.hotkey_window.read_keys(ctx);
        }
        key_focus::begin_frame(ctx, hotkey_open || self.capture.is_some() || self.dirty_prompt.is_some()
            || self.hold.is_some() || self.comment_edit.is_some() || self.typing(ctx) || self.layout_strip.is_renaming()
            || self.c3d_window.is_some() || self.scene_marker_menu.is_open(), initial_focus);
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.remember_graph_press(ctx);
        }
        let now = ctx.input(|i| i.time);
        self.layout_time = now;
        if !self.no_persist && !self.exit_approved && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_exit(ctx);
        }
        // v0.27.0 speed fix: the graphs' building and thinning share a budget per frame
        // (`graph::spend`; the passes of one frame have the same input time); none outside this
        // frame (`GraphFrame`). A picture run (`--screenshot`, `--capture`, menu capture) has no
        // budget: no one watches its frames, and its pictures come in the same frames as before
        // (later frames would put the text's glyphs in the font atlas in another order, which
        // moves edge pixels of text by 1/255). `--bench` has the budget, as a window.
        let budget = (self.auto.is_none() && self.capture.is_none()).then_some(graph::FRAME_WORK);
        self.graph_put_off = graph::start_frame(now.to_bits(), budget);
        let _graph_frame = GraphFrame;
        self.watch_other_windows(ctx);

        if ctx.input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty())
            || !self.desktop_hover.paths.is_empty() || self.desktop_hover.position.is_some() {
            self.read_desktop_drop(ctx);
        }
        let global_keys = !hotkey_open && !self.typing(ctx) && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()
            && self.capture.is_none() && !self.scene_marker_menu.is_open()
            && !crate::ui::explorer::menu::is_open(ctx)
            && !ctx.input(|input| input.key_down(Key::M)) && !ctx.memory(|m| m.any_popup_open());
        if global_keys && exact_key(ctx, Key::O, true, true, false) {
            self.pick_folder();
        }
        if global_keys && exact_key(ctx, Key::O, true, false, false) {
            self.pick_file(ctx, false);
        }
        if global_keys && exact_key(ctx, Key::L, true, false, false) {
            self.open_path_dialog();
        }
        let tab_keys = global_keys && self.capture.is_none();
        if tab_keys && exact_key(ctx, Key::T, true, true, false) { self.reopen_layout_item_with_context(ctx); }
        if tab_keys && exact_key(ctx, Key::T, true, false, false) { self.new_layout_tab(); }
        if tab_keys && (exact_key(ctx, Key::Tab, true, true, false) || exact_key(ctx, Key::PageUp, true, false, false)) {
            self.step_layout_tab(-1);
        }
        if tab_keys && (exact_key(ctx, Key::Tab, true, false, false) || exact_key(ctx, Key::PageDown, true, false, false)) {
            self.step_layout_tab(1);
        }
        if tab_keys && key_focus::target(ctx) != key_focus::Target::Workspace
            && !ctx.input(|i| i.pointer.any_pressed()) && exact_key(ctx, Key::F2, false, false, false) {
            if let Some(id) = self.layout_tabs.active_id() { self.layout_strip.begin_rename(&self.layout_tabs, id); }
        }
        // Side toggles (VS Code keys). Ctrl+Alt+B first: Ctrl+B also matches it.
        for (key, alt, side) in [(Key::B, true, Side::Right), (Key::B, false, Side::Left), (Key::J, false, Side::Bottom)] {
            if global_keys && exact_key(ctx, key, true, false, alt) && self.capture.is_none() {
                self.toggle_side(side);
            }
        }
        if global_keys {
            if exact_key(ctx, Key::PageDown, false, false, false) {
                self.step_file(ctx, 1);
            }
            if exact_key(ctx, Key::PageUp, false, false, false) {
                self.step_file(ctx, -1);
            }
        }

        // Folder listings finished? Changes the folder watcher found on disk swap in here too;
        // then the watcher gets the folders shown expanded (only when they changed) and whether
        // the window is minimized (no re-reading then; egui `None` = not minimized).
        self.workspace.poll();
        self.workspace.poll_remote(&mut self.ssh);
        if self.workspace.is_watching() {
            let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
            self.workspace.set_minimized(minimized);
            explorer::keep_watch(&mut self.explorer, &mut self.workspace);
        }
        if self.workspace.is_loading() || self.ssh.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if !hotkey_open && self.labeling_reorder && self.dirty_prompt.is_none() && self.hold.is_none()
            && self.comment_edit.is_none() && !self.scene_marker_menu.is_open()
            && exact_key(ctx, Key::Escape, false, false, false)
        {
            self.log_action("label_reorder", "Finished label order editing", || serde_json::json!({"enabled": false}));
            self.labeling_reorder = false;
            ctx.memory_mut(|memory| memory.close_popup());
            egui::DragAndDrop::clear_payload(ctx);
        } else if !hotkey_open && self.ssh.is_busy() && !matches!(key_focus::target(ctx), key_focus::Target::Workspace | key_focus::Target::Editors)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.log_action("ssh", "Canceled SSH work", || serde_json::json!({"command": "Cancel"}));
            self.ssh.cancel_all();
        }
        // Background loads: markers ready? Then force plates / EMG.
        self.start_next_launch_tab(ctx);
        self.poll_loads(ctx);
        self.prune_view_picks();
        for path in std::mem::take(&mut self.pending_shared_promotions) { self.promote_shared_waiter(ctx, &path); }
        self.poll_hidden_file_work(ctx);
        self.poll_marker_jobs(ctx);
        if ctx.output(|output| output.num_completed_passes == 0) {
            self.advance_pattern_preparation(ctx);
        }
        self.poll_marker_saves(ctx);
        self.poll_overlay_marker_work(ctx);
        self.poll_hidden_marker_work(ctx);
        for slot in self.open_views() { self.views[slot].sync_shared(); }
        self.apply_startup_views(now);
        self.poll_exit_wait(ctx);
        self.update_body_values(ctx);

        self.apply_ssh_demo(ctx);
        if !self.poll_command_output(ctx) {
            self.drive_auto_shot(ctx, now);
            self.drive_capture(ctx, now);
        }
        self.explorer.progress.begin_frame();
        self.ssh.begin_progress_frame();
        self.poll_explorer_progress(ctx);
        if let Some(note) = self.pending_graph_refusal.take() {
            self.takm_note = Some(note);
        }
        // A cell edit of the COMMENTS pane first (its Enter / Esc), then `M` held (comment while
        // watching): its Esc and its key-up come before the rest.
        // The type strip closes on the next action elsewhere (it uses nothing up).
        self.type_strip_input(ctx);
        if !hotkey_open {
            if self.capture.is_none() {
                self.comment_edit_keys(ctx);
            }
            self.handle_hold(ctx);
            if self.capture.is_none() {
                self.handle_keys(ctx, now);
            }
        }
        if global_keys && exact_key(ctx, Key::S, true, true, false) {
            self.start_menu_capture();
        }
        self.log_playback_edges(ctx);
        // A reverse-playback screenshot holds its initial frame for a repeatable picture.
        if !self.auto.as_ref().is_some_and(|shot| shot.reverse_playing && shot.stage > 0) {
            // Every view plays on its own (no frame matching between views).
            for k in self.open_views() {
                let pb = &mut self.views[k].pb;
                let before = pb.frame;
                if pb.tick(now) || pb.playing {
                    ctx.request_repaint();
                }
                self.log_playback_tick(k, before);
            }
        }
        self.close_hold_on_wrap(ctx);
        if (self.settings.scene.anatomy && (self.auto.is_some() || self.capture.is_some()
            || self.marker_ui[self.active].pattern_painted_file == Some(self.views[self.active].file_id)))
            || (!self.settings.scene.anatomy && self.anatomy_driver.is_some()) {
            self.update_anatomy(ctx);
            #[cfg(windows)]
            if self.auto.is_none() && self.capture.is_none() && self.settings.scene.anatomy {
                let v = self.view();
                if let Some(scene) = &v.anatomy {
                    scene.measure_device(ctx, v.cam.view(v.scene_rect), v.scene_rect);
                }
            }
        }
        self.settings.speed = self.view().pb.speed;
        // Keys above may have changed the cells or the names in them.
        self.settle_cell_focus(ctx, false);
        self.refresh_graph_start();
        self.dirty_dialog(ctx);

        self.give_escape(ctx);
        self.menu_bar(ctx);
        self.status_bar(ctx);

        if self.capture.is_none() && !dock::has(&self.dock, Pane::LayoutTabs) {
            dock::ensure_layout_strip(&mut self.dock, self.active as u8);
        }
        dock::size_layout_strip(&mut self.dock);

        // Panes (Explorer, 3D views, Labels, graph, devices): tabs that can be dragged anywhere.
        // A copy is drawn so the tabs can use the rest of the app. `self.dock` keeps the real
        // panels meanwhile: a click in a panel records undo steps right away, and those compare
        // and store the layout. It takes the drawn copy (tab moves, sizes) afterwards.
        let open = self.open_views();
        // Only views drawn this frame have a place on screen (a view behind another tab has none).
        for v in &mut self.views {
            v.scene_rect = egui::Rect::NOTHING;
            v.graph_rect = None;
            v.plate_rect = None;
        }
        let mut lone = [false; MAX_VIEWS];
        for k in dock::lone_views(&self.dock) {
            if let Some(l) = lone.get_mut(usize::from(k)) {
                *l = true;
            }
        }
        let order = dock::views_reading_order(&self.dock).into_iter().map(usize::from).collect();
        // A dock tab let go over the layout tab row (whole_layout_strip) is no dock move. Keep the
        // layout as it was before egui_dock moves the pane, then a 3D view becomes its own tab.
        if let Some(pane) = ctx.dragged_id().and_then(|id| dock::dragged_pane(&self.dock, id)) {
            self.dock_drag = Some(pane);
        }
        let strip_drop = dock::layout_strip_rect(&self.dock).filter(|strip| ctx.input(|i| i.pointer.any_released()
            && i.pointer.interact_pos().is_some_and(|p| strip.contains(p))));
        let dock_before = strip_drop.and(self.dock_drag).map(|pane| (pane, self.dock.clone()));
        let mut dock_state = self.dock.clone();
        let style = dock::style(&ctx.style());
        let dock_enabled = self.dirty_prompt.is_none();
        let shown = dock::shown_tabs(&dock_state);
        let mut tabs = Tabs { title_family: theme::title_family(ctx), app: self, ssh_actions: Vec::new(), action: None, ws_action: None, pressed_view: None, closed_view: None, open, lone, tags: Default::default(), shown, order, ed_action: None };
        let area = egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                if !dock_enabled { ui.disable(); }
                let _span=crate::platform::bench_timing::span("egui.dock_layout");
                DockArea::new(&mut dock_state)
                    .id(egui::Id::new("panes"))
                    .style(style)
                    .show_add_buttons(false)
                    .show_window_close_buttons(dock_enabled)
                    .show_inside(ui, &mut tabs);
            })
            .response
            .rect;
        let (action, ws_action) = (tabs.action.take(), tabs.ws_action.take());
        let (pressed_view, closed_view) = (tabs.pressed_view, tabs.closed_view);
        let ed_action = tabs.ed_action.take();
        let ssh_actions = std::mem::take(&mut tabs.ssh_actions);
        // GRAPH left the screen, or shows another view, with a menu open: nothing would close it,
        // and an open menu keeps every key.
        let graph_drawn = (0..MAX_VIEWS).find(|&k| !self.views[k].graph.hidden(ctx));
        if std::mem::replace(&mut self.graph_drawn, graph_drawn).is_some_and(|was| Some(was) != graph_drawn) {
            ctx.memory_mut(|memory| memory.close_popup());
        }
        for view in &mut self.views {
            if view.graph.hidden(ctx) { view.graph.off_screen(); }
        }
        let graph_was_front = dock::graph_in_front(&self.dock);
        let drawn = std::mem::replace(&mut self.dock, dock_state);
        self.dock_area = area;
        // Closed by their × (or their window's), or from the tab's menu.
        if dock_before.is_none() && Pane::PANELS.iter().any(|p| dock::has(&drawn, *p) && !dock::has(&self.dock, *p)) {
            self.panels_closed(&drawn);
        }
        // Its tab clicked: room for it, and the floating graph goes or comes.
        if dock::graph_in_front(&self.dock) != graph_was_front {
            let places = self.settings.panel_places.get_or_insert_default();
            dock::widen_first_look(&mut self.dock, places.get(Pane::Graph), area);
            if !graph_was_front && places.get(Pane::Graph) == Some(&dock::PanelPlace::BesideExplorer) { places.take(Pane::Graph); }
            ctx.request_repaint();
        }
        let mut view_to_new_tab = None;
        if let Some((pane, before)) = dock_before {
            self.dock = before;
            if let Pane::View(k) = pane { view_to_new_tab = Some(usize::from(k)); }
        }
        if !ctx.input(|i| i.pointer.any_down()) { self.dock_drag = None; }
        if let Some(rect) = dock::layout_strip_rect(&self.dock).filter(|_| self.capture.is_none()) {
            if let Some(regions) = &mut self.shot_regions {
                regions.record("Layout Tabs", rect);
            }
            let actions = egui::Area::new(egui::Id::new("whole_layout_strip"))
                // Command screenshots need the final tab colors even on a fast first load.
                .fade_in(self.auto.is_none())
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.set_min_width(rect.width());
                    ui.set_max_width(rect.width());
                    key_focus::region(ui, rect, key_focus::Target::Blocked);
                    let rename_shortcut = key_focus::target(ctx) != key_focus::Target::Workspace
                        && !ctx.input(|i| i.pointer.any_pressed()) && !crate::ui::explorer::menu::is_open(ctx);
                    ui.add_enabled_ui(self.dirty_prompt.is_none(), |ui|
                        self.layout_strip.show(ui, &self.layout_tabs, rename_shortcut)).inner
                }).inner;
            for action in actions { self.layout_strip_action(ctx, action); }
        } else {
            self.layout_strip.wheel.clear_region();
        }
        // A click on a view's tab or inside a view makes it the active one.
        let focused = self.dock.find_active_focused().map(|(_, t)| *t);
        if self.dirty_prompt.is_none() && focused != self.focused_tab {
            self.focused_tab = focused;
            if let Some(Pane::View(k)) = focused {
                self.activate(usize::from(k));
            }
        }
        if let Some(k) = pressed_view.filter(|_| self.dirty_prompt.is_none()) {
            if k != self.active {
                self.activate(k);
            }
        }
        if let Some(k) = closed_view {
            self.close_view(k);
        }
        if let Some(k) = view_to_new_tab {
            self.move_view_to_new_tab(ctx, k);
        }
        if std::mem::take(&mut self.graph_to_panel) {
            self.set_graph_float(false);
        }
        self.after_comments_tab(now, ctx);
        // A type clicked on the strip: that type for its comment, and the strip closes.
        if let Some(t) = self.strip_pick.take() {
            // Kept open while its text is being typed.
            let strip = if self.strip_writing() { self.type_strip.clone() } else { self.type_strip.take() };
            if let Some(s) = strip.filter(|s| !s.shot) {
                if self.views[s.slot].file_id == s.file_id {
                    self.set_comment_type(ctx, s.slot, s.id, &t);
                }
            }
        }
        if self.type_strip.as_ref().and_then(|s| s.note.as_ref()).is_some_and(|n| n.store) {
            self.finish_strip_note(ctx);
        }
        let deck_action = self.deck_action.take().filter(|_| self.dirty_prompt.is_none());
        match deck_action {
            Some((slot, DeckAction::MakeComment)) => self.make_comment(ctx, slot),
            Some((slot, DeckAction::DeleteComment(id))) => self.delete_comment(ctx, slot, id),
            Some((_, DeckAction::GotoComment(_))) | None => {}
        }
        self.apply(action, now);
        if let Some((slot, uid)) = self.marker_click.take().filter(|_| self.dirty_prompt.is_none()) { self.label_sample(ctx, slot, uid); }
        self.apply_scene_marker_menu(ctx);
        if let Some(a) = ws_action {
            self.explorer_action(ctx, a);
        }
        if let Some(a) = ed_action {
            self.editor_action(ctx, a);
        }
        let probe_row = self.ssh_probe_row.take();
        for action in ssh_actions.into_iter().chain(probe_row) {
            self.remote_action(ctx, action);
        }
        // A name tag of a laid-over view clicked (plan step 7): hide / show, ✕ = take it off.
        // (The press on the tag chose its view above, `pressed_view`.)
        if std::mem::take(&mut self.apply_view_overlays) { self.lay_picked_views(ctx); }
        if let Some((slot, which, close)) = self.overlay_click.take() {
            self.name_tag_click(slot, which, close);
        }
        // Explorer file being dragged: its name follows the pointer.
        if let (Some(file), Some(p)) = (egui::DragAndDrop::payload::<explorer::FileDrag>(ctx), ctx.pointer_hover_pos()) {
            let name = file.0.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("file_drag")));
            let galley = painter.layout_no_wrap(name, egui::FontId::proportional(13.0), theme::TEXT);
            let r = egui::Rect::from_min_size(p + egui::vec2(14.0, 10.0), galley.size() + egui::vec2(16.0, 8.0));
            painter.rect_filled(r, 4.0, theme::PANEL_BG);
            painter.rect_stroke(r, 4.0, egui::Stroke::new(1.0_f32, theme::ACTIVE_VIEW));
            painter.galley(r.min + egui::vec2(8.0, 4.0), galley, theme::TEXT);
        }
        if let Some((slot, zone, path)) = self.file_drop.take() {
            egui::DragAndDrop::clear_payload(ctx);
            self.drop_file(ctx, slot, zone, path);
        }
        let label = self.view().data.as_ref().and_then(|_| self.view_label(self.active, &self.open_views()));
        let title = crate::platform::version::window_title(label.as_deref());
        if title != self.title_shown {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_shown = title;
        }

        if let Some(e) = self.error.clone() {
            let mut open = true;
            egui::Window::new("파일을 열 수 없어요").open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).show(ctx, |ui| {
                ui.label(e);
            });
            if !open {
                self.error = None;
            }
        }
        if self.show_warnings {
            let mut open = true;
            egui::Window::new("Read Warnings").id(egui::Id::new("읽기 경고")).open(&mut open).default_width(520.0).show(ctx, |ui| {
                if let Some(d) = &self.views[self.active].data {
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for w in &d.take.warnings {
                            ui.label(w);
                        }
                    });
                }
            });
            self.show_warnings = open;
        }
        if let Some(mut text) = self.path_input.take() {
            let mut open = true;
            let mut submit = false;
            let locked = self.dirty_prompt.is_some();
            let (focus, name) = (&mut self.path_focus, &mut self.path_name);
            egui::Window::new("Open by Path").id(egui::Id::new("경로로 열기")).open(&mut open).collapsible(false).default_width(620.0).show(ctx, |ui| {
                if locked { ui.disable(); }
                let (instruction, example) = if cfg!(target_os = "macos") {
                    ("Paste a file or folder path.", "Example: /Users/your-name/Documents/session.takm")
                } else {
                    ("Paste a file or folder path. WSL paths work too.",
                    "Example: /home/user/workspace/tak-viewer · /mnt/c/Users/User/… · \\\\wsl.localhost\\Ubuntu\\… · C:\\…")
                };
                ui.label(instruction);
                ui.label(RichText::new(example).small().color(theme::TEXT_DIM));
                let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
                if !locked && std::mem::take(focus) {
                    resp.request_focus();
                }
                let enter = |ui: &egui::Ui| ui.input(|i| i.key_pressed(Key::Enter));
                if resp.lost_focus() && enter(ui) {
                    submit = true;
                }
                if !text.trim().is_empty() {
                    let p = workspace::resolve_path(&text);
                    let (kind, color) = if p.is_dir() {
                        ("Folder · Add to Workspace", theme::LABEL_TRACKED)
                    } else if p.is_file() {
                        ("File · Open now", theme::LABEL_TRACKED)
                    } else {
                        ("찾을 수 없어요", theme::WARN)
                    };
                    ui.label(RichText::new(format!("{}  ({kind})", p.display())).color(color));
                    if p.is_dir() {
                        // Optional display name for the saved folder (the folder keeps its name).
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Display Name (Optional)");
                            let r = ui.add(egui::TextEdit::singleline(name).hint_text(workspace::folder_name(&p)).desired_width(280.0));
                            if r.lost_focus() && enter(ui) {
                                submit = true;
                            }
                        });
                        ui.label(
                            RichText::new("Leave blank to use the folder name. Use the pencil to rename it later.")
                                .small()
                                .color(theme::TEXT_DIM),
                        );
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Open").clicked() {
                        submit = true;
                    }
                });
            });
            if submit && !text.trim().is_empty() {
                let p = workspace::resolve_path(&text);
                if p.is_dir() {
                    let name = std::mem::take(&mut self.path_name);
                    if self.open_workspace(p.clone()) && !name.trim().is_empty() {
                        self.workspace.set_name(&p, &name);
                    }
                } else if p.exists() {
                    self.open_any(ctx, p);
                } else {
                    self.error = Some(format!("경로를 찾을 수 없어요:\n{}", p.display()));
                }
            } else if open {
                self.path_input = Some(text);
            }
        }
        if let Some((dir, lines)) = self.capture_done.clone() {
            let mut open = true;
            egui::Window::new("Captures Saved").id(egui::Id::new("캡처를 저장했어요")).open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
                for l in &lines {
                    ui.label(l);
                }
                if let Some(dir) = &dir {
                    ui.horizontal(|ui| {
                        if ui.button("Open Folder").clicked() {
                            self.log_action("capture_open_folder", "Opened capture folder", ||
                                serde_json::json!({"folder": action_log::path_text(dir)}));
                            #[cfg(target_os = "macos")]
                            match std::process::Command::new("/usr/bin/open").arg(dir).spawn() {
                                Ok(mut child) => {
                                    std::thread::spawn(move || {
                                        let _ = child.wait();
                                    });
                                }
                                Err(error) => self.notice = Some(format!("캡처 폴더를 열 수 없어요. {error}")),
                            }
                            #[cfg(not(target_os = "macos"))]
                            let _ = std::process::Command::new("explorer").arg(dir).spawn();
                        }
                        if let Some(w) = workspace::to_wsl_path(dir) {
                            if ui.button("Copy WSL Path").clicked() {
                                ctx.output_mut(|o| o.copied_text = w);
                            }
                        }
                    });
                }
            });
            if !open {
                self.capture_done = None;
            }
        }
        if let Some(msg) = self.notice.clone() {
            let mut open = true;
            egui::Window::new("Notice").id(egui::Id::new("알림")).open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).default_width(460.0).show(ctx, |ui| {
                ui.label(msg);
            });
            if !open {
                self.notice = None;
            }
        }
        if hotkey_open {
            let locked = self.dirty_prompt.is_some();
            let can_edit = eframe::App::persist_egui_memory(self);
            let before = self.action_log.on().then(|| self.settings.comment_hotkeys.clone());
            self.show_settings |= self.hotkey_window.show(
                ctx, area, &self.comment_types.types, &mut self.settings.comment_hotkeys, can_edit, locked,
            );
            if let Some(before) = before.filter(|before| before != &self.settings.comment_hotkeys) {
                self.log_action("hotkey_settings", "Changed Comment shortcuts",
                    || serde_json::json!({"before": before, "after": self.settings.comment_hotkeys}));
            }
        }
        self.show_c3d_export(ctx, area);
        if self.show_settings {
            let names_before = self.settings.channel_names.clone();
            let can_reset_order = !self.settings.marker_orders.is_empty() || !self.settings.marker_order.is_empty();
            let order_summary = if self.view().data.is_some() {
                self.refresh_marker_ui(self.active);
                crate::model::marker_order::summary(&self.marker_ui[self.active].labeling.groups, &self.settings)
            } else {
                Vec::new()
            };
            let mut marker_order_action = None;
            let mut open = true;
            let mut hotkey_opened = false;
            let mut channel_catalog = BTreeMap::<String, (String, usize)>::new();
            let all_views = self.views.iter().chain(
                self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|layout| layout.views.iter()),
            );
            for data in all_views.filter_map(|view| view.data.as_ref()) {
                for (index, device) in data.devices.iter().enumerate().filter(|(_, device)| device.plate.is_none()) {
                    let entry = channel_catalog.entry(device.title.clone()).or_insert_with(|| {
                        let name = data.take.device_names.get(index).and_then(Option::as_ref);
                        let caption = name.cloned().unwrap_or_else(|| format!("Analog device {}", index + 1));
                        (caption, 0)
                    });
                    entry.1 = entry.1.max(device.channels.len());
                }
            }
            let order_preview = self.auto.as_ref()
                .and_then(|shot| shot.output.marker_order.as_ref())
                .is_some_and(|order| order.pane == crate::pictures::shot_output::MarkerOrderPane::Settings);
            let window = egui::Window::new("Settings").id(egui::Id::new("설정")).open(&mut open)
                .fade_in(!order_preview)
                .collapsible(false).resizable(false).default_width(500.0)
                .default_pos(egui::pos2((area.center().x - 250.0).max(area.left()), area.top() + 42.0))
                .vscroll(true).show(ctx, |ui| {
                if self.dirty_prompt.is_some() { ui.disable(); }
                ui.horizontal_wrapped(|ui| {
                    hotkey_opened = ui.button("Hotkey…").clicked();
                    ui.label(RichText::new("Open keyboard shortcuts for Comment types and viewer.").size(11.0).color(theme::TEXT_DIM));
                });
                ui.separator();
                ui.label(RichText::new("Floating Graphs").color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    ui.label("Graph Background");
                    ui.add(egui::Slider::new(&mut self.settings.graph_opacity, 0..=100).suffix(" %"));
                });
                ui.label(RichText::new("0% is clear. 100% hides what is behind. Click the number to type.").small().color(theme::TEXT_DIM));
                ui.add_space(4.0);
                if ui.button(format!("Reset ({}%)", graph_float::DEFAULT_OPACITY)).clicked() {
                    self.settings.graph_opacity = graph_float::DEFAULT_OPACITY;
                }
                self.show_comment_type_settings(ui);
                crate::ui::channel_names::show(ui, channel_catalog, &mut self.settings.channel_names);
                marker_order_action = crate::ui::marker_order::show(ui, &order_summary, can_reset_order);
                if order_preview {
                    ui.scroll_to_cursor_animation(Some(egui::Align::BOTTOM), egui::style::ScrollAnimation::none());
                }
            });
            if let (Some(window), Some(regions)) = (window, &mut self.shot_regions) {
                regions.record("Settings", window.response.rect);
            }
            if names_before != self.settings.channel_names { self.observe(true); }
            match marker_order_action {
                Some(crate::ui::marker_order::Action::GoToLabeling) => {
                    self.start_labeling_reorder();
                    open = false;
                }
                Some(crate::ui::marker_order::Action::UseFileOrder) => self.clear_marker_orders(),
                None => {}
            }
            if hotkey_opened {
                self.log_menu("Settings", "Hotkey…");
                self.hotkey_window.open();
                self.hold = None;
                open = false;
            }
            if !open { self.close_comment_type_settings(); }
            self.show_settings = open;
        }
        if self.show_help {
            crate::ui::help_window::show(ctx, &mut self.show_help, area);
        }
        if self.show_anatomy_about { self.anatomy_about(ctx); }
        let update_preview = self.update_preview();
        let can_restart = self.dirty_prompt.is_none() && self.progress_job.is_none();
        if self.updater.show(ctx, self.others_open, can_restart, update_preview) {
            self.request_exit(ctx);
        }
        if !self.desktop_hover.paths.is_empty() { self.paint_desktop_drop(ctx); }
        if let Some(regions) = &mut self.shot_regions {
            regions.freeze();
        }
        // Current click geometry and higher-priority widgets settle before destructive keys.
        self.end_escape(ctx);
        key_focus::finish_frame(ctx);
        self.settle_cell_focus(ctx, true);
        self.comment_type_hotkey(ctx);
        self.graph_fit_keys(ctx);
        self.comment_list_keys(ctx);
        self.editor_list_keys(ctx);
        self.workspace_list_keys(ctx);
        let focus = key_focus::target(ctx);
        if tab_keys && focus != key_focus::Target::Workspace && !key_focus::keys_blocked(ctx)
            && exact_key(ctx, Key::F2, false, false, false) {
            if let Some(id) = self.layout_tabs.active_id() { self.layout_strip.begin_rename(&self.layout_tabs, id); }
        }
        if global_keys && focus != key_focus::Target::Editors && !key_focus::keys_blocked(ctx)
            && self.view().data.is_some() && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()
            && exact_key(ctx, Key::S, true, false, false) {
            self.save_markers(ctx, self.active, false, false);
        }
        self.marker_focus_keys(ctx);
        self.follow_scene_key(ctx);
        // Last: what a person changed this frame becomes an undo action (`app/history/undo.rs`).
        self.log_frame_end(ctx);
        self.observe_frame(ctx);
        self.suspend_pattern_build_if_busy();
        let local_progress = self.explorer.progress.has_work();
        if local_progress || self.ssh.progress_visible() {
            let minimized = ctx.input(|input| input.viewport().minimized).unwrap_or(false);
            let opening = self.views.iter().any(|v| v.loading.is_some() || v.overlay_loading()
                || v.waiting_shared_path().is_some()) || self.hidden_file_work_pending();
            if local_progress {
                self.explorer.progress.finish_frame(ctx, minimized || opening);
            }
            self.ssh.finish_progress_frame(minimized || opening);
        }
        self.finish_launch_frame(ctx);
        self.publish_window(ctx);
        if !self.painted_markers.is_empty() { ctx.request_repaint(); }
        if let Some(drag) = self.orbit.as_mut() {
            if self.views.iter().any(|v| v.pb.playing || v.loading.is_some() || v.edit_refresh.is_some()
                || v.overlay_loading() || v.analog_rx.is_some())
                || ctx.will_discard() || self.active != drag.slot {
                self.orbit = None;
            } else {
                drag.capture(ctx);
            }
        }
    }

}

/// `--bench` (`headless.rs`): load state and timing of each view, read-only.
pub struct BenchState {
    /// Exact markers of every file have arrived.
    pub loaded: bool,
    /// Every file has drawn markers, possibly from a progressive local open.
    pub markers_shown: bool,
    /// Force plates / EMG still coming in some view.
    pub analog_pending: bool,
    /// A file to lay over a view (plan step 7) still coming.
    pub overlay_pending: bool,
    pub error: Option<String>,
    pub views: Vec<BenchView>,
}

pub struct BenchView {
    pub file: String,
    /// ms from the open to markers on screen / force plates attached.
    pub markers_ms: Option<f64>,
    pub analog_ms: Option<f64>,
    pub lazy_analog: bool,
    /// A requested lazy read can finish with an error even after pending becomes false.
    pub emg_failure: Option<String>,
    pub fallback: Option<String>,
    /// Step times of the open in ms (container, channels, markers, view, analog).
    pub steps: Vec<(&'static str, f64)>,
    /// The file laid over this view and ms from asking until it was on screen (plan step 7).
    pub overlays: Vec<(String, Option<f64>)>,
}

impl TakViewerApp {
    pub fn bench_workspace_count(&self, folder: &Path) -> Option<Result<usize, &str>> {
        match self.workspace.listing(folder)? {
            workspace::Listing::Ready { files, .. } => Some(Ok(files.len())),
            workspace::Listing::Failed(error) => Some(Err(error)),
            workspace::Listing::Loading => None,
        }
    }

    pub fn bench_state(&self) -> BenchState {
        let open = self.open_views();
        let views = open
            .iter()
            .map(|&k| {
                let v = &self.views[k];
                BenchView {
                    file: v.target().map(|p| p.display().to_string()).unwrap_or_default(),
                    markers_ms: v.markers_ms,
                    analog_ms: v.analog_ms,
                    lazy_analog: v.data.as_ref().is_some_and(|d| d.emg_pending),
                    emg_failure: v.emg_failure.clone(),
                    fallback: v.analog_fallback.clone(),
                    steps: v.load_steps.clone(),
                    overlays: (0..views::OVERLAY_LIMIT).filter_map(|i| v.overlay_target_at(i).map(|p| (p.display().to_string(), v.overlay_ms[i]))).collect(),
                }
            })
            .collect();
        BenchState {
            loaded: open.iter().all(|&k| self.views[k].data.is_some() && self.views[k].loading.is_none()),
            markers_shown: open.iter().all(|&k| {
                let view = &self.views[k];
                view.data.is_some() && (view.loading.is_none() || view.local_stage_visible())
                    && view.scene_rect.is_positive()
            }),
            analog_pending: open.iter().any(|&k| self.views[k].analog_rx.is_some() || self.views[k].data.as_ref().is_some_and(|d| d.analog_pending)),
            overlay_pending: open.iter().any(|&k| self.views[k].overlay_loading()),
            error: self.error.clone(),
            views,
        }
    }

    /// Open files the way the Explorer does: the first with a click, the others with
    /// Ctrl+click (next to it).
    pub fn bench_open(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        for (k, f) in files.iter().enumerate() {
            if k == 0 {
                self.open(ctx, f.clone());
            } else {
                self.open_side(ctx, f.clone());
            }
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_drag_panels(&mut self, static_path: PathBuf, xray: bool) {
        for pane in Pane::PANELS {
            self.show_pane(pane);
        }
        self.settings.scene.anatomy = true;
        self.settings.scene.anatomy_display.xray = xray;
        self.anatomy_panel.file_id = Some(self.views[self.active].file_id);
        self.choose_body_static(self.active, static_path);
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_anatomy_enabled(&mut self, enabled: bool) {
        self.settings.scene.anatomy = enabled;
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_anatomy_play(&mut self, playing: bool, now: f64) {
        for k in self.open_views() {
            if playing { self.views[k].pb.play(now); } else { self.views[k].pb.pause(); }
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_frame_index(&self) -> i64 { self.view().pb.frame }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_anatomy_graph(&mut self, now: f64) {
        for slot in self.open_views() {
            let v = &mut self.views[slot];
            v.pb.set_frame(v.pb.first + 400.min((v.pb.last - v.pb.first) / 2), now);
            if v.data.as_ref().is_some_and(|d| !d.markers.is_empty()) { v.select(0, false); }
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_anatomy_frame(&self) -> Result<(egui::Rect, Camera, crate::anatomy::Status), String> {
        if let Some(error) = self.anatomy_driver.as_ref().and_then(|d| d.error.as_ref()) {
            return Err(error.clone());
        }
        let v = self.view();
        let status = v.anatomy.as_ref().filter(|a| self.settings.scene.anatomy
            && crate::anatomy::nearby(a.file_id, a.frame_index, v.file_id, v.pb.frame, v.pb.rate))
            .map(|a| a.status()).unwrap_or_default();
        Ok((v.scene_rect, v.cam, status))
    }

    /// Go to a frame the way the time bar does.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_seek(&mut self, frame: i64, now: f64) {
        let v = &mut self.views[self.active];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_speed(&mut self, speed: f64, reverse: bool, now: f64) {
        let pb = &mut self.views[self.active].pb;
        pb.set_speed(speed, now);
        pb.set_reverse(reverse, now);
        pb.play(now);
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_frames(&self) -> (i64, i64) { (self.view().pb.first, self.view().pb.last) }

    /// Poses for the whole take, a few a second, are there. How many are kept.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_poses_kept(&self) -> (bool, usize) {
        self.anatomy_driver.as_ref().map_or((false, 0), |d| d.kept())
    }

    /// The frame of the shown body, and how far the ankle and wrist markers (then any marker) are
    /// from where they were in that frame, in mm.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_pose_lag(&self) -> Option<(i64, f32, f32)> {
        let v = self.view();
        let (body, data) = (v.anatomy.as_ref()?, v.data.as_ref()?);
        let (mut limbs, mut any) = (0_f32, 0_f32);
        for m in data.markers.iter().filter(|m| m.kind != tak_core::tak::MarkerKind::Unlabeled) {
            let (Some(a), Some(b)) = (m.position(v.pb.frame), m.position(body.frame_index)) else { continue };
            let mm = (a - b).length() * 1000.;
            any = any.max(mm);
            let name = m.name.to_ascii_lowercase();
            if name.contains("ank") || name.contains("wr") { limbs = limbs.max(mm); }
        }
        Some((body.frame_index, limbs, any))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_gap_lines_ready(&self) -> bool {
        self.anatomy_driver.as_ref().is_some_and(|d| d.error.is_none() && d.gaps_ready(self.view()))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_drag_state(&self) -> Result<Option<(egui::Rect, Camera)>, String> {
        if let Some(error) = self.anatomy_driver.as_ref().and_then(|d| d.error.as_ref()) {
            return Err(error.clone());
        }
        let v = self.view();
        Ok(v.anatomy.as_ref().filter(|a| a.file_id == v.file_id && a.frame_index == v.pb.frame)
            .map(|_| (v.scene_rect, v.cam)))
    }

    /// Start playing every view from its first frame (it loops), with its first marker selected
    /// (trail, name tag and the marker graph floating over each view are drawn too) and, when
    /// the file has force plates, its first plate chosen (plate graph floating too), for the
    /// per-frame time. Returns how many views have a plate chosen.
    pub fn bench_play(&mut self, now: f64) -> usize {
        self.suspend_pattern_build();
        let mut plates = 0;
        for k in self.open_views() {
            let v = &mut self.views[k];
            crate::model::device_filter::apply_probe(v,&egui::Context::default(),false);
            crate::model::graph_cells::apply_probe(v);
            if let Some(data) = &v.data { crate::model::graph_cells::apply_names(data,&mut self.settings.channel_names); }
            if v.data.as_ref().is_some_and(|d| !d.markers.is_empty()) {
                v.select(0, false);
            }
            // `--bench-select N` (v0.27.0): the first N markers of the LABELS list instead.
            let n = crate::command::headless::BENCH_SELECT.load(std::sync::atomic::Ordering::Relaxed);
            if n > 1 {
                let first: Vec<usize> = v.data.as_ref().map_or_else(Vec::new, |d| d.groups.iter().flat_map(|g| g.members.iter().copied()).take(n).collect());
                v.select_many(first, None, false);
                v.primary = v.selected.iter().next().copied();
            }
            if v.data.as_ref().is_some_and(|d| !d.plates.is_empty()) {
                v.plate = Some(0);
                plates += 1;
            }
            let pb = &mut v.pb;
            pb.set_frame(pb.first, now);
            pb.play(now);
        }
        if crate::model::graph_cells::PROBE.get().is_some_and(|p| p.size.is_some()) {
            self.graph_for_devices();
        }
        plates
    }

    pub(crate) fn bench_start_pattern_preparation(
        &mut self,
        ctx: &egui::Context,
        trace: Option<crate::platform::bench_timing::PatternTrace>,
    ) -> bool {
        self.bench_pattern_trace = trace;
        self.prepare_pattern(ctx, self.active, &[], true);
        self.bench_pattern_trace = None;
        self.pattern_preparation_started()
    }

    /// `--device-*` options: GRAPH alone beside the 3D. With `--device-grid` it takes most of the
    /// window, so benchmarks of the earlier Devices pane stay comparable.
    fn graph_for_devices(&mut self) {
        let grid = crate::model::graph_cells::PROBE.get().is_some_and(|p| p.size.is_some());
        self.settings.graph_float = false;
        for pane in [Pane::Labeling, Pane::EditTools, Pane::Selected, Pane::Graph] { dock::hide(&mut self.dock, pane); }
        if grid { dock::hide(&mut self.dock, Pane::Explorer); }
        self.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), if grid { 0.16 } else { 0.64 }, vec![Pane::Graph]);
    }

    /// Show force plates and EMG in GRAPH and trigger the ordinary lazy path while timing.
    pub fn bench_emg(&mut self, ctx: &egui::Context) -> usize {
        if !dock::has(&self.dock, Pane::Graph) || crate::model::graph_cells::PROBE.get().is_none_or(|p| p.size.is_none()) {
            self.set_graph_float(false);
        }
        let mut count = 0;
        for slot in self.open_views() {
            let view = &mut self.views[slot];
            crate::model::device_filter::apply_probe(view, ctx, false);
            let Some(data) = view.data.clone().filter(|d| d.devices.iter().any(|device| device.plate.is_none())) else { continue };
            view.graph.layout = Some(crate::model::graph_cells::Layout::default_for(&data));
            view.graph.request_emg = true;
            view.request_emg(ctx);
            count += 1;
        }
        count
    }

    pub fn bench_emg_pending(&self) -> bool {
        self.open_views().into_iter().any(|slot| {
            let view = &self.views[slot];
            (view.emg_requested && view.data.as_ref().is_some_and(|d| d.emg_pending))
                || view.analog_work_pending() || view.lanes.preparing() || view.graph.preparing()
                || view.filters.lock().unwrap().devices.values().any(|device|device.pending())
        })
    }

    /// Graph cells prepared, and those of them with a completed filter result.
    pub fn bench_graph_cells(&self) -> (usize, usize) {
        self.views[self.active].graph.ready_cells()
    }

    /// `--bench-hover` (v0.29.0): before playing frame `i`, every view's marker graph hovered as if
    /// the mouse were on the curve of its graphed marker `(i / 2) % (n + 1)` (`n` = off every
    /// curve): another curve, or none, every second frame.
    pub fn bench_hover(&mut self, i: usize) {
        for k in self.open_views() {
            let v = &mut self.views[k];
            let n = match (v.data.as_ref(), v.primary) {
                (Some(d), Some(p)) => panels::graphed(d, &v.selected, p).0.len(),
                _ => 0,
            };
            let at = (i / 2) % (n + 1);
            v.lanes.hover_at = (at < n).then_some(at);
            v.graph.hover = v.data.as_ref().zip(v.primary).and_then(|(d, p)| panels::graphed(d, &v.selected, p).0.get(at).copied());
        }
    }
}

impl eframe::App for TakViewerApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.finish_action_log();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.desktop_hover.native_input(ctx, raw);
        self.layout_strip.wheel.route(ctx, raw);
        #[cfg(any(windows, test))]
        hotkeys::restore_keypad_shift(
            raw,
            self.dirty_prompt.is_none() && self.hotkey_window.records_keys(),
            (!self.settings.comment_hotkeys.is_empty() && self.comment_types.ready()
                && !self.hotkey_window.open && !self.typing(ctx))
                .then_some((&self.comment_types.types, &self.settings.comment_hotkeys)),
        );
        if self.hotkey_window.open {
            return;
        }
        // egui processes Tab focus traversal before update(), even with Ctrl held.
        // Normalize to our existing PageUp/Down path before that happens. The frame's
        // popup, capture, held-M and dirty-dialog guards still decide whether to switch.
        let typing = self.typing(ctx);
        let mut releases = Vec::new();
        raw.events.retain_mut(|event| {
            if let egui::Event::Key { key, physical_key, pressed, modifiers, .. } = event {
                if *key == Key::Tab && (modifiers.ctrl || modifiers.command) && !modifiers.alt {
                    if typing || !*pressed { return false; }
                    *key = if modifiers.shift { Key::PageUp } else { Key::PageDown };
                    *physical_key = None;
                    modifiers.shift = false;
                    // A synthetic tap must not leave PageUp/Down held if Ctrl or Shift
                    // is released before the physical Tab key-up arrives.
                    releases.push(egui::Event::Key {
                        key: *key, physical_key: None, pressed: false, repeat: false, modifiers: *modifiers,
                    });
                }
            }
            true
        });
        raw.events.extend(releases);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame(ctx);
        crate::anatomy::retire_gpu(ctx);
        if self.updater.restart_needs_launch() {
            let saved_session = if self.persist_egui_memory() {
                frame.storage_mut().and_then(|storage| {
                    self.save(storage);
                    storage.flush();
                    storage.get_string(SAVED_KEY)
                })
            } else {
                None
            };
            self.updater.launch_restart(ctx, saved_session);
        }
    }

    /// A normal window saves on close and every `AUTO_SAVE` while alone. Each save writes
    /// the file (`SAVED_KEY`), so the last normal window to close leaves its settings.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.persist_egui_memory() {
            self.sync_settings();
            eframe::set_value(storage, eframe::APP_KEY, &self.settings);
            self.saves += 1;
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            storage.set_string(SAVED_KEY, format!("{}-{}-{nanos}", std::process::id(), self.saves));
        }
    }

    /// Periodic saves run only in a normal window while it is alone.
    fn auto_save_interval(&self) -> Duration {
        if !self.persist_egui_memory() || self.others_open {
            Duration::MAX
        } else {
            AUTO_SAVE
        }
    }

    /// Only normal windows write the app's settings and eframe's UI memory.
    fn persist_egui_memory(&self) -> bool {
        !self.no_persist && !self.only
    }
}

impl TakViewerApp {
    /// Copy saved folders, their open state and the pane layout into the settings.
    fn sync_settings(&mut self) {
        self.refresh_graph_start();
        let s = |p: &PathBuf| p.to_string_lossy().into_owned();
        self.settings.workspace_roots = self.workspace.roots().iter().map(s).collect();
        self.settings.workspace_open = self.explorer.open_roots(&self.workspace).iter().filter(|p| !workspace::is_remote_root_key(p)).map(s).collect();
        self.settings.workspace_names = self.workspace.names().map(|(p, n)| (s(p), n.clone())).collect();
        self.settings.layout = Some(self.dock.clone());
        self.settings.layout_version = dock::LAYOUT_VERSION;
        self.settings.hidden = self.hidden.clone();
        self.settings.graph_place = self.settings.panel_places.as_ref().and_then(|p| p.get(Pane::Graph)).cloned();
        // Views and where each file is being looked at; the active view is remembered last so
        // it is the newest entry.
        let open = self.open_views();
        self.settings.views = open
            .iter()
            .filter(|&&k| self.views[k].remote.is_none())
            .filter_map(|&k| self.views[k].path().map(|p| (k as u8, p.to_string_lossy().into_owned())))
            .collect();
        self.settings.ssh_python = self.ssh.python_settings.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        self.settings.ssh_platforms = self.ssh.platform_overrides.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        self.settings.active_view = self.active as u8;
        let active = self.active;
        for k in open.into_iter().filter(|&k| k != active).chain([active]) {
            self.remember(k);
        }
        self.sync_layout_settings();
    }

}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ssh_settings_tests {
    use super::*;
    #[test]
    fn python_settings_round_trip_and_old_settings_default() {
        let mut settings = Settings::default();
        settings.ssh_platforms.insert("lab".into(), "windows".into());
        settings.ssh_python.insert("lab".into(), crate::storage::ssh::PythonSetting { explicit:Some(r"codex sandbox -c sandbox_mode=read-only -- C:\Python313\python.exe".into()), remembered:Some("py -3".into()) });
        let decoded: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
        assert_eq!(settings.ssh_python, decoded.ssh_python);
        assert_eq!(settings.ssh_platforms, decoded.ssh_platforms);
        let old: Settings = ron::from_str("(ssh_platforms:{\"lab\":\"windows\"})").unwrap();
        assert!(old.ssh_python.is_empty());
    }
}
