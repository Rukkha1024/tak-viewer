//! The app side of OPEN EDITORS (`ui/explorer/open_editors.rs`): what it lists and what its clicks do.
//! Every click reuses an action that already exists, so undo works as for them: × on a view's
//! file = the view tab's ✕ (`close_view`, including the last view), × on a laid-over file = `overlay_off`,
//! `폴더 추가` = `open_workspace` (the add-folder action), a row = `activate`. A row of a view
//! with a file laid over it = a click on that file's name tag 1 / 2: `activate` (what the press
//! on the tag does) and `name_tag_click` (hide / show, the same layout undo action and notes);
//! a row being read does what its tag does then (no tag yet = nothing to hide, only `activate`).

use crate::app::*;
use crate::ui::explorer::open_editors::{EditorAction, Entry, Group};

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use tak_core::edit::DocumentId;

struct CachedGroups {
    version: u64,
    documents: Vec<DocumentId>,
    groups: Vec<Group>,
}

/// Hidden rows are presentation data. A frame may draw their cached rows, but does not
/// inspect the hidden View, rebuild a dock or query its document until an event invalidates it.
pub(in crate::app) struct EditorCache {
    tabs: HashMap<layout_tabs::TabId, CachedGroups>,
    document_tabs: HashMap<DocumentId, BTreeSet<layout_tabs::TabId>>,
    invalid: HashSet<layout_tabs::TabId>,
    roots: Vec<PathBuf>,
    update_tx: Sender<DocumentId>,
    update_rx: Receiver<DocumentId>,
    #[cfg(test)]
    pub(in crate::app) rebuilds: HashMap<layout_tabs::TabId, usize>,
}

impl Default for EditorCache {
    fn default() -> Self {
        let (update_tx, update_rx) = channel();
        Self {
            tabs: HashMap::new(),
            document_tabs: HashMap::new(),
            invalid: HashSet::new(),
            roots: Vec::new(),
            update_tx,
            update_rx,
            #[cfg(test)]
            rebuilds: HashMap::new(),
        }
    }
}

impl EditorCache {
    pub(in crate::app) fn invalidate(&mut self, tab: layout_tabs::TabId) {
        self.invalid.insert(tab);
    }
    fn remove(&mut self, tab: layout_tabs::TabId) {
        if let Some(old) = self.tabs.remove(&tab) {
            for document in old.documents {
                if let Some(tabs) = self.document_tabs.get_mut(&document) {
                    tabs.remove(&tab);
                    if tabs.is_empty() {
                        self.document_tabs.remove(&document);
                    }
                }
            }
        }
        self.invalid.remove(&tab);
    }
}

impl TakViewerApp {
    /// Every tab's populated views, in tab order and then reading order, including hidden
    /// layouts. Each file occurrence remains a row even when it shares its document.
    pub(in crate::app) fn editor_groups(&self, order: &[usize]) -> Vec<Group> {
        let mut cache = self.editor_cache.borrow_mut();
        if cache.roots != self.workspace.roots() {
            cache.roots = self.workspace.roots().to_vec();
            let tabs: Vec<_> = cache.tabs.keys().copied().collect();
            cache.invalid.extend(tabs);
        }
        while let Ok(document) = cache.update_rx.try_recv() {
            let tabs = cache
                .document_tabs
                .get(&document)
                .cloned()
                .unwrap_or_default();
            cache.invalid.extend(tabs);
        }
        let mut groups = Vec::new();
        for tab in self.layout_tabs.tabs() {
            if Some(tab.id) == self.layout_tabs.active_id() {
                cache.remove(tab.id);
                groups.extend(self.editor_view_groups(tab.id, &tab.name, &self.views, order, true));
                continue;
            }
            let version = self.layout_tabs.payload_version(tab.id);
            if cache.invalid.contains(&tab.id)
                || cache
                    .tabs
                    .get(&tab.id)
                    .map_or(true, |cached| cached.version != version)
            {
                cache.remove(tab.id);
                let Some(runtime) = tab.layout.as_ref() else {
                    continue;
                };
                let mut dock = dock::scene_only(0);
                dock::set_editor_layout(&mut dock, &runtime.layout);
                let ordered: Vec<_> = dock::views_reading_order(&dock)
                    .into_iter()
                    .map(usize::from)
                    .collect();
                let cached_groups =
                    self.editor_view_groups(tab.id, &tab.name, &runtime.views, &ordered, false);
                let mut documents = Vec::new();
                for view in &runtime.views {
                    view.subscribe_editor_updates(&cache.update_tx);
                    if let Some(document) = view.document_id() {
                        documents.push(document);
                    }
                    for owner in view.overlay_owners() {
                        owner.subscribe_editor_updates(&cache.update_tx);
                        if let Some(document) = owner.document_id() {
                            documents.push(document);
                        }
                    }
                }
                let mut seen = HashSet::new();
                documents.retain(|document| seen.insert(*document));
                for &document in &documents {
                    cache
                        .document_tabs
                        .entry(document)
                        .or_default()
                        .insert(tab.id);
                }
                cache.tabs.insert(
                    tab.id,
                    CachedGroups {
                        version,
                        documents,
                        groups: cached_groups,
                    },
                );
                #[cfg(test)]
                {
                    *cache.rebuilds.entry(tab.id).or_default() += 1;
                }
            }
            if let Some(cached) = cache.tabs.get(&tab.id) {
                // The connection can change without a document or layout change.
                groups.extend(cached.groups.iter().cloned().map(|mut group| {
                    for entry in &mut group.entries {
                        if let Some(loc) = &entry.remote {
                            entry.connected = self.remote.manager.is_connected(&loc.host);
                            entry.remote_windows = self.remote.manager.platform(&loc.host) == "windows";
                        }
                    }
                    group
                }));
            }
        }
        let closed: Vec<_> = cache
            .tabs
            .keys()
            .filter(|&&tab| self.layout_tabs.tab(tab).is_none())
            .copied()
            .collect();
        for tab in closed {
            cache.remove(tab);
        }
        groups
    }

    fn editor_view_groups(
        &self,
        tab_id: layout_tabs::TabId,
        tab_name: &str,
        views: &[View; MAX_VIEWS],
        order: &[usize],
        active: bool,
    ) -> Vec<Group> {
        let mut groups = Vec::new();
        for &slot in order {
            let Some(view) = views.get(slot) else {
                continue;
            };
            let Some(own) = view.shared_target() else {
                continue;
            };
            let overlays = std::array::from_fn::<_, { views::OVERLAY_LIMIT }, _>(|index| {
                view.overlay_loads[index].as_ref().map(|load| load.path.clone())
                    .or_else(|| view.overlays[index].as_ref().and_then(|o| o.owner().shared_target()))
            });
            let has_overlay = overlays.iter().any(Option::is_some);
            let reconstruct = self.reconstruct_available_for_view(view);
            let entry = |path: &Path, index: usize| {
                let remote = (index == 0).then(|| view.remote_loading.as_ref().map(|(_, location, _)| location)
                    .or(view.remote.as_ref()).filter(|location| location.memory_key() == path)).flatten();
                Entry {
                    path: path.to_path_buf(),
                    host: if index == 0 {
                        view.remote_loading
                            .as_ref()
                            .map(|(_, location, _)| location.host.clone())
                            .or_else(|| view.remote.as_ref().map(|location| location.host.clone()))
                    } else {
                        None
                    },
                    mark: has_overlay.then_some(index),
                    hidden: view.has_overlays() && !view.shown[index],
                    loading: if index == 0 {
                        view.loading.is_some() || view.remote_loading.is_some() || view.waiting_shared_path().is_some()
                    } else {
                        view.overlay_loads[index - 1].is_some()
                    },
                    remote: remote.cloned(),
                    remote_windows: remote.is_some_and(|loc| self.remote.manager.platform(&loc.host) == "windows"),
                    connected: remote.is_none_or(|loc| self.remote.manager.is_connected(&loc.host)),
                    progress: {
                        let owner = if index == 0 { Some(view) } else { view.overlays[index - 1].as_ref().map(views::Overlay::owner) };
                        owner.filter(|v| v.path() == Some(path)).and_then(View::take_progress)
                    },
                    dirty: if index == 0 {
                        view.unsaved()
                    } else {
                        view.overlays[index - 1].as_ref().is_some_and(views::Overlay::marker_dirty)
                    },
                    add_folder: if index == 0
                        && (view.remote.is_some() || view.remote_loading.is_some())
                    {
                        view.remote.as_ref().or_else(|| view.remote_loading.as_ref().map(|(_, l, _)| l)).and_then(|location| {
                            let root = workspace::RemoteRoot { alias: location.host.clone(), path: crate::storage::ssh::parent_path(&location.path), platform: self.remote.manager.platform(&location.host).to_owned() };
                            let key = root.key();
                            self.workspace.key_for_remote(location).is_none().then_some(key)
                        })
                    } else {
                        self.folder_outside_workspace(path)
                    },
                    reconstruct: index == 0 && reconstruct,
                }
            };
            let mut entries = vec![entry(&own, 0)];
            entries.extend(overlays.iter().enumerate().filter_map(|(i, path)| Some(entry(path.as_ref()?, i + 1))));
            groups.push(Group {
                tab_id,
                tab_name: tab_name.to_owned(),
                view_index: groups.len(),
                slot,
                active: active && slot == self.active,
                entries,
            });
        }
        groups
    }

    /// The folder of `file` when no WORKSPACE folder holds it (path comparison, the folder
    /// itself or any folder above it counts).
    fn folder_outside_workspace(&self, file: &Path) -> Option<PathBuf> {
        let dir = file.parent().filter(|d| d.is_absolute())?;
        self.workspace
            .root_of(file)
            .is_none()
            .then(|| dir.to_path_buf())
    }

    /// What a click in OPEN EDITORS asked for (applied after drawing).
    pub(in crate::app) fn editor_action(&mut self, ctx: &egui::Context, a: EditorAction) {
        if self.asking() {
            return;
        }
        if let EditorAction::Command { command, row, selected } = a {
            self.editor_menu_command(ctx, command, row, selected);
            return;
        }
        let plain = matches!(&a, EditorAction::Activate(..) | EditorAction::ToggleShown(..));
        let before = self.editor_selection.clone();
        self.observe(true);
        let seen = self.history.seen;
        match &a {
            EditorAction::Activate(tab, slot) | EditorAction::ToggleShown(tab, slot, _) => {
                let rows = self.editor_rows();
                let file_slot = if let EditorAction::ToggleShown(_, _, which) = &a { *which } else { 0 };
                if let Some(id) = rows.iter().find(|id| id.tab_id == *tab && id.slot == *slot && id.file_slot == file_slot).cloned() {
                    self.editor_selection.click(&rows, id, false, false);
                }
            }
            _ => {}
        }
        match a {
            EditorAction::Progress(pick) => self.pick_progress(ctx, pick),
            EditorAction::Select { id, ctrl, shift } => {
                let rows = self.editor_rows();
                self.editor_selection.click(&rows, id, ctrl, shift);
            }
            EditorAction::Activate(tab, k) => {
                self.activate_editor_view(tab, k);
            }
            // As a click on name tag `which + 1`: its press chooses the view (`pressed_view`),
            // then `name_tag_click`.
            EditorAction::ToggleShown(tab, k, which) => {
                if self.activate_editor_view(tab, k) {
                    self.name_tag_click(k, which, false);
                }
            }
            EditorAction::Close(tab, k) => {
                if self.activate_editor_view(tab, k) {
                    self.close_editor(k);
                }
            }
            EditorAction::OverlayOff(tab, k, index) => {
                if self.activate_editor_view(tab, k) {
                    self.overlay_off_at(k, index);
                }
            }
            EditorAction::AddFolder(dir) => {
                if let Some((root, location)) = workspace::remote_address(&dir) {
                    self.add_remote_workspace(ctx, location, root.platform);
                } else { self.open_workspace(dir); }
            }
            EditorAction::Full => {
                let why = format!("폴더를 추가할 수 없어요: WORKSPACE가 다 찼어요 ({MAX_ROOTS}/{MAX_ROOTS}). WORKSPACE에서 폴더를 오른쪽 클릭 → 목록에서 빼기로 하나 뺀 뒤 다시 누르세요.");
                self.overlay_note = Some((why, ctx.input(|i| i.time)));
            }
            EditorAction::Command { .. } => unreachable!(),
        }
        self.editor_selection.retain(&self.editor_rows());
        self.observe(true);
        if plain { self.absorb_plain_editor_selection(); }
        else { self.record_editor_selection(before, seen); }
    }

    fn editor_menu_command(&mut self, ctx: &egui::Context, command: crate::ui::explorer::menu::Command,
        row: crate::ui::explorer::open_editors::EditorRowId, selected: std::collections::BTreeSet<crate::ui::explorer::open_editors::EditorRowId>) {
        self.log_action("explorer_menu", "Chose Open Editors menu item",
            || serde_json::json!({"menu": "Open Editors", "command": format!("{command:?}"), "row": format!("{row:?}")}));
        use crate::ui::explorer::menu::{self as menu, Command::*};
        use crate::ui::explorer::open_editors::entry_path;
        use crate::storage::file_ops;
        let order = dock::views_reading_order(&self.dock).into_iter().map(usize::from).collect::<Vec<_>>();
        let groups = self.editor_groups(&order);
        let entries = || groups.iter().flat_map(|g| g.entries.iter().enumerate().map(|(i, e)| (g.row_id(i), e)));
        let Some((_, entry)) = entries().find(|(id, _)| id == &row) else { return };
        let selection = || entries().filter(|(id, _)| selected.contains(id)).map(|(_, e)| e);
        let copy_path = |entry: &Entry| entry.remote.as_ref().map_or_else(
            || file_ops::paths_text(std::slice::from_ref(&entry.path)),
            |loc| file_ops::remote_path_text(&loc.host, &loc.path));
        match command {
            Save if entry.dirty && !entry.loading && entry.connected => {
                if row.file_slot > 0 {
                    if self.activate_editor_view(row.tab_id, row.slot) {
                        self.with_overlay_owner_at(ctx, row.slot, row.file_slot - 1, |app| app.save_markers(ctx, row.slot, false, false));
                    }
                } else {
                    self.save_editor(ctx, row.tab_id, row.slot);
                }
            }
            Convert if selected.len() == 1 && menu::take(entry_path(entry)) => {
                if let Some(location) = &entry.remote {
                    if self.activate_editor_view(row.tab_id, row.slot) { self.save_remote_takm(ctx, location.clone()); }
                } else {
                    self.save_takm(ctx, entry.path.clone());
                }
            }
            Convert => self.convert_explorer_batch(ctx, menu::Conversions::editors(selection())),
            ExportC3d => {
                let paths = selection().filter(|entry| entry.remote.is_none()).map(|entry| entry.path.clone()).collect();
                self.open_c3d_export(ctx, paths);
            }
            Reconstruct if row.file_slot == 0 => {
                if self.activate_editor_view(row.tab_id, row.slot) {
                    self.request_reconstruct(ctx, row.slot);
                }
            }
            ShowWorkspace => {
                let path = if let Some(location) = &entry.remote { self.workspace.key_for_remote(location) }
                    else { Some(entry.path.clone()).filter(|path| self.workspace.root_of(path).is_some()) };
                if let Some(path) = path { self.show_in_workspace(path); }
            }
            ShowFiles if entry.remote.is_none() => file_ops::show_in_files(&entry.path),
            CopyPath => ctx.copy_text(selection().map(copy_path).collect::<Vec<_>>().join("\n")),
            CopyName => ctx.copy_text(entry.remote.as_ref().map_or_else(|| file_ops::name_of(&entry.path),
                |loc| crate::app::files::menu::remote_name(&loc.path).to_owned())),
            Close => self.begin_editor_batch(ctx, selected),
            RemoveAllOverlays => {
                let overlays = self.editor_rows().into_iter().filter(|other| {
                    other.tab_id == row.tab_id && other.slot == row.slot && other.file_slot > 0
                }).collect();
                self.begin_editor_batch(ctx, overlays);
            }
            CloseOthers => self.close_other_editors(ctx, row.tab_id, row.slot),
            CloseSaved => self.close_saved_editors(ctx),
            CloseAll => self.close_all_editors(ctx),
            Progress(value) => {
                let mut local = Vec::new();
                let mut remote = Vec::new();
                for entry in selection().filter(|e| e.connected && !e.loading && menu::takm(entry_path(e))) {
                    if let Some(location) = &entry.remote {
                        if !remote.iter().any(|(other, _)| other == location) { remote.push((location.clone(), entry.progress)); }
                    } else if !local.contains(&entry.path) {
                        local.push(entry.path.clone());
                    }
                }
                self.prepare_explorer_progress(ctx, local, remote, value);
            }
            _ => {}
        }
    }

    /// Close every other view (this view keeps its laid-over file): the same one-undo batch
    /// and save prompts as Delete on a selection.
    pub(in crate::app) fn close_other_editors(&mut self, ctx: &egui::Context, tab: u64, slot: usize) {
        let rows = self.editor_rows().into_iter().filter(|row| (row.tab_id, row.slot) != (tab, slot)).collect();
        self.begin_editor_batch(ctx, rows);
    }

    /// Close every view without unsaved edits (with its laid-over file).
    pub(in crate::app) fn close_saved_editors(&mut self, ctx: &egui::Context) {
        self.begin_editor_batch(ctx, self.saved_editor_rows());
    }

    pub(in crate::app) fn saved_editor_rows(&self) -> BTreeSet<crate::ui::explorer::open_editors::EditorRowId> {
        let order = dock::views_reading_order(&self.dock).into_iter().map(usize::from).collect::<Vec<_>>();
        self.editor_groups(&order).iter()
            .filter(|group| group.entries.iter().all(|entry| !entry.dirty))
            .flat_map(|group| (0..group.entries.len()).map(|k| group.row_id(k))).collect()
    }

    pub(in crate::app) fn close_all_editors(&mut self, ctx: &egui::Context) {
        let rows = self.editor_rows().into_iter().collect();
        self.begin_editor_batch(ctx, rows);
    }

    /// Save one OPEN EDITORS row's view (same as Ctrl+S with that view active).
    pub(in crate::app) fn save_editor(&mut self, ctx: &egui::Context, tab: u64, slot: usize) {
        if self.dirty_prompt.is_none() && self.activate_editor_view(tab, slot) {
            self.save_markers(ctx, self.active, false, false);
        }
    }

    /// Open the WORKSPACE folders down to `path` and scroll to it (as when a file opens).
    pub(in crate::app) fn show_in_workspace(&mut self, path: PathBuf) {
        if !dock::has(&self.dock, Pane::Explorer) { self.show_pane(Pane::Explorer); }
        self.explorer.filter.clear();
        self.set_folder_scope(None, false);
        self.explorer.reveal = Some(path);
    }

    /// `Add to WORKSPACE` for any local or server folder (a subfolder's menu).
    pub(in crate::app) fn add_folder_to_workspace(&mut self, ctx: &egui::Context, dir: PathBuf) {
        if let Some((root, location)) = workspace::remote_address(&dir) {
            self.add_remote_workspace(ctx, location, root.platform);
        } else { self.open_workspace(dir); }
    }

    pub(in crate::app) fn editor_rows(&self) -> Vec<crate::ui::explorer::open_editors::EditorRowId> {
        let order = dock::views_reading_order(&self.dock).into_iter().map(usize::from).collect::<Vec<_>>();
        crate::ui::explorer::open_editors::displayed_rows(&self.editor_groups(&order))
    }

    pub(in crate::app) fn select_all_editors(&mut self) {
        self.observe(true);
        let seen = self.history.seen;
        let before = self.editor_selection.clone();
        self.editor_selection.all(&self.editor_rows());
        self.record_editor_selection(before, seen);
    }

    pub(in crate::app) fn clear_editor_selection(&mut self) {
        self.observe(true);
        let seen = self.history.seen;
        let before = self.editor_selection.clone();
        self.editor_selection.clear();
        self.record_editor_selection(before, seen);
    }

    /// Dispatch only after every panel has registered this frame's click target.
    pub(in crate::app) fn editor_list_keys(&mut self, ctx: &egui::Context) {
        if key_focus::target(ctx) != key_focus::Target::Editors || key_focus::keys_blocked(ctx)
            || self.typing(ctx) || self.capture.is_some() || self.hold.is_some() || self.comment_edit.is_some() || self.dirty_prompt.is_some() { return; }
        if let Some(stroke) = exact_key(ctx, Key::A, true, false, false) {
            self.with_source(stroke.source(), Self::select_all_editors);
        }
        if let Some(stroke) = exact_key(ctx, Key::Escape, false, false, false) {
            self.with_source(stroke.source(), Self::clear_editor_selection);
        }
        if let Some(stroke) = exact_key(ctx, Key::Delete, false, false, false) {
            self.with_source(stroke.source(), |app| app.close_selected_editors(ctx));
        }
        if let Some(stroke) = exact_key(ctx, Key::S, true, false, false) {
            if self.editor_selection.selected.len() == 1 {
                if let Some(id) = self.editor_selection.selected.first().cloned() {
                    self.with_source(stroke.source(), |app| app.editor_menu_command(ctx,
                        crate::ui::explorer::menu::Command::Save, id.clone(), std::collections::BTreeSet::from([id])));
                }
            }
        }
    }

    /// A queued click owns a stable tab id, so moving or closing another tab cannot redirect
    /// it to an unrelated view with the same slot. Ignore stale rows for closed tabs/views.
    fn activate_editor_view(&mut self, tab: u64, slot: usize) -> bool {
        let Some(target) = self.layout_tabs.tab(tab) else {
            return false;
        };
        let views = if self.layout_tabs.active_id() == Some(tab) {
            Some(&self.views)
        } else {
            target.layout.as_ref().map(|runtime| &runtime.views)
        };
        if !views
            .and_then(|views| views.get(slot))
            .is_some_and(|view| view.target().is_some())
        {
            return false;
        }
        self.switch_layout_tab(tab);
        if self.layout_tabs.active_id() != Some(tab) {
            return false;
        }
        self.activate(slot);
        true
    }

    /// × on a view's file: the same close and dirty prompt as its tab ✕ and Ctrl+W.
    pub(in crate::app) fn close_editor(&mut self, slot: usize) {
        self.close_view(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor_path(name: &str) -> PathBuf {
        std::env::temp_dir().join("open_editors").join(name)
    }

    fn show_file(view: &mut View, name: &str) {
        let path = editor_path(name);
        let path = path.to_str().unwrap();
        let (_, rx) = std::sync::mpsc::channel();
        view.show(views::sample_data(path, &["M"]), rx, 10, 1.0, 0.0);
    }

    fn app_with_hidden_views(ctx: &egui::Context) -> (TakViewerApp, u64, u64) {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        app.set_command_run();
        let first = app.layout_tabs.active_id().unwrap();
        show_file(&mut app.views[2], "top.tak");
        show_file(&mut app.views[0], "bottom.tak");
        dock::set_editor_layout(
            &mut app.dock,
            &dock::EditorLayout::Vertical {
                fraction: 0.5,
                top: Box::new(dock::EditorLayout::Leaf {
                    slots: vec![2],
                    active: 2,
                }),
                bottom: Box::new(dock::EditorLayout::Leaf {
                    slots: vec![0],
                    active: 0,
                }),
            },
        );
        app.activate(2);
        app.views[2].overlays[0] = Some(views::Overlay::from_data(
            editor_path("over.tak"),
            views::sample_data(editor_path("over.tak").to_str().unwrap(), &["M"]),
        ));
        app.views[2].shown[1] = false;
        let second = app.new_layout_tab();
        show_file(&mut app.views[0], "active.tak");
        dock::set_editor_layout(
            &mut app.dock,
            &dock::EditorLayout::Leaf {
                slots: vec![0],
                active: 0,
            },
        );
        app.activate(0);
        (app, first, second)
    }

    #[test]
    fn remote_comment_pending_and_failed_states_mark_primary_editor_dirty() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        show_file(&mut app.views[0], "remote.tak");
        app.views[0].remote = Some(crate::storage::ssh::RemoteLocation { host: "lab-server".into(), path: r"E:\agent\remote.tak".into() });
        assert!(!app.editor_groups(&[0])[0].entries[0].dirty);
        app.views[0].comments.pending = 1;
        assert!(app.editor_groups(&[0])[0].entries[0].dirty, "staged remote Comment requires save");
        app.views[0].comments.pending = 0;
        app.views[0].comments.failed = Some("서버에 저장하지 못했어요.".into());
        assert!(app.editor_groups(&[0])[0].entries[0].dirty, "failed remote Comment remains unsaved");
        app.views[0].comments.failed = None;
        assert!(!app.editor_groups(&[0])[0].entries[0].dirty, "successful save clears the badge");
    }

    #[test]
    fn open_editors_include_hidden_layouts_in_tab_then_view_reading_order() {
        let ctx = egui::Context::default();
        let (app, first, second) = app_with_hidden_views(&ctx);
        let groups = app.editor_groups(&[0]);
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.tab_id, g.slot, g.view_index, g.active))
                .collect::<Vec<_>>(),
            vec![
                (first, 2, 0, false),
                (first, 0, 1, false),
                (second, 0, 0, true)
            ]
        );
        assert_eq!(
            groups
                .iter()
                .map(crate::ui::explorer::open_editors::group_title)
                .collect::<Vec<_>>(),
            vec!["tab1 · View 1", "tab1 · View 2", "tab2 · View 1"]
        );
        assert_eq!(groups[0].entries.len(), 2);
        assert_eq!(
            groups[0].entries[1].path,
            editor_path("over.tak")
        );
        assert_eq!(
            (groups[0].entries[1].mark, groups[0].entries[1].hidden),
            (Some(1), true)
        );
        assert!(groups[0].entries[1].add_folder.is_some());
    }

    #[test]
    fn open_editors_actions_switch_to_stable_tab_before_view_and_overlay_actions() {
        let ctx = egui::Context::default();
        let (mut app, first, second) = app_with_hidden_views(&ctx);
        assert!(app.layout_tabs.move_tab(first, 1));
        app.editor_action(&ctx, EditorAction::ToggleShown(first, 2, 1));
        assert_eq!((app.layout_tabs.active_id(), app.active), (Some(first), 2));
        assert!(app.views[2].shown[1]);
        assert_eq!(
            app.views[0].target(),
            Some(editor_path("bottom.tak").as_path())
        );
        app.editor_action(&ctx, EditorAction::Activate(second, 0));
        assert_eq!(
            app.views[0].target(),
            Some(editor_path("active.tak").as_path())
        );
        app.editor_action(&ctx, EditorAction::OverlayOff(first, 2, 0));
        assert_eq!((app.layout_tabs.active_id(), app.active), (Some(first), 2));
        assert!(app.views[2].overlay_target().is_none());
    }

    #[test]
    fn open_editors_close_hidden_view_then_its_final_tab_without_touching_other_tabs() {
        let ctx = egui::Context::default();
        let (mut app, first, second) = app_with_hidden_views(&ctx);
        app.editor_action(&ctx, EditorAction::Close(first, 2));
        assert_eq!(app.layout_tabs.active_id(), Some(first));
        assert!(app.views[2].target().is_none());
        assert_eq!(
            app.views[0].target(),
            Some(editor_path("bottom.tak").as_path())
        );
        app.editor_action(&ctx, EditorAction::Close(first, 0));
        assert!(app.layout_tabs.tab(first).is_none());
        assert_eq!(app.layout_tabs.active_id(), Some(second));
        assert_eq!(
            app.views[0].target(),
            Some(editor_path("active.tak").as_path())
        );
        app.editor_action(&ctx, EditorAction::Close(first, 0));
        app.editor_action(&ctx, EditorAction::Activate(second, MAX_VIEWS));
        assert_eq!((app.layout_tabs.active_id(), app.active), (Some(second), 0));
        assert_eq!(
            app.views[0].target(),
            Some(editor_path("active.tak").as_path())
        );
    }
}
