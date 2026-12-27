use super::*;
use super::super::integration_tests::{wait_for, settled};
use crate::platform::control::Ticket;
use tak_core::test_support::TempDir;

mod recovery;

fn edited_c3d(ctx: &egui::Context, dir: &TempDir) -> (PathBuf, TakViewerApp, Vec<u8>, usize) {
    use tak_core::c3d::{Source, Taken};
    let seed = dir.join("seed.bin");
    let path = dir.join("walk.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Default::default(), &path, Taken::Refuse).unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.open_in(ctx, 0, path.clone());
    wait_for(ctx, &mut app, |a| a.views[0].data.is_some() && a.views[0].loading.is_none());
    let id = app.views[0].live_file_id();
    let (ticket, reply) = Ticket::test_pair();
    app.live_edit(ctx, br#"[{"op":"delete","tracks":["A"],"range":[1,1]}]"#.to_vec(), ticket, false).unwrap();
    wait_for(ctx, &mut app, settled);
    reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert!(app.views[0].marker_dirty());
    (path, app, original, id)
}

#[test]
fn live_c3d_edit_save_and_fresh_save_as_follow_the_window() {
    let dir = TempDir::new("live_c3d");
    let copy = dir.join("copy.c3d");
    let ctx = egui::Context::default();
    let (path, mut app, original, id) = edited_c3d(&ctx, &dir);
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

#[test]
fn saving_c3d_picker_checks_the_name_away_from_drawing() {
    let ctx = egui::Context::default();
    let drawing = std::thread::current().id();
    let dir = TempDir::new("c3d_choice_thread");
    let chosen = dir.join("new.c3d");
    let name = chosen.clone();
    let (tx, rx) = mpsc::channel();
    let result = pick_c3d(&ctx, move || {
        tx.send(std::thread::current().id()).unwrap();
        Some(name)
    });
    let (path, check) = result.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_ne!(rx.recv().unwrap(), drawing, "dialog and target check blocked drawing");
    assert_eq!(path, chosen);
    assert!(check.is_ok() && !path.exists());
    assert!(pick_c3d(&ctx, || None).recv_timeout(Duration::from_secs(10)).unwrap().is_none());
}

#[test]
fn saving_c3d_cancel_keeps_a_previously_queued_copy() {
    use crate::model::action_source::{ActionSource, By, Via};
    let dir = TempDir::new("c3d_cancel");
    let ctx = egui::Context::default();
    let (_, mut app, _, _) = edited_c3d(&ctx, &dir);
    let chosen = dir.join("chosen.c3d");
    app.start_test_action_log(&ctx, dir.join("actions"));
    let key = ActionSource::shortcut("Ctrl+S");
    let menu = ActionSource::user(By::Mouse, Some(Via::Menu));
    app.with_source(key, |app| app.save_markers(&ctx, 0, false, false));
    app.with_source(menu, |app| {
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(chosen.clone())), false);
        app.request_marker_save(&ctx, 0, Some(|_: &TakViewerApp, ctx: &egui::Context, _, request, snapshot, close| {
            let mut intent = SaveIntent::new(request, snapshot, None, close);
            intent.choice = Some(C3dChoice::Dialog(pick_c3d(ctx, || None), None));
            Some(intent)
        }), false, false);
    });
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(chosen.exists(), "cancel lost an earlier queued copy");
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &chosen));
    assert!(!tak_core::c3d::read(&chosen).unwrap().trajectories[0].frames.contains(&1));
    recovery::assert_save_actions(&mut app, &[
        ("save", key, "save_complete"),
        ("save", menu, "save_complete"),
        ("save", menu, "save_discarded"),
    ]);
}

#[test]
fn saving_c3d_pins_the_edit_and_tracks_undo_through_completion() {
    let dir = TempDir::new("c3d_undo_saving");
    let ctx = egui::Context::default();
    let (path, mut app, original, _) = edited_c3d(&ctx, &dir);
    let shown = |app: &TakViewerApp| app.views[0].data.as_ref().unwrap().take.trajectories[0].frames.contains(&1);
    assert!(!shown(&app));
    app.save_markers(&ctx, 0, false, false);
    assert!(app.marker_saving(0));
    app.undo_redo(&ctx, false);
    assert!(!app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
    assert!(!tak_core::c3d::read(&path).unwrap().trajectories[0].frames.contains(&1));
    assert!(shown(&app) && app.views[0].marker_dirty());
    app.undo_redo(&ctx, true);
    wait_for(&ctx, &mut app, settled);
    assert!(!shown(&app) && !app.views[0].marker_dirty());
}

#[test]
fn saving_queued_manual_copy_survives_failed_command() {
    let dir = TempDir::new("manual_after_command");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let source = dir.join("source.takm");
    let before = std::fs::read(&source).unwrap();
    let taken = dir.join("taken.takm");
    std::fs::copy(&source, &taken).unwrap();
    let copy = dir.join("manual.takm");
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, taken.to_str(), false).unwrap();
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    assert!(app.marker_ui[0].next_save.is_some());
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(reply.recv_timeout(Duration::from_secs(10)).unwrap().is_err());
    assert_eq!(std::fs::read(source).unwrap(), before);
    assert_eq!(std::fs::read(taken).unwrap(), before);
    assert!(copy.exists(), "lost a queued Save As after a command failed");
    assert!(!tak_core::tak::read_take(&copy).unwrap().trajectories[0].frames.contains(&2));
    assert!(!app.views[0].unsaved());
}

#[test]
fn saving_first_choice_protects_a_new_owner_while_waiting() {
    let dir = TempDir::new("first_choice");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let copy = dir.join("chosen.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    // Freeze dispatch at the end of the initial name check, before draining Comments.
    let Some(SaveJob::Waiting(intent)) = &mut app.marker_ui[0].save else { panic!("not waiting") };
    if let Some(check) = intent.target_check.take() {
        let (tx, rx) = mpsc::channel();
        tx.send(check.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
        intent.target_check = Some(rx);
    }
    let other = dir.join("source.takm");
    std::fs::copy(other, &copy).unwrap();
    tak_core::edit::save::save_progress(&copy, None, Some(4), None, None).unwrap();
    let before = std::fs::read(&copy).unwrap();
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(std::fs::read(&copy).unwrap() == before, "overwrote the new owner's Progress");
    assert!(app.views[0].unsaved() && app.notice.is_some());
}

#[test]
fn saving_by_command_replies_for_its_snapshot_and_keeps_a_later_undo() {
    let dir = TempDir::new("live_save_undo");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let source = dir.join("source.takm");
    let original = std::fs::read(&source).unwrap();
    let copy = dir.join("command.takm");
    let lock = tak_core::takm::lock_path(&copy).unwrap();
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, copy.to_str(), false).unwrap();
    wait_for(&ctx, &mut app, |a| a.save_destination_reserved(&copy));
    let (second, _) = Ticket::test_pair();
    assert!(app.agent_save(&ctx, second, None, false).is_err());
    app.undo_redo(&ctx, false);
    assert!(!app.views[0].marker_dirty());
    assert!(matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(!copy.exists());
    drop(lock);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
    let result = reply.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(result["saved"], true);
    assert!(TakViewerApp::same_local_path(Path::new(result["path"].as_str().unwrap()), &copy));
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert!(!tak_core::tak::read_take(&copy).unwrap().trajectories[0].frames.contains(&2));
    assert!(app.views[0].data.as_ref().unwrap().take.trajectories[0].frames.contains(&2));
    assert!(app.views[0].marker_dirty());
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
    assert!(tak_core::tak::read_take(&copy).unwrap().trajectories[0].frames.contains(&2));
    assert!(!app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&source).unwrap(), original);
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

// Test-only replay. Attach the seed to each complete archive for the independent
// Python stream reader. No application object supplies the expected disk state.
#[test]
#[ignore = "synthetic saved-file corpus, pass a .replay output path as a second filter"]
fn saving_seeded_orders() {
    use std::io::Write;
    use tak_core::test_support::{child_test, assert_one_passed};
    const OTHER: &str = "TAK_TEST_ORDER_WRITER";
    if let Some(p) = std::env::var_os(OTHER) {
        let path = PathBuf::from(p);
        let e = tak_core::comments::Event {
            time: "2026-12-01T00:00:00+00:00".into(), kind: tak_core::comments::Kind::Add, id: 90001,
            markers: vec!["B".into()], start: 1, end: 2, comment_type: String::new(), text: "second process".into(),
            shown_a: "1".into(), shown_b: String::new(), file_a: "source".into(), file_b: String::new(),
            shown_c: String::new(), file_c: String::new(), operation: None, expected: None,
        };
        tak_core::takm::append_events(&path, &[e]).unwrap();
        return;
    }
    let output = std::env::args_os().map(PathBuf::from)
        .find(|p| p.extension().is_some_and(|x| x == "replay")).expect("supply output.replay");
    let cases: u32 = match output.file_stem().unwrap().to_str().unwrap() {
        "quick" => 128, "fault" => 1000, _ => 2048,
    };
    let mut corpus = std::io::BufWriter::new(std::fs::File::create_new(&output).unwrap());
    for seed in 1..=cases {
        let mut rnd = u64::from(seed) ^ 0x6A09_E667_F3BC_C909;
        let mut roll = || {
            rnd ^= rnd << 13;
            rnd ^= rnd >> 7;
            rnd ^= rnd << 17;
            (rnd >> 20) as u32
        };
        let ctx = egui::Context::default();
        let dir = TempDir::new("save_orders");
        let mut app = prepared(&ctx, &dir);
        let src = dir.join("source.takm");
        let copy = dir.join("copy.takm");
        let failed = dir.join("missing").join("copy.takm");
        let before = std::fs::read(&src).unwrap();
        let first = roll() % 6;
        let live = first == 1 || first == 2;
        let bad = first == 2 || first == 3;
        let external = roll() % 8 == 0;
        let local = roll() % 4 == 0;
        let progress = roll() % 4 == 0;
        let mut steps = format!("edit A2 first={first}");
        let reply = if live {
            let (ticket, reply) = Ticket::test_pair();
            app.agent_save(&ctx, ticket, if bad { Some(src.to_str().unwrap()) } else { None }, false).unwrap();
            Some(reply)
        } else {
            if bad {
                app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(failed.clone())), false);
            } else {
                app.save_markers(&ctx, 0, false, false);
            }
            None
        };
        assert!(app.marker_saving(0), "seed {seed}");
        if external {
            steps.push_str(" external");
            let result = child_test(module_path!(), "saving_seeded_orders")
                .arg("--ignored").env(OTHER, &src).output().unwrap();
            assert_one_passed(&result);
        }
        let mut edited = true;
        let mut queued = None;
        let mut explicit = false;
        // No polling until the last request. The first write cannot finish early.
        for _ in 0..3 + roll() % 11 {
            match roll() % 7 {
                0 | 1 => {
                    steps.push_str(if edited { " undo" } else { " redo" });
                    app.undo_redo(&ctx, !edited);
                    edited = !edited;
                }
                2 => {
                    steps.push_str(" copy");
                    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
                    queued = Some(edited);
                    explicit = true;
                }
                3 | 4 => {
                    steps.push_str(" save");
                    app.save_markers(&ctx, 0, false, false);
                    queued = Some(edited);
                }
                5 => {
                    steps.push_str(" tab");
                    let tab = app.layout_tabs.active_id().unwrap();
                    crate::app::tests::next_empty_tab(&mut app);
                    assert!(app.switch_layout_tab_internal(tab));
                }
                _ => {
                    steps.push_str(" busy");
                    let (ticket, _) = Ticket::test_pair();
                    assert!(app.agent_save(&ctx, ticket, None, false).is_err());
                }
            }
            assert_eq!(app.views[0].unsaved(), edited, "seed {seed} {steps}");
        }
        let written = if bad && !explicit { false } else { queued.unwrap_or(true) };
        let selected = if explicit { &copy } else { &src };
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0) && settled(a));
        if let Some(reply) = reply {
            assert_eq!(reply.recv_timeout(Duration::from_secs(10)).unwrap().is_err(), bad, "seed {seed}");
        }
        assert!(!failed.exists());
        assert_eq!(copy.exists(), explicit, "seed {seed} {steps} {:?}", app.notice);
        assert_eq!(app.views[0].unsaved(), edited != written, "seed {seed} {steps} star");
        assert_eq!(!app.views[0].data.as_ref().unwrap().take.trajectories[0].frames.contains(&2),
            edited, "seed {seed} {steps} screen");
        assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), selected), "seed {seed} {steps}");
        if bad && !external { assert!(std::fs::read(&src).unwrap() == before, "seed {seed} {steps} source"); }
        let on_disk = |path: &Path| !tak_core::tak::read_take(path).unwrap().trajectories[0].frames.contains(&2);
        assert_eq!(on_disk(&src), if explicit { !bad } else { written }, "seed {seed} {steps} source edit");
        assert_eq!(on_disk(selected), written, "seed {seed} {steps} disk edit");
        assert_eq!(tak_core::takm::read_comments(selected).unwrap().comments().len(), usize::from(external),
            "seed {seed} {steps} external comment");
        app.notice = None;
        if local {
            steps.push_str(" comment");
            wait_for(&ctx, &mut app, |a| a.views[0].comments.id_pool.as_ref().is_some_and(|pool| !pool.is_empty()));
            app.add_comment(&ctx, 0, vec!["A".into()], 3, 5);
            wait_for(&ctx, &mut app, |a| a.views[0].comments.pending == 0);
            assert_eq!(tak_core::takm::read_comments(selected).unwrap().comments().len(),
                usize::from(external) + 1, "seed {seed} {steps}");
        }
        if progress {
            steps.push_str(" progress");
            tak_core::edit::save::save_progress(selected, None, Some(4), None, None).unwrap();
        }
        if roll() % 4 == 0 {
            steps.push_str(" close");
            app.close_view(0);
            if edited == written {
                assert!(app.views[0].data.is_none(), "seed {seed} {steps}");
                app.open_in(&ctx, 0, selected.clone());
                wait_for(&ctx, &mut app, |a| a.views[0].data.is_some() && !a.views[0].busy());
                assert_eq!(!app.views[0].data.as_ref().unwrap().take.trajectories[0].frames.contains(&2), written);
                assert!(!app.views[0].unsaved());
                steps.push_str(" reopen");
            } else {
                assert!(app.dirty_prompt.is_some() && app.views[0].unsaved(), "seed {seed} {steps} prompt");
            }
        }
        let bytes = std::fs::read(selected).unwrap();
        writeln!(corpus, "{seed}\t{written}\t{external}\t{local}\t{progress}\t{}\t{steps}", bytes.len()).unwrap();
        corpus.write_all(&bytes).unwrap();
        if seed % 32 == 0 {
            let ctx = egui::Context::default();
            let (path, mut c3d, _, _) = edited_c3d(&ctx, &dir);
            c3d.save_markers(&ctx, 0, false, false);
            c3d.undo_redo(&ctx, false);
            let repeat = roll() % 2 == 0;
            if repeat { c3d.save_markers(&ctx, 0, false, false); }
            wait_for(&ctx, &mut c3d, |a| !a.marker_saving(0) && settled(a));
            assert_eq!(tak_core::c3d::read(&path).unwrap().trajectories[0].frames.contains(&1), repeat);
            assert_eq!(c3d.views[0].unsaved(), !repeat);
        }
        if seed % 128 == 0 { println!("checked {seed} orders"); }
    }
    corpus.flush().unwrap();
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DuringSave { DropWaiter, DiscardClose, DiscardExit, Close, Exit, SecondCommand }

const POINTS: [SavePoint; 6] = [
    SavePoint::Visible, SavePoint::Accepted, SavePoint::Synced,
    SavePoint::Unlocked, SavePoint::BeforeReply, SavePoint::Replied,
];

fn check_save_boundary(point: SavePoint, action: DuringSave, fresh: bool, trace: bool) {
    use DuringSave::*;
    let dir = TempDir::new("live_discard");
    let ctx = egui::Context::default();
    let mut app = prepared(&ctx, &dir);
    let source = dir.join("source.takm");
    let path = if fresh { dir.join("output.takm") } else { source.clone() };
    wait_for(&ctx, &mut app, |a| a.comment_ready(0).is_ok());
    app.add_comment(&ctx, 0, vec!["B".into()], 1, 2);
    wait_for(&ctx, &mut app, |a| a.views[0].comments.pending == 0);
    let original = std::fs::read(&source).unwrap();
    let whole = |file: &Path, edited: bool| {
        tak_core::takm::verify_fixed(file).unwrap();
        let take = tak_core::tak::read_take(file).unwrap();
        assert_eq!(!take.trajectories[0].frames.contains(&2), edited);
        let comments = tak_core::takm::read_comments(file).unwrap().comments();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments.list()[0].markers, ["B"]);
    };
    whole(&source, false);
    let (seen, reached) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    let timeout = Duration::from_secs(30);
    tak_core::test_support::at_save_point(&path, point, move |_| {
        seen.send(()).unwrap();
        go.recv_timeout(timeout).unwrap();
    });
    let (ticket, reply) = Ticket::test_pair();
    app.agent_save(&ctx, ticket, fresh.then(|| path.to_str().unwrap()), false).unwrap();
    // Pump the reservation. Only the worker handshake determines the interleaving.
    let start = Instant::now();
    while !app.save_destination_reserved(&path) {
        assert!(start.elapsed() < timeout && app.marker_saving(0), "{point:?} {action:?}");
        super::super::integration_tests::step(&ctx, &mut app, start.elapsed().as_secs_f64());
        std::thread::yield_now();
    }
    reached.recv_timeout(timeout).unwrap();
    assert!(app.views[0].unsaved() && app.marker_saving(0));
    let early = reply.try_recv();
    assert_eq!(early.is_ok(), point == SavePoint::Replied);
    whole(&path, true);
    let visible = std::fs::read(&path).unwrap();
    let siblings = || std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p != &source && p != &path).collect::<Vec<_>>();
    let locked = matches!(point, SavePoint::Visible | SavePoint::Accepted | SavePoint::Synced);
    let backups = siblings();
    assert_eq!(backups.len(), usize::from(locked && (!fresh || cfg!(unix))), "{backups:?}");
    for file in &backups {
        let bytes = std::fs::read(file).unwrap();
        assert!(bytes == if fresh { &visible } else { &original }.as_slice());
    }

    match action {
        DropWaiter => app.marker_ui[0].discard_work(&app.action_log),
        Close | DiscardClose => app.close_view(0),
        Exit | DiscardExit => app.request_exit(&ctx),
        SecondCommand => {
            let (second, _) = Ticket::test_pair();
            assert!(app.agent_save(&ctx, second, None, false).is_err());
        }
    }
    if matches!(action, Close | Exit | DiscardClose | DiscardExit) {
        assert!(app.dirty_prompt.as_ref().is_some_and(|p| p.saving));
        assert!(!app.exit_approved && app.views[0].unsaved());
        if matches!(action, DiscardClose | DiscardExit) {
            app.discard_pending_transition(&ctx);
        }
    }
    let cancelled = point == SavePoint::Visible && matches!(action, DropWaiter | DiscardClose | DiscardExit);
    resume.send(()).unwrap();
    let result = early.unwrap_or_else(|_| reply.recv_timeout(timeout).unwrap());
    if cancelled {
        assert!(result.as_ref().unwrap_err().contains("저장을 취소했어요"), "{result:?}");
        if fresh { assert!(!path.exists()); }
    } else {
        let receipt = result.as_ref().unwrap();
        assert_eq!(receipt["saved"], true);
        assert!(TakViewerApp::same_local_path(Path::new(receipt["path"].as_str().unwrap()), &path));
        assert!(std::fs::read(&path).unwrap() == visible);
        whole(&path, true);
    }
    if fresh || cancelled {
        assert!(std::fs::read(&source).unwrap() == original);
        whole(&source, false);
    }
    assert!(siblings().is_empty(), "left {:?}", siblings());
    let start = Instant::now();
    while app.marker_saving(0) {
        assert!(start.elapsed() < timeout);
        app.poll_marker_saves(&ctx);
        std::thread::yield_now();
    }
    assert!(app.dirty_prompt.is_none());
    assert_eq!(app.exit_approved, matches!(action, Exit | DiscardExit));
    assert_eq!(app.views[0].data.is_none(), matches!(action, Close | DiscardClose));
    assert_eq!(app.views[0].unsaved(), action == DropWaiter);
    if matches!(action, DropWaiter | SecondCommand | Exit | DiscardExit) {
        let shown = if matches!(action, DropWaiter | DiscardExit) { &source } else { &path };
        assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), shown));
        if action != DiscardExit {
            assert!(!app.views[0].data.as_ref().unwrap().take.trajectories[0].frames.contains(&2));
        }
    }
    if trace {
        println!("D7 {point:?} {action:?} new={fresh} saved={} exists={} open={} exit={} star={} siblings={}->0",
            !cancelled, path.exists(), app.views[0].data.is_some(), app.exit_approved,
            app.views[0].unsaved(), backups.len());
    }
}

#[test]
fn d7_discard_after_publication_retains_worker_receipt() {
    check_save_boundary(SavePoint::Unlocked, DuringSave::DropWaiter, true, true);
}

fn publication_matrix(trace: bool) {
    use DuringSave::*;
    for point in POINTS {
        for action in [DropWaiter, DiscardClose, DiscardExit, Close, Exit, SecondCommand] {
            for fresh in [true, false] {
                check_save_boundary(point, action, fresh, trace);
            }
        }
    }
}

#[test]
fn d7_publication_boundaries() { publication_matrix(true); }

#[test]
#[ignore = "four simultaneous save matrices, 200 repetitions per case"]
fn d7_publication_under_load() {
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..50 { publication_matrix(false); }
            });
        }
    });
    println!("D7: 200 passes each, {} cases per pass", POINTS.len() * 6 * 2);
}
