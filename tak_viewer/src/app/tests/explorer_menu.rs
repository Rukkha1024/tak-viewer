use crate::app::*;
use super::support::*;
use super::editor_batch::editor_batch_prepare_dirty;
use super::file_ops::{HomeDir, until_batch_done, until_files_done};
use super::take_progress::wait_for_progress;

// Drive the painted Explorer and its focused key dispatch through real egui input frames.

fn right_click_explorer(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) -> egui::FullOutput {
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        frame_with(ctx, app, vec![egui::Event::PointerButton {
            pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
        }]);
    }
    frame_with(ctx, app, vec![])
}

fn explorer_point(out: &egui::FullOutput, word: &str) -> egui::Pos2 {
    text_rects(out, word).first().unwrap_or_else(|| panic!("Missing Explorer text {word:?}")).center()
}

/// Near the first letters of a long name. Its middle can lie under the row's buttons on the right.
fn explorer_name_start(out: &egui::FullOutput, word: &str) -> egui::Pos2 {
    let name = *text_rects(out, word).first().unwrap_or_else(|| panic!("Missing Explorer text {word:?}"));
    name.left_center() + egui::vec2(20.0, 0.0)
}

fn pick_explorer_menu(ctx: &egui::Context, app: &mut TakViewerApp, menu: &egui::FullOutput, word: &str) -> egui::FullOutput {
    let at = text_rects(menu, word).last().unwrap_or_else(|| panic!("Missing menu command {word:?}")).center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![button(true)]);
    frame_with(ctx, app, vec![button(false)])
}

fn explorer_key(ctx: &egui::Context, app: &mut TakViewerApp, key: Key, modifiers: Modifiers) -> egui::FullOutput {
    let event = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    frame_with(ctx, app, vec![event(true), event(false)])
}

fn explorer_wait(ctx: &egui::Context, app: &mut TakViewerApp,
    predicate: impl Fn(&TakViewerApp, &egui::FullOutput) -> bool) -> egui::FullOutput {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let out = frame_with(ctx, app, vec![]);
        if predicate(app, &out) { return out; }
        assert!(Instant::now() < deadline, "Explorer state did not arrive: {:?}", app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn explorer_test_workspace(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    assert!(app.open_workspace(dir.to_path_buf()));
    explorer_wait(ctx, &mut app, |app, _| !app.workspace.is_loading());
    app
}

#[test]
fn bundle1_actions_02_shift_uses_the_last_remaining_pick_in_both_lists() {
    let names = ["003.tak", "007.tak", "009.tak", "010.tak"];
    for editors in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("bundle1_picks");
        let mut app = if editors {
            let (mut app, files) = overlay_app(&ctx, &dir, &names);
            lay_over(&ctx, &mut app, &files[1]);
            overlay_arrive(&ctx, &mut app, 0);
            app.open_side(&ctx, files[2].clone());
            arrive(&ctx, &mut app, 1);
            lay_over(&ctx, &mut app, &files[3]);
            overlay_arrive(&ctx, &mut app, 1);
            assert_eq!(app.editor_rows().into_iter().map(|r| r.path).collect::<Vec<_>>(), files);
            app
        } else {
            let all = (3..=10).map(|n| format!("{n:03}.tak")).collect::<Vec<_>>();
            take_files(&dir, &all.iter().map(String::as_str).collect::<Vec<_>>());
            explorer_test_workspace(&ctx, &dir)
        };
        let _log = super::shortcut_routes::record(&ctx, &mut app, "bundle1_picks_log");
        let mut expected = Vec::new();
        for (index, picked) in [(0usize, vec![0usize]), (1, vec![0, 1]), (2, vec![0, 1, 2]), (1, vec![0, 2]), (3, vec![2, 3])] {
            let out = frame_with(&ctx, &mut app, vec![]);
            let at = if editors {
                editor_texts(&out, place_of(&app, Pane::Explorer)).into_iter()
                    .find(|(_, text, _)| text.starts_with(names[index])).unwrap().0.left_center() + egui::vec2(12., 0.)
            } else {
                explorer_point(&out, names[index])
            };
            click_with(&ctx, &mut app, at, if index == 3 { Modifiers::SHIFT } else { Modifiers::CTRL });
            let paths: BTreeSet<_> = picked.into_iter().map(|i| dir.join(names[i])).collect();
            if editors {
                let selected = &app.editor_selection.selected;
                assert_eq!(selected.iter().map(|row| row.path.clone()).collect::<BTreeSet<_>>(), paths);
                expected.push(serde_json::json!(format!("{selected:?}")));
            } else {
                assert_eq!(app.explorer.selection.selected, paths);
                expected.push(serde_json::json!(paths));
            }
        }
        let rows = super::shortcut_routes::finish(&mut app, false);
        let kind = if editors { "editor_selection" } else { "workspace_selection" };
        let events = rows.iter().filter(|r| r["kind"] == kind).collect::<Vec<_>>();
        assert_eq!(events.len(), 5, "{kind}");
        for (row, after) in events.into_iter().zip(expected) {
            assert_eq!(row["source"]["by"], "mouse", "{row}");
            assert_eq!(row["source"]["via"], "list", "{row}");
            assert!(row["source"]["shortcut"].is_null());
            assert_eq!(row["details"]["data"]["parts"][0]["data"]["after"], after);
        }
        assert!(!rows.iter().any(|r| r["kind"] == "load_request" || r["kind"] == "overlay_visibility"));
    }
}

#[test]
fn bundle1_actions_03_menu_logs_three_conversions_for_five_picked_files() {
    let ctx = egui::Context::default();
    let dir = comment_dir("bundle1_convert");
    let local = dir.to_path_buf();
    let offline = workspace::RemoteRoot { alias: "offline".into(), path: "/data".into(), platform: "linux".into() }.key();
    let names = ["a.tak", "b.tak", "c.tak"];
    let sample = tak_core::sample_tak::sample_tak();
    for name in names { std::fs::write(local.join(name), &sample).unwrap(); }
    // Cached names from before a disconnect stay visible. No connection or host is needed.
    let remote = workspace::Listing::Ready {
        dirs: vec![],
        files: ["d.tak", "e.tak"].into_iter().map(|name| workspace::WsFile {
            path: offline.join(name), name: name.into(), size: 0, modified: None,
        }).collect(),
    };
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.workspace = Workspace::from_listings(vec![local.clone(), offline.clone()], [
        (local.clone(), workspace::list_dir(&local)), (offline.clone(), remote),
    ].into());
    for root in [&local, &offline] { app.explorer.expand(&mut app.workspace, root); }
    let _log = super::shortcut_routes::record(&ctx, &mut app, "bundle1_convert_log");
    let out = frame_with(&ctx, &mut app, vec![]);
    let first = explorer_point(&out, "a.tak");
    click_with(&ctx, &mut app, first, Modifiers::CTRL);
    click_with(&ctx, &mut app, explorer_point(&out, "e.tak"), Modifiers::SHIFT);
    assert_eq!(app.explorer.picked_paths().len(), 5);
    // The selection count inserts a line above the file rows.
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "a.tak"));
    assert!(!text_rects(&menu, "5 selected").is_empty());
    pick_explorer_menu(&ctx, &mut app, &menu, "Save 3 TAK as .takm");
    assert!(app.explorer_remote_saves.is_empty());
    until_batch_done(&ctx, &mut app);
    assert_eq!(app.takm_note.as_ref().unwrap().0, "Saved 3");
    assert!(app.remote_convert.is_none() && !app.remote.manager.workers_running());
    let rows = super::shortcut_routes::finish(&mut app, false);
    let events = |kind: &str| rows.iter().filter(|r| r["kind"] == kind).collect::<Vec<_>>();
    let menu = events("explorer_menu");
    let batches = events("convert_batch");
    let requests = events("convert_request");
    let results = events("convert_result");
    let done = events("convert_batch_result");
    assert_eq!((menu.len(), batches.len(), requests.len(), results.len(), done.len()), (1, 1, 3, 3, 1));
    assert_eq!(menu[0]["details"]["data"]["command"], "Convert");
    assert_eq!(batches[0]["details"]["data"]["files"], 3);
    assert_eq!(done[0]["details"]["saved"], 3);
    assert_eq!(done[0]["source"]["cause"], batches[0]["seq"]);
    for row in menu.iter().chain(&batches).chain(&requests).chain(&results).chain(&done) {
        assert_eq!(row["source"]["by"], "mouse", "{row}");
        assert_eq!(row["source"]["via"], "context_menu", "{row}");
    }
    for (i, name) in names.into_iter().enumerate() {
        let path = local.join(name);
        assert_eq!(requests[i]["details"]["data"]["file"], serde_json::json!(path));
        assert_eq!(requests[i]["source"]["cause"], batches[0]["seq"]);
        assert_eq!(results[i]["source"]["cause"], requests[i]["seq"]);
        assert!(path.with_extension("takm").is_file());
        assert_eq!(std::fs::read(path).unwrap(), sample);
    }
}

#[test]
fn v2a_03_workspace_queues_only_the_three_available_takes() {
    let ctx = egui::Context::default();
    let dir = comment_dir("convert_mixed_workspace");
    let mut paths: Vec<_> = ["a.tak", "b.TAK", "c.tak"].map(|name| dir.join(name)).into();
    for path in &paths { std::fs::write(path, tak_core::sample_tak::sample_tak()).unwrap(); }
    let offline = workspace::RemoteRoot { alias: "offline".into(), path: "/data".into(), platform: "linux".into() }.key();
    paths.extend([offline.join("4.tak"), offline.join("5.tak"), dir.join("skip.c3d"),
        dir.join("done.takm"), dir.join("input/keep.tak")]);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.workspace_menu_command(&ctx, explorer::menu::Command::Convert, paths);
    assert_eq!(app.takm_batch_working().as_deref(), Some("Saving 1/3 as .takm… a.tak"));
    assert!(app.explorer_remote_saves.is_empty());
    until_batch_done(&ctx, &mut app);
    assert_eq!(app.takm_note.as_ref().unwrap().0, "Saved 3");
    for name in ["a.takm", "b.takm", "c.takm"] { assert!(dir.join(name).is_file()); }
    assert!(app.ssh_note.is_none());
}

#[test]
fn v2a_03_disconnected_workspace_takes_never_enter_the_server_queue() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let root = workspace::RemoteRoot { alias: "offline".into(), path: "/data".into(), platform: "linux".into() }.key();
    app.workspace_menu_command(&ctx, explorer::menu::Command::Convert, vec![root.join("4.tak"), root.join("5.tak")]);
    assert!(app.explorer_remote_saves.is_empty());
    assert!(app.remote_convert.is_none() && app.takm_job.is_none());
    assert!(app.ssh_note.is_none() && app.takm_note.is_none());
}

#[test]
fn v2a_03_editor_batch_ignores_input_and_rows_that_are_already_takm() {
    use explorer::open_editors::EditorAction;
    let ctx = egui::Context::default();
    let dir = comment_dir("convert_mixed_editors");
    std::fs::create_dir(dir.join("input")).unwrap();
    let (mut app, paths) = overlay_app(&ctx, &dir, &["done.takm", "input/guarded.tak", "pending.tak"]);
    app.open_side(&ctx, paths[1].clone());
    arrive(&ctx, &mut app, 1);
    app.open_side(&ctx, paths[2].clone());
    let rows = app.editor_rows();
    assert_eq!(rows.len(), 3);
    app.editor_action(&ctx, EditorAction::Command {
        command: explorer::menu::Command::Convert, row: rows[0].clone(), selected: rows.into_iter().collect(),
    });
    assert!(app.takm_batch.is_none() && app.takm_job.is_none());
    assert!(app.takm_note.is_none() && app.explorer_remote_saves.is_empty());
}

#[test]
fn v2_check_04_scoped_search_tooltip_uses_the_recording_size() {
    let ctx = egui::Context::default();
    let dir = comment_dir("scoped_search_size");
    let sub = dir.join("trials");
    std::fs::create_dir(&sub).unwrap();
    let path = sub.join("walk.c3d");
    std::fs::File::create(&path).unwrap().set_len(1_572_864).unwrap();
    let mut app = explorer_test_workspace(&ctx, &dir);
    app.set_folder_scope(Some(dir.to_path_buf()), false);
    app.explorer.filter = "walk".into();
    ctx.style_mut(|s| {
        s.animation_time = 0.0;
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let out = explorer_wait(&ctx, &mut app, |app, out|
        !app.folder_find_running() && !text_rects(out, "walk.c3d").is_empty());
    // A later size change cannot affect the cached search row until the next search.
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(0).unwrap();
    let at = explorer_point(&out, "walk.c3d");
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let expected = format!("1.5 MB\n{}", path.display());
    assert!(painted(&out).iter().any(|shape| matches!(shape,
        egui::Shape::Text(t) if t.galley.text().contains(&expected))));
}

#[test]
fn explorer_workspace_menu_dispatches_copy_path_name_paste_and_subfolder_add() {
    let dir = comment_dir("explorer_menu_copy");
    let source = dir.join("copy-source.takm");
    make_takm(&source);
    let sub = dir.join("destination");
    std::fs::create_dir(&sub).unwrap();
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = explorer_point(&out, "copy-source.takm");
    let menu = right_click_explorer(&ctx, &mut app, at);
    assert!(text_rects(&menu, "Paste").is_empty());
    assert!(text_rects(&menu, "Save as .takm").is_empty());
    assert_eq!(app.explorer.selection.selected, BTreeSet::from([source.clone()]));
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Path");
    assert_eq!(copied.platform_output.copied_text, source.display().to_string());
    let menu = right_click_explorer(&ctx, &mut app, at);
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Name");
    assert_eq!(copied.platform_output.copied_text, "copy-source.takm");
    let menu = right_click_explorer(&ctx, &mut app, at);
    click_at(&ctx, &mut app, explorer_point(&menu, "Copy"));
    assert_eq!(app.explorer.clipboard.as_ref().unwrap().paths, [source.clone()]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = explorer_point(&out, "destination");
    let menu = right_click_explorer(&ctx, &mut app, at);
    click_at(&ctx, &mut app, explorer_point(&menu, "Paste"));
    until_files_done(&ctx, &mut app);
    assert_eq!(std::fs::read(sub.join("copy-source.takm")).unwrap(), std::fs::read(&source).unwrap());
    assert!(app.explorer.clipboard.is_some());
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "destination"));
    click_at(&ctx, &mut app, explorer_point(&menu, "Add to WORKSPACE"));
    assert!(app.workspace.roots().contains(&sub));
}

#[test]
fn explorer_workspace_multi_select_keys_match_the_batch_and_keep_3d_keys_separate() {
    workspace_keys("workspace_multi");
}

fn workspace_keys(case: &str) {
    let dir = HomeDir::new(case);
    let a = dir.0.join("a.tak");
    let b = dir.0.join("b.tak");
    let c = dir.0.join("c.takm");
    for p in [&a, &b] { std::fs::write(p, tak_core::sample_tak::sample_tak()).unwrap(); }
    make_takm(&c);
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir.0);
    let out = frame_with(&ctx, &mut app, vec![]);
    let ca = explorer_point(&out, "a.tak");
    let cb = explorer_point(&out, "b.tak");
    let cc = explorer_point(&out, "c.takm");
    click_with(&ctx, &mut app, ca, Modifiers::CTRL);
    click_with(&ctx, &mut app, cc, Modifiers::SHIFT);
    let menu = right_click_explorer(&ctx, &mut app, cb);
    for label in ["3 selected", "Save 2 TAK as .takm", "Set Progress", "Copy Paths", "Cut 1", "Copy 3", "Delete 1"] {
        assert!(!text_rects(&menu, label).is_empty(), "{label} absent");
    }
    click_at(&ctx, &mut app, explorer_point(&menu, "Cut 1"));
    assert_eq!(app.explorer.clipboard.as_ref().unwrap().paths, [c.clone()]);
    click_with(&ctx, &mut app, cb, Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::A, Modifiers::CTRL);
    assert_eq!(app.explorer.selection.selected.len(), 3);
    explorer_key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(app.explorer.selection.selected.is_empty());
    undo_key(&ctx, &mut app);
    assert!(app.explorer.selection.selected.is_empty(), "picking rows is no undo step");
    click_with(&ctx, &mut app, cc, Modifiers::CTRL);
    frame_with(&ctx, &mut app, vec![egui::Event::Copy]);
    assert_eq!(app.explorer.clipboard.as_ref().unwrap().paths, [c.clone()]);
    assert!(!app.explorer.clipboard.as_ref().unwrap().cut);
    frame_with(&ctx, &mut app, vec![egui::Event::Cut]);
    assert!(app.explorer.clipboard.as_ref().unwrap().cut);
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    let out = explorer_key(&ctx, &mut app, Key::C, shift_alt);
    assert_eq!(out.platform_output.copied_text, c.display().to_string());
    explorer_key(&ctx, &mut app, Key::R, shift_alt);
    assert_eq!(crate::storage::file_ops::take_shown(), [c.clone()]);
    let before = std::fs::read(&c).unwrap();
    let log = (case == "workspace_multi").then(|| super::shortcut_routes::record(&ctx, &mut app, "delete_log"));
    explorer_key(&ctx, &mut app, Key::Delete, Modifiers::NONE);
    until_files_done(&ctx, &mut app);
    let deletion = takm_note(&app);
    let deleted = !c.try_exists().unwrap();
    assert!(deleted && a.is_file() && b.is_file(), "{deletion}");
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Files"), "{deletion}");
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    let reply = note(&app);
    let after = std::fs::read(&c);
    eprintln!("menu {case} before={} delete={deletion:?} absent={deleted} undo={reply:?} after={:?} same={}",
        before.len(), after.as_ref().map(Vec::len), after.as_ref().is_ok_and(|data| *data == before));
    assert!(deletion.starts_with("Moved 1 to trash · "), "{deletion}");
    assert_eq!(reply, "Undo · Added 1 file");
    assert_eq!(after.unwrap(), before);
    if log.is_some() {
        let rows = super::shortcut_routes::finish(&mut app, false);
        let files: Vec<_> = rows.iter().filter(|r| r["kind"] == "file_request" || r["kind"] == "file_result").collect();
        eprintln!("delete and undo {files:?}");
        assert_eq!(files.len(), 4);
        for (pair, (key, label)) in files.as_chunks::<2>().0.iter()
            .zip([("Delete", "Moved 1 to trash"), ("Ctrl+Z", "Added 1 file")]) {
            assert_eq!(pair[0]["kind"], "file_request");
            assert_eq!(pair[1]["kind"], "file_result");
            assert_eq!(pair[1]["details"]["data"]["done"], label);
            assert_eq!(pair[1]["source"]["cause"], pair[0]["seq"]);
            for row in pair {
                assert_eq!(row["source"]["actor"], "user");
                assert_eq!(row["source"]["via"], "shortcut");
                assert_eq!(row["source"]["by"], "keyboard");
                assert_eq!(row["source"]["shortcut"], key);
            }
        }
    }
    let out = explorer_wait(&ctx, &mut app, |_, out| !text_rects(out, "c.takm").is_empty());
    click_with(&ctx, &mut app, explorer_point(&out, "a.tak"), Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    click_with(&ctx, &mut app, explorer_point(&out, "a.tak"), Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    assert_eq!(app.view().target(), Some(a.as_path()));
    let out = frame_with(&ctx, &mut app, vec![]);
    click_with(&ctx, &mut app, explorer_point(&out, "b.tak"), Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    click_with(&ctx, &mut app, explorer_point(&out, "b.tak"), Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::CTRL);
    assert_eq!(app.open_views().len(), 2);
    assert_eq!(app.view().target(), Some(b.as_path()));
    // Let the two later opens finish before dropping their temporary folder.
    explorer_wait(&ctx, &mut app, |app, _| app.open_views().into_iter().all(|k| !app.views[k].busy()));
}

#[test]
#[ignore = "Repeat the Explorer keys under concurrent file and CPU load"]
fn undo_delete_under_load() {
    use crate::storage::file_ops::{self, Op};
    let dir = HomeDir::new("undo_load");
    let path = dir.0.join("roundtrip.takm");
    let mut failures = 0;
    std::thread::scope(|scope| {
        let (stop, receive) = std::sync::mpsc::channel::<()>();
        let busy = scope.spawn(move || {
            let block = vec![0x5a; 65536];
            use sha2::Digest;
            while matches!(receive.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                std::hint::black_box(sha2::Sha256::digest(&block));
            }
        });
        let menu = scope.spawn(|| {
            for i in 0..300 {
                workspace_keys(&format!("workspace_load_{i}"));
            }
        });
        for i in 0u32..300 {
            let trash = || {
                let result = file_ops::run(&Op::Trash { paths: vec![path.clone()] });
                assert!(!path.try_exists().unwrap() && result.skipped.is_empty(), "{i} {result:?}");
                result.done.unwrap()
            };
            let first = i.to_le_bytes();
            let second = (!i).to_le_bytes();
            std::fs::write(&path, first).unwrap();
            let a = trash();
            std::fs::write(&path, second).unwrap();
            let b = trash();
            // Another window trashed a different recording at the same path.
            // The first window must get its own file, even if both times tie.
            for (record, expected) in [(&a, first), (&b, second)] {
                let restored = file_ops::undo(record);
                let after = std::fs::read(&path).unwrap_or_else(|e| panic!("{i} {restored:?} disk={e}"));
                let ok = restored.done.as_ref().is_some_and(|d| d.files() == [path.clone()])
                    && restored.skipped.is_empty() && after == expected;
                eprintln!("core {i} before={expected:?} delete=Trashed absent=true undo={restored:?} after={after:?} same={ok}");
                failures += usize::from(!ok);
                std::fs::remove_file(&path).unwrap();
            }
        }
        menu.join().unwrap();
        stop.send(()).unwrap();
        busy.join().unwrap();
    });
    super::file_ops::partial_restore("load_retry");
    assert_eq!(failures, 0, "different content or unsuccessful reply");
}

#[test]
fn explorer_folder_search_chip_lists_nested_hits_and_clears_scope() {
    let dir = comment_dir("explorer_find_scope");
    let sub = dir.join("scope-child");
    std::fs::create_dir_all(sub.join("deep")).unwrap();
    make_takm(&sub.join("deep").join("inner-match.takm"));
    make_takm(&dir.join("outside.takm"));
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let _log = super::shortcut_routes::record(&ctx, &mut app, "route_scoped_search");
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "scope-child"));
    click_at(&ctx, &mut app, explorer_point(&menu, "Find in Folder…"));
    let out = explorer_wait(&ctx, &mut app, |_, out| !text_rects(out, "inner-match.takm").is_empty());
    assert_eq!(app.explorer.scope.as_deref(), Some(sub.as_path()));
    assert!(text_rects(&out, "outside.takm").is_empty());
    frame_with(&ctx, &mut app, vec![egui::Event::Text("inner".into())]);
    assert_eq!(app.explorer.filter, "inner");
    let out = explorer_wait(&ctx, &mut app, |app, _| !app.folder_find_running());
    let rows = super::shortcut_routes::finish(&mut app, false);
    let requests: Vec<_> = rows.iter().filter(|r| r["kind"] == "folder_find").collect();
    assert_eq!(requests.len(), 2);
    for (request, by) in requests.iter().zip(["mouse", "keyboard"]) {
        assert_eq!(request["source"]["by"], by);
        let result = rows.iter().find(|r| r["kind"] == "folder_found" && r["source"]["cause"] == request["seq"]).unwrap();
        assert_eq!(result["source"]["by"], by);
    }
    click_at(&ctx, &mut app, explorer_point(&out, "in scope-child ×"));
    assert!(app.explorer.scope.is_none());
    undo_key(&ctx, &mut app);
    assert!(app.explorer.scope.is_none(), "the scope is no undo step");
}

#[test]
fn explorer_inline_rename_and_new_folder_validate_commit_cancel_and_keep_duplicate_draft() {
    let dir = comment_dir("explorer_inline_name");
    let source = dir.join("old.takm");
    let taken = dir.join("taken.takm");
    make_takm(&source);
    make_takm(&taken);
    std::fs::create_dir(dir.join("New Folder")).unwrap();
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    let row = explorer_point(&out, "old.takm");
    click_with(&ctx, &mut app, row, Modifiers::CTRL);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::Workspace);
    assert_eq!(app.explorer.selection.selected, BTreeSet::from([source.clone()]));
    explorer_key(&ctx, &mut app, Key::F2, Modifiers::NONE);
    assert_eq!(app.explorer.draft(), Some(("old.takm", None, false)),
        "F2 should start a file draft, focus={:?}, tab rename={}, focused folder={:?}",
        key_focus::target(&ctx), app.layout_strip.is_renaming(), app.explorer.focused_folder);
    frame_with(&ctx, &mut app, vec![]);
    assert!(key_focus::text_input_focused(&ctx));
    frame_with(&ctx, &mut app, vec![egui::Event::Text("wrong/name".into())]);
    assert_eq!(app.explorer.draft(), Some(("wrong/name", None, false)));
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "이름에 '/'는 쓸 수 없어요.").is_empty(), "{:?}", app.explorer.draft());
    assert!(source.exists());
    explorer_key(&ctx, &mut app, Key::A, ctrl());
    frame_with(&ctx, &mut app, vec![egui::Event::Text("taken".into())]);
    assert_eq!(app.explorer.draft().map(|draft| draft.0), Some("taken"));
    explorer_key(&ctx, &mut app, Key::Enter, ctrl());
    until_files_done(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(matches!(app.explorer.draft(), Some(("taken", _, false))), "Ctrl+Enter does not end the field: {:?}", app.explorer.draft());
    assert!(text_rects(&out, "같은 이름의 파일이 이미 있어요: taken.takm").is_empty() && key_focus::text_input_focused(&ctx));
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    until_files_done(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "같은 이름의 파일이 이미 있어요: taken.takm").is_empty());
    assert!(key_focus::text_input_focused(&ctx));
    explorer_key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(source.exists());
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "old.takm"));
    click_at(&ctx, &mut app, explorer_point(&menu, "Rename…"));
    frame_with(&ctx, &mut app, vec![egui::Event::Text("renamed".into())]);
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    until_files_done(&ctx, &mut app);
    assert!(!source.exists() && dir.join("renamed.takm").exists());
    let root = workspace::folder_name(&dir).to_uppercase();
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_name_start(&out, &root));
    click_at(&ctx, &mut app, explorer_point(&menu, "New Folder…"));
    explorer_wait(&ctx, &mut app, |_, _| key_focus::text_input_focused(&ctx));
    assert!(!dir.join("New Folder 2").exists());
    explorer_key(&ctx, &mut app, Key::Escape, Modifiers::NONE);
    assert!(!dir.join("New Folder 2").exists());
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_name_start(&out, &root));
    click_at(&ctx, &mut app, explorer_point(&menu, "New Folder…"));
    explorer_wait(&ctx, &mut app, |_, _| key_focus::text_input_focused(&ctx));
    click_at(&ctx, &mut app, egui::pos2(700.0, 90.0));
    until_files_done(&ctx, &mut app);
    assert!(dir.join("New Folder 2").is_dir());
}

#[test]
fn explorer_cut_paste_with_empty_system_clipboard_clears_and_undo_restores_file_clipboard() {
    let dir = comment_dir("explorer_paste_key");
    let source = dir.join("move-me.takm");
    let folder = dir.join("new-home");
    let destination = folder.join("move-me.takm");
    make_takm(&source);
    std::fs::create_dir(&folder).unwrap();
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    click_with(&ctx, &mut app, explorer_point(&out, "move-me.takm"), Modifiers::CTRL);
    frame_with(&ctx, &mut app, vec![egui::Event::Cut]);
    click_at(&ctx, &mut app, explorer_point(&out, "new-home"));
    let _log = super::shortcut_routes::record(&ctx, &mut app, "paste_release");
    frame_with(&ctx, &mut app, vec![egui::Event::Key {
        key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: Modifiers::NONE,
    }]);
    let release = egui::Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: false, repeat: false, modifiers: Modifiers::CTRL };
    frame_with(&ctx, &mut app, vec![release]);
    until_files_done(&ctx, &mut app);
    let rows = super::shortcut_routes::finish(&mut app, false);
    let paste = rows.iter().find(|r| r["details"]["data"]["command"] == "Paste").unwrap();
    assert_eq!(paste["source"]["by"], "keyboard");
    assert!(paste["source"]["shortcut"].is_null());
    assert!(destination.exists() && !source.exists());
    assert!(app.explorer.clipboard.is_none());
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert!(source.exists() && !destination.exists());
    assert_eq!(app.explorer.clipboard.as_ref().unwrap().paths, [source.clone()]);
    redo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert!(destination.exists() && !source.exists());
    assert!(app.explorer.clipboard.is_none());
}

/// The window sends Paste when `V` goes down. The release that follows is the sign for a paste only
/// when no Paste came, with an empty system clipboard.
#[test]
fn explorer_ctrl_v_pastes_once_although_v_also_goes_up() {
    let dir = comment_dir("explorer_paste_once");
    make_takm(&dir.join("copy-me.takm"));
    let folder = dir.join("second-home");
    std::fs::create_dir(&folder).unwrap();
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    click_with(&ctx, &mut app, explorer_point(&out, "copy-me.takm"), Modifiers::CTRL);
    frame_with(&ctx, &mut app, vec![egui::Event::Copy]);
    click_at(&ctx, &mut app, explorer_point(&out, "second-home"));
    let v_up = || egui::Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: false, repeat: false, modifiers: Modifiers::CTRL };
    let copies = || {
        let mut names: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };
    for (round, wanted) in [vec!["copy-me.takm"], vec!["copy-me copy.takm", "copy-me.takm"]].into_iter().enumerate() {
        frame_with(&ctx, &mut app, vec![egui::Event::Paste("text".into())]);
        // The copy is done before the finger leaves the key: a second one would not be refused as busy.
        until_files_done(&ctx, &mut app);
        frame_with(&ctx, &mut app, vec![v_up()]);
        until_files_done(&ctx, &mut app);
        assert_eq!(copies(), wanted, "press {}", round + 1);
    }
}

#[test]
fn explorer_batch_progress_opens_six_choices_and_changes_only_selected_takm() {
    let dir = comment_dir("explorer_progress_menu");
    let a = dir.join("a.tak");
    let b = dir.join("b.takm");
    let c = dir.join("c.takm");
    let original = tak_core::sample_tak::sample_tak();
    std::fs::write(&a, &original).unwrap();
    make_takm(&b);
    make_takm(&c);
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    let a_at = explorer_point(&out, "a.tak");
    let b_at = explorer_point(&out, "b.takm");
    click_with(&ctx, &mut app, a_at, Modifiers::CTRL);
    click_with(&ctx, &mut app, b_at, Modifiers::CTRL);
    assert_eq!(app.explorer.selection.selected.len(), 2);
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "a.tak"));
    let at = explorer_point(&menu, "Set Progress");
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    let choices = explorer_wait(&ctx, &mut app, |_, out| !text_rects(out, "Exported").is_empty());
    for word in ["Empty", "Recorded", "Reviewed", "Cleaned", "Labeled", "Exported"] {
        assert!(!text_rects(&choices, word).is_empty(), "missing Progress choice {word}");
    }
    app.start_test_action_log(&ctx, dir.join("progress_log"));
    pick_explorer_menu(&ctx, &mut app, &choices, "Labeled");
    explorer_wait(&ctx, &mut app, |app, _| app.explorer_progress_read.is_none() && app.progress_job.is_none() && app.progress_batch.is_none());
    app.assert_one_menu_click();
    assert_eq!(tak_core::tak::read_take(&b).unwrap().meta("Progress"), Some("4"));
    assert_ne!(tak_core::tak::read_take(&c).unwrap().meta("Progress"), Some("4"));
    assert_eq!(std::fs::read(a).unwrap(), original);
    undo_key(&ctx, &mut app);
    wait_for_progress(&ctx, &mut app, &b);
    assert_ne!(tak_core::tak::read_take(&b).unwrap().meta("Progress"), Some("4"));
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "a.tak"));
    pick_explorer_menu(&ctx, &mut app, &menu, "Save 1 TAK as .takm");
    until_batch_done(&ctx, &mut app);
    assert!(dir.join("a.takm").is_file());
}

#[test]
fn explorer_editor_menus_copy_overlay_close_others_saved_and_batch() {
    let dir = comment_dir("explorer_editor_menu");
    let ctx = egui::Context::default();
    let (mut app, files) = editors_app(&ctx, &dir);
    let at = editor_at(&ctx, &mut app, "b.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    assert!(text_rects(&menu, "Save").is_empty());
    assert!(text_rects(&menu, "Show in WORKSPACE").is_empty());
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Name");
    assert_eq!(copied.platform_output.copied_text, "b.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Remove Overlay");
    assert_eq!(app.views[0].overlay_target(), None);
    app.activate(0);
    lay_over(&ctx, &mut app, &files[1]);
    overlay_arrive(&ctx, &mut app, 0);
    let at = editor_at(&ctx, &mut app, "c.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Close Others");
    assert_eq!(app.editor_rows().len(), 1);
    reopen_key(&ctx, &mut app);
    explorer_wait(&ctx, &mut app, |app, _| app.editor_rows().len() == 3);
    let at = editor_at(&ctx, &mut app, "c.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Close Saved");
    assert!(app.editor_rows().is_empty());
    reopen_key(&ctx, &mut app);
    explorer_wait(&ctx, &mut app, |app, _| app.editor_rows().len() == 3);
    let at = editor_at(&ctx, &mut app, "c.tak");
    click_with(&ctx, &mut app, at, Modifiers::CTRL);
    explorer_key(&ctx, &mut app, Key::A, Modifiers::CTRL);
    assert_eq!(app.editor_selection.selected.len(), 3);
    let at = editor_at(&ctx, &mut app, "c.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Close 3");
    assert!(app.editor_rows().is_empty());
}

#[test]
fn explorer_ssh_menu_routes_remote_paths_and_server_conversion() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let ssh = app.remote.manager.fake_open_list();
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = explorer_point(&out, "gait_001.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    assert!(text_rects(&menu, "Show Reason").is_empty());
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Path");
    assert_eq!(copied.platform_output.copied_text, "CHO_workstation:~/data/2_gait/gait_001.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Name");
    assert_eq!(copied.platform_output.copied_text, "gait_001.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Save as .takm");
    assert_eq!(ssh.converted().path, "~/data/2_gait/gait_001.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Open");
    assert_eq!(ssh.opened().1.path, "~/data/2_gait/gait_001.tak");
}

#[test]
fn explorer_saved_root_menu_renames_resets_converts_and_removes() {
    let temp = comment_dir("explorer_root_menu");
    let dir = temp.join("trials");
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("root-take.tak");
    std::fs::write(&source, tak_core::sample_tak::sample_tak()).unwrap();
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let own = workspace::folder_name(&dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, &own.to_uppercase()));
    assert!(text_rects(&menu, &format!("Reset Name ({own})")).is_empty());
    pick_explorer_menu(&ctx, &mut app, &menu, "Save All TAK as .takm");
    until_batch_done(&ctx, &mut app);
    assert!(dir.join("root-take.takm").is_file());
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, &own.to_uppercase()));
    click_at(&ctx, &mut app, explorer_point(&menu, "Rename Shown Name…"));
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Trial files".into())]);
    explorer_key(&ctx, &mut app, Key::Enter, Modifiers::NONE);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.workspace.name_of(&dir), Some("Trial files"));
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, "Trial files"));
    pick_explorer_menu(&ctx, &mut app, &menu, &format!("Reset Name ({own})"));
    assert_eq!(app.workspace.name_of(&dir), None);
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = right_click_explorer(&ctx, &mut app, explorer_point(&out, &own.to_uppercase()));
    pick_explorer_menu(&ctx, &mut app, &menu, "Remove from WORKSPACE");
    assert!(app.workspace.roots().is_empty());
    assert!(source.exists());
}

#[test]
fn explorer_ssh_folder_menu_copies_the_address_and_saves_the_root() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.remote.manager.set_demo("top_linux");
    app.remote.manager.collapsed = false;
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = explorer_point(&out, "home");
    let menu = right_click_explorer(&ctx, &mut app, at);
    let copied = pick_explorer_menu(&ctx, &mut app, &menu, "Copy Path");
    assert_eq!(copied.platform_output.copied_text, "CHO_workstation:/home");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Add to WORKSPACE");
    let (root, _) = workspace::remote_address(&app.workspace.roots()[0]).unwrap();
    assert_eq!((root.alias.as_str(), root.path.as_str(), root.platform.as_str()), ("CHO_workstation", "/home", "linux"));
}

#[test]
fn explorer_workspace_open_overlay_tab_and_single_conversion_reach_the_app() {
    let dir = comment_dir("explorer_open_menu");
    for name in ["a.tak", "d.tak"] {
        std::fs::write(dir.join(name), tak_core::sample_tak::sample_tak()).unwrap();
    }
    for name in ["b.takm", "c.takm"] { make_takm(&dir.join(name)); }
    let ctx = egui::Context::default();
    let mut app = explorer_test_workspace(&ctx, &dir);
    let choose = |app: &mut TakViewerApp, file: &str, command: &str| {
        let explorer = place_of(app, Pane::Explorer);
        let out = frame_with(&ctx, app, vec![]);
        let workspace_top = explorer_point(&out, "WORKSPACE (1/10)").y;
        let at = text_rects(&out, file).into_iter().map(|rect| rect.center())
            .find(|p| explorer.contains(*p) && p.y > workspace_top).expect("WORKSPACE file");
        let menu = right_click_explorer(&ctx, app, at);
        pick_explorer_menu(&ctx, app, &menu, command);
    };
    choose(&mut app, "a.tak", "Open Here");
    explorer_wait(&ctx, &mut app, |app, _| app.view().path() == Some(dir.join("a.tak").as_path()));
    choose(&mut app, "b.takm", "Add Overlay");
    assert_eq!(app.views[0].overlay_target(), Some(dir.join("b.takm").as_path()));
    choose(&mut app, "c.takm", "Open Beside");
    assert_eq!(app.open_views().len(), 2);
    let tabs = app.layout_tabs.tabs().len();
    choose(&mut app, "d.tak", "Open in New Tab");
    assert_eq!(app.layout_tabs.tabs().len(), tabs + 1);
    explorer_wait(&ctx, &mut app, |app, _| app.view().path() == Some(dir.join("d.tak").as_path()));
    choose(&mut app, "d.tak", "Save as .takm");
    until_batch_done(&ctx, &mut app);
    assert!(dir.join("d.takm").exists());
}

#[test]
fn explorer_editor_menu_saves_the_addressed_view_and_reveals_its_workspace_row() {
    let tmp = comment_dir("explorer_editor_save");
    let dir = tmp.join("trials");
    std::fs::create_dir(&dir).unwrap();
    let ctx = egui::Context::default();
    let (mut app, files) = editors_app(&ctx, &dir);
    editor_batch_prepare_dirty(&mut app, 0);
    let editor_row = |app: &mut TakViewerApp, prefix: &str| {
        let explorer = place_of(app, Pane::Explorer);
        let out = frame_with(&ctx, app, vec![]);
        editor_texts(&out, explorer).into_iter().find(|(_, label, _)| label.starts_with(prefix))
            .unwrap_or_else(|| panic!("OPEN EDITORS file {prefix:?} missing")).0.center()
    };
    let at = editor_row(&mut app, "a.tak*");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Save");
    assert_eq!(app.active, 0);
    assert!(app.open_workspace(dir));
    let at = editor_row(&mut app, "c.tak");
    let menu = right_click_explorer(&ctx, &mut app, at);
    pick_explorer_menu(&ctx, &mut app, &menu, "Show in WORKSPACE");
    assert_eq!(app.explorer.reveal.as_ref(), Some(&files[2]));
}
