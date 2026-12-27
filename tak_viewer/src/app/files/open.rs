//! Opening, stepping and closing files in views, WORKSPACE folders and arriving loads.
use crate::app::*;

const MAX_RECENT: usize = 10;

/// Filters of the "파일 열기" dialog: the first (shown at start) holds the two static kinds the viewer
/// opens, then each kind alone, then everything.
pub(in crate::app) const STATIC_FILTERS: [(&str, &[&str]); 4] =
    [("TAK · TAKM (.tak, .takm)", &["tak", "takm"]), ("TAK (.tak)", &["tak"]), ("TAKM (.takm)", &["takm"]), ("All Files", &["*"])];

pub(in crate::app) const OPEN_FILTERS: [(&str, &[&str]); 5] = [
    ("TAK · TAKM · C3D (.tak, .takm, .c3d)", &["tak", "takm", "c3d"]),
    STATIC_FILTERS[1], STATIC_FILTERS[2], ("C3D (.c3d)", &["c3d"]), STATIC_FILTERS[3],
];

/// Why no view could be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum NoView {
    /// Every slot of this tab is on screen.
    Full,
    /// The view to go beside is not on screen.
    NoEdge,
}

pub(in crate::app) fn push_recent(list: &mut Vec<String>, s: String) {
    if Path::new(&s).parent().is_some_and(workspace::in_trash) { return; }
    list.retain(|r| r != &s);
    list.insert(0, s);
    list.truncate(MAX_RECENT);
}

impl TakViewerApp {
    /// Views of the last session: each saved file opens again in its view (at its remembered
    /// spot). Views whose file is gone are taken out; an explicitly empty editor stays empty.
    pub(in crate::app) fn restore_views(&mut self, ctx: &egui::Context) {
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
    pub(in crate::app) fn open_views(&self) -> Vec<usize> {
        dock::views(&self.dock).into_iter().map(usize::from).collect()
    }

    /// Add a folder to the saved folders (at most `MAX_ROOTS`) and expand it.
    /// Skip trash folders. Show a notice when the list is full.
    pub(crate) fn open_workspace(&mut self, root: PathBuf) -> bool {
        if self.dirty_prompt.is_some() { return false; }
        let result = self.workspace.add_root(root.clone());
        if result == AddRoot::Hidden { return false; }
        if result == AddRoot::Full {
            self.notice = Some(format!(
                "저장 폴더는 {MAX_ROOTS}개까지예요.\n왼쪽 Explorer에서 폴더 줄에 마우스를 올리고 ✕로 하나 뺀 뒤 다시 추가하세요.\n\n추가하려던 폴더:\n{}",
                root.display()
            ));
            return false;
        }
        if !workspace::is_remote_root_key(&root) {
            push_recent(&mut self.settings.recent_workspaces, root.to_string_lossy().into_owned());
        }
        self.remember_app_source("folders", self.action_source());
        if !dock::has(&self.dock, Pane::Explorer) {
            self.show_pane(Pane::Explorer);
        }
        self.explorer.filter.clear();
        // Lists that folder only; sub-folders are read when expanded.
        self.explorer.expand(&mut self.workspace, &root);
        self.explorer.reveal = self.current_path().map(Path::to_path_buf);
        true
    }

    /// Open whatever a path points to: folder -> saved folders, file -> take.
    pub(in crate::app) fn open_any(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if path.is_dir() {
            self.open_workspace(path);
        } else {
            self.open(ctx, path);
        }
    }

    /// "경로로 열기" window (Ctrl+L): empty path and name boxes, path box focused.
    pub(in crate::app) fn open_path_dialog(&mut self) {
        self.log_action("open_path_dialog", "Open by Path", || serde_json::Value::Null);
        self.path_input = Some(String::new());
        self.path_name.clear();
        self.path_focus = true;
    }

    pub(in crate::app) fn pick_folder(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(last) = self.workspace.roots().last() {
            dialog = dialog.set_directory(last);
        }
        // Headless input tests exercise the same cancellation path without a native window.
        let picked = if cfg!(test) { None } else { dialog.pick_folder() };
        if let Some(dir) = picked {
            self.open_workspace(dir);
        } else {
            self.log_action("open_cancelled", "Canceled Add Folder dialog", || serde_json::Value::Null);
        }
    }

    /// File of the active view.
    pub(in crate::app) fn current_path(&self) -> Option<&Path> {
        self.view().path()
    }

    /// PageDown / PageUp: next / previous .tak or .takm in the same folder as the open file
    /// (the Explorer's name order: `a.tak`, `a.takm`, `b.tak`).
    pub(in crate::app) fn step_file(&mut self, ctx: &egui::Context, delta: i64) {
        if self.view().remote.is_some() {
            self.ssh_note = Some(("원격 파일은 SSH 목록에서 골라 여세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if let Some(path) = self.adjacent_take(delta) { self.open(ctx, path); }
    }

    pub(in crate::app) fn adjacent_take(&self, delta: i64) -> Option<PathBuf> {
        let cur = self.current_path()?;
        let files = self.workspace.siblings(cur)?;
        let k = files.iter().position(|f| f.path == cur)?;
        let next = (k as i64 + delta).clamp(0, files.len() as i64 - 1) as usize;
        (next != k).then(|| files[next].path.clone())
    }

    /// Open a file in the active view. Another view may already show the same shared document.
    pub(in crate::app) fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        self.open_in(ctx, self.active, path);
    }

    /// Open a file in a new view next to the others (Ctrl+click, "옆 화면에 열기").
    pub(in crate::app) fn open_side(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if self.defer_open(ctx, &path, Self::open_side) { return; }
        if !self.allow_open_file(&path, None) { return; }
        // The first file goes into a default view, including after every view was closed.
        if self.only_empty_view() {
            self.open_in(ctx, self.active, path);
            return;
        }
        let Ok(slot) = self.add_empty_view(None) else {
            self.full_notice(&path);
            self.discard_identity_candidate();
            return;
        };
        self.open_in(ctx, slot, path);
    }

    /// Nothing is open yet: no view, or one without a file.
    pub(in crate::app) fn only_empty_view(&self) -> bool {
        self.open_views().is_empty() || (self.open_views().len() == 1 && self.view().target().is_none())
    }

    /// Put a view in the first free slot on screen and make it the active one: at this edge of
    /// another view, else where new views go. The caller says why there is none.
    pub(in crate::app) fn add_empty_view(&mut self, edge: Option<(usize, dock::DropZone)>) -> Result<usize, NoView> {
        let slot = dock::free_slot(&self.dock).ok_or(NoView::Full)?;
        match edge {
            None => dock::add_view(&mut self.dock, slot, self.dock_area),
            Some((beside, zone)) => if !dock::add_view_at(&mut self.dock, slot, beside as u8, zone) { return Err(NoView::NoEdge); },
        }
        self.activate(usize::from(slot));
        Ok(usize::from(slot))
    }

    pub(in crate::app) fn full_notice(&mut self, path: &Path) {
        self.notice = Some(format!(
            "한 탭에는 3D 화면을 {MAX_VIEWS}개까지 열 수 있어요.\n화면 이름표의 ✕로 하나 닫거나 화면 가운데에 놓아서 파일을 바꾸세요.\n\n열려던 파일:\n{}",
            path.display()
        ));
    }

    /// An Explorer file dropped on 3D view `slot`: its middle = open the file there, an edge =
    /// a new view on that side (VS Code editor drop). A file already open in a view is not
    /// opened twice: that view is chosen.
    pub(in crate::app) fn drop_file(&mut self, ctx: &egui::Context, slot: usize, zone: dock::DropZone, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if self.defer_open(ctx, &path, move |app, ctx, p| app.drop_file(ctx, slot, zone, p)) { return; }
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
        match self.add_empty_view(Some((slot, zone))) {
            Ok(new) => self.open_in(ctx, new, path),
            Err(why) => {
                if why == NoView::Full { self.full_notice(&path); }
                self.discard_identity_candidate();
            }
        }
    }

    /// Before a view gives up its files: other views of them take over the running reads, edits
    /// and saves. `shared_elsewhere` = its own file had another view before the first check.
    /// Refused with the sentence to show when that work has to end first, then the view may do
    /// `again`.
    fn leave_shared_files(&mut self, slot: usize, shared_elsewhere: bool, again: &str) -> Result<(), String> {
        if shared_elsewhere {
            if self.comments_unsaved(slot) && self.views[slot].remote.is_none() {
                return Err(format!("Comment 저장을 마친 뒤 다시 {again} 주세요."));
            }
            let needs_handoff = self.views[slot].owns_shared_file_work() || self.marker_ui[slot].has_pending_work();
            if !self.handoff_shared_owner(slot) && needs_handoff {
                return Err(format!("읽기나 편집을 마친 뒤 다시 {again} 주세요."));
            }
        }
        if self.views[slot].owns_shared_file_work() && self.has_other_overlay_for_primary(slot)
            && !self.handoff_primary_to_overlay(slot) {
            return Err(format!("겹쳐 본 파일의 읽기나 저장을 마친 뒤 다시 {again} 주세요."));
        }
        if self.views[slot].overlay_owners().any(View::owns_shared_file_work)
            && self.has_other_reference_for_overlay(slot) && !self.handoff_overlay_file_work(slot) {
            return Err(format!("겹쳐 본 파일의 읽기를 마친 뒤 다시 {again} 주세요."));
        }
        Ok(())
    }

    /// Read a file into a view on a background thread (markers first, `views.rs`). The file
    /// the view showed is remembered where it was; the new one comes back to its own spot.
    pub(in crate::app) fn open_in(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf) {
        if self.dirty_prompt.is_some() { return; }
        if self.moving_batch().is_some() {
            let visible = self.open_views().contains(&slot);
            if self.defer_open(ctx, &path, move |app, ctx, p| {
                if app.open_views().contains(&slot) == visible { app.open_in(ctx, slot, p); }
            }) { return; }
        }
        let creating_tab = self.layout_tabs.active_id().is_none();
        let view = &self.views[slot];
        // A link can now point at a different take. Compare the worker's new
        // identity with the existing reader's binding, never the candidate itself.
        let same = match self.identity_candidate.borrow().as_ref() {
            Some((listed, identity)) if self.window.settings_read_only && listed == &path =>
                view.target().and_then(|p| view.bound_identity(p)).as_ref() == Some(identity),
            _ => view.target() == Some(path.as_path()),
        };
        if same && (view.loading.is_some() || !view.local_stage_incomplete()) {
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
        if let Err(why) = self.leave_shared_files(slot, shared_elsewhere, "열어") {
            self.discard_identity_candidate();
            self.notice = Some(why);
            return;
        }
        self.stop_owner_view(slot, shared_elsewhere);
        let previous_load = self.views[slot].loading.as_ref().map(|(path, _)| path.clone());
        let shared = self.find_shared_file(&path, slot);
        let wait_for_shared = shared.is_none() && self.file_is_loading_elsewhere(&path, slot);
        let retained = if shared.is_none() && !wait_for_shared { self.find_retained_document(&path) } else { None };
        self.cancel_pending_marker_job(slot);
        self.prepare_close_remote_view(slot);
        if let Some(location) = self.remote.sources.get(&path).cloned() {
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
        if let Some(tab) = self.layout_tabs.active_id() { self.window.failures.remove(&(tab, slot)); }
        if creating_tab { self.observe(true); }
        self.remember_app_source("layout", self.action_source());
        self.views[slot].open_request = Some(self.action_request("load_request", "Read file", ||
            serde_json::json!({"path":action_queue::path_text(&path),"view":slot + 1})));
        self.ensure_open_view(slot);
        self.remember(slot);
        // A file laid over this view goes with the file it was laid over.
        self.remove_view_overlays(slot);
        let restore = if self.no_persist { None } else { views::recall(&self.settings.file_memory, &path).cloned() };
        if let Some(shared) = shared {
            self.next_file_id += 1;
            self.views[slot].restore = restore.into();
            drop_later(self.views[slot].show_shared_file(shared, self.next_file_id, self.settings.speed, ctx.input(|i| i.time)));
            if let Some(request) = self.views[slot].open_request.take() {
                self.action_log.result(&request, "load_result", "Show shared file", ||
                    serde_json::json!({"file_id":self.views[slot].file_id,"view":slot + 1}));
            }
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
        let checked = self.moving_batch().map(|_| pending_identity.clone());
        self.views[slot].start_primary_load(ctx, path, restore, checked);
        self.views[slot].set_pending_identity(pending_identity);
        self.views[slot].set_fresh_open_candidate(retained);
        if let Some(old) = previous_load { self.promote_shared_waiter(ctx, &old); }
        self.error = None;
        self.record_implicit_file_open(creating_tab);
    }

    /// A first file after closing every view starts with the default panel arrangement.
    /// Undo restoring an old layout already supplied its own views and never resets it here.
    pub(in crate::app) fn ensure_open_view(&mut self, slot: usize) {
        if self.layout_tabs.active_id().is_none() { self.layout_tabs.add(None); }
        if self.open_views().is_empty() {
            dock::set_editor_layout(&mut self.dock, &dock::EditorLayout::Leaf { slots: vec![slot as u8], active: slot as u8 });
            self.activate(slot);
        }
    }

    /// Keep where a view is looking (files opened from the command line are not remembered).
    pub(in crate::app) fn remember(&mut self, slot: usize) {
        self.cache_remote(slot);
        if !self.no_persist && self.views[slot].remote.is_none() {
            if let Some(spot) = self.views[slot].spot() {
                views::remember(&mut self.settings.file_memory, spot);
            }
        }
    }

    /// If several views share a file, keep the pick in the active one.
    pub(in crate::app) fn remember_open_views(&mut self, open: Vec<usize>) {
        let active = self.active;
        for slot in open.into_iter().filter(|&i| i != active).chain([active]) {
            self.remember(slot);
        }
    }

    /// A 3D view dragged onto the layout tab row: a new tab with just that view (same loaded file,
    /// frame and camera), and the view leaves its first tab. A tab's only view already is a
    /// one-view tab and stays. Two undo steps: the first puts the view back, the second removes
    /// the new tab.
    pub(in crate::app) fn move_view_to_new_tab(&mut self, slot: usize) {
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
    fn stop_owner_view(&mut self, slot: usize, shared: bool) {
        if !shared && self.action_log.records(self.views[slot].path()) {
            self.action_log.stop();
        }
    }

    pub(in crate::app) fn close_view(&mut self, slot: usize) {
        if self.dirty_prompt.is_some() { return; }
        let open_before = self.open_views();
        if !open_before.contains(&slot) { return; }
        if !self.restoring_layout && open_before.len() == 1 {
            if let Some(id) = self.layout_tabs.active_id() { self.close_layout_tab(id); }
            return;
        }
        let shared_elsewhere = self.views[slot].target().is_some_and(|path| self.file_has_other_view(slot, path));
        if !self.restoring_layout && self.guard_view_removal(slot, marker_edit::PendingTransition::CloseView { slot }) { return; }
        if !self.restoring_layout {
            if let Err(why) = self.leave_shared_files(slot, shared_elsewhere, "닫아") {
                self.notice = Some(why);
                return;
            }
        }
        self.stop_owner_view(slot, shared_elsewhere);
        let previous_layout = dock::editor_layout(&self.dock);
        self.remember_app_source("layout", self.action_source());
        let previous_load = self.views[slot].loading.as_ref().map(|(path, _)| path.clone());
        self.cancel_pending_marker_job(slot);
        self.remember_closing(slot);
        self.remember(slot);
        let previous_remote = self.views[slot].remote_loading.as_ref().map(|(_, _, path)| path.clone());
        self.prepare_close_remote_view(slot);
        if let Some(path) = previous_remote { self.pending_shared_promotions.push(path); }
        let mut view = std::mem::take(&mut self.views[slot]);
        drop_later(view.anatomy.take());
        Self::park_overlay_readers(&mut view, &mut self.pending_shared_promotions);
        if let Some(path) = &previous_load {
            // Its preview may be on screen and moved by hand already.
            let restore = view.take_restore();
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
        } else if !open.contains(&self.active) {
            // `active` still names the closed view, so the action log can say which one was left.
            self.activate(open[0]);
        }
    }

    /// Markers, comment files or force plates arrived in any view; comment writes finished.
    pub(in crate::app) fn poll_loads(&mut self, ctx: &egui::Context) {
        self.poll_file_opens(ctx);
        self.refresh_graph_start();
        for slot in self.open_views() {
            let _span=crate::platform::bench_timing::span_view("view.load",Some(slot));
            if let Some((path, result)) = self.views[slot].poll_local_open(ctx, self.settings.speed, &mut self.next_file_id) {
                self.finish_load(ctx, slot, path, result);
            }
            self.views[slot].poll_comments();
            let view = &mut self.views[slot];
            if std::mem::take(&mut view.restore_link) {
                view.link_labeling_to_scene(self.settings.labeling_link);
            }
            let overlay_warning = std::mem::take(&mut view.lanes.overlay_warning) | view.graph.take_overlay_warning();
            if std::mem::take(&mut view.pick_warning) {
                self.takm_note = Some((views::UNCERTAIN_PICK.into(), ctx.input(|i| i.time)));
            } else if overlay_warning {
                self.takm_note = Some(("어느 마커인지 구별할 수 없어 점선을 뺐어요.".into(), ctx.input(|i| i.time)));
            }
            self.views[slot].poll_analog();
            if !self.marker_saving(slot) { self.views[slot].request_emg(ctx); }
        }
        self.poll_comment_ids(ctx);
        self.poll_overlays(ctx);
        self.poll_remote_writes(ctx);
        self.poll_comment_writes(ctx);
        let converted = self.poll_takm(ctx);
        self.poll_c3d(ctx);
        self.advance_takm_batch(ctx, converted);
        self.poll_remote_convert(ctx);
        // Keep the same SSH stage through every sizing pass of one painted frame.
        if ctx.output(|output| output.num_completed_passes == 0) {
            self.poll_ssh(ctx);
        }
        self.poll_progress_write(ctx);
        self.poll_recording_jobs(ctx);
        self.advance_progress_batch(ctx);
        self.poll_file_job(ctx);
        self.poll_folder_find();
        self.poll_explorer_saves(ctx);
        self.poll_remote_emg(ctx);
    }

    fn finish_load(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, result: Result<(), String>) {
        if let Some(request) = self.views[slot].open_request.take() {
            self.action_log.result(&request, "load_result", "Finished file read", ||
                serde_json::json!({"file_id": self.views[slot].file_id, "view":slot + 1, "error":result.as_ref().err()}));
        }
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

    /// What a click in the Explorer asked for (applied after drawing).
    pub(in crate::app) fn explorer_action(&mut self, ctx: &egui::Context, a: WsAction) {
        if self.dirty_prompt.is_some() { return; }
        let remote = match &a {
            WsAction::Open(p) | WsAction::OpenSide(p) | WsAction::OpenNewTab(p) | WsAction::Overlay(p) => workspace::remote_address(p),
            _ => None,
        };
        if let Some((root, location)) = remote {
            match a {
                WsAction::Open(_) | WsAction::OpenSide(_) | WsAction::OpenNewTab(_) => {
                    if !self.remote.manager.is_connected(&root.alias) {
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
                if self.defer_open(ctx, &p, |app, ctx, p| app.explorer_action(ctx, WsAction::OpenNewTab(p))) { return; }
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
    pub(in crate::app) fn pick_file(&mut self, ctx: &egui::Context, side: bool) {
        let mut dialog = rfd::FileDialog::new();
        for (name, exts) in OPEN_FILTERS {
            dialog = dialog.add_filter(name, exts);
        }
        if let Some(dir) = self.settings.recent.first().and_then(|r| PathBuf::from(r).parent().map(|p| p.to_path_buf())) {
            dialog = dialog.set_directory(dir);
        }
        let picked = if cfg!(test) { None } else { dialog.pick_file() };
        if let Some(path) = picked {
            if side {
                self.open_side(ctx, path);
            } else {
                self.open(ctx, path);
            }
        } else {
            self.log_action("open_cancelled", "Canceled Open dialog", || serde_json::json!({"beside": side}));
        }
    }
}
