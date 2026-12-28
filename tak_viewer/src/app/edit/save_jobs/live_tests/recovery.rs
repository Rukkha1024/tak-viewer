use super::*;
use crate::model::action_source::{ActionSource, By, Via};

#[test]
fn trial_duplicate_live_rename() {
    use crate::platform::control::Request;
    let ctx = egui::Context::default();
    let dir = TempDir::new("duplicate_rename");
    let file = dir.join("pair.takm");
    let saved = dir.join("result.takm");
    tak_core::takm::write(&mut std::fs::File::create(&file).unwrap(),
        &tak_core::sample_tak::sample_duplicate_labels(), "synthetic.tak", "").unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.open_in(&ctx, 0, file.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
        && !a.views[0].analog_work_pending() && settled(a));
    let select = |name| Request { select: Some(name), ..Default::default() };
    assert!(app.live_view(&select("Heel".into()), 0., &ctx).unwrap_err().contains("여러"));
    let uid = tak_core::tak::uid_hex(&[2;16]);
    let state = app.live_view(&select(format!("uid:{uid}")), 1., &ctx).unwrap();
    assert_eq!(state["selected_uids"], serde_json::json!([uid]));
    let rows = serde_json::json!([{"op":"rename","target":{"uid":uid},"name":"RightHeel"}]);
    let (ticket, reply) = Ticket::test_pair();
    app.live_edit(&ctx, rows.to_string().into_bytes(), ticket, false).unwrap();
    wait_for(&ctx, &mut app, settled);
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, saved.to_str(), false).unwrap();
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    let take = tak_core::tak::read_take(&saved).unwrap();
    for (id,name) in [(1,"Heel"),(2,"RightHeel")] {
        assert_eq!(take.trajectories.iter().find(|t| t.uid == [id;16]).unwrap().name, name);
    }
}

fn export_request(file: &Path, output: &Path) -> crate::platform::control::Request {
    crate::platform::control::Request { export_c3d: Some(vec![output.display().to_string(),
        file.display().to_string()]), ..Default::default() }
}

#[test]
fn g1_devices_and_edits_match_save_then_export() {
    use tak_core::c3d::{Source, Taken};
    for devices in [true, false] {
        let ctx = egui::Context::default();
        let dir = TempDir::new("export_parity");
        let file = dir.join("source.takm");
        let output = dir.join("live.c3d");
        let saved = dir.join("saved.takm");
        let bytes = if devices { tak_core::sample_tak::sample_tak_with_export_plate() }
            else { tak_core::sample_tak::sample_tak_for_definitions() };
        tak_core::takm::write(&mut std::fs::File::create(&file).unwrap(), &bytes, "walk.tak", "").unwrap();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.window.settings_read_only = true;
        app.open_in(&ctx, 0, file.clone());
        wait_for(&ctx, &mut app, |a| a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
            && !a.views[0].analog_work_pending());
        let rows = if devices { r#"[
            {"op":"delete","tracks":["LKNE"],"range":[30,30]},
            {"op":"fill","tracks":["LKNE"],"method":"constant","range":[30,30]},
            {"op":"smooth","tracks":["LKNE"],"range":[25,35]}
        ]"# } else { r#"[
            {"op":"merge","direction":"down","tracks":["B","A"],"range":[4,4]},
            {"op":"rename","target":"A","name":"Knee"}
        ]"# };
        let (ticket, reply) = Ticket::test_pair();
        app.live_edit(&ctx, rows.as_bytes().to_vec(), ticket, false).unwrap();
        wait_for(&ctx, &mut app, settled);
        let edits = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert!(edits["rows"].as_array().unwrap().iter().all(|r| r["changed"] == true), "{edits}");
        let (ticket, reply) = Ticket::test_pair();
        app.live_c3d(&export_request(&file, &output), ticket).unwrap();
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(saved.clone())), false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
        let result = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(result["items"][0]["unsaved_edits"], true);
        let reference = dir.join("saved.c3d");
        let (_, report) = Source::read(&saved).unwrap().save(&Default::default(), &reference, Taken::Refuse).unwrap();
        if devices { assert_eq!((report.frames, report.plates, report.analog_channels), (300, 1, 8)); }
        let a = std::fs::read(&output).unwrap();
        let b = std::fs::read(&reference).unwrap();
        assert_eq!(a.len(), b.len());
        assert_eq!(a.iter().zip(b).position(|(x,y)| *x != y), None, "devices={devices}");
    }
}

#[test]
fn one_take_after_save() {
    for overlay in [false, true] {
        let ctx = egui::Context::default();
        let dir = TempDir::new("saved_export");
        let mut app = prepared(&ctx, &dir);
        let file = dir.join("source.takm");
        if overlay {
            super::super::super::integration_tests::add_overlay_host(&ctx, &mut app);
        }
        app.save_markers(&ctx, 0, false, false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
        if overlay {
            app.close_view(0);
            assert!(app.views[1].overlay_owner().is_some());
        } else {
            let shared = app.views[0].shared_file().unwrap();
            app.new_layout_tab();
            app.dock = dock::default_layout_for(&[0]);
            app.views[0].show_shared_file(shared, 99, 1., 0.);
        }
        let output = dir.join("after.c3d");
        let (ticket, reply) = Ticket::test_pair();
        app.live_c3d(&export_request(&file, &output), ticket).unwrap();
        let result = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(result["items"][0]["origin"], "open_document");
        assert_eq!(result["items"][0]["unsaved_edits"], false);
        let mut expected = Vec::new();
        tak_core::c3d::Source::read(&file).unwrap().write(&Default::default(), &mut expected).unwrap();
        assert_eq!(std::fs::read(output).unwrap(), expected);
    }
}

#[test]
fn one_take_busy_stamp() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("busy_stamp");
    let app = prepared(&ctx, &dir);
    let stamp = app.views[0].source_stamp.as_ref().unwrap().clone();
    let request = export_request(&dir.join("source.takm"), &dir.join("busy.c3d"));
    for release in [false, true] {
        let guard = stamp.lock().unwrap();
        let (ticket, reply) = Ticket::test_pair();
        app.live_c3d(&request, ticket).unwrap();
        if release {
            drop(guard);
            reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        } else {
            let why = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap_err();
            assert!(why.contains("사용 중"), "{why}");
        }
    }
}

#[test]
fn g1_snapshot_survives_undo_tab_and_overlay() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("export_tabs");
    let mut app = prepared(&ctx, &dir);
    let file = dir.join("source.takm");
    let output = dir.join("before.c3d");
    let (ticket, reply) = Ticket::test_pair();
    app.live_c3d(&export_request(&file, &output), ticket).unwrap();
    app.undo_redo(&ctx, false);
    assert!(!app.views[0].marker_dirty());
    let shared = app.views[0].shared_file().unwrap();
    app.new_layout_tab();
    app.dock = dock::default_layout_for(&[0]);
    app.views[0].show_shared_file(shared, 99, 1., 0.);
    super::super::super::integration_tests::add_overlay_host(&ctx, &mut app);
    assert_eq!(reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()["items"][0]["unsaved_edits"], true);
    let after = dir.join("after.c3d");
    let (ticket, reply) = Ticket::test_pair();
    app.live_c3d(&export_request(&file, &after), ticket).unwrap();
    let result = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(result["items"][0]["origin"], "open_document");
    assert_eq!(result["items"][0]["unsaved_edits"], false);
    let count = |p: &Path| tak_core::c3d::read(p).unwrap().trajectories[0].frames.len();
    assert_eq!(count(&output) + 1, count(&after));
}

#[test]
fn g1_same_name_has_one_winner() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("export_race");
    let app = prepared(&ctx, &dir);
    let output = dir.join("one.c3d");
    let request = export_request(&dir.join("source.takm"), &output);
    let jobs = [0, 1].map(|_| {
        let (ticket, reply) = Ticket::test_pair();
        app.live_c3d(&request, ticket).unwrap();
        reply
    });
    assert_eq!(jobs.into_iter().filter(|rx| rx.recv_timeout(Duration::from_secs(10)).unwrap().is_ok()).count(), 1);
    tak_core::c3d::read(&output).unwrap();
    assert!(!dir.join("one (1).c3d").exists());
}

#[test]
fn g1_export_rejects_replacement_and_continues() {
    use crate::platform::control::Request;
    let ctx = egui::Context::default();
    let dir = TempDir::new("export_replacement");
    let app = prepared(&ctx, &dir);
    let file = dir.join("source.takm");
    let other = dir.join("other.takm");
    std::fs::copy(&file, &other).unwrap();
    tak_core::takm::write(&mut std::fs::File::create(&file).unwrap(),
        &tak_core::sample_tak::sample_tak_with_devices(), "other.tak", "").unwrap();
    let (ticket, reply) = Ticket::test_pair();
    app.live_c3d(&Request { export_c3d_batch: Some(vec![dir.display().to_string(),
        file.display().to_string(), other.display().to_string()]), ..Default::default() }, ticket).unwrap();
    let result = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(result["complete"], false, "{result}");
    assert!(result["items"][0]["error"].as_str().unwrap().contains("바뀌"));
    assert!(!dir.join("source.c3d").exists());
    assert!(dir.join("other.c3d").exists());
}

#[test]
fn g1_export_preview_guidance() {
    let request = crate::platform::control::Request { dry_run: true, ..Default::default() };
    assert!(request.validate().unwrap_err().contains("내보내기"));
}

#[test]
fn live_save_as_rescues_changed_and_missing_source() {
    use crate::platform::control::{Inbox, Request};
    for missing in [false, true] {
        let ctx = egui::Context::default();
        let dir = TempDir::new("live_rescue");
        let mut app = prepared(&ctx, &dir);
        app.window.control = Some(Inbox::isolated_for_static_test());
        wait_for(&ctx, &mut app, |a| a.live_busy(&ctx).is_none());
        let source = dir.join("source.takm");
        let copy = dir.join("rescued.takm");
        if missing { std::fs::remove_file(&source).unwrap(); }
        else { std::fs::write(&source, b"external").unwrap(); }
        let mut request = Request { save_as: Some(copy.to_str().unwrap().into()), ..Default::default() };
        request.prepare();
        let id = request.id.as_deref().unwrap();
        assert_eq!(app.agent_request(id, request.kind(), &request, 0., &ctx).unwrap()["pending"], true);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        app.window.control.as_ref().unwrap().static_test_result(id).unwrap().unwrap();
        assert!(!tak_core::tak::read_take(&copy).unwrap().trajectories[0].frames.contains(&2));
        if missing { assert!(!source.exists()); }
        else { assert_eq!(std::fs::read(source).unwrap(), b"external"); }
    }
}

#[test]
fn live_export_keeps_edits_in_single_and_mixed_batch_without_overwrite() {
    use crate::platform::control::Request;
    let ctx = egui::Context::default();
    let dir = TempDir::new("live_export");
    let app = prepared(&ctx, &dir);
    let source = dir.join("source.takm");
    let other = dir.join("other.takm");
    let output = dir.join("out.c3d");
    std::fs::copy(&source, &other).unwrap();
    let run = |request| {
        let (ticket, reply) = Ticket::test_pair();
        app.live_c3d(&request, ticket).unwrap();
        reply.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    let one = Request { export_c3d: Some(vec![output.display().to_string(), "--one-based".into(),
        source.display().to_string()]), ..Default::default() };
    let preview = Request { dry_run: true, ..one.clone() };
    assert_eq!(run(preview.clone()).unwrap()["items"][0]["status"], "planned");
    assert!(!output.exists());
    assert_eq!(run(one.clone()).unwrap()["items"][0]["unsaved_edits"], true);
    assert!(run(preview).is_err());
    let bytes = std::fs::read(&output).unwrap();
    assert!(run(one).is_err());
    assert_eq!(std::fs::read(&output).unwrap(), bytes);
    let batch = Request { export_c3d_batch: Some(vec![dir.display().to_string(),
        source.display().to_string(), other.display().to_string()]), ..Default::default() };
    let result = run(batch).unwrap();
    assert_eq!(result["items"][0]["unsaved_edits"], true);
    assert_eq!(result["items"][1]["unsaved_edits"], false);
    assert_eq!(result["items"][0]["origin"], "open_document");
    assert_eq!(result["items"][1]["origin"], "disk");
    let count = |path: &Path| tak_core::c3d::read(path).unwrap().trajectories[0].frames.len();
    assert_eq!(count(&output), count(&dir.join("source.c3d")));
    assert_eq!(count(&output) + 1, count(&dir.join("other.c3d")));
    assert!(app.views[0].marker_dirty());
}

// The requests in these cases all precede the first worker reply.
pub(super) fn assert_save_actions(app: &mut TakViewerApp, expected: &[(&str, ActionSource, &str)]) {
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<_> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| matches!(row["kind"].as_str(), Some("agent" | "save" | "agent_result"
            | "save_complete" | "save_failed" | "save_discarded")))
        .collect();
    assert_eq!(rows.len(), expected.len() * 2, "{rows:?}");
    let (requests, replies) = rows.split_at(expected.len());
    for (i, &(kind, source, result)) in expected.iter().enumerate() {
        assert_eq!(requests[i]["kind"], kind, "{rows:?}");
        assert_eq!(requests[i]["source"], serde_json::json!(source));
        let seq = requests[i]["seq"].as_u64().unwrap();
        // Cancelling a dialog finishes it before the earlier copy resumes.
        let reply = replies.iter().find(|row| row["source"]["cause"] == seq)
            .unwrap_or_else(|| panic!("missing result for {seq}: {rows:?}"));
        assert_eq!(reply["kind"], result, "{rows:?}");
        assert_eq!(reply["source"], serde_json::json!(source.caused_by(seq)));
    }
}

#[test]
fn saving_log_discard_accounts_for_both_the_worker_and_the_waiting_copy() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("save_log_discard");
    let mut app = prepared(&ctx, &dir);
    let copy = dir.join("copy.takm");
    app.start_test_action_log(&ctx, dir.join("actions"));
    let key = ActionSource::shortcut("Ctrl+S");
    let menu = ActionSource::user(By::Mouse, Some(Via::Menu));
    app.with_source(key, |app| app.save_markers(&ctx, 0, false, false));
    app.with_source(menu, |app| {
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    });
    assert!(app.marker_ui[0].next_save.is_some());
    app.close_view(0);
    app.discard_pending_transition(&ctx);
    assert!(app.views[0].data.is_none() && !copy.exists());
    assert_save_actions(&mut app, &[
        ("save", key, "save_discarded"),
        ("save", menu, "save_discarded"),
    ]);
}

#[test]
fn saving_log_waiting_copy_keeps_its_own_source_after_command_failure() {
    use crate::platform::control::{Inbox, Request};
    let ctx = egui::Context::default();
    let dir = TempDir::new("save_log_waiting");
    let mut app = prepared(&ctx, &dir);
    let taken = dir.join("taken.takm");
    let copy = dir.join("copy.takm");
    std::fs::copy(dir.join("source.takm"), &taken).unwrap();
    app.window.control = Some(Inbox::isolated_for_static_test());
    wait_for(&ctx, &mut app, |a| a.live_busy(&ctx).is_none());
    app.start_test_action_log(&ctx, dir.join("actions"));
    let mut request = Request { save_as: Some(taken.to_str().unwrap().into()), ..Default::default() };
    request.prepare();
    let id = request.id.as_deref().unwrap();
    let accepted = app.agent_request(id, request.kind(), &request, 0., &ctx).unwrap();
    assert_eq!(accepted["pending"], true);
    let menu = ActionSource::user(By::Mouse, Some(Via::Menu));
    app.with_source(menu, |app| {
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    });
    assert!(app.marker_ui[0].next_save.is_some());
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    let reply = app.window.control.as_ref().unwrap().static_test_result(id).unwrap();
    assert!(reply.unwrap_err().contains("taken.takm"));
    assert!(tak_core::tak::read_take(&taken).unwrap().trajectories[0].frames.contains(&2));
    assert!(!tak_core::tak::read_take(&copy).unwrap().trajectories[0].frames.contains(&2));
    assert_save_actions(&mut app, &[
        ("agent", ActionSource::agent(), "save_failed"),
        ("save", menu, "save_complete"),
    ]);
}

#[test]
fn saving_log_rebind_after_another_edit_finishes_once() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("save_log_rebind");
    let mut app = prepared(&ctx, &dir);
    let copy = dir.join("copy.takm");
    let lock = tak_core::takm::lock_path(&copy).unwrap();
    app.start_test_action_log(&ctx, dir.join("actions"));
    let menu = ActionSource::user(By::Mouse, Some(Via::Menu));
    app.with_source(menu, |app| {
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    });
    wait_for(&ctx, &mut app, |a| a.save_destination_reserved(&copy));
    app.views[0].select(1, false);
    app.views[0].range = Some((3, 3));
    app.with_source(ActionSource::shortcut("Delete"), |app| app.delete_selected(&ctx, 0));
    assert!(app.marker_job_running(0));
    wait_for(&ctx, &mut app, settled);
    assert!(!app.views[0].data.as_ref().unwrap().take.trajectories[1].frames.contains(&3));
    drop(lock);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert!(tak_core::tak::read_take(&copy).unwrap().trajectories[1].frames.contains(&3));
    assert!(!app.views[0].data.as_ref().unwrap().take.trajectories[1].frames.contains(&3));
    assert!(app.views[0].marker_dirty());
    assert_save_actions(&mut app, &[("save", menu, "save_complete")]);
}

#[test]
fn saving_log_late_failure_keeps_the_shortcut() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("save_log_late");
    let mut app = prepared(&ctx, &dir);
    let source = dir.join("source.takm");
    let published = dir.join("published.takm");
    let moved = published.clone();
    // Move the completed file before the worker rechecks its Comments.
    crate::app::tests::after_publication(&source, move |path| std::fs::rename(path, moved).unwrap());
    app.start_test_action_log(&ctx, dir.join("actions"));
    let key = ActionSource::shortcut("Ctrl+S");
    app.with_source(key, |app| app.save_markers(&ctx, 0, false, false));
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(!tak_core::tak::read_take(&published).unwrap().trajectories[0].frames.contains(&2));
    assert!(app.views[0].marker_dirty() && app.notice.is_some());
    assert_save_actions(&mut app, &[("save", key, "save_failed")]);
}

fn shared_edit(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let mut app = prepared(ctx, dir);
    app.dock = dock::default_layout_for(&[0, 1]);
    let shared = app.views[0].shared_file().unwrap();
    app.views[1].show_shared_file(shared, 99, 1., 0.);
    wait_for(ctx, &mut app, |a| a.comment_ready(0).is_ok() && a.comment_ready(1).is_ok());
    assert!(app.views[0].shares_document(&app.views[1]));
    app
}

#[test]
fn shared_save_waits_for_own_comment_then_writes_both_changes() {
    for save_as in [false, true] {
        let ctx = egui::Context::default();
        let dir = TempDir::new("shared_wait");
        let mut app = shared_edit(&ctx, &dir);
        app.add_comment(&ctx, 0, vec!["A".into()], 1, 1);
        assert_eq!(app.views[1].comment_write_state().0, 1);
        let out = dir.join(if save_as { "copy.takm" } else { "source.takm" });
        app.save_markers_to(&ctx, 0, save_as.then_some(|_: &TakViewerApp, _: usize| Some(out.clone())), false);
        app.poll_marker_saves(&ctx);
        assert!(matches!(&app.marker_ui[0].save, Some(SaveJob::Waiting(_))), "{:?}", app.takm_note);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
        // Windows shows the resolved path after a save.
        let shown = app.views[0].path().unwrap();
        assert!(TakViewerApp::same_local_path(shown, &out), "{shown:?} != {out:?}");
        let parsed = tak_core::takm::read_comments(&out).unwrap();
        assert_eq!(parsed.comments().list().len(), 1);
        assert_eq!(parsed.comments().list()[0].markers, vec!["A"]);
    }
}

#[test]
fn shared_save_blocks_second_writer_until_its_reply() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("shared_other");
    let mut app = shared_edit(&ctx, &dir);
    app.add_comment(&ctx, 1, vec!["A".into()], 1, 1);
    assert_eq!(app.views[0].comment_write_state().0, 1);
    app.save_markers(&ctx, 0, false, false);
    assert!(!app.marker_saving(0));
    assert!(app.takm_note.as_ref().unwrap().0.contains("2번 화면"));
    assert!(app.save_comment_conflict(1, true).is_none());
    wait_for(&ctx, &mut app, |a| a.comments.outstanding == 0);
    assert!(app.save_comment_conflict(0, false).is_none());
}

#[test]
fn shared_save_as_names_second_writer_after_real_failure() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("shared_failed");
    let mut app = shared_edit(&ctx, &dir);
    std::fs::remove_file(dir.join("source.takm")).unwrap();
    app.add_comment(&ctx, 1, vec!["A".into()], 1, 1);
    wait_for(&ctx, &mut app, |a| a.comments.outstanding == 0);
    assert_eq!(app.comments.failed[0].0, app.views[1].file_id);
    let out = dir.join("copy.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(out.clone())), false);
    assert!(!app.marker_saving(0));
    assert!(!out.exists());
    assert!(app.takm_note.as_ref().unwrap().0.contains("2번 화면"));
    assert!(app.save_comment_conflict(1, true).is_none());
}

fn failed_owner(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let mut app = prepared(ctx, dir);
    let comment = Comment {
        id: 1025, markers: vec!["A".into()], start: 2, end: 2,
        comment_type: String::new(), type_meaning: None, text: "keep".into(),
    };
    let path = dir.join("source.takm");
    let event = Event::of(EventKind::Add, &comment, "t".into(), "source.takm|0".into());
    let owner = &mut app.views[0];
    owner.comments.list.apply(&event);
    owner.comments.failed = Some("writer failed".into());
    app.comments.failed.push((owner.file_id, path, event));
    let shared = owner.shared_file().unwrap();
    owner.publish_shared_file();
    app.new_layout_tab();
    app.dock = dock::default_layout_for(&[0]);
    app.views[0].show_shared_file(shared, 99, 1., 0.);
    assert!(app.views[0].comments.failed.is_some());
    app
}

#[test]
fn review_d7c_save_as_names_the_comment_owner() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("comment_owner");
    let mut app = failed_owner(&ctx, &dir);
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(dir.join("bad.takm"))), false);
    assert!(!app.marker_saving(0));
    let note = &app.takm_note.as_ref().unwrap().0;
    assert!(note.contains("1번 탭") && note.contains("1번 화면") && note.contains("댓글"), "{note}");
}

#[test]
fn review_d7c_second_hand_save_as_after_owner_recovers() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("second_save");
    let mut app = failed_owner(&ctx, &dir);
    let id = app.layout_tabs.tabs()[0].id;
    assert!(app.switch_layout_tab_internal(id));
    for name in ["recovered.takm", "again.takm"] {
        let output = dir.join(name);
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(output.clone())), false);
        assert!(app.marker_saving(0), "{name} {:?}", app.takm_note);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(app.comments.failed.is_empty(), "{name} {:?}", app.takm_note);
        let comments = tak_core::takm::read_comments(&output).unwrap().comments();
        assert_eq!(comments.get(1025).unwrap().text, "keep");
    }
}
