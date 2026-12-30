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

fn settings_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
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
    Ok(Some(bytes))
}

fn check_settings(path: &Path) -> io::Result<Option<SettingsFile>> {
    let Some(bytes) = settings_bytes(path)? else { return Ok(None) };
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
    /// Picked static file by person key (folder and `day_person`). At most `MAX_STATIC_PICKS`.
    pub static_picks: BTreeMap<String, String>,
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
    /// Force plates ticked in the `Combine` column of GRAPH, also those of other files.
    pub combined_plates: crate::model::plates::Ticks,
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
    pub(crate) comment_hotkeys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scene: SceneOptions::default(),
            recent: vec![],
            ssh_platforms: BTreeMap::new(),
            ssh_python: BTreeMap::new(),
            static_picks: BTreeMap::new(),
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
            combined_plates: Default::default(),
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

pub(super) struct MemoryStorage(pub(super) Option<String>);
impl eframe::Storage for MemoryStorage {
    fn get_string(&self, key: &str) -> Option<String> { (key == eframe::APP_KEY).then(|| self.0.clone()).flatten() }
    fn set_string(&mut self, key: &str, value: String) { if key == eframe::APP_KEY { self.0 = Some(value); } }
    fn flush(&mut self) {}
}

#[cfg(test)]
thread_local! {
    static LATE_WINDOW: std::cell::RefCell<Option<std::fs::File>> = const { std::cell::RefCell::new(None) };
    #[cfg(target_os = "linux")]
    static DISK_FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[test]
fn personal_late_window_warns() {
    let root = tak_core::test_support::TempDir::new("late_window");
    std::fs::create_dir(root.join("windows")).unwrap();
    LATE_WINDOW.set(Some(std::fs::File::create(root.join("windows/12345.lock")).unwrap()));
    let row = root.join("row.json");
    std::fs::write(&row, r#"{"key":"extra","value":["New"]}"#).unwrap();
    let args = ["set".into(),"order".into(),"--from".into(),row.display().to_string()];
    let result = crate::command::settings::execute(&root, &args);
    LATE_WINDOW.take();
    let Err(tak_core::cli_args::CommandError::Failure(msg)) = result else { panic!("expected late conflict") };
    assert!(msg.contains("old") && msg.contains("New") && msg.contains("닫"));
    assert!(root.join("app.ron").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn personal_preflight_before_stage() {
    let root = tak_core::test_support::TempDir::new("preflight");
    let row = root.join("row.json");
    fs::write(&row,r#"{"key":"extra","value":["New"]}"#).unwrap();
    let _window = crate::platform::instances::shared_settings(&root).unwrap();
    DISK_FULL.set(true);
    let args = ["set".into(),"order".into(),"--from".into(),row.display().to_string()];
    let result = crate::command::settings::execute(&root,&args);
    DISK_FULL.set(false);
    let Err(tak_core::cli_args::CommandError::Failure(msg)) = result else { panic!("expected busy") };
    assert!(msg.contains("창"),"{msg}");
}

#[cfg(target_os = "linux")]
#[test]
fn personal_full_disk() {
    let root = tak_core::test_support::TempDir::new("full_disk");
    let path = root.join("app.ron");
    let row = root.join("row.json");
    let original = ron::to_string(&BTreeMap::from([(eframe::APP_KEY,"(speed:0.75,)")])).unwrap();
    fs::write(&path,&original).unwrap();
    fs::write(&row,r#"{"key":"extra","value":["New"]}"#).unwrap();
    drop(crate::platform::instances::exclusive(Some(&root)).unwrap());
    let entries = || fs::read_dir(&*root).unwrap().map(|e| e.unwrap().file_name()).collect::<std::collections::BTreeSet<_>>();
    let before = entries();
    DISK_FULL.set(true);
    let args = ["set".into(),"order".into(),"--from".into(),row.display().to_string()];
    let result = crate::command::settings::execute(&root,&args);
    DISK_FULL.set(false);
    let Err(tak_core::cli_args::CommandError::Failure(msg)) = result else { panic!("expected ENOSPC") };
    assert!(msg.contains("os error 28"), "{msg}");
    assert_eq!(fs::read_to_string(path).unwrap(),original);
    assert_eq!(entries(),before);
}

fn sibling(path: &Path) -> io::Result<PathBuf> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(path.with_file_name(format!(".tak-viewer-{:032x}.part", u128::from_le_bytes(random))))
}

#[cfg(unix)]
fn private_file(path:&Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options().create_new(true).read(true).write(true).mode(0o600).open(path)
}

#[cfg(unix)]
fn ours(file:&File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.uid() == unsafe { libc::geteuid() })
}

#[cfg(windows)]
use crate::platform::control::{private_file,ours,copy_access};

#[cfg(unix)]
fn copy_access(source: &File, stage: &File) -> io::Result<()> {
    use std::os::unix::{fs::MetadataExt,io::AsRawFd};
    let old = source.metadata()?;
    let current = stage.metadata()?;
    if (current.uid(),current.gid()) != (old.uid(),old.gid())
        && unsafe { libc::fchown(stage.as_raw_fd(),old.uid(),old.gid()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    stage.set_permissions(old.permissions())?;
    let new = stage.metadata()?;
    if (old.uid(),old.gid(),old.mode()) != (new.uid(),new.gid(),new.mode()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn still_stage(path:&Path,file:&File) -> io::Result<bool> {
    use tak_core::file_stamp::{link_count,number};
    Ok(fs::symlink_metadata(path)?.is_file() && link_count(file)? == 1
        && number(file)? == number(&File::open(path)?)?)
}

fn access_source(path: &Path) -> io::Result<File> {
    match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Sample the same directory defaults and umask as File::create.
            let probe = sibling(path)?;
            let file = File::create_new(&probe)?;
            if !still_stage(&probe,&file)? { return Err(io::ErrorKind::PermissionDenied.into()); }
            fs::remove_file(probe)?;
            Ok(file)
        }
        result => result,
    }
}

fn publish<G>(path:&Path,bytes:&[u8],check:impl Fn() -> io::Result<G>) -> io::Result<()> {
    let part = sibling(path)?;
    let guard = check()?;
    let mut file = private_file(&part)?;
    let result = (|| {
        file.try_lock().map_err(io::Error::from)?;
        drop(guard);
        if !ours(&file)? || !still_stage(&part,&file)? { return Err(io::ErrorKind::PermissionDenied.into()); }
        #[cfg(all(test, target_os = "linux"))]
        if DISK_FULL.get() {
            file.write_all(&bytes[..32])?;
            return File::options().write(true).open("/dev/full")?.write_all(bytes);
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        let _guard = check()?;
        if !still_stage(&part,&file)? { return Err(io::ErrorKind::PermissionDenied.into()); }
        copy_access(&access_source(path)?, &file)?;
        fs::rename(&part,path)
    })();
    if result.is_err() && still_stage(&part,&file).unwrap_or(false) {
        let _ = fs::remove_file(part);
    }
    result
}

#[cfg(test)]
fn staged(root: &Path) -> Option<PathBuf> {
    fs::read_dir(root).unwrap().map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|ext| ext == "part"))
}

#[test]
fn personal_killed_stage() {
    const CHILD: &str = "TAK_TEST_STAGE_CHILD";
    if let Some(root) = std::env::var_os(CHILD) {
        let path = PathBuf::from(root).join("app.ron");
        publish(&path,b"private",|| {
            if staged(path.parent().unwrap()).is_some() {
                fs::write(path.with_file_name("ready"),b"")?;
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
            Ok(())
        }).unwrap();
        return;
    }
    let dir = tak_core::test_support::TempDir::new("killed_stage");
    let mut child = tak_core::test_support::child_test(module_path!(),"personal_killed_stage")
        .env(CHILD,&*dir).env("TAK_VIEWER_DATA_DIR",&*dir)
        .spawn().unwrap();
    for _ in 0..500 {
        if dir.join("ready").exists() || child.try_wait().unwrap().is_some() { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(dir.join("ready").exists());
    let part = staged(&dir).unwrap();
    let args = ["list".into(),"order".into()];
    assert!(crate::command::settings::execute(&dir,&args).is_ok());
    assert_eq!(fs::read(&part).unwrap(), b"private");
    assert!(!dir.join("app.ron").exists());
    publish(&dir.join("app.ron"),b"new",|| Ok(())).unwrap();
    assert_eq!(fs::read(part).unwrap(), b"private");
}

#[test]
fn personal_private_stage() {
    let root = tak_core::test_support::TempDir::new("private_stage");
    let path = root.join("app.ron");
    fs::write(&path,"old").unwrap();
    let seen = std::cell::Cell::new(false);
    publish(&path,b"new",|| {
        if let Some(part) = staged(&root) {
            seen.set(true);
            assert!(File::open(&part)?.try_lock().is_err());
            #[cfg(unix)] {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(&part)?.permissions().mode() & 0o777,0o600);
                assert_eq!(fs::read(&part)?,b"new");
            }
        }
        Ok(())
    }).unwrap();
    assert!(seen.get());
    assert_eq!(fs::read(path).unwrap(),b"new");
}

// Validate before a typed map can collapse two entries. Visit keys too.
struct Unique(ron::Value);

impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self,D::Error> {
        use ron::Value as V;
        use serde::de::{Visitor,MapAccess,SeqAccess,Error};
        struct Check;
        impl<'de> Visitor<'de> for Check {
            type Value = Unique;
            fn expecting(&self,f:&mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("settings") }
            fn visit_map<M:MapAccess<'de>>(self,mut m:M) -> Result<Unique,M::Error> {
                let mut seen = ron::value::Map::new();
                while let Some(Unique(k)) = m.next_key()? {
                    let Unique(v) = m.next_value()?;
                    if seen.insert(k.clone(),v).is_some() {
                        return Err(M::Error::custom(format!("중복된 항목이 있어요. {k:?}")));
                    }
                }
                Ok(Unique(V::Map(seen)))
            }
            fn visit_seq<S:SeqAccess<'de>>(self,mut s:S) -> Result<Unique,S::Error> {
                let mut values = Vec::new();
                while let Some(Unique(v)) = s.next_element()? { values.push(v); }
                Ok(Unique(V::Seq(values)))
            }
            fn visit_some<D:serde::Deserializer<'de>>(self,d:D) -> Result<Unique,D::Error> {
                Ok(Unique(V::Option(Some(Box::new(Unique::deserialize(d)?.0)))))
            }
            fn visit_none<E>(self) -> Result<Unique,E> { Ok(Unique(V::Option(None))) }
            fn visit_unit<E>(self) -> Result<Unique,E> { Ok(Unique(V::Unit)) }
            fn visit_str<E>(self,v:&str) -> Result<Unique,E> { Ok(Unique(V::String(v.into()))) }
            fn visit_char<E>(self,v:char) -> Result<Unique,E> { Ok(Unique(V::Char(v))) }
            fn visit_bool<E>(self,v:bool) -> Result<Unique,E> { Ok(Unique(V::Bool(v))) }
            fn visit_i64<E>(self,v:i64) -> Result<Unique,E> { Ok(Unique(V::Number(ron::value::Number::new(v)))) }
            fn visit_u64<E>(self,v:u64) -> Result<Unique,E> { Ok(Unique(V::Number(ron::value::Number::new(v)))) }
            fn visit_f64<E>(self,v:f64) -> Result<Unique,E> { Ok(Unique(V::Number(ron::value::Number::new(v)))) }
        }
        d.deserialize_any(Check)
    }
}

fn unique_ron(bytes:&[u8]) -> Result<ron::Value,String> {
    match ron::de::from_bytes::<Unique>(bytes) {
        Ok(Unique(value)) => Ok(value),
        Err(e) => match e.code {
            ron::error::Error::Message(msg) => Err(msg),
            _ => Err("설정 파일을 읽을 수 없어요. 원본을 확인해 주세요.".into()),
        }
    }
}

// The window stores some structures as RON strings so an older viewer can skip them.
fn check_app_keys(raw:&str) -> Result<(),String> {
    use ron::Value;
    fn embedded(v:&Value) -> Result<(),String> {
        match v {
            Value::Option(Some(inner)) => embedded(inner)?,
            Value::Seq(rows) => for row in rows { embedded(row)?; },
            Value::String(text) => { unique_ron(text.as_bytes())?; }
            _ => {}
        }
        Ok(())
    }
    if let Value::Map(fields) = unique_ron(raw.as_bytes())? {
        for (key,value) in fields.iter() {
            if matches!(key,Value::String(n) if matches!(n.as_str(),
                "graph_layouts" | "graph_start" | "panel_places" | "graph_place" | "c3d_export")) {
                embedded(value).map_err(|e| format!("{key:?} {e}"))?;
            }
        }
    }
    Ok(())
}

/// Compare untyped RON before and after a window round trip. A typed decode
/// alone silently skips newer fields, including fields inside saved objects.
fn preserved(original: &str, encoded: &str, changed: &[&str]) -> Result<(), String> {
    use ron::Value;
    fn fields(text: &str) -> Result<ron::value::Map, String> {
        match ron::from_str(text) {
            Ok(Value::Map(map)) => Ok(map),
            Ok(Value::Unit) => Ok(ron::value::Map::new()),
            _ => Err("app.ron 항목을 대조하지 못했어요.".into()),
        }
    }
    let after = fields(encoded)?;
    for (key, value) in fields(original)?.iter() {
        if matches!(key, Value::String(field) if changed.contains(&field.as_str())) { continue; }
        if !after.iter().any(|(k, v)| k == key && v == value) {
            return Err(format!("다시 읽으면 {key:?} 설정이 사라지거나 달라져요."));
        }
    }
    Ok(())
}

impl Settings {
    pub(crate) fn request_has_value(bytes:&[u8]) -> Result<bool,String> {
        match serde_json::from_slice::<Unique>(bytes) {
            Ok(Unique(ron::Value::Map(map))) => Ok(map.iter().any(|(k,_)| k == &ron::Value::String("value".into()))),
            Err(e) if e.to_string().starts_with("중복") => Err(e.to_string()),
            Err(e) => Err(format!("요청 파일 {}행 {}열을 확인해 주세요.",e.line(),e.column())),
            _ => Err("요청 파일을 확인해 주세요.".into()),
        }
    }

    /// Preserve geometry, egui state and other owners' keys. Never repair a damaged file here.
    pub(crate) fn transaction(
        path: &Path, changed: &[&str], save: bool,
        change: impl FnOnce(&mut Self) -> Result<(serde_json::Value,bool), String>,
        verify: impl FnOnce(&mut Self, &serde_json::Value) -> Result<(), String>,
    ) -> Result<serde_json::Value, tak_core::cli_args::CommandError> {
        use tak_core::cli_args::CommandError::{Failure, Argument};
        let failed = || Failure("설정 파일을 읽거나 저장할 수 없어요. 원본을 확인해 주세요.".into());
        let original = settings_bytes(path).map_err(|_| failed())?;
        let mut storage: BTreeMap<String, String> = BTreeMap::new();
        let mut settings = if let Some(bytes) = &original {
            unique_ron(bytes).map_err(Failure)?;
            storage = ron::de::from_bytes(bytes).map_err(|_| failed())?;
            if let Some(raw) = storage.get(eframe::APP_KEY) { check_app_keys(raw).map_err(Failure)?; }
            let decoded = crate::pictures::shot_output::decode_settings(bytes).map_err(|_| failed())?;
            // Reads use the same tolerant decoder as the window.
            *decoded
        } else { Self::default() };
        settings.migrate();
        let write = !changed.is_empty();
        if let Some(raw) = storage.get(eframe::APP_KEY).filter(|_| write) {
            preserved(raw, &ron::to_string(&settings).map_err(|_| failed())?, &[])
                .map_err(|msg| Failure(format!("{msg} 예전 설정이라면 지금 쓰는 뷰어를 한 번 열었다가 닫고 다시 해 주세요.")))?;
        }
        let (receipt,replay) = change(&mut settings).map_err(Argument)?;
        if replay { return Ok(receipt); }
        if write {
            let mut encoded = MemoryStorage(None);
            eframe::set_value(&mut encoded, eframe::APP_KEY, &settings);
            let encoded = encoded.0.ok_or_else(failed)?;
            if let Some(raw) = storage.get(eframe::APP_KEY) {
                preserved(raw, &encoded, changed).map_err(Failure)?;
            }
            storage.insert(eframe::APP_KEY.into(), encoded);
            let next = ron::to_string(&storage).map_err(|_| failed())?;
            let mut loaded = crate::pictures::shot_output::decode_settings(next.as_bytes()).map_err(|_| failed())?;
            loaded.migrate();
            verify(&mut loaded, &receipt).map_err(Argument)?;
            preserved(&storage[eframe::APP_KEY], &ron::to_string(&*loaded).map_err(|_| failed())?, &[]).map_err(Failure)?;
            if !save { return Ok(receipt); }
            use crate::platform::instances;
            let root = path.parent().ok_or_else(failed)?;
            fs::create_dir_all(root).map_err(|_| failed())?;
            publish(path, next.as_bytes(), || {
                let guard = instances::exclusive(Some(root)).map_err(io::Error::other)?;
                if settings_bytes(path)? != original {
                    return Err(io::Error::other("app.ron 파일이 바뀌었어요."));
                }
                if original.is_some() {
                    if fs::metadata(path)?.permissions().readonly() {
                        return Err(io::Error::other("app.ron 파일이 읽기 전용이에요."));
                    }
                    File::options().write(true).open(path)?;
                }
                Ok(guard)
            }).map_err(|e| Failure(format!("app.ron 파일을 저장하지 못했어요. {e}")))?;
            #[cfg(test)]
            LATE_WINDOW.with_borrow(|file| if let Some(f) = file { f.lock().unwrap() });
            if instances::check_windows(root).is_err() {
                return Err(Failure(format!("저장했지만 창을 닫을 때 이전 설정으로 돌아갈 수 있어요. {receipt}")));
            }
        }
        Ok(receipt)
    }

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
        crate::model::body::angles::trim_static_picks(&mut self.static_picks);
        if let Some(old) = self.workspace.take() {
            if self.workspace_roots.is_empty() {
                self.workspace_roots = vec![old.clone()];
                self.workspace_open = vec![old];
            }
        }
        super::layout::panes::fit_graph_places(&mut self.graph_boxes, &mut self.plate_boxes, &mut self.plate_channels);
        self.graph_opacity = self.graph_opacity.min(100);
        self.scene.arrow_size = self.scene.arrow_size.filter(|v| v.is_finite() && *v >= 0.0);
        self.scene.minimum_force = self.scene.minimum_force.filter(|v| v.is_finite() && *v >= 0.0);
        if !crate::anatomy::panel::JOINT_SCALES.contains(&self.scene.anatomy_display.joint_scale) {
            self.scene.anatomy_display.joint_scale = 800;
        }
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

    pub(super) fn remember_static_pick(&mut self, take: &Path, still: &Path) {
        use crate::model::body::angles;
        angles::remember_static_pick(&mut self.static_picks, angles::person_key(take), still.to_string_lossy().into_owned());
    }

    pub(super) fn forget_static_pick(&mut self, take: &Path) {
        self.static_picks.remove(&crate::model::body::angles::person_key(take));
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
fn force_plates_keep_old_settings_and_round_trip_overrides() {
    let mut old: Settings = ron::from_str("(scene:(grid:false,names:true),speed:0.5)").unwrap();
    old.migrate();
    assert!(old.scene.plates && !old.scene.plate_light && old.scene.force_arrow && old.scene.plate_numbers);
    assert_eq!((old.scene.arrow_size, old.scene.minimum_force), (None, None));
    assert!(!old.scene.grid && old.scene.names && old.speed == 0.5);
    old.scene.arrow_size = Some(0.5);
    old.scene.minimum_force = Some(0.0);
    old.scene.plate_light = true;
    old.scene.force_arrow = false;
    old.scene.plate_numbers = false;
    let mut next: Settings = ron::from_str(&ron::to_string(&old).unwrap()).unwrap();
    next.migrate();
    assert_eq!(next.scene, old.scene);
    let mut hidden: Settings = ron::from_str("(scene:(plates:false,arrow_size:Some(-1.0)))").unwrap();
    hidden.migrate();
    assert!(!hidden.scene.plates && hidden.scene.arrow_size.is_none());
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
fn joint_scale_preserves_old_preferences_and_saves_only_the_choice() {
    let mut old: Settings = ron::from_str(r#"(scene:(anatomy_display:(joint_bars:true)),speed:0.5)"#).unwrap();
    old.migrate();
    assert_eq!(old.scene.anatomy_display.joint_scale, 800);
    assert!(old.scene.anatomy_display.joint_bars && old.speed == 0.5);
    for choice in crate::anatomy::panel::JOINT_SCALES {
        old.scene.anatomy_display.joint_scale = choice;
        old.scene.anatomy_display.replay_step = Some(400);
        let mut next: Settings = ron::from_str(&ron::to_string(&old).unwrap()).unwrap();
        next.migrate();
        assert_eq!(next.scene.anatomy_display.joint_scale, choice);
        assert_eq!(next.scene.anatomy_display.replay_step, None);
    }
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

#[cfg(test)]
mod static_pick_settings_tests {
    use super::*;

    #[test]
    fn static_picks_round_trip() {
        let mut settings = Settings::default();
        settings.static_picks.insert("/lab/person".into(), "/lab/still.takm".into());
        settings.speed = 0.5;
        let decoded: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
        assert_eq!(decoded.static_picks, settings.static_picks);
        assert_eq!(decoded.speed, 0.5);
    }

    #[test]
    fn old_settings_without_static_picks_keep_every_other_field() {
        let saved = Settings {
            speed: 0.5,
            recent: vec!["/lab/keep.takm".into()],
            workspace_roots: vec!["/lab".into()],
            workspace_names: BTreeMap::from([("/lab".into(), "Lab".into())]),
            graph_opacity: 37,
            ..Default::default()
        };
        let text = ron::to_string(&saved).unwrap();
        assert!(text.contains("static_picks:{},"), "{text}");
        let old = text.replacen("static_picks:{},", "", 1);
        assert_ne!(old, text);
        let back: Settings = ron::from_str(&old).expect("old settings still load");
        assert!(back.static_picks.is_empty());
        assert_eq!(ron::to_string(&back).unwrap(), text);
    }

    #[test]
    fn static_picks_keep_at_most_500_and_drop_the_first_key() {
        let mut settings = Settings::default();
        for i in 0..crate::model::body::angles::MAX_STATIC_PICKS {
            settings.static_picks.insert(format!("p{i:04}"), format!("/s/{i}.takm"));
        }
        settings.remember_static_pick(Path::new("zzzz"), Path::new("/s/new.takm"));
        assert_eq!(settings.static_picks.len(), crate::model::body::angles::MAX_STATIC_PICKS);
        assert!(!settings.static_picks.contains_key("p0000"));
        assert_eq!(settings.static_picks.get("zzzz").map(String::as_str), Some("/s/new.takm"));
        settings.remember_static_pick(Path::new("p0001"), Path::new("/s/updated.takm"));
        assert_eq!(settings.static_picks.len(), crate::model::body::angles::MAX_STATIC_PICKS);
        assert_eq!(settings.static_picks.get("p0001").map(String::as_str), Some("/s/updated.takm"));
        settings.static_picks.insert("p5000".into(), "/s/extra.takm".into());
        settings.migrate();
        assert_eq!(settings.static_picks.len(), crate::model::body::angles::MAX_STATIC_PICKS);
        assert!(!settings.static_picks.contains_key("p0001"));
    }
}
