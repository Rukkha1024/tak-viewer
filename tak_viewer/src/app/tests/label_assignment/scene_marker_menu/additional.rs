use super::*;
use tak_core::edit::LabelKey;
use tak_core::tak::LabelGroup;

#[test]
fn additional_disabled_without_a_unique_track_or_while_busy() {
    let ctx = egui::Context::default();
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            for (multiple, busy, enabled) in [
                (false, None, true),
                (true, None, false),
                (false, Some("busy"), false),
            ] {
                let add = crate::ui::labeling::additional_button(ui, multiple, false, busy);
                assert_eq!(add.enabled(), enabled);
            }
        });
    });
}

fn ready(ctx: &egui::Context) -> (TempDir, TakViewerApp) {
    ctx.style_mut(|s| s.animation_time = 0.0);
    let (dir, mut app) = fixture_from(ctx, tak_core::sample_tak::sample_tak_for_definitions());
    app.settings.scene.unlabeled = true;
    app.settings.graph_float = false;
    app.show_pane(Pane::Labeling);
    app.unlabel_selected(ctx, 0);
    wait(ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    let view = &mut app.views[0];
    view.range = None;
    let data = view.data.as_ref().unwrap();
    let i = data.markers.iter().position(|m| m.name == "FKA-A").unwrap();
    view.cam.pivot = data.markers[i].position(5).unwrap();
    view.select(i, false);
    for _ in 0..3 { frame_with(ctx, &mut app, vec![]); }
    app.quiet();
    (dir, app)
}

fn open_menu(ctx: &egui::Context, app: &mut TakViewerApp, list: bool) -> egui::FullOutput {
    if list {
        app.views[0].pb.set_frame(6, 0.0);
        let pane = place_of(app, Pane::Labeling);
        let frame = frame_with(ctx, app, vec![]);
        let at = text_rects(&frame, "FKA-A").iter().map(|r| r.center())
            .find(|&p| pane.contains(p)).expect("free row");
        frame_with(ctx, app, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame_with(ctx, app, vec![Event::PointerButton {
                pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        frame_with(ctx, app, vec![])
    } else {
        let point = marker_on_screen(app, app.views[0].primary.unwrap());
        open(ctx, app, point)
    }
}

fn start(ctx: &egui::Context, app: &mut TakViewerApp, list: bool) {
    let output = open_menu(ctx, app, list);
    let add = menu_item(&output, "Add Additional…");
    if list {
        assert!(add.top() < menu_item(&output, "Remove Marker").top());
    } else {
        assert!(add.top() > menu_item(&output, "Label Marker").top());
        assert!(add.top() < menu_item(&output, "Unlabel Marker(s)").top());
    }
    click_at(ctx, app, add.center());
    menu_item(&frame_with(ctx, app, vec![]), "Add Additional");
}

#[test]
fn additional_menus_disable_when_label_groups_unread() {
    for list in [false, true] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = ready(&ctx);
        ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.0;
            s.interaction.show_tooltips_only_when_still = false;
        });
        std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).take.label_groups_unread = true;
        app.refresh_marker_ui(0);
        assert!(app.marker_ui[0].labeling.sets_unread);
        let output = open_menu(&ctx, &mut app, list);
        let add = menu_item(&output, "Add Additional…");
        let reason = "추가 마커 세트를 읽지 못한 파일이라 넣을 수 없어요.";
        // The tooltip waits out the click that opened the menu.
        let mut hovered = hover(&ctx, &mut app, add.center());
        for _ in 0..10 {
            if !text_rects(&hovered, reason).is_empty() {
                break;
            }
            hovered = frame_with(&ctx, &mut app, vec![]);
        }
        assert!(!text_rects(&hovered, reason).is_empty(), "list={list}");
        let before = steps(&app, 0);
        click_at(&ctx, &mut app, add.center());
        let after = frame_with(&ctx, &mut app, vec![]);
        assert!(text_rects(&after, "Add Additional").is_empty(), "list={list}");
        assert_eq!(steps(&app, 0), before, "list={list}");
    }
}

#[test]
fn additional_both_menus_move_once_undo_redo_and_reopen() {
    for list in [false, true] {
        let ctx = egui::Context::default();
        let (dir, mut app) = ready(&ctx);
        let before = snapshot(&app);
        let source = before.tracks().find(|t| t.name == "FKA-A").unwrap();
        assert!(sample(source, 6).is_none());
        let n = steps(&app, 0).0;
        start(&ctx, &mut app, list);
        frame_with(&ctx, &mut app, vec![Event::Text("New".into())]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        assert_eq!(steps(&app, 0).0, n + 1, "{:?}", app.takm_note);
        let after = snapshot(&app);
        let row = after.tracks().find(|t| t.name == "New").unwrap();
        assert_eq!(row.samples, source.samples);
        assert_eq!(row.label, Some(key(3)));
        assert_eq!(app.views[0].edit_selection_state().primary, Some(row.uid));
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &before);
        assert!(snapshot(&app).label(&key(3)).is_none());
        redo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &after);
        let disk = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
        assert_same_tracks(&disk, &after);
    }
}

#[test]
fn additional_refusal_and_escape_keep_selection_and_content() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = ready(&ctx);
    let before = snapshot(&app);
    let selection = app.views[0].edit_selection_state();
    let n = steps(&app, 0);
    for name in ["A", "  ", "X\tY", ""] {
        start(&ctx, &mut app, false);
        frame_with(&ctx, &mut app, vec![Event::Paste(name.into())]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        let out = frame_with(&ctx, &mut app, vec![]);
        menu_item(&out, if name == "A" { "이미 있는 이름입니다." } else { "마커 이름을 확인해 주세요." });
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(!app.scene_marker_menu.is_open());
        assert_eq!(steps(&app, 0), n);
        assert_eq!(app.views[0].edit_selection_state(), selection);
        assert_same_tracks(&snapshot(&app), &before);
    }
}

#[test]
fn additional_new_set_keyboard_and_pointer_are_one_edit() {
    let ctx = egui::Context::default();
    let (dir, mut app) = ready(&ctx);
    let before = snapshot(&app);
    let n = steps(&app, 0).0;
    start(&ctx, &mut app, true);
    let key = |app: &mut TakViewerApp, k| run_frame(&ctx, app, &[(Modifiers::NONE, k)]);
    frame_with(&ctx, &mut app, vec![Event::Text("A".into())]);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::Tab)]);
    key(&mut app, Key::Space);
    key(&mut app, Key::ArrowDown);
    key(&mut app, Key::ArrowUp);
    menu_item(&frame_with(&ctx, &mut app, vec![]), "New set…");
    key(&mut app, Key::Escape);
    let frame = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&frame, "New set…").is_empty());
    let title = menu_item(&frame, "Add Additional");
    let choice = text_rects(&frame, "Set").into_iter().min_by_key(|r|
        (r.center().distance(title.center() + egui::vec2(0., 64.))) as i32).unwrap();
    click_at(&ctx, &mut app, choice.center());
    let new = menu_item(&frame_with(&ctx, &mut app, vec![]), "New set…");
    click_at(&ctx, &mut app, new.center());
    key(&mut app, Key::Enter);
    menu_item(&frame_with(&ctx, &mut app, vec![]), "세트 이름을 확인해 주세요.");
    frame_with(&ctx, &mut app, vec![Event::Paste("X\t".into())]);
    key(&mut app, Key::Enter);
    menu_item(&frame_with(&ctx, &mut app, vec![]), "세트 이름을 확인해 주세요.");
    assert_eq!(steps(&app, 0).0, n);
    key(&mut app, Key::Backspace);
    key(&mut app, Key::Enter);
    let ready = |a: &TakViewerApp| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none();
    wait(&ctx, &mut app, ready);
    assert_eq!(steps(&app, 0).0, n + 1, "{:?}", app.takm_note);
    let after = snapshot(&app);
    let sets = after.definition_groups().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[1].name, "X");
    assert_eq!(sets[1].labels, vec![("A".to_owned(), 0)]);
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, ready);
    assert_same_tracks(&snapshot(&app), &before);
    assert_eq!(snapshot(&app).definition_groups().unwrap().len(), 1);
    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, ready);
    let disk = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
    assert_same_tracks(&disk, &after);
    assert_eq!(disk.definition_groups().unwrap()[1].uid, sets[1].uid);
}

fn additional_scene(ctx: &egui::Context, names: &[&str]) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture_as_opened(ctx, tak_core::sample_tak::sample_additional_sets(names));
    ctx.style_mut(|s| {
        s.animation_time = 0.0;
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    app.settings.graph_float = false;
    app.settings.label_split = 0.53;
    app.settings.scene.unlabeled = true;
    app.hide_pane(Pane::EditTools);
    app.hide_pane(Pane::Comments);
    app.hide_pane(Pane::Labeling);
    let view = &mut app.views[0];
    view.range = None;
    view.armed_label = None;
    view.pb.set_frame(0, 0.);
    view.clear_selection();
    idle(ctx, &mut app);
    (dir, app)
}

fn start_additional(ctx: &egui::Context, app: &mut TakViewerApp) {
    let index = app.views[0].data.as_ref().unwrap().markers.iter()
        .position(|m| m.name == "Unlabeled 5009").unwrap();
    app.views[0].select(index, false);
    let point = marker_on_screen(app, index);
    let out = open(ctx, app, point);
    click_at(ctx, app, menu_item(&out, "Add Additional…").center());
    menu_item(&frame_with(ctx, app, vec![]), "Add Additional");
}

fn key_events(key: Key) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key {
        key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE,
    }).to_vec()
}

fn key_frame(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) -> egui::FullOutput {
    frame_with(ctx, app, key_events(key))
}

/// Draw a frame with the pointer away from the box, so no tooltip is open.
fn rest_pointer(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::FullOutput {
    frame_with(ctx, app, vec![Event::PointerMoved(Pos2::new(5., 5.))]);
    for _ in 0..3 { frame_with(ctx, app, vec![]); }
    frame_with(ctx, app, vec![])
}

/// Count `text` before and after hovering `at` long enough for a tooltip to appear.
fn hover_count(ctx: &egui::Context, app: &mut TakViewerApp, at: Pos2, text: &str) -> (usize, usize) {
    frame_with(ctx, app, vec![Event::PointerMoved(Pos2::new(5., 5.))]);
    for _ in 0..8 { frame_with(ctx, app, vec![]); }
    let before = text_rects(&frame_with(ctx, app, vec![]), text).len();
    let mut out = frame_with(ctx, app, vec![Event::PointerMoved(at)]);
    let mut after = text_rects(&out, text).len();
    for _ in 0..12 {
        if after > before { break; }
        out = frame_with(ctx, app, vec![]);
        after = text_rects(&out, text).len();
    }
    (before, after)
}

fn painted_prefix(out: &egui::FullOutput, prefix: &str) -> usize {
    fn walk(shape: &Shape, prefix: &str, count: &mut usize) {
        match shape {
            Shape::Text(text) if text.galley.text().starts_with(prefix) => *count += 1,
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, prefix, count)),
            _ => {}
        }
    }
    let mut count = 0;
    out.shapes.iter().for_each(|shape| walk(&shape.shape, prefix, &mut count));
    count
}

/// A point inside the widget that paints `rect`, even when its text is clipped.
fn inside_left(rect: Rect) -> Pos2 {
    Pos2::new(rect.left() + 8., rect.center().y)
}

#[test]
fn additional_duplicate_set_names_are_numbered_and_store_into_the_chosen_set() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = additional_scene(&ctx, &["Arms", "Arms"]);
    let second = app.views[0].data.as_ref().unwrap().take.label_groups[1].uid;
    start_additional(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![Event::Text("Zed".into())]);
    key_frame(&ctx, &mut app, Key::Tab);
    key_frame(&ctx, &mut app, Key::Space);
    let out = rest_pointer(&ctx, &mut app);
    menu_item(&out, "1 · Arms");
    menu_item(&out, "2 · Arms");
    menu_item(&out, "New set…");
    assert!(text_rects(&out, "Arms").is_empty(), "rows use the numbered texts");
    let row = menu_item(&out, "2 · Arms");
    click_at(&ctx, &mut app, inside_left(row));
    let out = rest_pointer(&ctx, &mut app);
    assert!(!text_rects(&out, "2 · Arms").is_empty());
    assert!(text_rects(&out, "1 · Arms").is_empty());
    assert!(text_rects(&out, "New set…").is_empty());
    key_frame(&ctx, &mut app, Key::Enter);
    let ready = |a: &TakViewerApp| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none();
    wait(&ctx, &mut app, ready);
    let after = snapshot(&app);
    let sets = after.definition_groups().unwrap();
    assert_eq!(sets[1].uid, second);
    assert_eq!(sets[1].labels, vec![
        ("LWRM".to_owned(), 0), ("RWRM".to_owned(), 1), ("Zed".to_owned(), 2),
    ]);
    assert_eq!(sets[0].labels.len(), 4);
    let track = after.tracks().find(|t| t.name == "Zed").unwrap();
    assert_eq!(track.label, Some(LabelKey { parent: second, slot: 2 }));
}

#[test]
fn additional_distinct_short_set_names_have_no_numbers_or_hover_text() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = additional_scene(&ctx, &["Legs", "Arms"]);
    start_additional(&ctx, &mut app);
    key_frame(&ctx, &mut app, Key::Tab);
    key_frame(&ctx, &mut app, Key::Space);
    let out = rest_pointer(&ctx, &mut app);
    let legs = menu_item(&out, "Legs");
    menu_item(&out, "Arms");
    menu_item(&out, "New set…");
    for numbered in ["1 · Legs", "2 · Legs", "1 · Arms", "2 · Arms"] {
        assert!(text_rects(&out, numbered).is_empty(), "{numbered}");
    }
    let (before, after) = hover_count(&ctx, &mut app, inside_left(legs), "Legs");
    assert_eq!(after, before, "a fitting row has no hover text");
    click_at(&ctx, &mut app, inside_left(legs));
    let out = rest_pointer(&ctx, &mut app);
    assert!(!text_rects(&out, "Legs").is_empty());
    assert!(text_rects(&out, "1 · Legs").is_empty());
    let field = menu_item(&out, "Legs");
    let (before, after) = hover_count(&ctx, &mut app, inside_left(field), "Legs");
    assert_eq!(after, before, "a fitting field has no hover text");
}

#[test]
fn additional_long_names_with_the_same_cut_text_are_numbered_and_hover_shows_the_whole_name() {
    let ctx = egui::Context::default();
    let a = format!("{}A", "M".repeat(59));
    let b = format!("{}B", "M".repeat(59));
    let (_dir, mut app) = additional_scene(&ctx, &[a.as_str(), b.as_str()]);
    start_additional(&ctx, &mut app);
    key_frame(&ctx, &mut app, Key::Tab);
    key_frame(&ctx, &mut app, Key::Space);
    let out = rest_pointer(&ctx, &mut app);
    let first = format!("1 · {a}");
    let second = format!("2 · {b}");
    let row = menu_item(&out, &first);
    menu_item(&out, &second);
    menu_item(&out, "New set…");
    let (before, after) = hover_count(&ctx, &mut app, inside_left(row), &first);
    assert_eq!(before, 1);
    assert!(after > before, "the row shows its whole text on hover");
    rest_pointer(&ctx, &mut app);
    click_at(&ctx, &mut app, inside_left(row));
    let out = rest_pointer(&ctx, &mut app);
    assert!(!text_rects(&out, &first).is_empty());
    let field = menu_item(&out, &first);
    let (before, after) = hover_count(&ctx, &mut app, inside_left(field), &first);
    assert_eq!(before, 1);
    assert!(after > before, "the closed field shows its whole text on hover");
}

#[test]
fn additional_set_named_new_set_is_numbered_but_the_last_row_is_not() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = additional_scene(&ctx, &["New set…"]);
    start_additional(&ctx, &mut app);
    let out = rest_pointer(&ctx, &mut app);
    assert!(!text_rects(&out, "1 · New set…").is_empty());
    key_frame(&ctx, &mut app, Key::Tab);
    key_frame(&ctx, &mut app, Key::Space);
    let out = rest_pointer(&ctx, &mut app);
    menu_item(&out, "1 · New set…");
    menu_item(&out, "New set…");
    assert!(text_rects(&out, "2 · New set…").is_empty());
}

#[test]
fn additional_long_set_list_draws_only_visible_rows_and_reaches_the_end() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = additional_scene(&ctx, &["Legs"]);
    let groups: Vec<LabelGroup> = (0..5000).map(|i| {
        let mut uid = [0u8; 16];
        uid[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        LabelGroup { uid, name: format!("Set {i}"), labels: Vec::new(), member_rgb: Vec::new() }
    }).collect();
    std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).take.label_groups = groups;
    start_additional(&ctx, &mut app);
    key_frame(&ctx, &mut app, Key::Tab);
    let out = key_frame(&ctx, &mut app, Key::Space);
    let painted = painted_prefix(&out, "Set ");
    assert!((1..=10).contains(&painted), "{painted} rows painted");
    let out = rest_pointer(&ctx, &mut app);
    assert!(!text_rects(&out, "Set 0").is_empty());
    for _ in 0..10 { run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowDown)]); }
    // Scroll targets take effect on a later pass; let the list settle before reading rows.
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Set 10").is_empty(), "the current row scrolls into view");
    assert!(text_rects(&out, "Set 0").is_empty(), "the first row scrolled away");
    for _ in 0..4990 { run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowDown)]); }
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Set 4999").is_empty());
    assert!(!text_rects(&out, "New set…").is_empty(), "the end of the list is visible");
}

#[test]
fn additional_long_set_names_work_out_the_error_once_until_input_changes() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = additional_scene(&ctx, &["Arms"]);
    let mut labels: Vec<(String, u32)> = (0..5000).map(|i| (format!("Name {i}"), i as u32)).collect();
    labels[0] = ("X".to_owned(), 0);
    std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).take.label_groups[0].labels = labels;
    start_additional(&ctx, &mut app);
    let before = app.additional_error_checks().unwrap();
    assert_eq!(before, 1);
    let out = frame_with(&ctx, &mut app, vec![Event::Text("X".into())]);
    let typed = app.additional_error_checks().unwrap();
    assert_eq!(typed, before + 1);
    assert!(!text_rects(&out, "이미 있는 이름입니다.").is_empty());
    for _ in 0..10 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(app.additional_error_checks().unwrap(), typed);
    let out = key_frame(&ctx, &mut app, Key::Enter);
    let attempted = app.additional_error_checks().unwrap();
    assert_eq!(attempted, typed + 1);
    assert!(!text_rects(&out, "이미 있는 이름입니다.").is_empty());
    assert!(!text_rects(&out, "Add Additional").is_empty(), "the box stays open");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.additional_error_checks().unwrap(), attempted);
    assert!(!text_rects(&out, "이미 있는 이름입니다.").is_empty());
    key_frame(&ctx, &mut app, Key::Tab);
    key_frame(&ctx, &mut app, Key::Space);
    key_frame(&ctx, &mut app, Key::ArrowDown);
    key_frame(&ctx, &mut app, Key::Enter);
    let selected = app.additional_error_checks().unwrap();
    assert_eq!(selected, attempted + 1);
    let out = frame_with(&ctx, &mut app, vec![Event::Text("Y".into())]);
    let named = app.additional_error_checks().unwrap();
    assert_eq!(named, selected + 1);
    assert!(text_rects(&out, "이미 있는 이름입니다.").is_empty());
}
