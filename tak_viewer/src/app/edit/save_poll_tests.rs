//! Saves of a tab out of sight, and saves that end without a file.
use super::integration_tests::{add_overlay_host, dirty_prepared_app, prepared_app, step};
use super::save_jobs::{SaveFailure, SaveIntent, SaveMessage};
use super::*;
use crate::app::tests::next_empty_tab;
use std::time::Instant;

/// The file of view 0 is being saved until the sender is used.
fn held_save(app: &mut TakViewerApp) -> mpsc::Sender<SaveMessage> {
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: app.action_request("save", "Save", || serde_json::Value::Null),
        document: app.views[0].document_id().unwrap(), close_after: false, rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.marker_ui[0].save_started = Some(Instant::now());
    tx
}

/// A tab in front with `left.tak` and `right.tak` side by side.
fn pair_in_front(app: &mut TakViewerApp) -> layout_tabs::TabId {
    let tab = next_empty_tab(app);
    for (slot, name) in [(0, "left.tak"), (1, "right.tak")] {
        let (_tx, rx) = mpsc::channel();
        app.views[slot].show(views::sample_data(name, &["M"]), rx, 40 + slot, 1.0, 0.0);
    }
    let one = |slot: u8| Box::new(dock::EditorLayout::Leaf { slots: vec![slot], active: slot });
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Horizontal { fraction: 0.5, left: one(0), right: one(1) });
    app.activate(0);
    app.observe(false);
    tab
}

fn focused(app: &mut TakViewerApp) -> Option<Pane> { app.dock.find_active_focused().map(|(_, pane)| *pane) }

/// Behind the front tab: a save of the file itself, or of the same file laid over another one.
fn save_behind(ctx: &egui::Context, laid_over: bool) -> (TakViewerApp, layout_tabs::TabId, mpsc::Sender<SaveMessage>) {
    let mut app = prepared_app(ctx);
    if laid_over { add_overlay_host(ctx, &mut app); }
    let host = usize::from(laid_over);
    let tx = held_save(&mut app);
    if laid_over { app.close_view(0); }
    assert_eq!(app.overlay_marker_ui.len(), host, "the save goes on for the file laid over");
    app.views[host].pb.set_frame(4, 0.0);
    app.views[host].pb.playing = true;
    let hidden = app.layout_tabs.active_id().unwrap();
    pair_in_front(&mut app);
    (app, hidden, tx)
}

#[test]
fn a_save_behind_the_front_tab_leaves_playback_picks_focus_and_body_alone() {
    for laid_over in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, hidden, tx) = save_behind(&ctx, laid_over);
        let front = app.layout_tabs.active_id().unwrap();
        let mut now = 0.0;
        for _ in 0..4 { now += 0.02; step(&ctx, &mut app, now); }
        app.pick_views_for_shot(&[1, 0]);
        let (surface, node, _) = app.dock.find_tab(&Pane::Comments).unwrap();
        app.dock.set_focused_node_and_surface((surface, node));
        app.focused_tab = Some(Pane::Comments);
        app.views[0].pb.set_frame(0, now);
        app.views[0].pb.playing = true;
        let mut frames = BTreeSet::new();
        for _ in 0..10 {
            now += 0.02;
            step(&ctx, &mut app, now);
            frames.insert(app.views[0].pb.frame);
        }
        let still_saving = |app: &TakViewerApp| if laid_over { !app.overlay_marker_ui.is_empty() }
            else { app.layout_tabs.tab(hidden).unwrap().layout.as_ref().unwrap().marker_ui[0].has_save() };
        assert!(still_saving(&app), "laid_over={laid_over}");
        assert_eq!(app.layout_tabs.active_id(), Some(front));
        assert!(frames.len() >= 4, "laid_over={laid_over}: playback of the front tab stood still at {frames:?}");
        assert_eq!([1, 0].map(|slot| app.view_pick_order(slot)), [Some(1), Some(2)], "laid_over={laid_over}: picked file tags");
        assert_eq!(focused(&mut app), Some(Pane::Comments), "laid_over={laid_over}: the panel with the keyboard");
        let behind = &app.layout_tabs.tab(hidden).unwrap().layout.as_ref().unwrap().views[usize::from(laid_over)];
        assert_eq!((behind.pb.frame, behind.pb.playing), (4, true), "a tab out of sight waits at its frame");

        app.settings.scene.anatomy = true;
        app.views[0].anatomy = Some(crate::anatomy::SceneFrame::sample(app.views[0].file_id, 0));
        app.poll_overlay_marker_work(&ctx);
        app.poll_hidden_marker_work(&ctx);
        assert!(app.views[0].anatomy.is_some(), "laid_over={laid_over}: the body in front");
        app.settings.scene.anatomy = false;

        tx.send(SaveMessage::Done(Err(SaveFailure::Other("write failed behind".into())))).unwrap_or_else(|_| panic!("the save was lost"));
        step(&ctx, &mut app, now + 0.02);
        assert!(!still_saving(&app), "laid_over={laid_over}: the end of the save arrives");
        assert!(app.takm_note.as_ref().unwrap().0.contains("write failed behind"));
        assert_eq!([1, 0].map(|slot| app.view_pick_order(slot)), [Some(1), Some(2)]);

        // A person going there enters: the picks go, and the hidden view plays on from its frame.
        app.switch_layout_tab(hidden);
        assert_eq!([1, 0].map(|slot| app.view_pick_order(slot)), [None, None]);
        assert_eq!(app.views[usize::from(laid_over)].pb.frame, 4);
    }
}

#[test]
fn a_save_behind_the_front_tab_keeps_the_type_strip_and_the_row_to_show() {
    for laid_over in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _, _tx) = save_behind(&ctx, laid_over);
        app.type_strip = Some(TypeStrip {
            slot: 0, file_id: app.views[0].file_id, id: 7, number: 1, rect: egui::Rect::NOTHING, note: None,
            buttons: Vec::new(), shot: false,
        });
        app.explorer.reveal = Some("somewhere.tak".into());
        let shape = dock::shape(&app.dock);
        app.poll_overlay_marker_work(&ctx);
        app.poll_hidden_marker_work(&ctx);
        assert_eq!(app.type_strip.as_ref().map(|strip| strip.id), Some(7), "laid_over={laid_over}");
        assert_eq!(app.explorer.reveal.as_deref(), Some(Path::new("somewhere.tak")), "laid_over={laid_over}");
        assert_eq!((app.active, app.focused_tab), (0, Some(Pane::View(0))));
        assert_eq!(dock::shape(&app.dock), shape);
    }
}

#[test]
fn saving_and_refresh_owners_can_join_without_dropping_either_job() {
    let ctx = egui::Context::default();
    for moving_save in [false, true] {
        let mut app = dirty_prepared_app(&ctx);
        let _reply = held_save(&mut app);
        app.save_markers(&ctx, 0, false, false);
        assert!(app.marker_ui[0].next_save.is_some());
        let snapshot = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        let (_tx, rx) = mpsc::channel();
        let mut refresh = MarkerUi {
            job: Some(MarkerJob::Refresh {
                document: snapshot.document_id(), revision: snapshot.revision(), rx,
            }),
            ..Default::default()
        };
        let owner = &mut app.marker_ui[0];
        let (from, to) = if moving_save { (owner, &mut refresh) } else { (&mut refresh, owner) };
        assert!(from.transfer_work_to(to, 17));
        assert!(!from.has_pending_work());
        assert!(to.has_save() && to.has_marker_job() && to.next_save.is_some());
        assert_eq!(to.detached_job_selection, !moving_save);
    }
}

#[test]
fn a_save_that_cannot_begin_says_so_and_gives_the_question_back() {
    for missing in ["markers", "document", "edit session"] {
        let ctx = egui::Context::default();
        let mut app = dirty_prepared_app(&ctx);
        app.ensure_comment_writer(&ctx);
        app.comments.writer_start = None;
        let snapshot = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        app.marker_ui[0].save = Some(SaveJob::Waiting(SaveIntent {
            request: app.action_request("save", "Save", || serde_json::Value::Null),
            destination: Some("never_written.takm".into()), choice: None, target_check: None, close_after: true, snapshot,
        }));
        app.request_exit(&ctx);
        assert!(app.dirty_prompt.as_ref().unwrap().saving);
        match missing {
            "markers" => app.views[0].data = None,
            "document" => app.views[0].edit_document = None,
            _ => app.marker_sessions.clear(),
        }
        app.takm_note = None;
        app.poll_marker_saves(&ctx);
        assert!(!app.marker_saving(0));
        assert!(!app.dirty_prompt.as_ref().unwrap().saving, "{missing}: \"Saving changes…\" would stay for good");
        let note = &app.takm_note.as_ref().unwrap_or_else(|| panic!("{missing}: lost without a word")).0;
        assert!(note.starts_with("Save · ") && note.len() > "Save · ".len(), "{missing}: {note}");
        assert!(!app.exit_approved);
    }
}
