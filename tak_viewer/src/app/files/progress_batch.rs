//! Progress for many TAKM files at once (backend; the menu comes later): runs the normal
//! one-file Progress write (`app/files/progress.rs`) file after file and records ONE undo step. Ctrl+Z /
//! Ctrl+Y write every file back / again the same way.

use crate::app::history::undo::Part;
use crate::app::*;
use crate::storage::take_progress::{Pick, Target};
use std::collections::{HashSet, VecDeque};

pub(in crate::app) struct Batch {
    request: history::action_log::Request,
    pending: VecDeque<Pick>,
    done: Vec<Pick>,
    failed: Vec<String>,
    /// None = a new change; Some(redo) = undo (false) / redo (true) of `action`.
    replay: Option<bool>,
    /// The history step being replayed (its original picks, as stored).
    action: Vec<Pick>,
    after: crate::storage::take_progress::State,
}

impl TakViewerApp {
    /// Set Progress on many files. TAK files are left out (Progress lives only in TAKM).
    pub(in crate::app) fn set_progress_many(&mut self, ctx: &egui::Context, picks: Vec<Pick>) {
        // A linked folder and the real folder may both be in WORKSPACE.
        let mut seen = HashSet::new();
        let picks: Vec<Pick> = picks.into_iter()
            .filter(|p| tak_core::takm::is_takm_path(p.target.path()))
            .filter(|p| match &p.target {
                Target::Row(_, source) => seen.insert(source.path().to_owned()),
                _ => true,
            }).collect();
        let Some(after) = picks.first().map(|p| p.after) else {
            self.takm_note = Some(("진행 상태는 TAKM에서만 바꿀 수 있어요.".into(), ctx.input(|i| i.time)));
            return;
        };
        self.start_progress_batch(ctx, picks.clone(), picks, None, after);
    }

    fn start_progress_batch(&mut self, ctx: &egui::Context, run: Vec<Pick>, action: Vec<Pick>, replay: Option<bool>, after: crate::storage::take_progress::State) {
        if self.progress_batch.is_some() || self.progress_job.is_some() || self.recording_job() {
            self.takm_note = Some(("진행 중인 작업이 끝난 뒤 진행 상태를 바꿔 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if replay.is_none() {
            self.observe(true);
        }
        let request = self.action_request("progress_batch", "Save Progress for files", || serde_json::json!({"files":run.len()}));
        self.progress_batch = Some(Batch { request, pending: run.into(), done: vec![], failed: vec![], replay, action, after });
        self.advance_progress_batch(ctx);
    }

    /// Ctrl+Z / Ctrl+Y on a several-file Progress step.
    pub(in crate::app) fn replay_progress_batch(&mut self, ctx: &egui::Context, action: Vec<Pick>, redo: bool) {
        let run = action.iter().map(|p| {
            let mut p = p.clone();
            if !redo { std::mem::swap(&mut p.before, &mut p.after); }
            p.stamp = None;
            p
        }).collect::<Vec<_>>();
        let after = run.first().map_or(action[0].after, |p| p.after);
        self.start_progress_batch(ctx, run, action, Some(redo), after);
    }

    /// A one-file write inside a batch finished (`finish_progress_history` hands it here).
    pub(in crate::app) fn progress_batch_took(&mut self, pick: Pick) -> bool {
        match &mut self.progress_batch {
            Some(batch) => { batch.done.push(pick); true }
            None => false,
        }
    }

    /// A one-file write inside a batch failed: keep its reason for the summary.
    pub(in crate::app) fn progress_batch_failed(&mut self, pick: &Pick, reason: &str) {
        if let Some(batch) = &mut self.progress_batch {
            batch.failed.push(format!("{}: {reason}", crate::storage::file_ops::name_of(pick.target.path())));
        }
    }

    /// Each frame after the Progress poll: start the next file or finish the step.
    pub(in crate::app) fn advance_progress_batch(&mut self, ctx: &egui::Context) {
        if self.progress_job.is_some() { return; }
        let Some(mut batch) = self.progress_batch.take() else { return };
        while let Some(pick) = batch.pending.pop_front() {
            let name = crate::storage::file_ops::name_of(pick.target.path());
            self.takm_note = None;
            // `replay: Some(..)` keeps the single-file history untouched; the batch records it.
            let request = batch.request.clone();
            self.progress_batch = Some(batch);
            self.with_result(&request, |app| app.start_progress(ctx, pick, Some(true)));
            batch = self.progress_batch.take().expect("batch kept");
            if self.progress_job.is_some() {
                self.progress_batch = Some(batch);
                return;
            }
            let why = self.takm_note.as_ref().map_or("", |note| {
                if Some(note) == self.action_log.private_save_notice.as_ref() {
                    Self::ssh_reason(&note.0)
                } else {
                    &note.0
                }
            });
            batch.failed.push(format!("{name}: {why}"));
        }
        let now = ctx.input(|i| i.time);
        let changed = batch.done.len();
        let mut line = format!("{} · {changed} {}", batch.after.label(), if changed == 1 { "file" } else { "files" });
        if !batch.failed.is_empty() {
            line += &format!(" · 못 바꾼 파일 {}개: {}", batch.failed.len(), batch.failed[0]);
        }
        self.with_result(&batch.request, |app| {
            app.log_action("progress_batch_complete", "Finished saving Progress", || serde_json::json!({
                "changed":changed, "failed":batch.failed.len(),
            }));
            match batch.replay {
                None => {
                    // Only the files that were written belong to the step.
                    if !batch.done.is_empty() {
                        app.push_history(batch.done.into_iter().map(Part::Progress).collect());
                        app.history.merge_open = false;
                    }
                    app.takm_note = Some((line, now));
                }
                Some(redo) => {
                    let (from, to) = if redo { (&mut app.history.redo, &mut app.history.undo) } else { (&mut app.history.undo, &mut app.history.redo) };
                    let same = |a: &Vec<Part>| a.len() == batch.action.len() && a.iter().zip(&batch.action).all(|(p, q)| matches!(p, Part::Progress(p) if p.target == q.target && p.before == q.before && p.after == q.after));
                    if let Some(k) = from.iter().rposition(same) {
                        let action = from.remove(k);
                        to.push(action);
                    }
                    let word = if redo { "Redo" } else { "Undo" };
                    let more = app.history.skipped_words();
                    app.history.note = Some((format!("{word} · {line}{more}"), now));
                    app.history.merge_open = false;
                }
            }
        });
    }
}
