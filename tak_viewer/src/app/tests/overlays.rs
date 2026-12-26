use crate::app::*;
use super::support::*;

#[test]
fn the_explorer_lays_a_file_over_the_active_view_as_white_rings_that_follow_its_frame() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_on");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak"]);
    let before = app.history.actions.clone();
    lay_over(&ctx, &mut app, &f[1]);
    assert_eq!(app.views[0].overlay_target(), Some(f[1].as_path()), "being read on its own (background) load");
    assert!(app.views[0].overlays[0].is_none() && app.history.actions == before, "not taken before it is on screen");
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!(app.views[0].overlay_path(), Some(f[1].as_path()));
    assert_eq!((app.views[0].shown, app.file_count()), ([true, true, true], 2));
    let mut kinds = before.clone();
    kinds.push("Layout".into());
    assert_eq!(app.history.actions, kinds, "laying a file over is one action");
    // The same frame as the view, whatever the view does; M sits on the dot, N (moved in b)
    // stands apart.
    for frame in [3, 7] {
        app.views[0].pb.set_frame(frame, 0.0);
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.views[0].overlay_frame(), Some(frame));
        let (m_dot, m_ring) = (dot_on_screen(&app, 0, 0), ring_on_screen(&app, 0, 0));
        assert!(m_dot.distance(m_ring) < 0.5, "same place in both files");
        assert_eq!(circles_at(&out, m_dot), (1, 1), "a dot with a white ring on it");
        let (n_dot, n_ring) = (dot_on_screen(&app, 0, 1), ring_on_screen(&app, 0, 1));
        assert!(n_dot.distance(n_ring) > 5.0, "the moved marker stands apart");
        assert_eq!((circles_at(&out, n_dot), circles_at(&out, n_ring)), ((1, 0), (0, 1)));
    }
    // The two name tags, next to the file name tag.
    let out = frame_with(&ctx, &mut app, vec![]);
    let (t1, t2) = (text_rects(&out, "1 a.tak"), text_rects(&out, "2 b.tak"));
    assert!(t1.len() == 1 && t2.len() == 1 && t1[0].right() < t2[0].left(), "{t1:?} {t2:?}");
    assert!(t1[0].top() < app.views[0].scene_rect.top() + dock::TAB_H, "in the tab row of a view alone");
}

#[test]
fn a_file_of_another_frame_count_or_rate_is_refused_with_both_numbers() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_refused");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak", "c.tak"]);
    let before = app.history.actions.clone();
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive_as(&ctx, &mut app, 0, overlay_take(&f[1], 19, 100.0));
    assert!(app.views[0].overlays[0].is_none() && app.views[0].overlay_loads[0].is_none());
    let note = app.overlay_note.clone().expect("a reason in the status bar").0;
    assert_eq!(note, "얹을 수 없어요: 프레임 수가 달라요 (a.tak 10개, b.tak 20개)");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, &note).len(), 1, "shown in the status bar");
    lay_over(&ctx, &mut app, &f[2]);
    overlay_arrive_as(&ctx, &mut app, 0, overlay_take(&f[2], 9, 120.0));
    assert!(app.views[0].overlays[0].is_none());
    assert_eq!(app.overlay_note.clone().unwrap().0, "얹을 수 없어요: 프레임 속도가 달라요 (a.tak 100 Hz, c.tak 120 Hz)");
    assert_eq!(app.history.actions, before, "a refused file is no action");
    assert_eq!(app.file_count(), 1);
}

#[test]
fn repeated_views_and_overlays_share_one_document_and_self_overlay_is_refused() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_twice");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak", "c.tak"]);
    app.open_side(&ctx, f[1].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    let primary_data = app.views[1].data.clone().unwrap();
    let primary_document = app.views[1].edit_document.clone().unwrap();
    app.activate(0);
    lay_over(&ctx, &mut app, &f[0]);
    assert!(app.views[0].overlays[0].is_none() && app.views[0].overlay_loads[0].is_none());
    assert!(app.overlay_note.take().unwrap().0.contains("이 화면에 열린 파일"));

    // A primary in another view supplies this overlay without another reader.
    lay_over(&ctx, &mut app, &f[1]);
    assert!(app.views[0].overlay_loads[0].is_none());
    assert!(std::sync::Arc::ptr_eq(&primary_data, &app.views[0].overlays[0].as_ref().unwrap().data));
    assert!(std::sync::Arc::ptr_eq(&primary_document,
        app.views[0].overlay_owner().unwrap().edit_document.as_ref().unwrap()));

    // An overlay can in turn supply other overlays and ordinary primary views.
    lay_over(&ctx, &mut app, &f[2]);
    overlay_arrive_at(&ctx, &mut app, 0, 1, overlay_take(&f[2], 9, 100.0));
    let second = app.views[0].overlays[1].as_ref().unwrap();
    let shared_data = second.data.clone();
    let shared_document = second.owner().edit_document.clone().unwrap();
    lay_over(&ctx, &mut app, &f[2]);
    assert!(!app.views[0].overlay_loading());
    assert!(app.overlay_note.take().unwrap().0.contains("이미 이 화면에 얹혀"));
    app.activate(1);
    lay_over(&ctx, &mut app, &f[2]);
    assert!(app.views[1].overlay_loads[0].is_none());
    assert!(std::sync::Arc::ptr_eq(&shared_data, &app.views[1].overlays[0].as_ref().unwrap().data));
    assert!(std::sync::Arc::ptr_eq(&shared_document, app.views[1].overlay_owner().unwrap().edit_document.as_ref().unwrap()));

    app.open_side(&ctx, f[2].clone());
    assert_eq!((app.active, app.open_views()), (2, vec![0, 1, 2]));
    assert!(app.views[2].loading.is_none());
    assert!(std::sync::Arc::ptr_eq(&shared_data, app.views[2].data.as_ref().unwrap()));
    assert!(std::sync::Arc::ptr_eq(&shared_document, app.views[2].edit_document.as_ref().unwrap()));
    app.open_side(&ctx, f[1].clone());
    assert_eq!((app.active, app.open_views()), (3, vec![0, 1, 2, 3]));
    assert!(app.views[3].loading.is_none());
    assert!(std::sync::Arc::ptr_eq(&primary_data, app.views[3].data.as_ref().unwrap()));
    assert!(std::sync::Arc::ptr_eq(&primary_document, app.views[3].edit_document.as_ref().unwrap()));
}

#[test]
fn four_views_with_overlays_obey_the_app_wide_file_limit() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_four");
    let dir = _dir_guard.to_path_buf();
    let names: Vec<String> = (0..=MAX_OPEN_FILES).map(|i| format!("source_{i}.tak")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut app, f) = overlay_app(&ctx, &dir, &names);
    let first_tab = app.layout_tabs.active_id().unwrap();
    for p in &f[1..3] {
        app.open_side(&ctx, p.clone());
        frame_with(&ctx, &mut app, vec![]);
        arrive_all(&ctx, &mut app);
    }
    app.activate(0);
    lay_over(&ctx, &mut app, &f[3]);
    overlay_arrive(&ctx, &mut app, 0);
    let overlay_data = app.views[0].overlays[0].as_ref().unwrap().data.clone();
    let overlay_document = app.views[0].overlay_owner().unwrap().edit_document.clone().unwrap();

    // An overlay uses a file reference, not one of the four 3D view slots.
    app.open_side(&ctx, f[4].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    assert_eq!(app.open_views(), vec![0, 1, 2, 3]);
    for (slot, path) in (1..4).zip(&f[5..8]) {
        app.activate(slot);
        lay_over(&ctx, &mut app, path);
        overlay_arrive(&ctx, &mut app, slot);
    }
    assert_eq!(app.file_count(), 8, "all four views keep their four overlay references");
    app.open_side(&ctx, f[0].clone());
    assert_eq!(app.open_views(), vec![0, 1, 2, 3]);
    assert!(app.notice.take().is_some_and(|n| n.contains("4개까지")));

    // Hidden pending primary reads also reserve distinct sources.
    for group in f[8..MAX_OPEN_FILES - 1].chunks(MAX_VIEWS) {
        app.new_layout_tab();
        for path in group { app.open_side(&ctx, path.clone()); }
        assert_eq!(app.open_views().len(), group.len());
        assert!(app.open_views().iter().all(|&slot| app.views[slot].loading.is_some()));
    }
    let slot = app.active;
    arrive(&ctx, &mut app, slot);
    lay_over(&ctx, &mut app, &f[MAX_OPEN_FILES - 1]);
    assert!(app.views[slot].overlay_loads[0].is_some());
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    app.new_layout_tab();
    app.open(&ctx, f[MAX_OPEN_FILES].clone());
    assert!(app.open_views().is_empty(), "source 31 must not create a view");
    assert!(app.notice.take().is_some_and(|n| n.contains("30개까지")));

    // Repeated sources still open at the cap, including a ready overlay and a pending read.
    app.open(&ctx, f[3].clone());
    assert!(std::sync::Arc::ptr_eq(&overlay_data, app.views[0].data.as_ref().unwrap()));
    assert!(std::sync::Arc::ptr_eq(&overlay_document, app.views[0].edit_document.as_ref().unwrap()));
    app.open_side(&ctx, f[8].clone());
    assert_eq!(app.views[1].waiting_shared_path(), Some(f[8].as_path()));
    app.activate(0);
    lay_over(&ctx, &mut app, &f[MAX_OPEN_FILES]);
    assert!(app.views[0].overlay_loads[0].is_none() && app.views[0].overlays[0].is_none());
    assert!(app.notice.take().is_some_and(|n| n.contains("30개까지")));
    app.switch_layout_tab(first_tab);
    assert_eq!(app.open_views(), vec![0, 1, 2, 3]);
    assert_eq!(app.file_count(), 8, "refused opens leave existing views and overlays intact");
    assert!(std::sync::Arc::ptr_eq(&overlay_data, &app.views[0].overlays[0].as_ref().unwrap().data));
}

#[test]
fn picked_tags_put_two_open_files_over_the_first_pick_as_one_action() {
    let ctx = egui::Context::default();
    let dir = comment_dir("picked_view_overlay");
    let (mut app, files) = overlay_app(&ctx, &dir.to_path_buf(), &["one.tak", "two.tak", "three.tak"]);
    for file in &files[1..] {
        app.open_side(&ctx, file.clone());
        frame_with(&ctx, &mut app, vec![]);
        arrive_all(&ctx, &mut app);
    }
    let tag = |app: &mut TakViewerApp, slot: usize| {
        let out = frame_with(&ctx, app, vec![]);
        let name = files[slot].file_name().unwrap().to_str().unwrap();
        let scene = app.views[slot].scene_rect;
        text_rects(&out, name).into_iter().find(|r| scene.contains(r.center())).unwrap().center()
    };
    for (order, slot) in [1, 2, 0].into_iter().enumerate() {
        let at = tag(&mut app, slot);
        click_with(&ctx, &mut app, at, if order == 0 { Modifiers::CTRL } else { Modifiers::SHIFT });
        assert_eq!(app.view_pick_order(slot), Some(order + 1));
    }
    let at = tag(&mut app, 1);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE,
    }]);
    let out = frame_with(&ctx, &mut app, vec![egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE,
    }]);
    let action = text_rects(&out, overlay::VIEW_OVERLAY_MENU).into_iter().next().or_else(|| {
        text_rects(&frame_with(&ctx, &mut app, vec![]), overlay::VIEW_OVERLAY_MENU).into_iter().next()
    }).expect("picked tag context menu");
    let before = app.history.actions.len();
    let source_data = [app.views[2].data.clone().unwrap(), app.views[0].data.clone().unwrap()];
    click_at(&ctx, &mut app, action.center());
    assert_eq!(app.history.actions[before..], ["Layout"]);
    assert_eq!(app.active, 1);
    for (index, source) in source_data.iter().enumerate() {
        assert!(std::sync::Arc::ptr_eq(&app.views[1].overlays[index].as_ref().unwrap().data, source));
    }
    assert_eq!(app.views[0].path(), Some(files[0].as_path()));
    assert_eq!(app.views[2].path(), Some(files[2].as_path()));
    assert_eq!(app.views[1].overlay_path_at(0), Some(files[2].as_path()));
    assert_eq!(app.views[1].overlay_path_at(1), Some(files[0].as_path()));
    let at = tag(&mut app, 0);
    click_with(&ctx, &mut app, at, Modifiers::CTRL);
    assert_eq!(app.view_pick_order(0), Some(1));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.view_pick_order(0), None);
}

#[test]
fn explorer_fills_two_slots_then_keys_and_tag_three_close_work_independently() {
    let ctx = egui::Context::default();
    let dir = comment_dir("three_overlay_slots");
    let (mut app, mut files) = pair_app(&ctx, &dir.to_path_buf());
    files.extend(take_files(&dir.to_path_buf(), &["c.tak", "d.tak"]));
    for (index, file) in files[1..3].iter().enumerate() {
        lay_over(&ctx, &mut app, file);
        overlay_arrive_at(&ctx, &mut app, 0, index, pair_take(file, &["M", "N"], false));
        assert_eq!(app.views[0].overlay_path_at(index), Some(file.as_path()));
    }
    lay_over(&ctx, &mut app, &files[3]);
    assert!(app.overlay_note.as_ref().unwrap().0.contains("3개까지만"));
    assert!(!app.views[0].overlay_loading());
    let marker = marker_index(&app, "M");
    app.set_graph_float(true);
    app.views[0].select(marker, false);
    wait_marker_graph(&ctx, &mut app, 0);
    let both = app.views[0].lanes.drew().clone();
    let file_three_red = egui::Color32::from_rgb(0xFF, 0x3B, 0x3B);
    assert_eq!(both.dash_colors, vec![vec![egui::Color32::WHITE, file_three_red]; 3]);
    let tab = app.layout_tabs.active_id().unwrap();
    app.editor_action(&ctx, crate::ui::explorer::open_editors::EditorAction::ToggleShown(tab, 0, 2));
    assert!(!app.views[0].shown[2]);
    wait_marker_graph(&ctx, &mut app, 0);
    let hidden = app.views[0].lanes.drew();
    assert_eq!(hidden.dash_colors, vec![vec![theme::OVERLAY_COLORS[0]]; 3]);
    assert_eq!(hidden.ranges, both.ranges);
    app.editor_action(&ctx, crate::ui::explorer::open_editors::EditorAction::ToggleShown(tab, 0, 2));
    for (i, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        assert!(!app.views[0].shown[i]);
    }
    let out = frame_with(&ctx, &mut app, vec![]);
    let third = text_rects(&out, "3 c.tak · Hidden")[0];
    click_at(&ctx, &mut app, egui::pos2(third.right() + 14.0, third.center().y));
    assert!(app.views[0].overlay_path_at(1).is_none());
    assert_eq!(app.views[0].overlay_path_at(0), Some(files[1].as_path()));
    assert_eq!(app.views[0].shown, [false, false, true]);
}

#[test]
fn name_tags_and_keys_1_2_hide_and_show_each_file_and_each_is_one_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_tags");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak"]);
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    let n = app.history.actions.len();
    // Tag 1: the first file's markers go; the tag stays, dim, saying so.
    let out = frame_with(&ctx, &mut app, vec![]);
    let t1 = text_rects(&out, "1 a.tak")[0];
    let out = click_at(&ctx, &mut app, t1.center());
    assert_eq!(app.views[0].shown, [false, true, true]);
    assert_eq!(text_rects(&out, "1 a.tak · Hidden").len(), 1);
    let out = frame_with(&ctx, &mut app, vec![]);
    let n_dot = dot_on_screen(&app, 0, 1);
    assert_eq!(circles_at(&out, n_dot), (0, 0), "no dot of the hidden file");
    assert_eq!(circles_at(&out, ring_on_screen(&app, 0, 1)), (0, 1), "the rings stay");
    // Click on it again: back.
    idle(&ctx, &mut app);
    let t1 = text_rects(&out, "1 a.tak · Hidden")[0];
    click_at(&ctx, &mut app, t1.center());
    assert_eq!(app.views[0].shown, [true, true, true]);
    // Keys: 2 hides the rings, 1 the dots.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num2)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].shown, [true, false, true]);
    assert_eq!(circles_at(&out, ring_on_screen(&app, 0, 1)), (0, 0));
    assert_eq!(text_rects(&out, "2 b.tak · Hidden").len(), 1);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    assert_eq!(app.views[0].shown, [false, false, true]);
    assert_eq!(app.history.actions.len(), n + 4, "each hide / show is one action");
    // Without an overlay the keys do nothing.
    app.overlay_off(0);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].shown, [true, true, true], "taking it off shows the first file again");
    let k = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    assert_eq!((app.views[0].shown, app.history.actions.len()), ([true, true, true], k));
}

#[test]
fn the_x_on_tag_2_and_the_explorer_take_it_off() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_off");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak"]);
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    let n = app.history.actions.len();
    // ✕ at the right end of tag 2.
    let out = frame_with(&ctx, &mut app, vec![]);
    let t2 = text_rects(&out, "2 b.tak")[0];
    let x = egui::pos2(t2.right() + 4.0 + 10.0, t2.center().y);
    // A click on tag 2 left of the ✕ only hides; the ✕ takes it off.
    click_at(&ctx, &mut app, x);
    assert_eq!((app.views[0].overlay_target(), app.views[0].shown), (None, [true, true, true]));
    assert_eq!(app.history.actions.len(), n + 1, "one action");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, "2 b.tak").is_empty() && text_rects(&out, "1 a.tak · Hidden").is_empty());
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!(app.views[0].overlay_path(), Some(f[1].as_path()));
    // Explorer "얹은 파일 내리기".
    app.explorer_action(&ctx, WsAction::OverlayOff);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].overlay_target(), None);
}

#[test]
fn the_overlay_goes_with_its_views_file() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_replace");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak", "c.tak", "d.tak"]);
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    let n = app.history.actions.len();
    // Another file in the view: the overlay goes at once, one action with the open.
    app.open(&ctx, f[2].clone());
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].overlay_target(), None);
    arrive(&ctx, &mut app, 0);
    assert_eq!(app.history.actions.len(), n + 1);
    // A closed view takes its overlay with it.
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    app.open_side(&ctx, f[3].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    app.close_view(0);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].overlay_target().is_none() && app.views[0].target().is_none());
    assert_eq!(app.file_count(), 1);
}

#[test]
fn rings_are_never_clicked_and_a_hidden_files_markers_neither() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_click");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = overlay_app(&ctx, &dir, &["a.tak", "b.tak"]);
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive(&ctx, &mut app, 0);
    frame_with(&ctx, &mut app, vec![]);
    let n = app.history.actions.len();
    // A click on b's ring of N (apart from a's N): nothing is selected.
    let ring = ring_on_screen(&app, 0, 1);
    assert_eq!(markers_at(&app, 0, ring), None, "no marker of a.tak there");
    click_at(&ctx, &mut app, ring);
    assert_eq!((sel(&app), app.history.actions.len()), ((vec![], None), n));
    // a's own markers are clicked as before; hidden, they are not.
    idle(&ctx, &mut app);
    let dot = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, dot);
    assert_eq!(sel(&app), (vec![1], Some(1)));
    idle(&ctx, &mut app);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    idle(&ctx, &mut app);
    click_at(&ctx, &mut app, dot);
    assert_eq!(sel(&app), (vec![], None));
}

#[test]
fn comments_made_with_an_overlay_say_which_files_were_shown_and_old_lines_read_the_same() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_comments");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.hold_loads = true;
    // Without an overlay: as before.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    let b = dir.join("b.tak");
    lay_over(&ctx, &mut app, &b);
    overlay_arrive(&ctx, &mut app, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    // Undo of that comment writes its delete line with what is shown now.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num2)]);
    undo_key(&ctx, &mut app);
    until_saved(&ctx, &mut app);
    let ev = file_events(&dir);
    let fa = takm_label(&dir.join("a.takm"));
    let fa = fa.as_str();
    let cols: Vec<(String, u64, &str, &str, &str, &str)> =
        ev.iter().map(|e| (e.kind.as_str().to_owned(), e.id, e.shown_a.as_str(), e.shown_b.as_str(), e.file_a.as_str(), e.file_b.as_str())).collect();
    assert_eq!(
        cols,
        vec![
            ("add".to_owned(), 1, "1", "", fa, ""),
            ("add".to_owned(), 2, "1", "1", fa, "b.tak|0"),
            ("add".to_owned(), 3, "0", "1", fa, "b.tak|0"),
            ("delete".to_owned(), 3, "0", "0", fa, "b.tak|0"),
        ]
    );
    // The file reads back the same (no column added), old line and new lines alike.
    assert_eq!(ids(&app), vec![1, 2]);
    let text = tak_core::takm::read_tail_text(&dir.join("a.takm")).unwrap();
    assert!(text.starts_with("time,kind,comment_id,markers,frame_start,frame_end,comment_type,comment_text,shown_a,shown_b,file_a,file_b\r\n"));
    let folded = tail_read(&dir.join("a.takm")).unwrap().unwrap();
    assert_eq!(folded.skipped, 0);
}

#[test]
fn same_names_get_their_folder_and_a_narrow_view_shortens_the_names_but_keeps_both_tags() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_names");
    let dir = _dir_guard.to_path_buf();
    let name = "000000_S01_perturb_20_001.tak";
    for sub in ["copy", "raw"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let (mut app, _) = overlay_app(&ctx, &dir.join("copy"), &[name]);
    lay_over(&ctx, &mut app, &dir.join("raw").join(name));
    overlay_arrive(&ctx, &mut app, 0);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, &format!("1 {name} · copy")).len(), 1);
    assert_eq!(text_rects(&out, &format!("2 {name} · raw")).len(), 1);
    let wide = app.views[0].scene_rect;
    let narrow = egui::Rect::from_min_size(wide.min, egui::vec2(420.0, wide.height()));
    let t = app.overlay_tags(&ctx, 0, narrow, None).unwrap();
    assert!(t.tags[1].right() <= narrow.right() && t.close[0].right() <= narrow.right(), "{:?} {narrow:?}", t.tags);
    assert!(t.labels[0].starts_with("1 00") && t.labels[0].contains('…') && t.labels[0].ends_with(".tak · copy"), "{}", t.labels[0]);
    assert!(t.labels[1].starts_with("2 00") && t.labels[1].ends_with(".tak · raw"), "{}", t.labels[1]);
}
