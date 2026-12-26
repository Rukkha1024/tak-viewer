use crate::app::*;
use super::support::*;

fn editor_lines(ctx: &egui::Context, app: &mut TakViewerApp) -> Vec<String> {
    let explorer = place_of(app, Pane::Explorer);
    let out = frame_with(ctx, app, vec![]);
    editor_texts(&out, explorer).into_iter().map(|t| t.1)
        .filter(|text| !text.ends_with(" selected") && text != "·").collect()
}

#[test]
fn open_editors_lists_every_open_file_by_view_with_the_laid_over_ones() {
    use crate::ui::explorer::open_editors::{ADD_FOLDER, CHOSEN, CHOSEN_VIEW};
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editors_list");
    let dir = _dir_guard.to_path_buf();
    // The long temp folder name does not fit beside the name and `폴더 추가`, so the row
    // leaves it out (v0.27.1: the folder goes first, the name stays whole).
    let row = |name: &str| name.to_owned();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak", "c.tak"]);
    // Even one view keeps its whole-layout tab/group title and active-view label.
    assert_eq!(editor_lines(&ctx, &mut app), vec!["OPEN EDITORS (1)".to_owned(), "tab1 · View 1".into(), CHOSEN_VIEW.into(), row("a.tak"), ADD_FOLDER.into()]);
    // A laid-over file is listed at once, while it is read.
    lay_over(&ctx, &mut app, &f[1]);
    assert_eq!(editor_lines(&ctx, &mut app), vec!["OPEN EDITORS (2)".to_owned(), "tab1 · View 1".into(), CHOSEN_VIEW.into(), row("a.tak"), ADD_FOLDER.into(), row("b.tak …"), ADD_FOLDER.into()]);
    overlay_arrive(&ctx, &mut app, 0);
    // A file opened beside it: listed at once too, then two groups in screen order.
    app.open_side(&ctx, f[2].clone());
    assert!(editor_lines(&ctx, &mut app).contains(&row("c.tak …")));
    arrive(&ctx, &mut app, 1);
    assert_eq!(app.active, 1);
    let want = |chosen: [bool; 2]| {
        let mut w = vec!["OPEN EDITORS (3)".to_owned(), "tab1 · View 1".into()];
        if chosen[0] {
            w.push(CHOSEN_VIEW.into());
        }
        w.extend([row("a.tak"), ADD_FOLDER.into(), row("b.tak"), ADD_FOLDER.into(), "tab1 · View 2".into()]);
        if chosen[1] {
            w.push(CHOSEN_VIEW.into());
        }
        w.extend([row("c.tak"), ADD_FOLDER.into()]);
        w
    };
    assert_eq!(editor_lines(&ctx, &mut app), want([false, true]));
    app.activate(0);
    assert_eq!(editor_lines(&ctx, &mut app), want([true, false]));
    // The chosen view's header is blue; the marks match the name tags (dot = a, ring = b).
    let explorer = place_of(&app, Pane::Explorer);
    let out = frame_with(&ctx, &mut app, vec![]);
    let t = editor_texts(&out, explorer);
    let color = |s: &str| t.iter().find(|x| x.1 == s).unwrap().2;
    assert_eq!((color("tab1 · View 1"), color("tab1 · View 2") == CHOSEN), (CHOSEN, false));
    let y = |s: &str| t.iter().find(|x| x.1 == s).unwrap().0.center().y;
    let mark = |s: &str| circles_at(&out, egui::pos2(explorer.left() + 44.0, y(s)));
    assert_eq!((mark(&row("a.tak")), mark(&row("b.tak")), mark(&row("c.tak"))), ((1, 0), (0, 1), (0, 0)));
    // Key 2 hides b: dim, with " · Hidden" like its name tag.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num2)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let hidden = editor_texts(&out, explorer).into_iter().find(|x| x.1 == row("b.tak · Hidden")).expect("b listed as hidden");
    assert_ne!(hidden.2, color(&row("a.tak")), "dim");
}

#[test]
fn open_editors_row_chooses_its_view_and_x_closes_or_takes_off() {
    use crate::ui::explorer::open_editors::EMPTY;
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editors_x");
    let dir = _dir_guard.to_path_buf();
    // (The long temp folder name is left out of the row: no room beside `폴더 추가`.)
    let row = |name: &str| name.to_owned();
    let (mut app, f) = editors_app(&ctx, &dir);
    app.quiet();
    // A row of a view with a file laid over it chooses the view and hides / shows that file
    // (as its name tag, below); clicked twice it is shown again.
    let at = editor_at(&ctx, &mut app, &row("b.tak"));
    click_at(&ctx, &mut app, at);
    assert_eq!((app.active, dock::views(&app.dock), app.file_count(), app.views[0].shown), (0, vec![0, 1], 3, [true, false, true]));
    click_at(&ctx, &mut app, at);
    assert_eq!(app.views[0].shown, [true, true, true]);
    // A row of a view without one only chooses it.
    let at = editor_at(&ctx, &mut app, &row("c.tak"));
    let n = app.history.actions.len();
    click_at(&ctx, &mut app, at);
    assert_eq!((app.active, app.views[1].shown, app.history.actions.len()), (1, [true, true, true], n), "no action");
    // × on the laid-over file takes it off (laid over again for what follows).
    let x = editor_x(&ctx, &mut app, &row("b.tak"));
    click_at(&ctx, &mut app, x);
    assert_eq!((app.views[0].overlay_target(), app.views[0].target()), (None, Some(f[0].as_path())));
    assert_eq!(editor_lines(&ctx, &mut app)[0], "OPEN EDITORS (2)");
    app.activate(0);
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    // × on a view's file closes that view (its tab ✕); Ctrl+Shift+T opens it again.
    let x = editor_x(&ctx, &mut app, &row("c.tak"));
    click_at(&ctx, &mut app, x);
    assert_eq!(dock::views(&app.dock), vec![0]);
    assert_eq!(editor_lines(&ctx, &mut app)[0], "OPEN EDITORS (2)");
    app.reopen_layout_item();
    assert_eq!((dock::views(&app.dock), app.views[1].target()), (vec![0, 1], Some(f[2].as_path())));
    arrive(&ctx, &mut app, 1);
    assert_eq!(editor_lines(&ctx, &mut app)[0], "OPEN EDITORS (3)");
    // The only view: × closes it and its overlay, leaving the empty editor.
    let x = editor_x(&ctx, &mut app, &row("c.tak"));
    click_at(&ctx, &mut app, x);
    let x = editor_x(&ctx, &mut app, &row("a.tak"));
    click_at(&ctx, &mut app, x);
    assert_eq!((dock::views(&app.dock), app.views[0].target(), app.file_count()), (vec![], None, 0));
    assert_eq!(editor_lines(&ctx, &mut app), vec!["OPEN EDITORS (0)", EMPTY]);
    app.reopen_layout_item();
    assert_eq!((app.views[0].target(), app.views[0].overlay_target()), (Some(f[0].as_path()), Some(f[1].as_path())));
}

#[test]
fn open_editors_row_of_a_laid_over_view_hides_its_file_exactly_like_its_name_tag() {
    // Two same apps (view 0 = a.tak with b.tak laid over it, view 1 = c.tak, the active
    // one): one clicks OPEN EDITORS rows, the other the name tags in the 3D view.
    let (ctx, ctx2) = (egui::Context::default(), egui::Context::default());
    let (_dir_guard, _dir2_guard) = (comment_dir("editors_hide"), comment_dir("editors_hide_tag"));
    let (dir, dir2) = (_dir_guard.to_path_buf(), _dir2_guard.to_path_buf());
    let (mut by_row, _) = editors_app(&ctx, &dir);
    let (mut by_tag, _) = editors_app(&ctx2, &dir2);
    by_row.quiet();
    by_tag.quiet();
    let n = by_row.history.actions.len();
    let state = |app: &TakViewerApp| (app.active, app.views[0].shown, app.views[1].shown, app.history.actions.clone(), app.overlay_note.as_ref().map(|o| o.0.clone()));
    assert_eq!(state(&by_row), state(&by_tag));
    let hidden = |app: &TakViewerApp| app.editor_groups(&[0, 1]).iter().map(|g| g.entries.iter().map(|e| e.hidden).collect::<Vec<_>>()).collect::<Vec<_>>();
    let tag_click = |ctx: &egui::Context, app: &mut TakViewerApp, text: &str| {
        let out = frame_with(ctx, app, vec![]);
        let t = text_rects(&out, text)[0];
        click_at(ctx, app, t.center());
    };
    // Row b.tak (view 0 is not the active one) = name tag 2 of view 0: the view is chosen
    // and b's markers are hidden, one action, no status-bar note.
    let at = editor_at(&ctx, &mut by_row, "b.tak");
    click_at(&ctx, &mut by_row, at);
    tag_click(&ctx2, &mut by_tag, "2 b.tak");
    assert_eq!(state(&by_row), state(&by_tag), "the row = the name tag");
    assert_eq!((by_row.active, by_row.views[0].shown, by_row.history.actions.len()), (0, [true, false, true], n + 1));
    assert_eq!(by_row.overlay_note, None);
    assert_eq!(hidden(&by_row), vec![vec![false, true], vec![false]]);
    assert!(editor_lines(&ctx, &mut by_row).contains(&"b.tak · Hidden".to_owned()), "dim with · Hidden at once");
    // Row a.tak = name tag 1 (the view's own file).
    let at = editor_at(&ctx, &mut by_row, "a.tak");
    click_at(&ctx, &mut by_row, at);
    tag_click(&ctx2, &mut by_tag, "1 a.tak");
    assert_eq!(state(&by_row), state(&by_tag));
    assert_eq!((by_row.views[0].shown, by_row.history.actions.len()), ([false, false, true], n + 2));
    assert_eq!(hidden(&by_row), vec![vec![true, true], vec![false]]);
    // A file still being read over view 1 has no name tag yet: its rows only choose view 1.
    let d = take_files(&dir, &["d.tak"]).remove(0);
    by_row.activate(1);
    lay_over(&ctx, &mut by_row, &d);
    by_row.activate(0);
    by_row.quiet();
    let k = by_row.history.actions.len();
    for text in ["d.tak …", "c.tak"] {
        let at = editor_at(&ctx, &mut by_row, text);
        by_row.activate(0);
        click_at(&ctx, &mut by_row, at);
        assert_eq!((by_row.active, by_row.views[1].shown, by_row.history.actions.len()), (1, [true, true, true], k), "{text}");
    }
    // Once it is on screen (laying it over = one action), its row hides it like name tag 2.
    overlay_arrive(&ctx, &mut by_row, 1);
    assert_eq!(by_row.history.actions.len(), k + 1);
    by_row.activate(0);
    let at = editor_at(&ctx, &mut by_row, "d.tak");
    click_at(&ctx, &mut by_row, at);
    assert_eq!((by_row.active, by_row.views[1].shown, by_row.history.actions.len()), (1, [true, false, true], k + 2));
}

#[test]
fn open_editors_add_folder_only_outside_workspace_adds_it_with_undo_and_says_why_when_full() {
    use crate::ui::explorer::open_editors::{ADD_FOLDER, DIM};
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editors_add");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak"]);
    app.quiet();
    assert!(editor_lines(&ctx, &mut app).contains(&ADD_FOLDER.to_owned()));
    let at = editor_at(&ctx, &mut app, ADD_FOLDER);
    click_at(&ctx, &mut app, at);
    assert_eq!(app.workspace.roots(), &[dir.clone()]);
    until_listed(&ctx, &mut app);
    assert!(!editor_lines(&ctx, &mut app).contains(&ADD_FOLDER.to_owned()), "inside WORKSPACE now");
    // The tree shows the folder with the file in it (below the WORKSPACE header).
    let explorer = place_of(&app, Pane::Explorer);
    let out = frame_with(&ctx, &mut app, vec![]);
    let ws = text_rects(&out, &format!("WORKSPACE (1/{MAX_ROOTS})"))[0];
    assert!(text_rects(&out, "a.tak").iter().any(|r| explorer.contains(r.center()) && r.top() > ws.bottom()), "a.tak in the tree");
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Folders"), "one action, like adding a folder");
    undo_key(&ctx, &mut app);
    assert!(app.workspace.roots().is_empty());
    assert!(editor_lines(&ctx, &mut app).contains(&ADD_FOLDER.to_owned()), "outside again");
    redo_key(&ctx, &mut app);
    assert_eq!(app.workspace.roots(), &[dir.clone()]);
    undo_key(&ctx, &mut app);
    // WORKSPACE full: the button is dim and a click says why in the status bar.
    for i in 0..MAX_ROOTS {
        app.workspace.add_root(PathBuf::from(format!("/no_such_root_{i}")));
    }
    app.quiet();
    let out = frame_with(&ctx, &mut app, vec![]);
    let button = editor_texts(&out, explorer).into_iter().find(|t| t.1 == ADD_FOLDER).expect("still shown");
    assert_eq!(button.2, DIM);
    click_at(&ctx, &mut app, button.0.center());
    assert_eq!(app.workspace.roots().len(), MAX_ROOTS);
    let why = app.overlay_note.clone().expect("a reason").0;
    assert!(why.contains("다 찼어요"), "{why}");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, &why).len(), 1, "in the status bar");
    assert_eq!(app.views[0].target(), Some(f[0].as_path()));
}

#[test]
fn folding_open_editors_is_one_action_and_a_second_click_unfolds() {
    use crate::ui::explorer::open_editors::{ADD_FOLDER, CHOSEN_VIEW};
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editors_fold");
    let dir = _dir_guard.to_path_buf();
    let (mut app, _) = overlay_app(&ctx, &dir, &["a.tak"]);
    app.quiet();
    let shown = editor_lines(&ctx, &mut app);
    assert_eq!(shown, vec!["OPEN EDITORS (1)", "tab1 · View 1", CHOSEN_VIEW, "a.tak", ADD_FOLDER]);
    let before = app.history.actions.len();
    let at = editor_at(&ctx, &mut app, "OPEN EDITORS (1)");
    click_at(&ctx, &mut app, at);
    assert!(app.explorer.editors_collapsed);
    assert_eq!(editor_lines(&ctx, &mut app), vec!["OPEN EDITORS (1)"]);
    assert_eq!(app.history.actions[before..], ["Folders"], "folding adds one action");
    let explorer = place_of(&app, Pane::Explorer);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, &format!("WORKSPACE (0/{MAX_ROOTS})")).iter().any(|r| explorer.contains(r.center())), "WORKSPACE stays");
    idle(&ctx, &mut app);
    let at = editor_at(&ctx, &mut app, "OPEN EDITORS (1)");
    click_at(&ctx, &mut app, at);
    assert!(!app.explorer.editors_collapsed);
    assert_eq!(editor_lines(&ctx, &mut app), shown, "unfolding restores group, active label, file and add-folder row");
    assert_eq!(app.history.actions[before..], ["Folders", "Folders"]);
}
