use super::*;
use super::super::integration_tests::{wait_for, settled};
use crate::platform::control::Ticket;
use tak_core::test_support::TempDir;

mod recovery;

#[test]
fn live_c3d_edit_save_and_fresh_save_as_follow_the_window() {
    use tak_core::c3d::{Source, Taken};
    let dir = TempDir::new("live_c3d");
    let seed = dir.join("seed.bin");
    let path = dir.join("walk.c3d");
    let copy = dir.join("copy.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Default::default(), &path, Taken::Refuse).unwrap();
    let original = std::fs::read(&path).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.open_in(&ctx, 0, path.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.is_some() && a.views[0].loading.is_none());
    let id = app.views[0].live_file_id();
    let (ticket, reply) = Ticket::test_pair();
    app.live_edit(&ctx, br#"[{"op":"delete","tracks":["A"],"range":[1,1]}]"#.to_vec(), ticket, false).unwrap();
    wait_for(&ctx, &mut app, settled);
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert!(app.views[0].marker_dirty());
    let save = |app: &mut TakViewerApp, name: Option<&str>, preview| {
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, name, preview)?;
        wait_for(&ctx, app, |a| !a.marker_saving(0) && settled(a));
        reply.recv_timeout(Duration::from_secs(10)).unwrap()
    };
    // A taken name must be rejected by the worker, never during UI dispatch.
    for preview in [true, false] {
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, path.to_str(), preview).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(reply.recv_timeout(Duration::from_secs(10)).unwrap().is_err());
    }
    save(&mut app, None, true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    save(&mut app, None, false).unwrap();
    assert!(!tak_core::c3d::read(&path).unwrap().trajectories[0].frames.contains(&1));
    assert_eq!(app.views[0].live_file_id(), id);
    assert!(!app.views[0].marker_dirty());
    save(&mut app, copy.to_str(), false).unwrap();
    assert_eq!(app.views[0].path(), Some(copy.as_path()));
    assert_ne!(app.views[0].live_file_id(), id);
    assert!(save(&mut app, path.to_str(), false).is_err());
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&path).unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn c3d_bad_resolved_preview_keeps_manual_save_working() {
    use std::os::unix::ffi::OsStrExt;
    let dir = TempDir::new("c3d_bad_parent");
    let bad = dir.join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    std::fs::create_dir(&bad).unwrap();
    let alias = dir.join("ok");
    std::os::unix::fs::symlink(&bad, &alias).unwrap();
    let out = alias.join("new.c3d");
    let seed = dir.join("seed.bin");
    let path = dir.join("edit.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    tak_core::c3d::Source::read(&seed).unwrap().save(&Default::default(), &path, tak_core::c3d::Taken::Refuse).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, path.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.is_some() && a.views[0].loading.is_none());
    let (ticket, reply) = Ticket::test_pair();
    app.live_edit(&ctx, br#"[{"op":"delete","tracks":["A"],"range":[1,1]}]"#.to_vec(), ticket, false).unwrap();
    wait_for(&ctx, &mut app, settled);
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    for preview in [true, false] {
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, out.to_str(), preview).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        let error = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap_err();
        assert!(error.contains("경로"), "{error}");
        assert!(!out.exists() && app.views[0].marker_dirty());
    }
    app.save_markers(&ctx, 0, false, false);
    assert!(app.marker_saving(0));
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(!app.views[0].marker_dirty());
    assert!(!tak_core::c3d::read(&path).unwrap().trajectories[0].frames.contains(&1));
}

#[cfg(test)]
mod review_d7c {
    use super::*;
    use crate::platform::control::Request;
    #[test]
    fn review_d7c_hidden_view_guard_rotates_without_changing_comment_id() {
        let dir = TempDir::new("hidden_guard");
        let ctx = egui::Context::default();
        let mut app = prepared(&ctx, &dir);
        let original_tab = app.layout_tabs.active_id().unwrap();
        let shared = app.views[0].shared_file().unwrap();
        app.new_layout_tab();
        app.dock = dock::default_layout_for(&[0]);
        app.next_file_id += 1;
        let tag = app.next_file_id;
        app.views[0].show_shared_file(shared, tag, 1., 0.);
        assert!(app.switch_layout_tab_internal(original_tab));
        let path = dir.join("hidden.takm");
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, path.to_str(), false).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
        reply.recv().unwrap().unwrap();
        let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
        let hidden = &state["tabs"][1]["views"][0];
        assert_ne!(hidden["file_id"], tag);
        assert!(hidden["file"].as_str().unwrap().ends_with("hidden.takm"));
        let mut request = Request { tab: Some(2), if_file: Some(tag), ..Default::default() };
        assert!(app.live_view(&request, 0., &ctx).is_err());
        request.if_file = Some(hidden["file_id"].as_u64().unwrap() as usize);
        app.live_view(&request, 0., &ctx).unwrap();
        assert_eq!(app.views[0].file_id, tag);
    }

    #[test]
    fn review_d7c_retry() {
        let dir = TempDir::new("retry_d7c");
        let ctx = egui::Context::default();
        let mut app = prepared(&ctx, &dir);
        app.live_history(&ctx, false).unwrap();
        wait_for(&ctx, &mut app, settled);
        let path = dir.join("broken.takm");
        std::fs::write(&path, b"").unwrap();
        let path = path.canonicalize().unwrap();
        let req = Request { open: Some(path.clone()), ..Default::default() };
        let open = |app: &mut TakViewerApp| {
            let (ticket, rx) = Ticket::test_pair();
            app.review_start(&req, ticket, &ctx).unwrap();
            let start = Instant::now();
            while app.window.live_open.is_some() {
                assert!(start.elapsed() < Duration::from_secs(10));
                app.poll_live_open(&ctx);
            }
            rx.recv().unwrap().unwrap()
        };
        assert_eq!(open(&mut app)["loading"], true);
        let start = Instant::now();
        while app.views[0].loading.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            app.poll_loads(&ctx);
        }
        assert!(app.error.take().is_some());
        std::fs::copy(dir.join("source.takm"), &path).unwrap();
        let result = open(&mut app);
        assert_eq!(result["loading"], true, "retry {result}");
    }
    #[test]
    fn review_d7c_save_as_guard() {
        let dir = TempDir::new("guard_d7c");
        let ctx = egui::Context::default();
        let mut app = prepared(&ctx, &dir);
        let guard = Request { if_file: Some(app.views[0].file_id), ..Default::default() };
        app.check_live_guards(&guard).unwrap();
        let path = dir.join("new.takm");
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, path.to_str(), false).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
        reply.recv().unwrap().unwrap();
        assert!(app.views[0].path().unwrap().ends_with("new.takm"));
        assert!(app.check_live_guards(&guard).is_err(), "old guard accepted for new destination");
    }
}

fn prepared(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let path = dir.join("source.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak_for_label_walk(), "walk.tak", "").unwrap();
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.open_in(ctx, 0, path);
    wait_for(ctx, &mut app, |a| a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
        && !a.views[0].analog_work_pending());
    let (ticket, reply) = Ticket::test_pair();
    app.live_edit(ctx, br#"[{"op":"delete","tracks":["A"],"range":[2,2]}]"#.to_vec(), ticket, false).unwrap();
    wait_for(ctx, &mut app, settled);
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert!(app.views[0].marker_dirty());
    app
}

#[test]
fn d7b_shared_comment_blocks_command_and_hand_save_as() {
    let dir = TempDir::new("shared_comment");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    app.dock = dock::default_layout_for(&[0, 1]);
    let shared = app.views[0].shared_file().unwrap();
    app.views[1].show_shared_file(shared, 99, 1., 0.);
    app.active = 1;
    assert!(app.views[0].shares_document(&app.views[1]));
    let path = dir.join("other.takm");
    for pending in [false, true] {
        app.views[0].comments.failed = (!pending).then(|| "writer failed".into());
        app.views[0].comments.pending = if pending { 1 } else { 0 };
        for preview in [false, true] {
            let (ticket, _) = Ticket::test_pair();
            let error = app.agent_save(&ctx, ticket, path.to_str(), preview).unwrap_err();
            assert!(error.contains("Comment"));
        }
        app.save_markers_to(&ctx, 1, Some(|_: &TakViewerApp, _: usize| Some(path.clone())), false);
        assert!(!app.marker_saving(1));
        assert!(!path.exists());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn d7b_non_unicode_resolved_parent_rejected_before_write() {
    use std::os::unix::ffi::OsStrExt;
    let dir = TempDir::new("non_unicode_save");
    let bad = dir.join(std::ffi::OsStr::from_bytes(b"bad\xff"));
    std::fs::create_dir(&bad).unwrap();
    let alias = dir.join("ok");
    std::os::unix::fs::symlink(&bad, &alias).unwrap();
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let path = alias.join("new.takm");
    for preview in [true, false] {
        let (ticket, reply) = Ticket::test_pair();
        app.agent_save(&ctx, ticket, path.to_str(), preview).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        let err = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap_err();
        assert!(err.contains("경로"), "{err}");
        assert!(!path.exists());
    }
}

#[test]
fn d7_save_as_refuses_existing_entry() {
    let dir = TempDir::new("live_exists");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let path = dir.join("other.takm");
    std::fs::copy(dir.join("source.takm"), &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, path.to_str(), false).unwrap();
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(reply.recv().unwrap().unwrap_err().contains("other.takm"));
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn d7_preview_rejects_open_destination() {
    let dir = TempDir::new("live_preview");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let path = dir.join("open.takm");
    app.dock = dock::default_layout_for(&[0, 1]);
    app.views[1].show(views::sample_data(path.to_str().unwrap(), &["A"]), mpsc::channel().1, 99, 1., 0.);
    app.active = 0;
    assert!(app.save_destination_open_elsewhere(0, &path));
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, path.to_str(), true).unwrap();
    assert!(reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap_err().contains("open.takm"));
    assert!(!path.exists());
}

#[test]
fn d7_discard_after_publication_retains_worker_receipt() {
    let dir = TempDir::new("live_discard");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let path = dir.join("output.takm");
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, path.to_str(), false).unwrap();
    wait_for(&ctx, &mut app, |a| matches!(a.marker_ui[0].save, Some(SaveJob::Running { reserved: Some(_), .. })));
    let start = Instant::now();
    while !path.is_file() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(5));
    }
    app.marker_ui[0].discard_work(&app.action_log);
    assert_eq!(reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()["saved"], true);
}
