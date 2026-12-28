//! Settings file: saved shape, defaults, old versions and what a save collects.
use super::*;
use std::fs::{self, File};
use std::io::{self, Read, Write};

/// Settings-file key that changes on every save, so every save writes the file (eframe writes
/// only changed files). With several windows the last one to close then always wins.
pub(super) const SAVED_KEY: &str = "tak_viewer_saved";

/// Keep a successful decode so startup only parses the viewer settings once.
pub(crate) enum SettingsFile {
    Loaded(Box<Settings>),
    Copied(PathBuf),
}

/// None for first use or a window which makes no settings writes.
pub(crate) type SettingsCheck = Result<Option<SettingsFile>, PathBuf>;

fn check_settings(path: &Path) -> io::Result<Option<SettingsFile>> {
    // eframe truncates the existing file, including any other names for it.
    if tak_core::takm::in_input(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidInput.into()),
        Ok(_) => {}
    }
    let mut source = File::open(path)?;
    if tak_core::file_stamp::link_count(&source)? != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes)?;
    if let Ok(settings) = crate::pictures::shot_output::decode_settings(&bytes) {
        return Ok(Some(SettingsFile::Loaded(settings)));
    }
    let copy = copy_settings(path, &bytes, &capture::local_stamp())?;
    Ok(Some(SettingsFile::Copied(copy)))
}

pub(super) fn copy_settings(path: &Path, bytes: &[u8], stamp: &str) -> io::Result<PathBuf> {
    let mut copy = path.with_file_name(format!("app_{stamp}.ron"));
    let mut next = 2;
    loop {
        match File::create_new(&copy) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&copy);
                    return Err(e);
                }
                return Ok(copy);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                copy = path.with_file_name(format!("app_{stamp}_{next}.ron"));
                next += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

impl TakViewerApp {
    /// Before run_native: eframe fixes its window writer before creating the app.
    /// Even on exit it writes geometry independently, then calls App::save and flush.
    pub(crate) fn prepare_settings_copy(options: &mut eframe::NativeOptions) -> SettingsCheck {
        if !options.persist_window { return Ok(None); }
        let path = options.persistence_path.clone()
            .or_else(|| crate::platform::instances::storage_dir(None).map(|dir| dir.join("app.ron")));
        // No drawing loop or egui context yet. Pin eframe to the path this worker checked.
        let checked = path.clone().and_then(|source| {
            std::thread::Builder::new().name("settings".into())
                .spawn(move || check_settings(&source)).ok()?.join().ok()?.ok()
        });
        if let Some(result) = checked {
            options.persistence_path = path;
            return Ok(result);
        }
        // None selects personal settings. An empty path can neither open nor create a file.
        options.persistence_path = Some(PathBuf::new());
        options.persist_window = false;
        Err(path.unwrap_or_default())
    }

    pub(crate) fn apply_settings_copy(&mut self, result: SettingsCheck) {
        let message = match result {
            Ok(Some(SettingsFile::Copied(path))) => {
                self.window.settings_blocked = false;
                format!("설정 파일을 읽지 못해 기본값으로 시작했어요. 이전 파일을 여기에 복사했어요.\n{}", path.display())
            }
            Err(path) => {
                self.window.settings_blocked = true;
                if path.as_os_str().is_empty() { return; } // No settings directory, as before.
                format!("설정 파일을 확인하거나 복사할 수 없어요. 이 창에서는 설정을 저장하지 않아요.\n{}", path.display())
            }
            _ => return,
        };
        self.notice = Some(match self.notice.take() {
            Some(previous) => format!("{message}\n\n{previous}"),
            None => message,
        });
    }
}

/// The persistent, small part of a layout tab. Remote file paths are never saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SavedLayoutTab {
    pub(super) name: String,
    pub(super) layout: dock::EditorLayout,
    pub(super) views: Vec<SavedLayoutView>,
    pub(super) active: u8,
    pub(super) graph_boxes: Vec<GraphBox>,
    pub(super) plate_boxes: Vec<GraphBox>,
    pub(super) plate_channels: Vec<LaneSet>,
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
pub(super) struct SavedLayoutView {
    pub(super) slot: u8,
    pub(super) path: String,
    pub(super) spot: Option<Spot>,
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
    pub(super) layout_tabs: Option<Vec<SavedLayoutTab>>,
    pub(super) active_layout_tab: usize,
    /// Where each file was being viewed, newest first (at most `views::selection::MAX_SPOTS`).
    pub file_memory: Vec<Spot>,
    pub speed: f64,
    /// The selected marker's graph floats over its 3D view (`ui/graph/float.rs`) while GRAPH is not
    /// in front; false = it is in the GRAPH pane only (or nowhere, when that pane is closed).
    pub graph_float: bool,
    /// AP and ML of the COM cell follow the walking direction (`auto dir`).
    pub com_auto_dir: bool,
    /// Where each closed panel was; it opens there again. Not in settings before v0.104.1.
    #[serde(with = "crate::model::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub panel_places: Option<dock::Places>,
    /// GRAPH's part of `panel_places`, for v0.101.0 to v0.104.0. Only written and read with the file.
    #[serde(with = "crate::model::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub(super) graph_place: Option<dock::PanelPlace>,
    /// How dark the floating graph's background is, in percent: 0 = lines only, 100 = nothing
    /// shows through (menu "보기 → 설정…").
    pub graph_opacity: u8,
    /// The choices of the last `Export to C3D…`.
    #[serde(with = "crate::model::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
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
    #[serde(with = "crate::model::graph_cells::layouts_text", skip_serializing_if = "Option::is_none")]
    pub(super) graph_layouts: Option<Vec<crate::model::graph_cells::Layout>>,
    /// The graph arrangement last in use; `None` = still `graph_layout`. Use `graph_start()`.
    #[serde(with = "crate::model::graph_cells::value_text", skip_serializing_if = "Option::is_none")]
    pub graph_start: Option<crate::model::graph_cells::Layout>,
    pub channel_names: crate::model::graph_cells::ChannelNames,
    pub emg_bindings: crate::model::activity::Bindings,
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
    pub(super) comment_hotkeys: BTreeMap<String, String>,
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
            emg_bindings: Default::default(),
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
    pub(super) fn reset_panels(&mut self, dock: &mut DockState<Pane>, hidden: &mut dock::Hidden) {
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
        self.recent.retain(|s| !Path::new(s).parent().is_some_and(workspace::in_trash));
        self.recent_workspaces.retain(|s| !workspace::in_trash(Path::new(s)));
        self.c3d_folders.retain(|s| !workspace::in_trash(Path::new(s)));
        if let Some(old) = self.workspace.take() {
            if self.workspace_roots.is_empty() {
                self.workspace_roots = vec![old.clone()];
                self.workspace_open = vec![old];
            }
        }
        super::layout::panes::fit_graph_places(&mut self.graph_boxes, &mut self.plate_boxes, &mut self.plate_channels);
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

impl TakViewerApp {
    /// Copy saved folders, their open state and the pane layout into the settings.
    pub(super) fn sync_settings(&mut self) {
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
        self.settings.ssh_python = self.remote.manager.python_settings.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        self.settings.ssh_platforms = self.remote.manager.platform_overrides.iter().map(|(k,v)| (k.clone(),v.clone())).collect();
        self.settings.active_view = self.active as u8;
        self.remember_open_views(open);
        self.sync_layout_settings();
    }
}

#[cfg(test)]
#[test]
fn activity_legacy_settings() {
    // The same persisted display fields in 0.133.0 and 0.134.0.
    let mut legacy: Settings = ron::from_str(r#"(scene:(anatomy:true,
        anatomy_display:(layers:(true,false,true,false),xray:true,gap_lines:false)),
        speed:0.5,channel_names:{"Device":{2:"Old label"}})"#).unwrap();
    legacy.migrate();
    assert!(legacy.scene.anatomy);
    assert_eq!(legacy.scene.anatomy_display.layers, [true, false, true, false]);
    assert!(!legacy.scene.anatomy_display.gap_lines);
    assert_eq!(legacy.channel_names["Device"][&2], "Old label");
    assert!(legacy.scene.anatomy_display.xray);
    assert_eq!(legacy.speed, 0.5);
    assert!(!legacy.scene.anatomy_display.joint_bars && !legacy.scene.anatomy_display.emg_colors);
    assert!(legacy.emg_bindings.0.is_empty());
}

#[cfg(test)]
#[test]
fn settings_with_stretch_on_open_with_a_plain_body_and_lose_nothing_else() {
    let mut old: Settings = ron::from_str(r#"(scene:(anatomy:true,names:true,anatomy_display:(layers:(true,false,true,false),
        xray:true,gap_lines:false,joint_bars:true,emg_colors:false,stretch:true)),speed:0.5,recent:["/lab/keep.takm"])"#).unwrap();
    old.migrate();
    let display = crate::anatomy::panel::Display { layers: [true, false, true, false], xray: true, gap_lines: false,
        joint_bars: true, ..Default::default() };
    assert!(!display.stretch);
    assert_eq!(old.scene.anatomy_display, display);
    assert!(old.scene.anatomy && old.scene.names && old.speed == 0.5 && old.recent == ["/lab/keep.takm"]);
    // A command that colored the body in a window leaves nothing for the next start.
    old.scene.anatomy_display.stretch = true;
    let next: Settings = ron::from_str(&ron::to_string(&old).unwrap()).unwrap();
    assert_eq!(next.scene.anatomy_display, display);
}

#[cfg(test)]
#[test]
fn s7_old_settings_keep_ordinary_recent_paths() {
    let mut saved: Settings = ron::from_str(r#"(recent: ["/lab/.Trash-1/files/gone.c3d","/lab/keep.takm"],
        recent_workspaces: ["/lab/.Trash-1","/lab"], c3d_folders: ["/lab/.Trash/1/files","/lab"])"#).unwrap();
    saved.migrate();
    assert_eq!(saved.recent, ["/lab/keep.takm"]);
    assert_eq!(saved.recent_workspaces, ["/lab"]);
    assert_eq!(saved.c3d_folders, ["/lab"]);
}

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
