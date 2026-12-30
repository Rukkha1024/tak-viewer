//! Unsaved work: the question before closing or replacing a file, and exit.
use super::*;
use crate::model::action_source::{ActionSource, Via};
use crate::ui::action_queue::widget_source;
use tak_core::edit::{DocumentId, ReconstructRefusal};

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
    Undo {
        redo: bool,
        skipped: usize,
    },
    Exit,
}
pub(in crate::app) struct DirtyPrompt {
    request: history::action_log::Request,
    retry_source: ActionSource,
    pub(in crate::app) slot: usize,
    pub(in crate::app) transition: PendingTransition,
    pub(in crate::app) saving: bool,
    retrying_comments: bool,
    pub(in crate::app) started: Instant,
}

/// A question before `Reconstruct` runs. Same window as `Unsaved changes`.
pub(in crate::app) struct ReconstructPrompt {
    pub(in crate::app) slot: usize,
    pub(in crate::app) document: DocumentId,
}

/// The one confirm window look: centered, not resizable, same text size and button row as
/// `Unsaved changes`. Returns the chosen button number and its source.
fn confirm_window(ctx: &egui::Context, title: &str, lines: &[String], buttons: &[(u8, &str, bool)], grow: bool) -> Option<(u8, ActionSource)> {
    let mut decision = None;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            for line in lines {
                if grow { ui.add(egui::Label::new(line.as_str()).extend()); }
                else { ui.label(line.as_str()); }
            }
            ui.horizontal(|ui| {
                for &(choice, label, enabled) in buttons {
                    let response = ui.add_enabled(enabled, egui::Button::new(label));
                    if response.clicked() {
                        decision = Some((choice, widget_source(&response, Via::Button)));
                    }
                }
            });
        });
    decision
}

impl TakViewerApp {
    /// A prompt window is open: `Unsaved changes` or `Reconstruct`.
    pub(in crate::app) fn asking(&self) -> bool {
        self.dirty_prompt.is_some() || self.reconstruct_prompt.is_some()
    }

    pub(in crate::app) fn guard_dirty(&mut self, slot: usize, transition: PendingTransition) -> bool {
        if matches!(&transition, PendingTransition::Remote { .. }) {
            return self.guard_view_removal(slot, transition);
        }
        self.guard_primary_dirty(slot, transition)
    }

    pub(in crate::app) fn guard_primary_dirty(&mut self, slot: usize, transition: PendingTransition) -> bool {
        if let Some(view) = self.views.get_mut(slot) { view.sync_shared(); }
        if self.asking() {
            return true;
        }
        if self.views.get(slot).is_some_and(View::marker_dirty)
            || self.comments_unsaved(slot)
            || self.marker_saving(slot)
            || self.marker_job_running(slot)
        {
            self.dirty_prompt = Some(DirtyPrompt {
                request: self.action_request("dirty_pending", "Waiting for unsaved changes", || serde_json::json!({"view":slot + 1})),
                retry_source: self.action_source(),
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
            if let Some(cancelled) = ui.reconstruct_cancel.take() { cancelled.store(true, std::sync::atomic::Ordering::Release); }
            ui.fail_edit(&self.action_log, "cancelled");
            drop_later(ui.job.take());
        }
    }

    pub(in crate::app) fn request_exit(&mut self, ctx: &egui::Context) {
        if self.progress_job.is_some() {
            self.updater.cancel_restart();
            self.takm_note = Some(("진행 상태를 저장 중이에요. 저장이 끝난 뒤 닫아 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if self.recording_job() {
            self.updater.cancel_restart();
            self.takm_note = Some((history::watch::delete::BUSY.into(), ctx.input(|i| i.time)));
            return;
        }
        if self.asking() { return; }
        if !self.leave_comment_edit(ctx) || !self.finish_strip_note(ctx) {
            self.updater.cancel_restart();
            return;
        }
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
            self.action_log.exit_source = Some(self.action_source());
            self.exit_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(in crate::app) fn finish_prompt(&mut self, ctx: &egui::Context, prompt: DirtyPrompt) {
        self.with_result(&prompt.request, |app| {
            app.log_action("dirty_continue", "Continued after unsaved changes", || serde_json::json!({"view":prompt.slot + 1}));
            app.finish_transition(ctx, prompt.transition);
        });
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
            PendingTransition::OverlayBridgeComplete => self.finish_overlay_dirty_bridge(),
            PendingTransition::Undo { redo, skipped } => self.resume_undo_redo(ctx, redo, skipped),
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
            if let Some(prompt) = self.dirty_prompt.take() { self.finish_prompt(ctx, prompt); }
        }
    }

    /// Apply a discard only after all batch decisions are complete.
    pub(in crate::app) fn discard_editor_work(&mut self, ctx: &egui::Context, slot: usize) -> bool {
        self.discard_remote_comments(slot);
        let document = self.views[slot].document_id();
        for (view, ui) in self.views.iter().zip(&mut self.marker_ui) {
            if view.document_id() == document { ui.discard_work(&self.action_log); }
        }
        for tab in self.layout_tabs.tabs_mut() {
            if let Some(runtime) = &mut tab.layout {
                for (view, ui) in runtime.views.iter().zip(&mut runtime.marker_ui) {
                    if view.document_id() == document { ui.discard_work(&self.action_log); }
                }
            }
        }
        if let Some(document) = document {
            if let Some(mut ui) = self.overlay_marker_ui.remove(&document) { ui.discard_work(&self.action_log); drop_later(Some(ui)); }
        }
        let tag = self.views[slot].file_id;
        let old_waiting: usize = self.comments.waiting.iter().map(|(_, _, events)| events.len()).sum();
        self.comments.waiting.retain(|(id, _, _)| *id != tag);
        self.comments.outstanding = self.comments.outstanding.saturating_sub(old_waiting - self.comments.waiting.iter().map(|(_, _, events)| events.len()).sum::<usize>());
        if let Some(writer) = &self.comments.writer { writer.cancel_tag(tag); }
        self.views[slot].comments.pending = 0;
        self.views[slot].comments.pending_here = 0;
        self.views[slot].comments.pending_since = None;
        let paths: Vec<_> = self
            .comments.failed
            .iter()
            .filter(|(id, _, _)| *id == tag)
            .map(|(_, path, _)| path.clone())
            .collect();
        self.comments.failed.retain(|(id, _, _)| *id != tag);
        self.comments.batches.retain(|batch| batch.tag != tag);
        if let Some(writer) = &self.comments.writer {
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
        // A short local save normally completes the transition itself. Keep
        // Esc and the existing stalled-write choices available.
        if esc.is_none() && saving && self.views[slot].remote.is_none()
            && prompt.started.elapsed() < Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        // Usually done within a frame or two; do not flash a question the user need not answer.
        if esc.is_none() && prompt.retrying_comments && !saving && pending_comments && prompt.started.elapsed() < Duration::from_millis(300) {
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
        let mut lines = vec![
            format!("Save changes to {name}?"),
            "Discard drops edits. Any save in progress may finish.".to_owned(),
        ];
        if stalled { lines.push("Still saving after 10 seconds.".to_owned()); }
        if saving {
            lines.push("Saving changes…".to_owned());
        } else if pending_comments {
            lines.push("Waiting for Comment writes…".to_owned());
        } else if computing {
            lines.push("Waiting for the edit. You can discard it.".to_owned());
        }
        let buttons = [
            (1, "Save", !saving && !computing && !pending_comments),
            (2, "Discard", true),
            (3, "Cancel", true),
        ];
        let mut decision = confirm_window(ctx, "Unsaved changes", &lines, &buttons, false);
        if let Some(source) = esc { decision = Some((3, source)); }
        let Some((choice, source)) = decision else { return };
        self.with_source(source, |app| app.dirty_choice(ctx, slot, choice));
    }

    /// Ask before replacing every marker track. The question always comes first.
    pub(in crate::app) fn request_reconstruct(&mut self, ctx: &egui::Context, slot: usize) {
        if self.asking() { return; }
        let Some(document) = self.views.get(slot).and_then(View::document_id) else { return; };
        if !self.reconstruct_available(slot) { return; }
        self.reconstruct_prompt = Some(ReconstructPrompt { slot, document });
        ctx.request_repaint();
    }

    pub(in crate::app) fn reconstruct_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &self.reconstruct_prompt else { return; };
        let (slot, document) = (prompt.slot, prompt.document);
        if self.views.get(slot).and_then(View::document_id) != Some(document) {
            self.reconstruct_prompt = None;
            return;
        }
        let name = self.views[slot].path().and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let lines = vec![
            format!("Reconstruct {name}?"),
            "Replaces all points and removes all names. Ctrl+Z brings them back.".to_owned(),
        ];
        let buttons = [(1, "Reconstruct", true), (2, "Cancel", true)];
        let esc = std::mem::take(&mut self.escape.cancel_reconstruct);
        let mut decision = confirm_window(ctx, "Reconstruct", &lines, &buttons, true);
        if let Some(source) = esc { decision = Some((2, source)); }
        let Some((choice, source)) = decision else { return };
        self.with_source(source, |app| app.reconstruct_choice(ctx, slot, document, choice));
    }

    fn reconstruct_choice(&mut self, ctx: &egui::Context, slot: usize, document: DocumentId, choice: u8) {
        let Some(prompt) = self.reconstruct_prompt.take() else { return; };
        if prompt.slot != slot || prompt.document != document { return; }
        match choice {
            1 => {
                self.log_menu("Reconstruct", "Reconstruct");
                if self.views.get(slot).and_then(View::document_id) == Some(document) {
                    let Some(edit) = self.views.get(slot).and_then(|view| view.edit_document.clone()) else { return; };
                    let points = self.reconstruct_points;
                    let source = super::run::ReconstructSource::worker(move |cancelled| {
                        // Clone and release the lock: the drawing thread needs the document while points load.
                        let document = edit.lock().map_err(|_| ReconstructRefusal::UnsupportedOpen)?.clone();
                        (points.load)(&document, cancelled)
                    });
                    self.start_marker_reconstruct(ctx, slot, source);
                }
            }
            2 => self.log_menu("Reconstruct", "Cancel"),
            _ => {}
        }
    }

    fn dirty_choice(&mut self, ctx: &egui::Context, slot: usize, choice: u8) {
        if choice == 1 {
            self.log_menu("Unsaved changes", "Save");
        }
        match choice {
            1 if self.comments_unsaved(slot) => self.retry_comments_and_transition(ctx, slot),
            1 if self.views[slot].marker_dirty() => self.save_markers(ctx, slot, false, true),
            1 => {
                if let Some(prompt) = self.dirty_prompt.take() {
                    self.finish_prompt(ctx, prompt);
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
                    .comments.failed
                    .iter()
                    .any(|(tag, _, _)| *tag == view.file_id)
        })
    }

    pub(in crate::app) fn retry_comments_and_transition(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views[slot].remote.is_some() { self.save_remote(ctx, slot, true); return; }
        let tag = self.views[slot].file_id;
        if self.comments.writer_start_error.take().is_some() {
            drop_later(self.comments.writer.take());
            self.comments.writer_start = None;
        }
        self.ensure_comment_writer(ctx);
        let mut retry = Vec::new();
        self.comments.failed.retain(|entry| {
            if entry.0 == tag {
                retry.push(entry.clone());
                false
            } else {
                true
            }
        });
        self.views[slot].comments.failed = None;
        let source = self.action_source();
        if let Some(prompt) = &mut self.dirty_prompt {
            prompt.retry_source = source;
            prompt.saving = true;
            prompt.retrying_comments = true;
            prompt.started = Instant::now();
        }
        let mut cleared = HashSet::new();
        for (_, path, _) in &retry {
            if cleared.insert(path.clone()) {
                if let Some(writer) = &self.comments.writer { writer.retry(path.clone()); }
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
            let source = self.dirty_prompt.as_ref().unwrap().retry_source;
            self.with_source(source, |app| app.save_markers(ctx, slot, false, true));
        } else if let Some(prompt) = self.dirty_prompt.take() {
            self.finish_prompt(ctx, prompt);
        }
    }
}
