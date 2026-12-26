//! Application shell: `TakViewerApp`, its start, the active view and the hooks eframe calls. `frame.rs`
//! runs one frame. Panes lie as in VS Code and can be dragged anywhere (`ui/dock.rs`). Up to `MAX_VIEWS`
//! 3D views, one file each (`views.rs`), each with its own playback bar under it; the side panes,
//! status bar, title, keys and captures follow the active view.
mod bench;
mod comment;
mod files;
mod frame;
mod graphs;
pub(crate) mod history;
pub(crate) mod input;
pub(crate) mod layout;
mod menus;
mod pictures;
mod scene_tab;
mod settings;

// Moved to the parts and still named through `app`.
pub use self::bench::BenchState;
pub use self::settings::Settings;
#[cfg(test)]
pub use self::bench::BenchView;
use self::comment::{Hold, TypeStrip};
use self::files::open::{OPEN_FILTERS, push_recent};
use self::input::keys::exact_key;
use self::layout::panes::{ClosedLayoutView, LayoutRuntime};
use self::menus::CHANGE_NOTE_S;
use self::scene_tab::OrbitFrame;
use self::settings::{SAVED_KEY, SavedLayoutTab, SavedLayoutView};

use crate::model::camera::Camera;
use crate::pictures::capture::{self, CapturePlan, CaptureRun, Fit};
use crate::platform::instances::Registration;
use crate::pictures::shot::{self, AutoShot};
use crate::ui::action_queue;
use crate::ui::comment_list::{self, Field};
use crate::ui::dock::{self, Pane, Side};
use crate::ui::explorer::{self, ExplorerState, WsAction};
use crate::ui::graph;
use crate::ui::graph::float::{self as graph_float, GraphBox, Kind, LaneSet};
use crate::ui::key_focus;
use crate::ui::panels::{self, Action};
use crate::ui::playback::{self, DeckAction};
use crate::ui::scene::{self, SceneOptions};
use crate::ui::theme;
use crate::model::views::{self, Change, Spot, View, MAX_OPEN_FILES, MAX_VIEWS};
use crate::platform::work_queue::drop_later;
use crate::command::window::{self as window_command, StartupTab};

use self::input::escape;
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
use self::layout::hidden_work;
#[cfg(test)]
use self::input::desktop_drop;
use self::layout::window_launch;
use self::input::scene_modes;
mod anatomy;
use crate::storage::workspace::{self, AddRoot, Workspace, MAX_ROOTS};
use eframe::egui::{self, Key, Modifiers, RichText};
use egui_dock::DockState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tak_core::comments::{self, Comment, Event, Kind as EventKind};
use tak_core::geom::v3;

/// Periodic settings save while this is the only open window (eframe's default).
const AUTO_SAVE: Duration = Duration::from_secs(30);
/// How often a window looks for other open windows (`instances.rs`).
const OTHERS_CHECK: Duration = Duration::from_secs(5);
/// A window opened while another is open moves this far (points) from the saved place,
/// so it does not sit exactly on top of the first one.
const NEW_WINDOW_SHIFT: f32 = 40.0;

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
    /// Tests: files are not read by a thread; the test hands each one in (`tests::support::arrive`), so
    /// nothing arrives at a time the test does not choose.
    #[cfg(test)]
    hold_loads: bool,
    /// A command line run failed (load, capture or PNG save); `--headless` exits with 1.
    pub failed: bool,
    pub(crate) native_command_result: Option<std::rc::Rc<std::cell::Cell<Option<bool>>>>,
    /// A lane picture was still being made or waited for its turn in the frame before
    /// (`graph::start_frame`), so a graph on screen is not complete yet; `--screenshot` waits.
    pub graph_put_off: bool,
    /// This window in the open-window list (`instances.rs`). None for command line runs.
    registration: Option<Registration>,
    control: Option<crate::platform::control::Inbox>,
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
        let interactive = auto.is_none() && capture_plan.is_none();
        let mut app = Self::build_window(&cc.egui_ctx, cc.storage, initial, auto, capture_plan, startup);
        if interactive { app.control = Some(crate::platform::control::Inbox::start(&cc.egui_ctx)); }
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
            control: None,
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

    fn view(&self) -> &View {
        &self.views[self.active]
    }

    fn view_mut(&mut self) -> &mut View {
        &mut self.views[self.active]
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
        if let Some((batch, session)) = self.control.as_ref().and_then(|inbox| inbox.next()) {
            let now = ctx.input(|i| i.time);
            batch.apply(&session, self.only, |id, kind, request| {
                self.agent_request(id, kind, request, now, ctx)
            });
            ctx.request_repaint();
        }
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

#[cfg(test)]
mod tests;
