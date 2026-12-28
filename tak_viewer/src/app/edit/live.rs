//! The window owns the job, the history item and the rebuilt view.
use super::*;
use super::run::{read_marker_input, EditDone};
use crate::platform::control::Ticket;
use serde_json::json;
use tak_core::edit::batch;

const BUSY: &str = "편집 문서를 사용 중이에요. 잠시 뒤 다시 시도해 주세요.";

#[cfg(test)]
fn manual_edit(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let (_, rx) = mpsc::channel();
    let data = views::sample_data("manual.takm", &["A", "B"]);
    let input = views::sample_document(&data.take);
    app.views[0].show(data, rx, 1, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.observe(false);
    let session = app.views[0].edit_document.clone().unwrap();
    let mut doc = session.lock().unwrap();
    let original = doc.revision();
    doc.install_input(original, input).unwrap();
    let streams = CreationStreams::from_streams(vec![], vec![]);
    let rows = br#"[{"op":"delete","tracks":["A"],"range":[1,2]}]"#;
    let (patch, _) = batch::prepare_rows(&doc, rows, &streams, 1., Default::default()).unwrap();
    drop(doc);
    app.commit_marker_edit(0, Arc::new(patch.unwrap())).unwrap();
    app
}

#[test]
fn d7_live_history_refuses_manual_undo_and_redo() {
    let ctx = egui::Context::default();
    let mut app = manual_edit(&ctx);
    let session = app.views[0].edit_document.clone().unwrap();
    let edited = session.lock().unwrap().revision();
    assert!(app.live_history(&ctx, false).unwrap_err().contains("직접"));
    assert_eq!(session.lock().unwrap().revision(), edited);
    app.undo_redo(&ctx, false);
    let original = session.lock().unwrap().revision();
    assert_ne!(original, edited);
    assert!(app.live_history(&ctx, true).unwrap_err().contains("직접"));
    assert_eq!(session.lock().unwrap().revision(), original);
    app.undo_redo(&ctx, true);
    assert_eq!(session.lock().unwrap().revision(), edited);
}

#[test]
fn d7_live_history_busy_does_not_wait_for_document() {
    assert_document_busy(|app, ctx| app.live_history(ctx, false));
}

#[test]
fn d7_live_edit_busy_does_not_wait_for_document() {
    assert_document_busy(|app, ctx| app.live_edit(ctx, b"[]".to_vec(), Ticket::test_pair().0, false));
}

#[test]
fn d7_live_state_busy_does_not_wait_for_document() {
    assert_document_busy(|app, ctx| {
        let state = app.live_view(&Default::default(), 0., ctx)?;
        assert_eq!(state["dirty"], true);
        Err(state["busy"].as_str().unwrap().to_owned())
    });
}

#[cfg(test)]
fn assert_document_busy(request: impl FnOnce(&mut TakViewerApp, &egui::Context) -> Result<(), String>) {
    let ctx = egui::Context::default();
    let mut app = manual_edit(&ctx);
    let session = app.views[0].edit_document.clone().unwrap();
    let (locked, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let holder = std::thread::spawn(move || {
        let _guard = session.lock().unwrap();
        locked.send(()).unwrap();
        wait.recv_timeout(std::time::Duration::from_secs(2))
    });
    ready.recv().unwrap();
    let result = request(&mut app, &ctx);
    let _ = release.send(());
    assert!(holder.join().unwrap().is_ok(), "drawing thread waited for the lock");
    assert!(result.unwrap_err().contains("사용 중"));
}

#[cfg(test)]
#[test]
fn live_rows_share_one_history_item_with_keyboard_replay() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_, rx) = mpsc::channel();
    let data = views::sample_data("batch.takm", &["A", "B"]);
    let input = views::sample_document(&data.take);
    app.views[0].show(data, rx, 1, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.observe(false);
    let session = app.views[0].edit_document.clone().unwrap();
    let mut doc = session.lock().unwrap();
    let original = doc.revision();
    doc.install_input(original, input).unwrap();
    let streams = CreationStreams::from_streams(vec![], vec![]);
    let rows = br#"[{"op":"delete","tracks":["A"],"range":[1,2]},
                    {"op":"delete","tracks":["B"],"range":[3,4]}]"#;
    let uid = tak_core::tak::uid_hex(&doc.snapshot().track_order()[0]);
    let exact = String::from_utf8_lossy(rows).replace("\"A\"", &format!("\"uid:{uid}\""));
    let (_, by_uid) = batch::prepare_rows(&doc, exact.as_bytes(), &streams, 1., Default::default()).unwrap();
    let (patch, receipts) = batch::prepare_rows(&doc, rows, &streams, 1., Default::default()).unwrap();
    assert_eq!(by_uid, receipts);
    assert_eq!(receipts.len(), 2);
    assert_eq!(doc.revision(), original);
    drop(doc);
    let patch = patch.unwrap();
    assert_eq!(patch.changes.len(), 2);
    assert_eq!((patch.affected.first, patch.affected.last), (1, 4));
    let edited = patch.after_revision();
    app.commit_marker_edit_from(0, Arc::new(patch), true).unwrap();
    assert_eq!(app.history.undo.len(), 1);
    app.live_history(&ctx, false).unwrap();
    assert_eq!(session.lock().unwrap().revision(), original);
    app.undo_redo(&ctx, true);
    assert_eq!(session.lock().unwrap().revision(), edited);
    app.undo_redo(&ctx, false);
    app.live_history(&ctx, true).unwrap();
    assert_eq!(session.lock().unwrap().revision(), edited);
}

#[test]
fn live_c3d_edits_respect_definition_limits_and_wait_for_save() {
    use super::integration_tests::{settled, wait_for};
    use tak_core::c3d::{Options, Source, Taken};
    let dir = tak_core::test_support::TempDir::new("live_c3d");
    let seed = dir.join("seed.bin");
    let source = dir.join("walk.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Options::default(), &source, Taken::Refuse).unwrap();
    let original = std::fs::read(&source).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, source.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.is_some() && a.marker_command_block(0, false).is_none());
    let run = |app: &mut TakViewerApp, rows: &[u8], dry_run| {
        let (ticket, reply) = Ticket::test_pair();
        app.live_edit(&ctx, rows.to_vec(), ticket, dry_run).unwrap();
        wait_for(&ctx, app, settled);
        reply.try_recv().unwrap()
    };
    let invalid = br#"[{"op":"delete","tracks":["A"],"range":[1,1]},
                       {"op":"move","target":"A","index":1}]"#;
    assert!(run(&mut app, invalid, false).unwrap_err().contains("C3D"));
    assert!(!app.views[0].marker_dirty());
    let remove = br#"[{"op":"delete","tracks":["A"],"range":[1,1]}]"#;
    assert_eq!(run(&mut app, remove, true).unwrap()["changed"], true);
    assert!(!app.views[0].marker_dirty());
    assert_eq!(run(&mut app, remove, false).unwrap()["changed"], true);
    assert!(app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    app.live_history(&ctx, false).unwrap();
    wait_for(&ctx, &mut app, settled);
    assert!(!app.views[0].marker_dirty());
}

impl TakViewerApp {
    pub(in crate::app) fn live_edit(
        &mut self, ctx: &egui::Context, bytes: Vec<u8>, ticket: Ticket, dry_run: bool,
    ) -> Result<(), String> {
        let slot = self.active;
        // Check before syncing the view or following shared document references.
        let mut doc = self.views[slot].edit_document.as_ref().ok_or("파일을 먼저 열어 주세요.")?
            .try_lock().map_err(|_| BUSY)?.clone();
        self.sync_marker_command_view(slot);
        if let Some(reason) = self.marker_command_block(slot, false) {
            return Err(reason.into());
        }
        let view = &self.views[slot];
        let data = view.data.clone().ok_or("파일을 먼저 열어 주세요.")?;
        let document = doc.id();
        let current = self.marker_sessions.get(&document).cloned();
        let remote = view.remote.as_ref().and_then(|loc| self.remote.manager.documents.get(loc)).cloned();
        if view.remote.is_some() && remote.is_none() {
            return Err("서버 편집 자료가 없어요. SSH 목록에서 파일을 다시 열어 주세요.".into());
        }
        let stamp = view.source_stamp.clone();
        let selection = view.edit_selection_state();
        let before = selection.clone();
        let wake = ctx.clone();
        let request = self.action_request("edit_request", "Edit marker batch",
            || json!({"view":slot + 1, "dry_run":dry_run}));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> Result<_, String> {
                let loaded = doc.snapshot().is_loaded();
                let session = if loaded {
                    current.ok_or("원본 편집 정보를 찾을 수 없어요. 다시 열어 주세요.")?
                } else {
                    let raw = read_marker_input(doc.source_path(), &data, remote, stamp.as_ref(), false)?;
                    doc.install_prepared(doc.revision(), raw.input).map_err(edit_error)?;
                    raw.session
                };
                let (patch, rows) = batch::prepare_rows(&doc, &bytes, &session.creation, data.unit_scale, before)?;
                let receipt = json!({"rows":rows, "changed":patch.is_some(), "dry_run":dry_run});
                let patch = patch.filter(|_| !dry_run);
                let view = patch.as_ref().map(|p| data.rebuild_marker_patch(p)).transpose().map_err(edit_error)?;
                let message = patch.as_ref().map(|p| p.result.message.clone()).unwrap_or_default();
                let prepared = (!loaded && !dry_run).then_some((doc, session));
                Ok((patch, view, message, prepared, receipt))
            })();
            let (patch, view, message, prepared, receipt) = match result {
                Ok((patch, view, message, prepared, receipt)) => (patch, view, message, prepared, Ok(receipt)),
                Err(reason) => (None, None, String::new(), None, Err(reason)),
            };
            let _ = tx.send(Ok(EditDone {
                patch, view, message, detail: String::new(), prepared, reuse_pattern: None,
                live: Some((ticket, receipt)), #[cfg(windows)] source_guard: None,
            }));
            wake.request_repaint();
        });
        self.pattern_cache.clear();
        let ui = &mut self.marker_ui[slot];
        ui.bind_file(view.file_id);
        ui.edit_ticket = Some(request);
        ui.detached_job_selection = false;
        ui.job = Some(MarkerJob::Edit { document, selection, rx });
        Ok(())
    }

    /// Never let a marker request undo a file operation, Progress or a Comment.
    pub(in crate::app) fn live_history(&mut self, ctx: &egui::Context, redo: bool) -> Result<(), String> {
        use crate::app::history::undo::Part;
        let doc = self.views[self.active].edit_document.clone().ok_or("파일을 먼저 열어 주세요.")?;
        let (id, revision) = {
            let current = doc.try_lock().map_err(|_| BUSY)?;
            (current.id(), current.revision())
        };
        self.observe(true);
        let history = self.history.stack(redo);
        let Some([part]) = history.last().map(Vec::as_slice) else {
            return Err("되돌릴 마커 편집이 없어요.".into());
        };
        let Part::MarkerEdit { patch, by_command, .. } = part.inner() else {
            return Err("마지막 작업이 마커 편집이 아니에요.".into());
        };
        if !*by_command {
            return Err("사람이 직접 한 편집은 명령으로 취소하거나 다시 실행할 수 없어요.".into());
        }
        let (from, to) = if redo { (patch.before_revision(), patch.after_revision()) }
            else { (patch.after_revision(), patch.before_revision()) };
        if id != patch.document_id() || revision != from {
            return Err("현재 파일과 마지막 편집이 달라요.".into());
        }
        self.undo_redo(ctx, redo);
        if doc.try_lock().map_err(|_| BUSY)?.revision() == to { Ok(()) }
        else { Err("마커 편집을 되돌릴 수 없어요.".into()) }
    }
}
