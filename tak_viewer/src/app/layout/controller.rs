//! Integration of whole-layout tabs with the existing dock and view slots.
use crate::app::*;
use crate::ui::dock::EditorLayout;
use layout_tabs::{ClosedItem, TabId};
use std::collections::HashSet;

#[cfg(test)]
thread_local! { static FILE_IDENTITY_FALLBACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
pub(in crate::app) fn reset_identity_fallbacks() { FILE_IDENTITY_FALLBACKS.with(|count| count.set(0)); }

#[cfg(test)]
pub(in crate::app) fn identity_fallbacks() -> usize { FILE_IDENTITY_FALLBACKS.with(std::cell::Cell::get) }

/// Asks the disk.
pub(in crate::app) fn file_identity(path: &Path) -> PathBuf {
    #[cfg(test)] FILE_IDENTITY_FALLBACKS.with(|count| count.set(count.get() + 1));
    tak_core::take_paths::resolved(path)
}

#[derive(Clone)]
pub(in crate::app) struct ViewTransfer {
    pub source: TabId,
    pub destination: TabId,
    pub slot: usize,
    pub original: EditorLayout,
    pub remaining: EditorLayout,
    pub active: usize,
    pub remaining_active: usize,
}

impl TakViewerApp {
    pub(in crate::app) fn notice_open_file_limit(&mut self) {
        self.notice = Some(format!("서로 다른 파일은 전체에서 {MAX_OPEN_FILES}개까지 열 수 있어요. 다른 파일을 닫고 다시 시도해 주세요."));
    }

    pub(crate) fn open_shot_tabs(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        for (index, group) in files.chunks(MAX_VIEWS).enumerate() {
            if index != 0 { self.new_layout_tab(); }
            for file in group {
                self.open_side(ctx, workspace::resolve_path(&file.to_string_lossy()));
            }
        }
    }

    pub(crate) fn shot_tabs_ready(&self, count: usize) -> bool {
        self.live_views().filter(|view| view.data.is_some()).count() == count
    }

    /// A fresh open resolves its requested path once. Bound views are identified by the
    /// canonical path captured by their reader, so a later symlink change is never hidden
    /// behind a process-wide path cache.
    pub(in crate::app) fn admit_identity(&self, path: &Path) -> PathBuf {
        let identity = self.checked_identity(path).unwrap_or_else(|| file_identity(path));
        *self.identity_candidate.borrow_mut() = Some((path.to_path_buf(), identity.clone()));
        identity
    }

    pub(in crate::app) fn discard_identity_candidate(&self) { self.identity_candidate.borrow_mut().take(); }

    pub(in crate::app) fn discard_identity_candidate_for(&self, path: &Path) {
        let mut candidate = self.identity_candidate.borrow_mut();
        if candidate.as_ref().is_some_and(|(requested, _)| requested == path) { candidate.take(); }
    }

    pub(in crate::app) fn known_identity(&self, path: &Path) -> PathBuf {
        if let Some((candidate, identity)) = self.identity_candidate.borrow().as_ref() {
            if candidate == path { return identity.clone(); }
        }
        self.checked_identity(path).or_else(|| self.bound_in_views(path)).unwrap_or_else(|| file_identity(path))
    }

    /// The identity some live view already read `path` under. Never asks the disk.
    pub(in crate::app) fn bound_in_views(&self, path: &Path) -> Option<PathBuf> {
        self.live_views().find_map(|view| view.bound_identity(path).or_else(|| view.overlay_bound_identity(path)))
    }

    pub(in crate::app) fn bound_primary_identity(view: &View, path: &Path) -> PathBuf {
        view.bound_identity(path).unwrap_or_else(|| file_identity(path))
    }

    pub(in crate::app) fn bound_overlay_identity(view: &View, path: &Path) -> PathBuf {
        view.overlay_bound_identity(path).unwrap_or_else(|| file_identity(path))
    }

    /// The view shows, reads or waits for the file `wanted`.
    fn shows_identity(view: &View, wanted: &Path) -> bool {
        view.shared_target().is_some_and(|path| Self::bound_primary_identity(view, &path) == wanted)
    }

    fn waits_for_identity(view: &View, wanted: &Path) -> bool {
        view.waiting_shared_path().is_some_and(|path| Self::bound_primary_identity(view, path) == wanted)
    }

    fn finish_layout_playback(&mut self) {
        let playing: Vec<usize> = self.open_views().into_iter().filter(|&slot| self.views[slot].pb.playing).collect();
        for &slot in &playing { self.views[slot].pb.pause(); }
        self.observe(true);
        // Preserve each tab's play state while hidden; activation resets its time anchor so
        // no frames elapse for a tab that was not drawn.
        for slot in playing { self.views[slot].pb.playing = true; }
    }
    pub(in crate::app) fn add_view_file_identities(view: &View, files: &mut HashSet<PathBuf>) {
        Self::count_view_files(view, files, false, file_identity);
    }

    /// Skip only the outgoing primary occurrence. Another view, overlay or pending
    /// reader of that source still contributes its own reference to the set.
    pub(in crate::app) fn count_view_files(
        view: &View, files: &mut HashSet<PathBuf>, replacing: bool, fallback: impl Fn(&Path) -> PathBuf,
    ) {
        let primary = |owner: &View, path: &Path| owner.bound_identity(path).unwrap_or_else(|| fallback(path));
        // An incoming reader takes the displayed file's place. A shared waiter
        // owns no reader, so keep its previous file until the owner succeeds.
        let reading = view.loading.is_some() || view.remote_loading.is_some();
        if let Some(path) = view.path().filter(|_| !replacing && !reading) {
            files.insert(primary(view, path));
        }
        if let Some(path) = view.shared_target().filter(|_| !replacing || reading || view.waiting_shared_path().is_some()) {
            files.insert(primary(view, &path));
        }
        for path in view.overlay_paths() {
            files.insert(view.overlay_bound_identity(path).unwrap_or_else(|| fallback(path)));
        }
        for owner in view.overlay_owners() {
            if let Some(path) = owner.shared_target() { files.insert(primary(owner, &path)); }
        }
    }

    pub(in crate::app) fn open_file_identities(&self, exclude_active_slot: Option<usize>) -> HashSet<PathBuf> {
        self.open_file_identities_with(exclude_active_slot, file_identity)
    }

    pub(in crate::app) fn open_file_identities_with(
        &self, exclude_active_slot: Option<usize>, fallback: fn(&Path) -> PathBuf,
    ) -> HashSet<PathBuf> {
        let mut files = HashSet::new();
        let replacing = exclude_active_slot.map(|slot| self.view_place(slot));
        for (place, view) in self.live_places() {
            Self::count_view_files(view, &mut files, Some(place) == replacing, fallback);
        }
        if let Some((_, destination)) = self.takm_reserved_replacement() { files.insert(destination); }
        files
    }

    pub(in crate::app) fn allow_open_file(&mut self, path: &Path, exclude_active_slot: Option<usize>) -> bool {
        if self.window.settings_read_only && self.identity_candidate.borrow().as_ref().is_some_and(|(p, _)| p == path) {
            let files = self.open_file_identities(exclude_active_slot);
            if files.len() < MAX_OPEN_FILES || files.contains(&self.known_identity(path)) { return true; }
            self.notice_open_file_limit();
            return false;
        }
        self.allow_open_files(&[path.to_path_buf()], exclude_active_slot)
    }

    pub(in crate::app) fn allow_replace_overlay(&mut self, path: &Path, _slot: usize) -> bool {
        let mut files = self.open_file_identities(None);
        files.insert(if self.restoring_layout { self.known_identity(path) } else { self.admit_identity(path) });
        if files.len() <= MAX_OPEN_FILES { return true; }
        self.discard_identity_candidate();
        self.notice_open_file_limit();
        false
    }

    pub(in crate::app) fn allow_open_files(&mut self, paths: &[PathBuf], exclude_active_slot: Option<usize>) -> bool {
        let mut files = self.open_file_identities(exclude_active_slot);
        files.extend(paths.iter().map(|path| self.admit_identity(path)));
        if files.len() <= MAX_OPEN_FILES { return true; }
        self.discard_identity_candidate();
        self.notice_open_file_limit();
        false
    }

    pub(in crate::app) fn file_has_other_view(&self, slot: usize, path: &Path) -> bool {
        // Look up the outgoing view, even if a replacement has the same listed name.
        let id = self.views[slot].bound_identity(path).unwrap_or_else(|| self.known_identity(path));
        self.other_views(slot).any(|view| Self::shows_identity(view, &id))
    }

    /// Read-only lookup in the same source order as `find_shared_file`. A source with no
    /// wrapper yet still exposes its document identity without allocating or publishing.
    fn retained_adoption_ready(&self, retained: &View, path: &Path) -> Option<bool> {
        let wanted = self.known_identity(path);
        for source in self.live_views() {
            if Self::shows_identity(source, &wanted) && source.waiting_shared_path().is_none() {
                if let Some(ready) = retained.can_adopt_from_view(source) { return Some(ready); }
            }
        }
        for owner in self.live_views().flat_map(View::overlay_owners) {
            if Self::shows_identity(owner, &wanted) {
                if let Some(ready) = retained.can_adopt_from_view(owner) { return Some(ready); }
            }
        }
        if self.restoring_layout {
            for held in &self.layout_restore_files {
                let source = held.view();
                if source.shared_target().is_some_and(|p| Self::same_local_path(&p, path)) {
                    if let Some(ready) = retained.can_adopt_from_view(source) { return Some(ready); }
                }
                for owner in source.overlay_owners() {
                    if owner.shared_target().is_some_and(|p| Self::same_local_path(&p, path)) {
                        if let Some(ready) = retained.can_adopt_from_view(owner) { return Some(ready); }
                    }
                }
            }
        }
        None
    }

    /// Check every adoption before a batch removes any retained runtime from history.
    pub(in crate::app) fn retained_view_ready(&self, view: &View) -> bool {
        if view.waiting_shared_path().is_none() {
            if let Some(path) = view.shared_target() {
                if let Some(ready) = self.retained_adoption_ready(view, &path) {
                    if !ready { return false; }
                } else if self.file_is_loading_elsewhere(&path, usize::MAX) { return false; }
            }
        }
        for owner in view.overlay_owners() {
            let Some(path) = owner.shared_target() else { continue };
            if let Some(ready) = self.retained_adoption_ready(owner, &path) {
                if !ready { return false; }
            } else if self.file_is_loading_elsewhere(&path, usize::MAX) { return false; }
        }
        true
    }

    /// A file may have been opened afresh after this view was closed. Reuse that live
    /// document instead of resurrecting a second independent document for the same path.
    fn reconcile_retained_view(&mut self, view: &mut View) -> bool {
        if !self.retained_view_ready(view) {
            self.notice = Some("닫은 화면이나 겹쳐 본 파일의 작업이 아직 끝나지 않았어요. 읽기·편집·저장이 끝난 뒤 다시 열어 주세요.".into());
            return false;
        }
        if view.waiting_shared_path().is_none() {
            if let Some(path) = view.shared_target() {
                if let Some(shared) = self.find_shared_file(&path, usize::MAX) {
                    if !view.adopt_shared_preserving_state(shared, self.layout_time) {
                        self.notice = Some("닫은 화면의 편집이나 저장이 아직 끝나지 않았어요. 작업을 마친 뒤 다시 열어 주세요.".into());
                        return false;
                    }
                } else if self.file_is_loading_elsewhere(&path, usize::MAX) {
                    self.notice = Some("같은 파일을 읽는 중이에요. 읽기가 끝난 뒤 다시 열어 주세요.".into());
                    return false;
                }
            }
        }
        for owner in view.overlay_owners_mut() {
            let Some(path) = owner.shared_target() else { continue };
            if let Some(shared) = self.find_shared_file(&path, usize::MAX) {
                if !owner.adopt_shared_preserving_state(shared, self.layout_time) {
                    self.notice = Some("겹쳐 본 파일의 편집이나 저장이 아직 끝나지 않았어요. 작업을 마친 뒤 다시 열어 주세요.".into());
                    return false;
                }
            } else if self.file_is_loading_elsewhere(&path, usize::MAX) {
                self.notice = Some("겹쳐 본 파일을 읽는 중이에요. 읽기가 끝난 뒤 다시 열어 주세요.".into());
                return false;
            }
        }
        view.sync_shared();
        true
    }

    /// Move a shared document's running workers to a surviving view before its owner closes.
    /// The first view of the document decides, also when it cannot take them.
    pub(in crate::app) fn handoff_shared_owner(&mut self, slot: usize) -> bool {
        fn hand_over(source: &mut View, source_ui: &mut marker_edit::MarkerUi, target: &mut View, target_ui: &mut marker_edit::MarkerUi) -> bool {
            if source_ui.conflicts_with(target_ui) { return false; }
            if source.owns_shared_file_work() && !source.transfer_shared_loads(target) { return false; }
            source_ui.transfer_work_to(target_ui, target.file_id);
            true
        }
        let Some(document) = self.views[slot].document_id() else { return false };
        let (source, mut others) = view_walk::split_out(&mut self.views, slot);
        let (source_ui, mut other_uis) = view_walk::split_out(&mut self.marker_ui, slot);
        if let Some((other, target)) = others.find(|(_, view)| view.document_id() == Some(document)) {
            let (_, target_ui) = other_uis.find(|(index, _)| *index == other).expect("one work list per view");
            return hand_over(source, source_ui, target, target_ui);
        }
        for (_, layout) in view_walk::hidden_mut(&mut self.layout_tabs) {
            if let Some((target, target_ui)) = layout.views.iter_mut().zip(&mut layout.marker_ui).find(|(view, _)| view.document_id() == Some(document)) {
                return hand_over(source, source_ui, target, target_ui);
            }
        }
        false
    }

    /// Transfer the only deferred reader from a closing primary to a surviving overlay.
    pub(in crate::app) fn handoff_primary_to_overlay(&mut self, slot: usize) -> bool {
        let Some(document) = self.views[slot].document_id() else { return false };
        if self.marker_ui[slot].has_pending_work() { return false; }
        let (source, others) = view_walk::split_out(&mut self.views, slot);
        let hidden = view_walk::hidden_mut(&mut self.layout_tabs).flat_map(|(_, layout)| &mut layout.views);
        others.map(|(_, view)| view).chain(hidden)
            .any(|target| target.overlay_index(document).is_some() && source.transfer_primary_work_to_overlay(target))
    }

    pub(in crate::app) fn has_other_overlay_for_primary(&self, slot: usize) -> bool {
        let Some(document) = self.views[slot].document_id() else { return false };
        self.other_views(slot).any(|view| view.overlay_index(document).is_some())
    }

    pub(in crate::app) fn has_other_reference_for_overlay(&self, slot: usize) -> bool {
        self.views[slot].overlay_owners().filter_map(View::document_id).any(|document| {
            self.other_views(slot).any(|view| view.document_id() == Some(document) || view.overlay_index(document).is_some())
        })
    }

    /// Restore exactly the view that was moved to reopen history by a close action.
    pub(in crate::app) fn restore_closed_view_for_history(&mut self, ctx: &egui::Context, tab: TabId, slot: usize, path: &Path, file_id: usize) -> bool {
        let key = view_walk::ClosedKey { tab: Some(tab), slot, file_id, path: Some(path) };
        let item = self.layout_tabs.take_closed_where(|item| key.find(item).is_some());
        let Some(ClosedItem::View { tab_id, index, view }) = item else { return false };
        let Some(closed) = self.admit_closed_view(tab_id, index, view) else { return false };
        self.install_closed_view(ctx, slot, closed.view, closed.marker_ui);
        true
    }

    /// A view from the reopen history joins the live document of its file. One with unfinished
    /// work goes back into the history, and the notice says why.
    fn admit_closed_view(&mut self, tab_id: TabId, index: usize, mut closed: ClosedLayoutView) -> Option<ClosedLayoutView> {
        if !closed.marker_ui.has_pending_work() && self.reconcile_retained_view(&mut closed.view) { return Some(closed); }
        if self.notice.is_none() { self.notice = Some("닫힌 화면의 편집이나 저장이 아직 끝나지 않았어요.".into()); }
        drop_later(self.layout_tabs.remember_closed(ClosedItem::View { tab_id, index, view: closed }));
        None
    }

    fn install_closed_view(&mut self, ctx: &egui::Context, slot: usize, mut view: View, marker_ui: marker_edit::MarkerUi) {
        view.sync_shared();
        drop_later(Some(std::mem::replace(&mut self.views[slot], view)));
        drop_later(Some(std::mem::replace(&mut self.marker_ui[slot], marker_ui)));
        self.handoff_closed_file_work(slot);
        self.resume_reopened_overlay_reads(ctx, slot);
    }

    /// Return a view to the same reopen history when a close is redone.
    pub(in crate::app) fn remember_closed_view_for_history(&mut self, tab: TabId, slot: usize) -> bool {
        if slot >= MAX_VIEWS || self.views[slot].target().is_none() { return false; }
        let layout = dock::editor_layout(&self.dock);
        let mut view = std::mem::take(&mut self.views[slot]);
        drop_later(view.anatomy.take());
        Self::park_overlay_readers(&mut view, &mut self.pending_shared_promotions);
        let marker_ui = std::mem::take(&mut self.marker_ui[slot]);
        let evicted = self.layout_tabs.record_closed_view(tab, slot, ClosedLayoutView { view, marker_ui, slot, layout });
        drop_later(evicted);
        true
    }

    /// Find an already-loaded copy; the returned handle shares both data and edit document.
    pub(in crate::app) fn find_shared_file(&mut self, path: &Path, exclude: usize) -> Option<views::SharedFile> {
        let wanted = self.known_identity(path);
        let own = self.view_place(exclude);
        for (place, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            if place != own && Self::shows_identity(view, &wanted) && view.waiting_shared_path().is_none() {
                if let Some(shared) = view.shared_file() { return Some(shared); }
            }
        }
        if let Some(shared) = self.find_shared_overlay_file(path) { return Some(shared); }
        if let Some(shared) = self.find_layout_restore_file(path) { return Some(shared); }
        None
    }

    /// Ordinary opens reread closed-only files. Keep only a candidate undo identity, which
    /// the new reader may restore after its independent source stamp proves unchanged.
    pub(in crate::app) fn find_retained_document(&mut self, path: &Path) -> Option<views::RetainedDocument> {
        let wanted = self.known_identity(path);
        let candidate = |view: &View| Self::shows_identity(view, &wanted).then(|| view.retained_document()).flatten();
        for (view, ui) in self.layout_tabs.closed_items_mut().rev().flat_map(view_walk::closed_views_mut) {
            if !ui.has_pending_work() {
                if let Some(candidate) = candidate(view) { return Some(candidate); }
            }
            if let Some(candidate) = view.overlay_owners().find_map(candidate) { return Some(candidate); }
        }
        None
    }

    /// A closed runtime can own the sole deferred force/EMG reader. Move it to a freshly
    /// opened or restored primary/overlay sharing its document before the view is used.
    pub(in crate::app) fn handoff_closed_file_work(&mut self, slot: usize) {
        let primary = self.views[slot].document_id();
        if primary.is_none() && !self.views[slot].has_overlays() { return; }
        for (source, _) in self.layout_tabs.closed_items_mut().rev().flat_map(view_walk::closed_views_mut) {
            if source.owns_shared_file_work() {
                if source.document_id().is_some() && source.document_id() == primary {
                    source.transfer_shared_loads(&mut self.views[slot]);
                } else {
                    source.transfer_primary_work_to_overlay(&mut self.views[slot]);
                }
            }
            source.transfer_overlay_work_to(&mut self.views[slot]);
        }
    }

    pub(in crate::app) fn file_is_loading_elsewhere(&self, path: &Path, exclude: usize) -> bool {
        let wanted = self.known_identity(path);
        let matches = |view: &View| view.loading.as_ref().is_some_and(|(p, _)| Self::bound_primary_identity(view, p) == wanted);
        self.other_views(exclude).any(matches) || self.overlay_file_is_loading(path)
    }

    /// The original read finished: attach all waiting views without another file read.
    pub(in crate::app) fn attach_shared_waiters(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(shared) = self.find_shared_file(path, usize::MAX) else { return };
        let wanted = self.known_identity(path);
        let now = ctx.input(|input| input.time);
        let speed = self.settings.speed;
        // A fresh read supersedes old closed aliases and their deferred readers. Otherwise
        // reopening an older alias after this owner closes could revive stale data/jobs,
        // even when an unchanged source deliberately preserved its edit document identity.
        let blocked: HashSet<_> = self.overlay_marker_ui.iter().filter(|(_, ui)| ui.has_pending_work()).map(|(id, _)| *id).collect();
        let reconcile = |view: &mut View| {
            if !view.document_id().is_some_and(|id| blocked.contains(&id))
                && Self::shows_identity(view, &wanted)
                && view.adopt_shared_preserving_state(shared.clone(), now) {
                view.cancel_load();
            }
        };
        for (view, ui) in self.layout_tabs.closed_items_mut().flat_map(view_walk::closed_views_mut) {
            if !ui.has_pending_work() { reconcile(view); }
            for owner in view.overlay_owners_mut() { reconcile(owner); }
        }
        for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            if Self::waits_for_identity(view, &wanted) {
                self.next_file_id += 1;
                drop_later(view.show_shared_file(shared.clone(), self.next_file_id, speed, now));
                if let Some(request) = view.open_request.take() {
                    self.action_log.result(&request, "load_result", "Show shared file", || serde_json::json!({"file_id":view.file_id}));
                }
            }
        }
        self.discard_identity_candidate_for(path);
    }

    /// A failed shared read must release every duplicate waiter; none may spin forever.
    pub(in crate::app) fn fail_shared_waiters(&mut self, path: &Path) {
        let wanted = self.known_identity(path);
        for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            if Self::waits_for_identity(view, &wanted) {
                view.clear_shared_wait();
                if let Some(request) = view.open_request.take() {
                    self.action_log.result(&request, "load_result", "Shared read failed", || serde_json::json!({"failed":true}));
                }
            }
        }
        self.discard_identity_candidate_for(path);
    }

    /// If the sole in-flight owner closes, let one waiting view finish the shared open.
    pub(in crate::app) fn promote_shared_waiter(&mut self, ctx: &egui::Context, path: &Path) {
        if !self.live_views().any(|view| view.waiting_shared_path().is_some()
            || (0..views::OVERLAY_LIMIT).any(|i| view.overlay_waiting_path_at(i).is_some())) { return; }
        if self.promote_remote_shared_waiter(ctx, path) { return; }
        if self.find_shared_file(path, usize::MAX).is_some() {
            self.attach_shared_waiters(ctx, path);
            self.promote_overlay_waiter(ctx, path);
            return;
        }
        if self.file_is_loading_elsewhere(path, usize::MAX) { return; }
        let wanted = self.known_identity(path);
        #[cfg(test)]
        let hold_loads = self.hold_loads;
        let checked = self.moving_batch().map(|_| wanted.clone());
        for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            if !Self::waits_for_identity(view, &wanted) { continue; }
            if let Some((path, restore)) = view.take_shared_wait() {
                #[cfg(test)]
                if hold_loads { view.hold_load(path, restore); view.set_pending_identity(wanted); return; }
                view.start_primary_load(ctx, path, restore, checked);
                view.set_pending_identity(wanted);
            }
            return;
        }
        self.promote_overlay_waiter(ctx, path);
    }

    /// Only tabs with already-running file reads or an explicit EMG request are visited.
    /// No playback, 3D scene, graph or idle hidden view is processed here.
    pub(in crate::app) fn poll_hidden_file_work(&mut self, ctx: &egui::Context) {
        let mut arrived = Vec::new();
        let mut failed = Vec::new();
        let speed = self.settings.speed;
        let saving = self.saving_documents();
        for (tab, slot) in self.hidden_file_locations() {
            let Some(runtime) = self.layout_tabs.work_payload_mut(tab).and_then(|tab| tab.layout.as_mut()) else { continue };
            let view = &mut runtime.views[slot];
            if let Some((path, result)) = view.poll_local_open(ctx, speed, &mut self.next_file_id) {
                if let Some(request) = view.open_request.take() {
                    self.action_log.result(&request, "load_result", "Finished hidden file read", ||
                        serde_json::json!({"file_id":view.file_id,"tab":tab,"view":slot + 1,"error":result.as_ref().err()}));
                }
                match result {
                    Ok(()) => arrived.push(path),
                    Err(reason) => {
                        view.comments_rx = None;
                        self.error = Some(format!("{}\n\n{}", path.display(), reason));
                        failed.push((tab, slot, path, reason));
                    }
                }
            }
            view.poll_started_comment_ids();
            view.poll_comments();
            view.poll_analog();
            if !view.document_id().is_some_and(|id| saving.contains(&id)) { view.request_emg(ctx); }
            view.poll_overlay_file_work_gated(ctx, |id| !id.is_some_and(|id| saving.contains(&id)));
            self.reindex_hidden_slot(tab, slot);
        }
        for path in arrived {
            if self.find_shared_file(&path, usize::MAX).is_some() {
                self.attach_shared_waiters(ctx, &path);
            } else {
                self.promote_shared_waiter(ctx, &path);
            }
        }
        for (tab, slot, path, reason) in failed {
            self.record_window_failure(tab, slot, &path, &reason);
            self.fail_shared_waiters(&path);
        }
    }

    /// A marker/save worker started in a tab can finish after that tab is hidden. Visit only
    /// tabs that own such workers, and only between gestures, so history remains ordered.
    pub(in crate::app) fn poll_hidden_marker_work(&mut self, ctx: &egui::Context) {
        if self.hold.is_some() || self.comment_edit.is_some()
            || (self.typing(ctx) && self.dirty_prompt.is_none()) || ctx.input(|input| input.pointer.any_down()) { return; }
        let pending = self.hidden_marker_tabs();
        if pending.is_empty() { return; }
        if self.layout_tabs.active_id().is_none() { return; }
        self.observe(true);
        // A save belonging to a hidden sibling must finish even while a dirty dialog is open.
        // Keep the dialog out of the temporary runtime and complete it only after returning.
        let prompt = self.dirty_prompt.take();
        for id in pending {
            self.visit_layout_tab(id, |app| {
                app.observe(false);
                app.poll_marker_jobs(ctx);
                app.poll_marker_saves(ctx);
            });
        }
        self.observe(false);
        if let Some(mut prompt) = prompt {
            if self.overlay_prompt().is_some() { self.dirty_prompt = Some(prompt); return; }
            self.views[prompt.slot].sync_shared();
            if prompt.saving && !self.marker_saving(prompt.slot) {
                prompt.saving = false;
                if !self.views[prompt.slot].marker_dirty() && !self.comments_unsaved(prompt.slot)
                    && !self.marker_job_running(prompt.slot) && self.views[prompt.slot].edit_refresh.is_none() {
                    self.finish_prompt(ctx, prompt);
                    return;
                }
            }
            self.dirty_prompt = Some(prompt);
        }
    }

    /// A restore cannot exceed the same distinct-file cap as a fresh open.
    fn allow_restore_tab(&mut self, id: TabId) -> bool {
        let mut files = self.open_file_identities(None);
        let Some(closed) = self.layout_tabs.closed_items().find_map(|item| match item {
            ClosedItem::Tab(closed) if closed.tab.id == id => Some(closed),
            _ => None,
        }) else { return false };
        if let Some(runtime) = &closed.tab.layout {
            for view in &runtime.views { Self::add_view_file_identities(view, &mut files); }
        }
        if files.len() <= MAX_OPEN_FILES { return true; }
        self.notice_open_file_limit();
        false
    }

    /// Rebuild a tab of a closed batch whose runtime is gone from the recently closed list.
    pub(in crate::app) fn create_layout_tab_for_undo(&mut self, id: TabId, name: &str, index: usize, paths: &[PathBuf]) -> bool {
        if self.layout_tabs.tab(id).is_some() { return false; }
        let mut files = self.open_file_identities(None);
        files.extend(paths.iter().map(|path| self.known_identity(path)));
        if files.len() > MAX_OPEN_FILES {
            self.notice_open_file_limit();
            return false;
        }
        self.stash_layout_runtime();
        let closed = layout_tabs::ClosedTab {
            tab: layout_tabs::LayoutTab { id, name: name.to_owned(), layout: Some(LayoutRuntime::default()) },
            index,
        };
        let restored = self.layout_tabs.restore_tab(closed);
        let runtime = self.layout_tabs.tab_mut(restored).and_then(|tab| tab.layout.take()).unwrap_or_default();
        self.install_layout_runtime(runtime);
        true
    }
    /// Migrate the single-layout settings or restore every persisted top tab.
    pub(in crate::app) fn restore_layout_tabs(&mut self, ctx: &egui::Context) {
        let Some(saved) = self.settings.layout_tabs.take() else {
            self.restore_views(ctx);
            if self.open_views().is_empty() { self.layout_tabs = Default::default(); }
            return;
        };
        let desired = self.settings.active_layout_tab;
        self.layout_tabs = Default::default();
        self.install_layout_runtime(LayoutRuntime::default());
        let mut ids = Vec::new();
        for saved_tab in saved {
            self.stash_layout_runtime();
            let id = self.layout_tabs.add(None);
            if !saved_tab.name.trim().is_empty() { let _ = self.layout_tabs.rename(id, &saved_tab.name); }
            ids.push(id);
            let mut runtime = LayoutRuntime::default();
            runtime.layout = dock::valid_editor_layout(&saved_tab.layout);
            runtime.active = usize::from(saved_tab.active).min(MAX_VIEWS - 1);
            runtime.graph_boxes = saved_tab.graph_boxes;
            runtime.plate_boxes = saved_tab.plate_boxes;
            runtime.plate_channels = saved_tab.plate_channels;
            super::panes::fit_graph_places(&mut runtime.graph_boxes, &mut runtime.plate_boxes, &mut runtime.plate_channels);
            self.install_layout_runtime(runtime);
            let open = self.open_views();
            for item in saved_tab.views {
                let slot = usize::from(item.slot);
                let own = item.spot.filter(|spot| spot.path == item.path);
                let path = PathBuf::from(item.path);
                if !open.contains(&slot) || remote_ui::is_remote_key(&path) || !path.is_file() { continue; }
                self.open_in(ctx, slot, path);
                let older = self.views[slot].restore.spot.take();
                self.views[slot].restore.spot = match own { Some(own) => Some(own.with_camera_of(older)), None => older };
            }
            // Missing files do not create phantom 3D views.
            for slot in self.open_views() {
                if self.views[slot].target().is_none() { dock::remove_view(&mut self.dock, slot as u8); }
            }
        }
        if let Some(&selected) = ids.get(desired.min(ids.len().saturating_sub(1))) {
            if self.layout_tabs.active_id() != Some(selected) { self.switch_layout_tab_internal(selected); }
        }
    }

    /// Record each tab's independent small viewing state, not its large data buffers.
    pub(in crate::app) fn sync_layout_settings(&mut self) {
        fn save_tab(name: &str, layout: EditorLayout, active: usize, views: &[View; MAX_VIEWS],
                    graph_boxes: &[GraphBox], plate_boxes: &[GraphBox], plate_channels: &[LaneSet]) -> SavedLayoutTab {
            let saved_views = views.iter().enumerate().filter_map(|(slot, view)| {
                if view.remote.is_some() || view.remote_loading.is_some() { return None; }
                let path = view.target()?;
                if remote_ui::is_remote_key(path) { return None; }
                Some(SavedLayoutView {
                    slot: slot as u8,
                    path: path.to_string_lossy().into_owned(),
                    spot: view.target_spot(),
                })
            }).collect();
            SavedLayoutTab {
                name: name.to_owned(), layout, views: saved_views, active: active as u8,
                graph_boxes: graph_boxes.to_vec(), plate_boxes: plate_boxes.to_vec(), plate_channels: plate_channels.to_vec(),
            }
        }
        let active = self.layout_tabs.active_id();
        let mut saved = Vec::with_capacity(self.layout_tabs.tabs().len());
        for tab in self.layout_tabs.tabs() {
            if Some(tab.id) == active {
                saved.push(save_tab(&tab.name, dock::editor_layout(&self.dock), self.active, &self.views,
                    &self.settings.graph_boxes, &self.settings.plate_boxes, &self.settings.plate_channels));
            } else if let Some(runtime) = &tab.layout {
                saved.push(save_tab(&tab.name, runtime.layout.clone(), runtime.active, &runtime.views,
                    &runtime.graph_boxes, &runtime.plate_boxes, &runtime.plate_channels));
            }
        }
        self.settings.active_layout_tab = self.layout_tabs.tabs().iter().position(|tab| Some(tab.id) == active).unwrap_or(0);
        self.settings.layout_tabs = Some(saved);
    }

    /// Take the active layout out of the app without copying view data or cancelling jobs.
    fn take_layout_runtime(&mut self) -> LayoutRuntime {
        LayoutRuntime {
            views: std::mem::replace(&mut self.views, std::array::from_fn(|_| View::default())),
            marker_ui: std::mem::replace(&mut self.marker_ui, std::array::from_fn(|_| marker_edit::MarkerUi::default())),
            layout: dock::editor_layout(&self.dock),
            active: self.active,
            graph_boxes: std::mem::replace(&mut self.settings.graph_boxes, vec![GraphBox::default(); MAX_VIEWS]),
            plate_boxes: std::mem::replace(&mut self.settings.plate_boxes, vec![GraphBox::default(); MAX_VIEWS]),
            plate_channels: std::mem::replace(&mut self.settings.plate_channels, vec![LaneSet::default(); MAX_VIEWS]),
        }
    }

    /// Put a tab's own things into the app and nothing more. `install_layout_runtime` also goes there.
    fn put_layout_runtime(&mut self, mut runtime: LayoutRuntime) {
        for view in &mut runtime.views { view.sync_shared(); }
        dock::set_editor_layout(&mut self.dock, &runtime.layout);
        self.views = runtime.views;
        self.marker_ui = runtime.marker_ui;
        self.settings.graph_boxes = runtime.graph_boxes;
        self.settings.plate_boxes = runtime.plate_boxes;
        self.settings.plate_channels = runtime.plate_channels;
        let open = self.open_views();
        self.active = if open.contains(&runtime.active) { runtime.active } else { open.first().copied().unwrap_or(0) };
    }

    /// Enter a tab: the keyboard and the Explorer follow its active view, playback resumes, and
    /// what pointed into the tab before ends.
    fn install_layout_runtime(&mut self, runtime: LayoutRuntime) {
        self.put_layout_runtime(runtime);
        for view in &mut self.views {
            // A hidden tab does no playback stepping; resume at the last shown frame.
            if view.pb.playing { view.pb.set_frame(view.pb.frame, self.layout_time); }
        }
        self.view_picks.clear();
        if !self.open_views().is_empty() { self.activate(self.active); }
        self.focused_tab = self.dock.find_active_focused().map(|(_, p)| *p);
        self.explorer.reveal = self.views[self.active].target().map(Path::to_path_buf);
        self.hold = None;
        self.drop_strip_note();
        self.comment_edit = None;
    }

    /// Leave the active tab.
    fn stash_layout_runtime(&mut self) {
        if self.layout_tabs.active_id().is_none() { return; }
        if self.settings.scene.anatomy {
            for view in &mut self.views { drop_later(view.anatomy.take()); }
        }
        self.park_layout_runtime();
    }

    fn park_layout_runtime(&mut self) {
        let Some(id) = self.layout_tabs.active_id() else { return };
        let runtime = self.take_layout_runtime();
        if let Some(tab) = self.layout_tabs.tab_mut(id) { tab.layout = Some(runtime); }
    }

    /// Work of a tab out of sight runs where its views stand in the app, then the tab in front is
    /// back as it was. Nobody enters or leaves a tab: playback, picked tags, focused panel, body and
    /// type strip in front go on. For workers only, `run` opens, closes and moves nothing.
    pub(in crate::app) fn visit_layout_tab(&mut self, id: TabId, run: impl FnOnce(&mut Self)) {
        let Some(front) = self.layout_tabs.active_id() else { return };
        if front == id { return run(self); }
        if self.layout_tabs.tab(id).is_none() { return; }
        // Putting the views back would give the keyboard to one of them.
        let dock = self.dock.clone();
        self.swap_layout_tab(id);
        run(self);
        self.swap_layout_tab(front);
        self.dock = dock;
    }

    fn swap_layout_tab(&mut self, id: TabId) {
        self.park_layout_runtime();
        self.layout_tabs.activate(id);
        let runtime = self.layout_tabs.active_mut().and_then(|tab| tab.layout.take()).unwrap_or_default();
        self.put_layout_runtime(runtime);
    }

    /// Enter a tab without recording an action. Undo/redo calls this directly.
    pub(in crate::app) fn switch_layout_tab_internal(&mut self, id: TabId) -> bool {
        if self.layout_tabs.active_id() == Some(id) || self.layout_tabs.tab(id).is_none() { return false; }
        self.stash_layout_runtime();
        if !self.layout_tabs.activate(id) { return false; }
        let runtime = self.layout_tabs.active_mut().and_then(|tab| tab.layout.take()).unwrap_or_default();
        self.install_layout_runtime(runtime);
        true
    }

    pub(in crate::app) fn transfer_layout_view(&mut self, transfer: &ViewTransfer, forward: bool) -> bool {
        let ViewTransfer { source, destination, slot, original, remaining, active, remaining_active } = transfer;
        let (&from, &to) = if forward { (source, destination) } else { (destination, source) };
        let slot = *slot;
        let contains = |tab| {
            let view = if self.layout_tabs.active_id() == Some(tab) { &self.views[slot] }
                else { &self.layout_tabs.tab(tab)?.layout.as_ref()?.views[slot] };
            Some(view.target().is_some())
        };
        if contains(from) != Some(true) || contains(to) != Some(false) { return false; }
        if self.layout_tabs.active_id() != Some(from) { self.switch_layout_tab_internal(from); }
        let other = self.layout_tabs.tab_mut(to).and_then(|tab| tab.layout.as_mut()).expect("inactive destination");
        std::mem::swap(&mut self.views[slot], &mut other.views[slot]);
        std::mem::swap(&mut self.marker_ui[slot], &mut other.marker_ui[slot]);
        std::mem::swap(&mut self.settings.graph_boxes[slot], &mut other.graph_boxes[slot]);
        std::mem::swap(&mut self.settings.plate_boxes[slot], &mut other.plate_boxes[slot]);
        std::mem::swap(&mut self.settings.plate_channels[slot], &mut other.plate_channels[slot]);
        if forward {
            dock::set_editor_layout(&mut self.dock, remaining);
            self.active = *remaining_active;
            other.layout = EditorLayout::Leaf { slots: vec![slot as u8], active: slot as u8 };
            other.active = slot;
        } else {
            dock::set_editor_layout(&mut self.dock, &EditorLayout::Empty);
            self.active = 0;
            other.layout = original.clone();
            other.active = *active;
        }
        if let Some(failure) = self.window.failures.remove(&(from, slot)) { self.window.failures.insert((to, slot), failure); }
        self.relocate_remote_reads(from, to, slot);
        self.switch_layout_tab_internal(to);
        self.editor_selection.retain(&self.editor_rows());
        self.observe(false);
        true
    }

    fn layout_tab_name(&self, id: TabId) -> Option<String> { self.layout_tabs.tab(id).map(|tab| tab.name.clone()) }

    /// Create an empty top tab. Its predecessor keeps its whole live layout.
    pub(in crate::app) fn new_layout_tab(&mut self) -> TabId {
        self.finish_layout_playback();
        self.stash_layout_runtime();
        let id = self.layout_tabs.add(None);
        self.install_layout_runtime(LayoutRuntime::default());
        self.observe(false);
        if !self.no_persist {
            if let Some(name) = self.layout_tab_name(id) {
                self.push_history(vec![undo::Part::TabLifecycle { id, before_open: false, after_open: true, name }]);
            }
        }
        id
    }

    /// Opening from zero tabs creates its tab and file as one recorded action.
    pub(in crate::app) fn record_implicit_file_open(&mut self, created: bool) {
        if !created { return; }
        self.observe(false);
        if self.no_persist { return; }
        let Some(id) = self.layout_tabs.active_id() else { return };
        if let Some(name) = self.layout_tab_name(id) {
            self.push_history(vec![undo::Part::TabLifecycle { id, before_open: false, after_open: true, name }]);
        }
    }

    pub(in crate::app) fn switch_layout_tab(&mut self, id: TabId) {
        if self.dirty_prompt.is_some() { return; }
        let Some(before) = self.layout_tabs.active_id() else { return };
        if before == id || self.layout_tabs.tab(id).is_none() { return; }
        self.finish_layout_playback();
        if self.switch_layout_tab_internal(id) {
            self.observe(false);
            if !self.no_persist { self.push_history(vec![undo::Part::TabSwitch { before, after: id }]); }
        }
    }

    /// Move a closed whole tab back to the strip without rereading its loaded file data.
    pub(in crate::app) fn restore_closed_tab_internal(&mut self, ctx: &egui::Context, id: TabId) -> bool {
        if !self.allow_restore_tab(id) { return false; }
        let Some(mut closed) = self.layout_tabs.take_closed_tab(id) else { return false };
        if let Some(runtime) = &mut closed.tab.layout {
            for (slot, view) in runtime.views.iter_mut().enumerate() {
                if runtime.marker_ui[slot].has_pending_work() || !self.reconcile_retained_view(view) {
                    if self.notice.is_none() { self.notice = Some("닫힌 탭의 편집이나 저장이 아직 끝나지 않았어요.".into()); }
                    let evicted = self.layout_tabs.remember_closed(ClosedItem::Tab(closed));
                    drop_later(evicted);
                    return false;
                }
            }
        }
        self.stash_layout_runtime();
        let restored = self.layout_tabs.restore_tab(closed);
        let runtime = self.layout_tabs.tab_mut(restored).and_then(|tab| tab.layout.take()).unwrap_or_default();
        self.install_layout_runtime(runtime);
        for slot in 0..MAX_VIEWS {
            self.handoff_closed_file_work(slot);
            self.resume_reopened_overlay_reads(ctx, slot);
        }
        self.pending_shared_promotions.extend(self.views.iter().filter_map(|v| v.waiting_shared_path().map(Path::to_path_buf)));
        true
    }

    /// Move a tab to the bounded reopen history, without asking or recording undo.
    pub(in crate::app) fn close_layout_tab_internal(&mut self, id: TabId) -> bool {
        if self.layout_tabs.tab(id).is_none() { return false; }
        let was_active = self.layout_tabs.active_id() == Some(id);
        if was_active {
            for slot in self.open_views() {
                let remote = self.views[slot].remote_loading.as_ref().map(|(_, _, path)| path.clone());
                self.prepare_close_remote_view(slot);
                if let Some(path) = remote { self.pending_shared_promotions.push(path); }
                if let Some(path) = self.views[slot].loading.as_ref().map(|(path, _)| path.clone()) {
                    let restore = self.views[slot].take_restore();
                    let identity = Self::bound_primary_identity(&self.views[slot], &path);
                    self.views[slot].wait_for_shared(path.clone(), restore);
                    self.views[slot].set_pending_identity(identity);
                    self.pending_shared_promotions.push(path);
                }
            }
        }
        if self.action_log.owner.is_some() {
            let remains = self.layout_tabs.tabs().iter().any(|tab| tab.id != id &&
                tab.layout.as_ref().map_or(&self.views, |r| &r.views).iter().any(|v| self.action_log.records(v.path())));
            if !remains { self.action_log.stop(); }
        }
        if was_active { self.stash_layout_runtime(); }
        let Some(mut closed) = self.layout_tabs.take_tab(id) else { return false };
        if let Some(runtime) = &mut closed.tab.layout {
            for view in &mut runtime.views { Self::park_overlay_readers(view, &mut self.pending_shared_promotions); }
        }
        let evicted = self.layout_tabs.remember_closed(ClosedItem::Tab(closed));
        drop_later(evicted);
        if was_active {
            let runtime = self.layout_tabs.active_mut().and_then(|tab| tab.layout.take()).unwrap_or_default();
            self.install_layout_runtime(runtime);
        }
        true
    }

    /// Prompt for dirty files in this tab only when closing removes their last view.
    pub(in crate::app) fn close_layout_tab(&mut self, id: TabId) {
        if self.dirty_prompt.is_some() { return; }
        if self.layout_tabs.tab(id).is_none() { return; }
        let original = self.tab_close_origin.filter(|(closing, _)| *closing == id)
            .map(|(_, original)| original).unwrap_or_else(|| self.layout_tabs.active_id());
        self.tab_close_origin = Some((id, original));
        if self.layout_tabs.active_id() != Some(id) {
            self.observe(true);
            self.switch_layout_tab_internal(id);
            self.observe(false);
        }
        if self.guard_tab_removal(marker_edit::PendingTransition::CloseLayoutTab { id }) {
            if self.dirty_prompt.is_none() { self.restore_tab_close_origin(); }
            return;
        }
        self.finish_layout_playback();
        let name = self.layout_tab_name(id);
        // The last view closes through the tab path, bypassing close_view's file memory.
        self.remember_open_views(self.open_views());
        if self.close_layout_tab_internal(id) {
            self.restore_tab_close_origin();
            self.observe(false);
            if !self.no_persist {
                if let Some(name) = name {
                    self.push_history(vec![undo::Part::TabLifecycle { id, before_open: true, after_open: false, name }]);
                }
            }
        }
    }

    pub(in crate::app) fn step_layout_tab(&mut self, delta: isize) {
        if let Some(id) = self.layout_tabs.neighbour(delta) { self.switch_layout_tab(id); }
    }

    pub(in crate::app) fn layout_strip_action(&mut self, _ctx: &egui::Context, action: layout_tabs::TabAction) {
        if self.dirty_prompt.is_some() { return; }
        match action {
            layout_tabs::TabAction::New => { self.new_layout_tab(); }
            layout_tabs::TabAction::Activate(id) => self.switch_layout_tab(id),
            layout_tabs::TabAction::Close(id) => self.close_layout_tab(id),
            layout_tabs::TabAction::Rename { id, name } => {
                let Some(before) = self.layout_tabs.tab(id).map(|tab| tab.name.clone()) else { return };
                if self.layout_tabs.rename(id, &name) == Ok(true) && !self.no_persist {
                    self.observe(true);
                    self.push_history(vec![undo::Part::TabRename { id, before, after: name }]);
                }
            }
            layout_tabs::TabAction::Move { id, to_index } => {
                let Some(before) = self.layout_tabs.tabs().iter().position(|tab| tab.id == id) else { return };
                if self.layout_tabs.move_tab(id, to_index) && !self.no_persist {
                    let after = self.layout_tabs.tabs().iter().position(|tab| tab.id == id).unwrap_or(before);
                    self.observe(true);
                    self.push_history(vec![undo::Part::TabMove { id, before, after }]);
                }
            }
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn reopen_layout_item(&mut self) { self.reopen_layout_item_with_context(&egui::Context::default()); }

    pub(in crate::app) fn reopen_layout_item_with_context(&mut self, ctx: &egui::Context) {
        if self.moving_batch().is_some() {
            let Some(item) = self.layout_tabs.last_closed() else { return };
            let mut paths = HashSet::new();
            let mut collect = |view: &View| {
                paths.extend(view.target().into_iter().chain(view.path()).chain(view.overlay_paths()).map(Path::to_owned));
                Self::count_view_files(view, &mut paths, false, Path::to_path_buf);
            };
            for leaf in item.leaves() {
                match leaf {
                    ClosedItem::View { view, .. } => collect(&view.view),
                    ClosedItem::Tab(closed) => {
                        if let Some(runtime) = &closed.tab.layout { runtime.views.iter().for_each(&mut collect); }
                    }
                    ClosedItem::Batch { .. } => unreachable!("leaves only"),
                }
            }
            if let ClosedItem::Batch { id, .. } = item {
                if let Some(archive) = self.editor_batch.archives.get(id) { paths.extend(archive.reopen_paths().cloned()); }
            }
            let paths: Vec<_> = paths.into_iter().collect();
            if self.defer_opens(ctx, &paths, |app, ctx, _| app.reopen_layout_item_with_context(ctx)) { return; }
        }
        self.log_action("reopen", "Reopen closed view or tab", || serde_json::Value::Null);
        if matches!(self.layout_tabs.last_closed(), Some(ClosedItem::Batch { .. })) { self.reopen_editor_batch(ctx); return; }
        enum Item { Tab(TabId), View(TabId, HashSet<PathBuf>) }
        let Some(item) = self.layout_tabs.last_closed().map(|item| match item {
            ClosedItem::Tab(closed) => Item::Tab(closed.tab.id),
            ClosedItem::View { tab_id, view, .. } => {
                let mut files = self.open_file_identities(None);
                Self::add_view_file_identities(&view.view, &mut files);
                Item::View(*tab_id, files)
            },
            ClosedItem::Batch { .. } => unreachable!("batch dispatched above"),
        }) else { return };
        match item {
            Item::Tab(id) => {
                self.observe(true);
                if self.restore_closed_tab_internal(ctx, id) {
                    self.observe(false);
                    if !self.no_persist {
                        if let Some(name) = self.layout_tab_name(id) {
                            self.push_history(vec![undo::Part::TabLifecycle { id, before_open: false, after_open: true, name }]);
                        }
                    }
                }
            }
            Item::View(id, files) => {
                if files.len() > MAX_OPEN_FILES { self.notice_open_file_limit(); return; }
                if self.layout_tabs.tab(id).is_none() {
                    self.notice = Some("먼저 이 화면이 속한 탭을 다시 열어 주세요.".into());
                    return;
                }
                // Reopening a hidden tab's view is one action, including the tab switch.
                // Move internally so the switch cannot create a separate undo entry.
                let before_active = self.layout_tabs.active_id();
                self.finish_layout_playback();
                if before_active != Some(id) {
                    self.switch_layout_tab_internal(id);
                    self.observe(false);
                }
                let Some(slot) = dock::free_slot(&self.dock).map(usize::from) else {
                    self.notice = Some("한 탭에는 3D 화면을 네 개까지 열 수 있어요.".into());
                    if let Some(before) = before_active { self.switch_layout_tab_internal(before); self.observe(false); }
                    return;
                };
                self.observe(true);
                let admitted = match self.layout_tabs.pop_closed() {
                    Some(ClosedItem::View { tab_id, index, view }) => self.admit_closed_view(tab_id, index, view),
                    _ => None,
                };
                let Some(closed) = admitted else {
                    if let Some(before) = before_active { self.switch_layout_tab_internal(before); self.observe(false); }
                    return;
                };
                let use_slot = if !self.open_views().contains(&closed.slot) { closed.slot } else { slot };
                self.install_closed_view(ctx, use_slot, closed.view, closed.marker_ui);
                if let Some(path) = self.views[use_slot].waiting_shared_path() { self.pending_shared_promotions.push(path.to_path_buf()); }
                fn slots(layout: &EditorLayout, out: &mut Vec<u8>) {
                    match layout {
                        EditorLayout::Empty => {},
                        EditorLayout::Leaf { slots, .. } => out.extend(slots.iter().copied()),
                        EditorLayout::Horizontal { left, right, .. } => { slots(left, out); slots(right, out); },
                        EditorLayout::Vertical { top, bottom, .. } => { slots(top, out); slots(bottom, out); },
                    }
                }
                let mut wanted = Vec::new();
                slots(&closed.layout, &mut wanted);
                wanted.sort_unstable();
                let mut live: Vec<u8> = self.open_views().into_iter().map(|k| k as u8).chain([use_slot as u8]).collect();
                live.sort_unstable();
                if use_slot == closed.slot && wanted == live {
                    dock::set_editor_layout(&mut self.dock, &closed.layout);
                } else if self.active_layout_is_empty() {
                    dock::set_editor_layout(&mut self.dock, &EditorLayout::Leaf { slots: vec![use_slot as u8], active: use_slot as u8 });
                } else {
                    dock::add_view(&mut self.dock, use_slot as u8, self.dock_area);
                }
                self.activate(use_slot);
                self.observe(true);
            }
        }
    }

    fn active_layout_is_empty(&self) -> bool {
        matches!(dock::editor_layout(&self.dock), EditorLayout::Empty)
    }
}
