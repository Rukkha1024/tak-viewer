//! Send key and pointer events through the same panels used in a normal frame.
use super::{graph_home::view_menu, shortcut_routes::{finish, keys, record}, support::*};
use crate::app::*;

#[test]
fn file_pickers_and_path_box_keep_their_shortcuts() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _log = record(&ctx, &mut app, "file_picker_keys");
    let strokes = [(ctrl(), Key::O), (ctrl() | Modifiers::SHIFT, Key::O), (ctrl(), Key::L)];
    for stroke in strokes { run_frame(&ctx, &mut app, &[stroke]); }
    assert!(app.path_input.is_some());
    frame_with(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.path_input.is_none());
    let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    for label in [
        format!("Open File… ({command}+O)"),
        format!("Open Beside… (Max {MAX_VIEWS})"),
        format!("Add Folder… ({command}+Shift+O) · Max {MAX_ROOTS}"),
        format!("Open by Path… ({command}+L)"),
    ] {
        idle(&ctx, &mut app);
        let out = frame_with(&ctx, &mut app, vec![]);
        let menu = click_at(&ctx, &mut app, text_rects(&out, "File")[0].center());
        click_at(&ctx, &mut app, text_rects(&menu, &label)[0].center());
    }
    assert!(app.path_input.is_some());
    idle(&ctx, &mut app);
    let rect = ctx.memory(|m| m.area_rect(egui::Id::new("경로로 열기")).unwrap());
    // Locate the painted diagonal of the title-bar close icon at the current font size.
    let out = frame_with(&ctx, &mut app, vec![]);
    let close = out.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::LineSegment { points: [a, b], .. }
            if a.x != b.x && a.y != b.y && rect.contains(*a) && a.distance(rect.right_top()) < 42. =>
                Some(a.lerp(*b, 0.5)),
        _ => None,
    }).expect("Open by Path close icon");
    click_at(&ctx, &mut app, close);
    assert!(app.path_input.is_none());
    let rows = finish(&mut app, false);
    assert!(rows.iter().any(|r| r["kind"] == "window_close" && r["source"]["by"] == "mouse"));
    keys(&rows, &strokes);
    keys(&rows, &[(Modifiers::NONE, Key::Escape)]);
    for (by, count) in [("keyboard", 2), ("mouse", 3)] {
        assert_eq!(rows.iter().filter(|r| r["kind"] == "open_cancelled" && r["source"]["by"] == by).count(), count);
        assert!(rows.iter().any(|r| r["kind"] == "open_path_dialog" && r["source"]["by"] == by));
    }
}

#[test]
fn explorer_distinguishes_clipboard_events_and_physical_keys() {
    let ctx = egui::Context::default();
    let dir = comment_dir("explorer_key_files");
    for name in ["a.takm", "b.takm"] { make_takm(&dir.join(name)); }
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    assert!(app.open_workspace(dir.to_path_buf()));
    until_listed(&ctx, &mut app);
    let _log = record(&ctx, &mut app, "explorer_key_log");
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = text_rects(&out, "a.takm")[0].center();
    click_with(&ctx, &mut app, at, Modifiers::CTRL);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    assert_eq!(app.explorer.selection.selected.len(), 2);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.explorer.selection.selected.is_empty());
    click_with(&ctx, &mut app, at, Modifiers::CTRL);
    // Paste before copying, so there is no filesystem operation.
    for event in [egui::Event::Paste("text".into()), egui::Event::Copy, egui::Event::Cut] {
        frame_with(&ctx, &mut app, vec![event]);
    }
    let copy_path = (Modifiers::ALT | Modifiers::SHIFT, Key::C);
    run_frame(&ctx, &mut app, &[copy_path]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.view().target(), Some(dir.join("a.takm").as_path()));
    arrive(&ctx, &mut app, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::PageDown)]);
    assert_eq!(app.view().target(), Some(dir.join("b.takm").as_path()));
    arrive(&ctx, &mut app, 0);
    for item in ["Copy", "Copy Path", "Open Here"] {
        let out = frame_with(&ctx, &mut app, vec![]);
        let at = text_rects(&out, "a.takm").last().unwrap().center();
        let menu = right_click_at(&ctx, &mut app, at);
        click_at(&ctx, &mut app, text_rects(&menu, item).last().unwrap().center());
    }
    let rows = finish(&mut app, false);
    for command in ["Open", "Copy", "CopyPath"] {
        for by in ["mouse", "keyboard"] {
            assert!(rows.iter().any(|r| r["kind"] == "explorer_menu" && r["details"]["data"]["command"] == command
                && r["source"]["by"] == by), "{command} {by}");
        }
    }
    keys(&rows, &[(ctrl(), Key::A), (Modifiers::NONE, Key::Escape), copy_path,
        (Modifiers::NONE, Key::Enter), (Modifiers::NONE, Key::PageDown)]);
    for command in ["Copy", "Cut", "Paste"] {
        let row = rows.iter().find(|r| r["kind"] == "explorer_menu" && r["details"]["data"]["command"] == command).unwrap();
        assert_eq!(row["source"]["by"], "keyboard");
        assert_eq!(row["source"]["via"], "shortcut");
        assert!(row["source"]["shortcut"].is_null());
    }
}

#[test]
fn editor_shortcuts_close_and_reopen_files() {
    let ctx = egui::Context::default();
    let dir = comment_dir("editor_shortcut_files");
    let (mut app, _) = editors_app(&ctx, &dir);
    let _log = record(&ctx, &mut app, "editor_shortcut_log");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views().len(), 1);
    reopen_key(&ctx, &mut app);
    assert_eq!(app.open_views().len(), 2);
    let at = editor_at(&ctx, &mut app, "c.tak");
    click_with(&ctx, &mut app, at, Modifiers::CTRL);
    let strokes = [(ctrl(), Key::S), (ctrl(), Key::A), (Modifiers::NONE, Key::Escape),
        (ctrl(), Key::A), (Modifiers::NONE, Key::Delete)];
    for stroke in strokes { run_frame(&ctx, &mut app, &[stroke]); }
    assert!(app.editor_rows().is_empty());
    let rows = finish(&mut app, false);
    keys(&rows, &strokes);
    keys(&rows, &[(ctrl(), Key::W), (ctrl() | Modifiers::SHIFT, Key::T)]);
}

#[test]
fn camera_shortcuts_and_menu_actions_have_distinct_sources() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.set_graph_float(false);
    let _log = record(&ctx, &mut app, "camera_shortcut_log");
    let at = empty_3d(&app);
    click_at(&ctx, &mut app, at);
    app.views[0].select(0, false);
    let strokes = [(Modifiers::NONE, Key::F), (Modifiers::SHIFT, Key::F), (Modifiers::NONE, Key::G)];
    for stroke in strokes {
        run_frame(&ctx, &mut app, &[stroke]);
        frame_with(&ctx, &mut app, vec![]);
    }
    assert!(app.view().cam.follow);
    view_menu(&ctx, &mut app, "Follow Selected (G)");
    assert!(!app.view().cam.follow);
    view_menu(&ctx, &mut app, "Fit View (Shift+F)");
    let marker = marker_on_screen(&app, 1);
    double_click(&ctx, &mut app, marker);
    assert_eq!(app.view().primary, Some(1));
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = click_at(&ctx, &mut app, text_rects(&out, "View")[0].center());
    let sub = text_rects(&menu, "View Direction").last().unwrap().center();
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(sub)]);
    idle(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, text_rects(&out, "Top").last().unwrap().center());
    assert_eq!(app.view().cam.preset, crate::model::camera::Preset::Top);
    let rows = finish(&mut app, false);
    keys(&rows, &strokes);
    for by in ["keyboard", "mouse"] {
        assert!(rows.iter().any(|r| r["kind"] == "fit_view" && r["source"]["by"] == by), "{by}");
    }
    assert!(rows.iter().any(|r| r["kind"] == "camera" && r["source"]["by"] == "mouse" && r["source"]["via"] == "scene"));
    let camera_paths: Vec<_> = rows.iter().filter(|r| r["kind"] == "path" && r["details"]["what"] == "camera")
        .map(|r| &r["source"]).collect();
    for stroke in ["F", "G"] {
        assert!(camera_paths.iter().any(|s| s["actor"] == "user" && s["by"] == "keyboard"
            && s["shortcut"] == stroke), "missing {stroke} path in {camera_paths:?}");
    }
    assert!(camera_paths.iter().any(|s| s["actor"] == "user" && s["by"] == "mouse"
        && s["via"] == "scene" && s["shortcut"].is_null()), "missing double-click path in {camera_paths:?}");
    assert!(rows.iter().any(|r| r["kind"] == "menu" && r["details"]["data"]["item"] == "Top"
        && r["source"]["by"] == "mouse"));
}

#[test]
fn path_and_explorer_fields_keep_keyboard_and_click_commits_separate() {
    for by in ["keyboard", "mouse"] {
        let ctx = egui::Context::default();
        let dir = comment_dir("file_field_routes");
        make_takm(&dir.join("first.takm"));
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let _log = record(&ctx, &mut app, "file_field_log");
        let commit = |app: &mut TakViewerApp, button: Option<egui::Pos2>| {
            if by == "keyboard" {
                run_frame(&ctx, app, &[(Modifiers::NONE, Key::Enter)]);
            } else {
                click_at(&ctx, app, button.unwrap_or(egui::pos2(700., 90.)));
            }
            frame_with(&ctx, app, vec![]);
        };
        run_frame(&ctx, &mut app, &[(ctrl(), Key::L)]);
        idle(&ctx, &mut app);
        type_over(&ctx, &mut app, &dir.display().to_string());
        let out = frame_with(&ctx, &mut app, vec![]);
        commit(&mut app, Some(text_rects(&out, "Open").last().unwrap().center()));
        assert!(app.path_input.is_none());
        until_listed(&ctx, &mut app);
        app.explorer.start_rename(&app.workspace, &dir);
        frame_with(&ctx, &mut app, vec![]);
        type_over(&ctx, &mut app, "Traces");
        commit(&mut app, None);
        assert_eq!(app.workspace.name_of(&dir), Some("Traces"));
        app.explorer.start_disk_edit(&ctx, explorer::EditKind::Rename, dir.join("first.takm"));
        frame_with(&ctx, &mut app, vec![]);
        type_over(&ctx, &mut app, "second");
        commit(&mut app, None);
        super::file_ops::until_files_done(&ctx, &mut app);
        assert!(dir.join("second.takm").exists());
        let out = frame_with(&ctx, &mut app, vec![]);
        click_at(&ctx, &mut app, text_rects(&out, "Find Files")[0].center());
        type_over(&ctx, &mut app, "second");
        commit(&mut app, None);
        let rows = finish(&mut app, false);
        for kind in ["path_submit", "workspace_folders", "file_request", "search"] {
            assert!(rows.iter().any(|r| r["kind"] == kind && r["source"]["by"] == by
                && r["source"]["shortcut"].is_null()), "{kind} {by} {:?}", rows.iter()
                .map(|r| (&r["kind"], &r["source"])).collect::<Vec<_>>());
        }
    }
}
