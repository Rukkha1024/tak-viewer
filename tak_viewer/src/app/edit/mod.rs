//! Viewer-side state and dispatch for the two marker-editing panels.
mod actions;
pub(crate) mod bench;
mod dirty;
pub(crate) mod label_shot;
mod live;
mod markersets;
mod record;
pub(in crate::app) mod watch;
use record::Dispatch;
mod panes;
mod pattern;
mod run;
mod save_jobs;
mod save_state;
pub(crate) mod scene_menu;

pub(super) use self::dirty::{DirtyPrompt, PendingTransition, ReconstructPrompt};
pub(super) use self::panes::PanelSetting;
pub(super) use self::pattern::PatternCache;
pub(super) use self::run::{reconstruct_points, ReconstructPoints, trace_timing, PreparedSession, SOURCE_CHANGED};

// Shared by the parts through `use super::*`. A name with one user is imported there.
use super::*;
use self::actions::is_free;
use self::bench as edit_bench;
use self::run::{edit_error, MarkerCommand, MarkerJob};
use self::save_jobs::{SaveIntent, SaveJob};
use crate::model::label_increment::IncrementMode;
use crate::model::marker_order;
use crate::ui::edit_tools::{self, EditToolsAction, EditToolsState};
use crate::ui::labeling::{
    self, LabelGroup, LabelingAction, LabelingMode, LabelingState, MarkerList, SelectionGesture,
};
use edit_bench::{mark, Stamp};
use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use tak_core::edit::delete::{delete_samples, DeleteRequest};
use tak_core::edit::fill::{FillMethod, FillScope as CoreFillScope, PreparedPattern};
use tak_core::edit::label::{CreationStreams, LabelRequest, UnlabelRequest};
use tak_core::edit::rescue::Rescue;
use tak_core::edit::save::{FileVersion, SaveRequest, TakmSave};
use tak_core::edit::smooth::SmoothScope as CoreSmoothScope;
use tak_core::edit::{
    DefinitionEdit, DocumentId, DocumentSnapshot, EditDocument, EditError, LabelKey, NativeContentCheck, PreparedInput, Revision,
};
use tak_core::tak::{MarkerKind, Uid};
use tak_core::view_data::{GroupKind, MarkerView, ViewData};

#[derive(Default)]
pub(super) struct MarkerUi {
    definitions: markersets::State,
    #[cfg(test)]
    pub(super) pending_work_checks: std::cell::Cell<usize>,
    file_id: usize,
    pub(super) pattern_painted_file: Option<usize>,
    pub(super) labeling: LabelingState,
    pub(super) tools: EditToolsState,
    job: Option<MarkerJob>,
    edit_ticket: Option<history::action_log::Request>,
    save: Option<SaveJob>,
    next_save: Option<SaveIntent>,
    pub(super) save_ticket: Option<crate::platform::control::Ticket>,
    save_started: Option<Instant>,
    detached_job_selection: bool,
    reconstruct_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl MarkerUi {
    #[cfg(test)]
    pub(super) fn hold_preparation_reply(&mut self) -> impl FnOnce(&mut Self) {
        let Some(MarkerJob::Prepare { document, revision, command, rx }) = self.job.take() else {
            panic!("expected the allowed Delete to be preparing");
        };
        let result = rx.recv_timeout(Duration::from_secs(60)).unwrap();
        move |ui| {
            let (tx, rx) = mpsc::channel();
            assert!(tx.send(result).is_ok());
            ui.job = Some(MarkerJob::Prepare { document, revision, command, rx });
        }
    }

    /// Hidden tabs need polling only while they own a worker; panel state stays untouched.
    pub(super) fn has_pending_work(&self) -> bool {
        #[cfg(test)] self.pending_work_checks.set(self.pending_work_checks.get() + 1);
        self.job.is_some() || self.save.is_some()
    }
    pub(super) fn has_marker_job(&self) -> bool {
        #[cfg(test)] self.pending_work_checks.set(self.pending_work_checks.get() + 1);
        self.job.is_some()
    }
    pub(super) fn has_save(&self) -> bool {
        #[cfg(test)] self.pending_work_checks.set(self.pending_work_checks.get() + 1);
        self.save.is_some()
    }
    pub(super) fn bind_file(&mut self, file_id: usize) { self.file_id = file_id; }
    fn discard_work(&mut self, log: &history::action_log::ActionLog) {
        if let Some(cancelled) = self.reconstruct_cancel.take() { cancelled.store(true, std::sync::atomic::Ordering::Release); }
        self.fail_edit(log, "discarded");
        drop_later(self.job.take());
        if let Some(SaveJob::Running { cancelled, .. }) = &self.save {
            cancelled.store(true, std::sync::atomic::Ordering::Release);
        }
        self.log_discarded_saves(log);
        drop_later(self.save.take());
        drop_later(self.next_save.take());
        self.save_ticket = None;
        self.save_started = None;
    }

    fn log_discarded_saves(&self, log: &history::action_log::ActionLog) {
        if let Some(job) = &self.save { job.log_discard(log); }
        if let Some(next) = &self.next_save { next.log_discard(log); }
    }

    /// A shared document may have one save and one edit in different views.
    pub(super) fn conflicts_with(&self, target: &Self) -> bool {
        (self.job.is_some() && target.job.is_some()) || (self.save.is_some() && target.save.is_some())
    }

    /// Transfer only worker ownership when its view closes. Keep panel settings
    /// and selection in the receiving view and bind its identity before polling.
    pub(super) fn transfer_work_to(&mut self, target: &mut Self, target_file_id: usize) -> bool {
        if !self.has_pending_work() || self.conflicts_with(target) { return false; }
        target.file_id = target_file_id;
        if self.job.is_some() {
            target.job = self.job.take();
            target.reconstruct_cancel = self.reconstruct_cancel.take();
            target.edit_ticket = self.edit_ticket.take();
            target.detached_job_selection = true;
        }
        if self.save.is_some() {
            target.save = self.save.take();
            target.next_save = self.next_save.take();
            target.save_ticket = self.save_ticket.take();
            target.save_started = self.save_started.take();
        }
        self.detached_job_selection = false;
        true
    }
}

impl TakViewerApp {
    pub(super) fn install_remote_marker_session(&mut self,id:DocumentId,creation:Arc<CreationStreams>){
        self.marker_sessions.entry(id).or_insert(PreparedSession{current_version:None,creation,rescue:None});
    }
    pub(super) fn select_pattern_for_capture(&mut self, slot: usize) {
        self.refresh_marker_ui(slot);
        self.marker_ui[slot].tools.interpolation = FillMethod::PatternBased;
    }
}

#[cfg(test)]
mod labeling_additions_tests;

#[cfg(test)]
mod save_poll_tests;

#[cfg(test)]
mod integration_tests;

#[cfg(test)]
mod batch_tests;

#[cfg(test)]
mod batch_label_tests;
