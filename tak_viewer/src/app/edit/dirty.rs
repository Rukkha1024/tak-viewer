//! Unsaved work: the question before closing or replacing a file, and exit.
use super::*;

#[derive(Clone)]
pub(in crate::app) enum PendingTransition {
    EditorBatch,
    Open {
        slot: usize,
        path: PathBuf,
    },
    Remote {
        slot: usize,
        location: crate::storage::ssh::RemoteLocation,
        cached: bool,
    },
    CloseView {
        slot: usize,
    },
    CloseLayoutTab {
        id: u64,
    },
    OverlayOff {
        slot: usize,
        index: Option<usize>,
    },
    ReplaceOverlay {
        slot: usize,
        index: usize,
        path: PathBuf,
        quiet: bool,
    },
    OverlayBridgeComplete,
    SwitchTakm {
        tak: PathBuf,
        takm: PathBuf,
    },
    Undo {
        redo: bool,
    },
    Exit,
}
pub(in crate::app) struct DirtyPrompt {
    pub(in crate::app) slot: usize,
    pub(in crate::app) transition: PendingTransition,
    pub(in crate::app) saving: bool,
    retrying_comments: bool,
    pub(in crate::app) started: Instant,
}

impl TakViewerApp {
    pub(in crate::app) fn guard_dirty(&mut self, slot: usize, transition: PendingTransition) -> bool {
        if matches!(&transition, PendingTransition::Remote { .. }) {
            return self.guard_view_removal(slot, transition);
        }
        self.guard_primary_dirty(slot, transition)
    }

    pub(in crate::app) fn guard_primary_dirty(&mut self, slot: usize, transition: PendingTransition) -> bool {
        if let Some(view) = self.views.get_mut(slot) { view.sync_shared(); }
        if self.dirty_prompt.is_some() {
            return true;
        }
        if self.views.get(slot).is_some_and(View::marker_dirty)
            || self.comments_unsaved(slot)
            || self.marker_saving(slot)
            || self.marker_job_running(slot)
        {
            self.dirty_prompt = Some(DirtyPrompt {
                slot,
                transition,
                saving: self.marker_saving(slot),
                // Only Comment writes are on their way: go on by itself once they are done.
                retrying_comments: self.views[slot].comments.pending > 0 && self.views[slot].comments.failed.is_none()
                    && self.views[slot].remote.is_none() && !self.views[slot].marker_dirty()
                    && !self.marker_saving(slot) && !self.marker_job_running(slot),
                started: self.views[slot].comments.pending_since.into_iter()
                    .chain(self.marker_saving(slot).then_some(self.marker_ui[slot].save_started).flatten())
                    .min().unwrap_or_else(Instant::now),
            });
            return true;
        }
        false
    }

    pub(in crate::app) fn cancel_pending_marker_job(&mut self, slot: usize) {
        if let Some(ui) = self.marker_ui.get_mut(slot) {
            drop_later(ui.job.take());
        }
    }

    pub(in crate::app) fn request_exit(&mut self, ctx: &egui::Context) {
        if self.progress_job.is_some() {
            self.takm_note = Some(("진행 상태를 저장 중이에요. 저장이 끝난 뒤 닫아 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if self.dirty_prompt.is_some() || !self.leave_comment_edit(ctx) || !self.finish_strip_note(ctx) { return; }
        for slot in self.open_views() {
            if self.guard_primary_dirty(slot, PendingTransition::Exit) { return; }
            if self.guard_overlay_exit(slot) { return; }
        }
        if let Some(id) = self.layout_tabs.tabs().iter().find_map(|tab| {
            let runtime = tab.layout.as_ref()?;
            runtime.views.iter().enumerate().any(|(slot, view)| view.marker_dirty()
                || view.comments.pending > 0 || view.comments.failed.is_some()
                || runtime.marker_ui[slot].has_pending_work()
                || view.overlay_owners().any(|owner| owner.marker_dirty() || owner.comments.pending > 0
                    || owner.comments.failed.is_some() || owner.document_id().is_some_and(|id| self.overlay_marker_ui.contains_key(&id))))
                .then_some(tab.id)
        }) {
            self.switch_layout_tab_internal(id);
            self.request_exit(ctx);
        } else if !self.updater.restart_if_requested(ctx) {
            self.exit_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(in crate::app) fn poll_exit_wait(&mut self, ctx: &egui::Context) {
        if !self.exit_waiting_comments {
            return;
        }
        if self.comment_registration.is_some()
            || self.comment_outstanding > 0
            || !self.comment_waiting.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        self.exit_waiting_comments = false;
        if let Some(reason) = self
            .comment_registration_error
            .as_ref()
            .or_else(|| self.views.iter().find_map(|v| {
                v.comments.failed.as_ref().filter(|_| v.remote.is_none())
            }))
        {
            self.notice = Some(format!("Comment를 저장하지 못해 닫지 않았어요: {reason}"));
            return;
        }
        if self.views.iter().any(|v| v.remote.is_some() && v.comments.failed.is_some()) {
            self.notice = Some("서버에 Comment를 저장하지 못해 닫지 않았어요.".into());
            return;
        }
        self.request_exit(ctx);
    }

    pub(in crate::app) fn finish_transition(&mut self, ctx: &egui::Context, transition: PendingTransition) {
        match transition {
            PendingTransition::EditorBatch => self.advance_editor_batch(ctx),
            PendingTransition::Open { slot, path } => self.open_in(ctx, slot, path),
            PendingTransition::Remote {
                slot,
                location,
                cached,
            } => self.open_remote_in(ctx, slot, location, cached),
            PendingTransition::CloseView { slot } => self.close_view(slot),
            PendingTransition::CloseLayoutTab { id } => self.close_layout_tab(id),
            PendingTransition::OverlayOff { slot, index: None } => self.overlay_off(slot),
            PendingTransition::OverlayOff { slot, index: Some(index) } => self.overlay_off_at(slot, index),
            PendingTransition::ReplaceOverlay { slot, index, path, quiet } => self.start_overlay_at(ctx, slot, index, path, quiet),
            PendingTransition::OverlayBridgeComplete => self.finish_overlay_dirty_bridge(ctx),
            PendingTransition::SwitchTakm { tak, takm } => {
                self.switch_to_takm(ctx, &tak, &takm);
            }
            PendingTransition::Undo { redo } => self.undo_redo(ctx, redo),
            PendingTransition::Exit => self.request_exit(ctx),
        }
    }

    pub(in crate::app) fn discard_pending_transition(&mut self, ctx: &egui::Context) {
        if !self.overlay_owner_scope {
            if let Some((slot, index)) = self.overlay_prompt() {
                self.with_overlay_owner_at(ctx, slot, index, |app| app.discard_pending_transition(ctx));
                return;
            }
        }
        let Some(slot) = self.dirty_prompt.as_ref().map(|prompt| prompt.slot) else {
            return;
        };
        if self.defer_editor_batch_discard(ctx, slot) { return; }
        if self.discard_editor_work(ctx, slot) {
            if let Some(prompt) = self.dirty_prompt.take() { self.finish_transition(ctx, prompt.transition); }
        }
    }

    /// Apply a discard only after all batch decisions are complete.
    pub(in crate::app) fn discard_editor_work(&mut self, ctx: &egui::Context, slot: usize) -> bool {
        self.discard_remote_comments(slot);
        let document = self.views[slot].document_id();
        for (view, ui) in self.views.iter().zip(&mut self.marker_ui) {
            if view.document_id() == document { ui.discard_work(); }
        }
        for tab in self.layout_tabs.tabs_mut() {
            if let Some(runtime) = &mut tab.layout {
                for (view, ui) in runtime.views.iter().zip(&mut runtime.marker_ui) {
                    if view.document_id() == document { ui.discard_work(); }
                }
            }
        }
        if let Some(document) = document {
            if let Some(mut ui) = self.overlay_marker_ui.remove(&document) { ui.discard_work(); drop_later(Some(ui)); }
        }
        let tag = self.views[slot].file_id;
        let old_waiting: usize = self.comment_waiting.iter().map(|(_, _, events)| events.len()).sum();
        self.comment_waiting.retain(|(id, _, _)| *id != tag);
        self.comment_outstanding = self.comment_outstanding.saturating_sub(old_waiting - self.comment_waiting.iter().map(|(_, _, events)| events.len()).sum::<usize>());
        if let Some(writer) = &self.comment_writer { writer.cancel_tag(tag); }
        self.views[slot].comments.pending = 0;
        self.views[slot].comments.pending_since = None;
        let paths: Vec<_> = self
            .comment_failed
            .iter()
            .filter(|(id, _, _)| *id == tag)
            .map(|(_, path, _)| path.clone())
            .collect();
        self.comment_failed.retain(|(id, _, _)| *id != tag);
        self.comment_batches.retain(|batch| batch.tag != tag);
        if let Some(writer) = &self.comment_writer {
            for path in paths {
                writer.retry(path);
            }
        }
        self.views[slot].comments.failed = None;
        self.views[slot].publish_shared_file();
        let result = if self.views[slot].marker_dirty() {
            self.discard_marker_edits(slot)
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.takm_note = Some((edit_error(error), ctx.input(|i| i.time)));
            false
        } else { true }
    }

    pub(in crate::app) fn dirty_dialog(&mut self, ctx: &egui::Context) {
        if !self.overlay_owner_scope {
            if let Some((slot, index)) = self.overlay_prompt() {
                self.with_overlay_owner_at(ctx, slot, index, |app| app.dirty_dialog(ctx));
                return;
            }
        }
        let Some(prompt) = &self.dirty_prompt else {
            return;
        };
        let slot = prompt.slot;
        let saving = prompt.saving || self.marker_saving(slot);
        let computing =
            self.marker_job_running(slot) || self.views[slot].edit_refresh.is_some();
        let pending_comments = self.views[slot].comments.pending > 0 && self.views[slot].remote.is_none();
        let esc = std::mem::take(&mut self.escape.cancel_dirty);
        // Usually done within a frame or two; do not flash a question the user need not answer.
        if !esc && prompt.retrying_comments && !saving && pending_comments && prompt.started.elapsed() < Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(15));
            return;
        }
        let stalled = (saving || pending_comments) && prompt.started.elapsed() >= Duration::from_secs(10);
        if saving || pending_comments { ctx.request_repaint_after(Duration::from_millis(250)); }
        let name = self.views[slot]
            .path()
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut choice = 0;
        egui::Window::new("Unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("Save changes to {name}?"));
                ui.label("Discard drops edits. Any save in progress may finish.");
                if stalled { ui.label("Still saving after 10 seconds."); }
                if saving {
                    ui.label("Saving changes…");
                } else if pending_comments {
                    ui.label("Waiting for Comment writes…");
                } else if computing {
                    ui.label("Waiting for the edit. You can discard it.");
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !saving && !computing && !pending_comments,
                            egui::Button::new("Save"),
                        )
                        .clicked()
                    {
                        choice = 1;
                    }
                    if ui.button("Discard").clicked()
                    {
                        choice = 2;
                    }
                    if ui.button("Cancel").clicked()
                    {
                        choice = 3;
                    }
                });
            });
        if esc { choice = 3; }
        match choice {
            1 if self.comments_unsaved(slot) => self.retry_comments_and_transition(ctx, slot),
            1 if self.views[slot].marker_dirty() => self.save_markers(ctx, slot, false, true),
            1 => {
                if let Some(prompt) = self.dirty_prompt.take() {
                    self.finish_transition(ctx, prompt.transition);
                }
            }
            2 => {
                self.log_menu("Unsaved changes", "Discard");
                self.discard_pending_transition(ctx);
            }
            3 => {
                self.log_menu("Unsaved changes", "Cancel");
                self.cancel_dirty_transition(ctx);
                self.cancel_editor_batch();
            }
            _ => {}
        }
    }

    pub(in crate::app) fn comments_unsaved(&self, slot: usize) -> bool {
        self.views.get(slot).is_some_and(|view| {
            view.comments.pending > 0
                || view.comments.failed.is_some()
                || self
                    .comment_failed
                    .iter()
                    .any(|(tag, _, _)| *tag == view.file_id)
        })
    }

    pub(in crate::app) fn retry_comments_and_transition(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views[slot].remote.is_some() { self.save_remote(ctx, slot, true); return; }
        let tag = self.views[slot].file_id;
        if self.comment_registration_error.take().is_some() {
            drop_later(self.comment_writer.take());
            self.comment_registration = None;
        }
        self.ensure_comment_writer(ctx);
        let mut retry = Vec::new();
        self.comment_failed.retain(|entry| {
            if entry.0 == tag {
                retry.push(entry.clone());
                false
            } else {
                true
            }
        });
        self.views[slot].comments.failed = None;
        if let Some(prompt) = &mut self.dirty_prompt {
            prompt.saving = true;
            prompt.retrying_comments = true;
            prompt.started = Instant::now();
        }
        let mut cleared = HashSet::new();
        for (_, path, _) in &retry {
            if cleared.insert(path.clone()) {
                if let Some(writer) = &self.comment_writer { writer.retry(path.clone()); }
            }
        }
        self.retry_comment_events(ctx, slot, retry);
        self.views[slot].publish_shared_file();
        ctx.request_repaint_after(Duration::from_millis(30));
    }

    pub(in crate::app) fn poll_comment_retry_transition(&mut self, ctx: &egui::Context) {
        if !self.overlay_owner_scope {
            if let Some((slot, index)) = self.overlay_prompt() {
                self.with_overlay_owner_at(ctx, slot, index, |app| app.poll_comment_retry_transition(ctx));
                return;
            }
        }
        let Some(slot) = self
            .dirty_prompt
            .as_ref()
            .filter(|p| p.retrying_comments)
            .map(|p| p.slot)
        else {
            return;
        };
        if self.views[slot].comments.pending > 0 {
            return;
        }
        if self.marker_job_running(slot) || self.views[slot].edit_refresh.is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        if let Some(prompt) = &mut self.dirty_prompt {
            prompt.retrying_comments = false;
        }
        if self.comments_unsaved(slot) {
            if let Some(prompt) = &mut self.dirty_prompt {
                prompt.saving = false;
            }
        } else if self.views[slot].marker_dirty() {
            self.save_markers(ctx, slot, false, true);
        } else if let Some(prompt) = self.dirty_prompt.take() {
            self.finish_transition(ctx, prompt.transition);
        }
    }
}
