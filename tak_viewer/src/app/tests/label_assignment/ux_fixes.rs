
fn names_of(app: &TakViewerApp) -> Vec<String> {
    let view = &app.views[0];
    let data = view.data.as_ref().unwrap();
    let mut names: Vec<_> = view.selected.iter().map(|&i| data.markers[i].name.clone()).collect();
    names.sort();
    names
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut names: Vec<_> = names.iter().map(|n| n.to_string()).collect();
    names.sort();
    names
}

/// Both legs, listed side by side in the file, in two columns or one.
fn legs_app(ctx: &egui::Context, wide: bool) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture_as_opened(ctx, tak_core::sample_tak::sample_tak_for_legs());
    app.settings.graph_float = false;
    let at = app.dock.find_tab(&Pane::Labeling).unwrap();
    app.dock.remove_tab(at);
    if wide {
        app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
        app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Labeling]);
    } else {
        app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
        app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.86, vec![Pane::Labeling]);
    }
    app.views[0].armed_label = None;
    for _ in 0..4 { frame_with(ctx, &mut app, vec![]); }
    app.refresh_marker_ui(0);
    app.quiet();
    (dir, app)
}

fn list_row(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) -> egui::Pos2 {
    let out = frame_with(ctx, app, vec![]);
    let pane = place_of(app, Pane::Labeling);
    // The last hit: the search box, when it holds this text, is above the list.
    text_rects(&out, name).into_iter().filter(|r| pane.contains(r.center()))
        .max_by(|a, b| a.top().total_cmp(&b.top())).unwrap_or_else(|| panic!("{name} is not drawn")).center()
}

fn row_range(ctx: &egui::Context, app: &mut TakViewerApp, from: &str, to: &str) -> Vec<String> {
    let at = list_row(ctx, app, from);
    click_at(ctx, app, at);
    idle(ctx, app);
    let at = list_row(ctx, app, to);
    click_with(ctx, app, at, Modifiers::SHIFT);
    idle(ctx, app);
    names_of(app)
}

#[test]
fn shift_range_stays_in_the_displayed_column() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = legs_app(&ctx, true);
    assert!(list_row(&ctx, &mut app, "LKNE").x < list_row(&ctx, &mut app, "RKNE").x, "two columns");
    assert_eq!(row_range(&ctx, &mut app, "RKNE", "RANK"), sorted(&["RKNE", "RTIB", "RANK"]));
    assert_eq!(row_range(&ctx, &mut app, "RANK", "RTIB"), sorted(&["RTIB", "RANK"]), "upwards");
    assert_eq!(row_range(&ctx, &mut app, "LTIB", "RKNE"), sorted(&["LTIB", "LANK", "RKNE"]), "left column down, then right");

    // Only these three are deleted.
    let samples = |app: &TakViewerApp| app.views[0].data.as_ref().unwrap().markers.iter()
        .map(|m| (m.name.clone(), m.n_samples)).collect::<Vec<_>>();
    let before = samples(&app);
    row_range(&ctx, &mut app, "RKNE", "RANK");
    press(&ctx, &mut app, Key::Delete);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    let changed: Vec<_> = before.iter().zip(samples(&app)).filter(|(a, b)| a.1 != b.1).map(|(a, _)| a.0.as_str()).collect();
    let mut changed: Vec<_> = changed.into_iter().map(String::from).collect();
    changed.sort();
    assert_eq!(changed, sorted(&["RKNE", "RTIB", "RANK"]));
}

#[test]
fn shift_range_in_one_column_follows_that_column() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = legs_app(&ctx, false);
    let shown: Vec<_> = ["LKNE", "LTIB", "LANK", "RKNE", "RTIB", "RANK"].into_iter()
        .map(|n| (list_row(&ctx, &mut app, n), n)).collect();
    assert!(shown.windows(2).all(|w| (w[0].0.x - w[1].0.x).abs() < 40.), "one column: {shown:?}");
    let mut order = shown;
    order.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let names: Vec<_> = order.iter().map(|r| r.1).collect();
    assert_eq!(row_range(&ctx, &mut app, names[1], names[3]), sorted(&names[1..=3]));
}

#[test]
fn shift_range_follows_percent_sort_and_saved_order() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = legs_app(&ctx, true);
    app.marker_ui[0].labeling.coverage_sort = [Some(false), Some(true)];
    let column = |ctx: &egui::Context, app: &mut TakViewerApp, names: [&'static str; 3]| {
        let mut rows: Vec<_> = names.into_iter().map(|n| (list_row(ctx, app, n).y, n)).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|r| r.1).collect::<Vec<_>>()
    };
    let right = column(&ctx, &mut app, ["RKNE", "RTIB", "RANK"]);
    assert_ne!(right, ["RKNE", "RTIB", "RANK"], "the sort moved the rows");
    assert_eq!(row_range(&ctx, &mut app, right[0], right[1]), sorted(&right[..2]));
    assert_eq!(row_range(&ctx, &mut app, right[1], right[2]), sorted(&right[1..]));
}

#[test]
fn shift_range_with_a_search_stays_in_the_column_and_keeps_hidden_names_between() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = legs_app(&ctx, true);
    app.marker_ui[0].labeling.filter = "n".into();
    app.views[0].labels.filter = "n".into();
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(row_range(&ctx, &mut app, "RKNE", "RANK"), sorted(&["RKNE", "RTIB", "RANK"]));
}

#[test]
fn d_toggles_quicklabel_like_q_as_one_undo_step() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    // Off and on again nets to nothing in the history, so each press starts from a clean one.
    for (key, before) in [(Key::D, LabelingMode::Select), (Key::D, LabelingMode::QuickLabel), (Key::Q, LabelingMode::Select), (Key::D, LabelingMode::QuickLabel)] {
        idle(&ctx, &mut app);
        app.quiet();
        app.history.undo.clear();
        assert_eq!(shown_mode(&mut app), before);
        press(&ctx, &mut app, key);
        assert_eq!((shown_mode(&mut app), steps(&app, 0).0), (before.toggled(), 1), "{key:?} from {before:?}");
        undo_key(&ctx, &mut app);
        assert_eq!(shown_mode(&mut app), before);
        redo_key(&ctx, &mut app);
    }
}

#[test]
fn reorder_blocks_3d_labeling_and_says_why() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.start_labeling_reorder();
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let before = snapshot(&app).revision();
    let b = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, b);
    idle(&ctx, &mut app);
    assert_eq!(snapshot(&app).revision(), before, "a 3D click only selects");
    assert_eq!(app.views[0].ordered_selection(), [1]);
    assert!(app.labeling_reorder);

    // The dim button gives the reason.
    let pane = place_of(&app, Pane::Labeling);
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = text_rects(&out, "QuickLabel  Q").into_iter().find(|r| pane.contains(r.center())).unwrap().center();
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    for _ in 0..60 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, crate::ui::labeling::QUICK_REORDER).is_empty(), "the reason on hover");

    // Finishing gives labeling back.
    app.labeling_reorder = false;
    idle(&ctx, &mut app);
    click_at(&ctx, &mut app, b);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0));
    assert_ne!(snapshot(&app).revision(), before);
}

#[test]
fn reorder_disables_label_marker_in_the_3d_menu_with_a_reason() {
    for index in [6, 0] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        app.start_labeling_reorder();
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let before = snapshot(&app).revision();
        app.views[0].select(index, false);
        app.views[0].focus_selected();
        idle(&ctx, &mut app);
        let at = marker_on_screen(&app, index);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] { frame_with(&ctx, &mut app, events); }
        let out = frame_with(&ctx, &mut app, vec![]);
        assert!(!text_rects(&out, crate::ui::labeling::LABEL_REORDER).is_empty(), "the reason");
        let row = text_rects(&out, "Label Marker").first().expect("the 3D menu").center();
        click_at(&ctx, &mut app, row);
        assert_eq!(snapshot(&app).revision(), before);
    }
}

fn esc(ctx: &egui::Context, app: &mut TakViewerApp) {
    press(ctx, app, Key::Escape);
    frame_with(ctx, app, vec![]);
}

/// A range, a pick and a Comment pick that one Esc must not touch.
fn esc_app(ctx: &egui::Context) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = panel_app(ctx, false, Pane::Labeling);
    app.views[0].set_range(3, 7);
    app.views[0].select(0, false);
    // The scene has the keys, as after a click there.
    let at = app.views[0].scene_rect.left_top() + egui::vec2(12., app.views[0].scene_rect.height() * 0.5);
    let keep = (app.views[0].selected.clone(), app.views[0].primary);
    click_at(ctx, &mut app, at);
    app.views[0].selected = keep.0;
    app.views[0].selection_order = vec![0];
    app.views[0].primary = keep.1;
    app.views[0].set_range(3, 7);
    idle(ctx, &mut app);
    app.quiet();
    (dir, app)
}

fn kept(app: &TakViewerApp) -> (Option<(i64, i64)>, Vec<usize>) {
    (app.views[0].range, app.views[0].ordered_selection())
}

type Open = fn(&egui::Context, &mut TakViewerApp);
type IsOpen = fn(&egui::Context, &TakViewerApp) -> bool;

const ESC_WINDOWS: [(&str, Open, IsOpen); 8] = [
    ("Help", |_, a| a.show_help = true, |_, a| a.show_help),
    ("Settings", |_, a| a.show_settings = true, |_, a| a.show_settings),
    ("Hotkey", |_, a| a.hotkey_window.open(), |_, a| a.hotkey_window.open),
    ("Notice", |_, a| a.notice = Some("text".into()), |_, a| a.notice.is_some()),
    ("error", |_, a| a.error = Some("text".into()), |_, a| a.error.is_some()),
    ("Open by Path", |_, a| a.open_path_dialog(), |_, a| a.path_input.is_some()),
    ("Read Warnings", |_, a| a.show_warnings = true, |_, a| a.show_warnings),
    ("Captures Saved", |_, a| a.capture_done = Some((None, vec!["one".into()])), |_, a| a.capture_done.is_some()),
];

#[test]
fn esc_closes_only_the_open_window_then_works_as_before() {
    for (name, open, is_open) in ESC_WINDOWS {
        let ctx = egui::Context::default();
        let (_dir, mut app) = esc_app(&ctx);
        let before = kept(&app);
        open(&ctx, &mut app);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        assert!(is_open(&ctx, &app), "{name}");
        esc(&ctx, &mut app);
        assert!(!is_open(&ctx, &app), "{name} closes");
        assert_eq!(kept(&app), before, "{name}: range and picks stay");
        esc(&ctx, &mut app);
        assert_eq!(kept(&app), (None, before.1.clone()), "{name}: then the range");
        esc(&ctx, &mut app);
        assert_eq!(kept(&app), (None, vec![]), "{name}: then the picks");
    }
}

#[test]
fn esc_closes_stacked_windows_one_at_a_time_and_a_held_key_closes_one() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = esc_app(&ctx);
    let before = kept(&app);
    app.show_help = true;
    frame_with(&ctx, &mut app, vec![]);
    app.show_settings = true;
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    app.notice = Some("text".into());
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let open = |a: &TakViewerApp| (a.notice.is_some(), a.show_settings, a.show_help);
    esc(&ctx, &mut app);
    assert_eq!(open(&app), (false, true, true));
    // Held down: the repeats belong to the same press.
    let key = |pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![key(true)]); }
    assert_eq!(open(&app), (false, false, true));
    frame_with(&ctx, &mut app, vec![key(false)]);
    esc(&ctx, &mut app);
    assert_eq!((open(&app), kept(&app)), ((false, false, false), before));
}

#[test]
fn esc_closes_a_menu_or_list_and_keeps_range_and_picks() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = esc_app(&ctx);
    let before = kept(&app);
    // A menu of the top bar.
    let out = frame_with(&ctx, &mut app, vec![]);
    let view = text_rects(&out, "View")[0].center();
    click_at(&ctx, &mut app, view);
    let shown = |ctx: &egui::Context, app: &mut TakViewerApp, text: &str| !text_rects(&frame_with(ctx, app, vec![]), text).is_empty();
    assert!(shown(&ctx, &mut app, "Reset Layout"));
    esc(&ctx, &mut app);
    assert!(!shown(&ctx, &mut app, "Reset Layout"));
    assert_eq!(kept(&app), before, "menu");
    idle(&ctx, &mut app);
    // A drop-down of a panel, over an open window.
    app.show_help = true;
    frame_with(&ctx, &mut app, vec![]);
    let place = place_of(&app, Pane::Labeling);
    let out = frame_with(&ctx, &mut app, vec![]);
    let all = text_rects(&out, "All").into_iter().find(|r| place.contains(r.center())).unwrap().center();
    app.show_help = false;
    frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, all);
    assert!(ctx.memory(|m| m.any_popup_open()));
    esc(&ctx, &mut app);
    assert!(!ctx.memory(|m| m.any_popup_open()));
    assert_eq!(kept(&app), before, "list");
    // The 3D marker menu.
    let at = marker_on_screen(&app, 0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] { frame_with(&ctx, &mut app, events); }
    assert!(app.scene_marker_menu.is_open());
    esc(&ctx, &mut app);
    assert!(!app.scene_marker_menu.is_open());
    assert_eq!(kept(&app), before, "3D menu");
    esc(&ctx, &mut app);
    assert_eq!(kept(&app).0, None, "nothing open: the range as before");
}

#[test]
fn esc_leaves_a_number_or_search_field_and_changes_nothing_else() {
    for (pane, shown) in [(Pane::EditTools, "1000"), (Pane::Labeling, "B")] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = panel_app(&ctx, false, pane);
        app.views[0].set_range(3, 7);
        app.views[0].select(0, false);
        // The search box is the topmost text of the pane with this content.
        if pane == Pane::Labeling { app.views[0].labels.filter = shown.into(); }
        idle(&ctx, &mut app);
        let before = kept(&app);
        panel_click(&ctx, &mut app, pane, shown);
        assert!(key_focus::text_input_focused(&ctx), "{pane:?}");
        esc(&ctx, &mut app);
        assert!(!key_focus::text_input_focused(&ctx), "{pane:?}");
        assert_eq!(kept(&app), before, "{pane:?}");
    }
}

#[test]
fn esc_is_cancel_in_the_unsaved_box() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = esc_app(&ctx);
    press(&ctx, &mut app, Key::C);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
    let before = kept(&app);
    app.request_exit(&ctx);
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    assert!(app.dirty_prompt.is_some());
    esc(&ctx, &mut app);
    assert!(app.dirty_prompt.is_none() && !app.exit_approved);
    assert!(app.views[0].marker_dirty(), "the edit stays");
    assert_eq!(kept(&app), before);
}

fn type_text(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) {
    frame_with(ctx, app, vec![egui::Event::Text(text.into())]);
    frame_with(ctx, app, vec![]);
}

fn notes_app(ctx: &egui::Context, name: &str) -> (TempDir, PathBuf, TakViewerApp) {
    let guard = comment_dir(name);
    let dir = guard.to_path_buf();
    comments_on_disk(&dir, &[(1, &["M"], 2, 5), (2, &["N"], 7, 8)]);
    let app = comments_tab_app(ctx, &dir, false);
    (guard, dir, app)
}

/// Type in the Comment cell of row 1 with the mouse and the keyboard.
fn type_note(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) {
    let cell = note_cell(ctx, app, 1);
    double_click(ctx, app, cell);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Text));
    frame_with(ctx, app, vec![]);
    type_text(ctx, app, text);
}

fn note_cell(ctx: &egui::Context, app: &mut TakViewerApp, id: u64) -> egui::Pos2 {
    cells_of(ctx, app, id)[2]
}

fn note_of(app: &TakViewerApp, id: u64) -> String {
    comment(app, id).text.clone()
}

fn on_disk(dir: &Path, id: u64) -> String {
    tak_core::takm::read_comments(&dir.join("a.takm")).unwrap().comments().get(id).unwrap().text.clone()
}

#[test]
fn a_typed_note_is_stored_by_a_click_on_another_row_or_panel() {
    for place in ["row", "3D", "tab", "menu"] {
        let ctx = egui::Context::default();
        let (_guard, dir, mut app) = notes_app(&ctx, "leave_click");
        let lines = line_count(&dir);
        let count = steps(&app, 0).0;
        type_note(&ctx, &mut app, "check this");
        let at = match place {
            "row" => cells_of(&ctx, &mut app, 2)[1],
            "3D" => empty_3d(&app),
            "tab" => place_of(&app, Pane::Labeling).left_top() + egui::vec2(30., 10.),
            _ => egui::pos2(20., 10.),
        };
        click_at(&ctx, &mut app, at);
        assert!(app.comment_edit.is_none(), "{place}");
        assert_eq!(note_of(&app, 1), "check this", "{place}");
        until_saved(&ctx, &mut app);
        assert_eq!((on_disk(&dir, 1), line_count(&dir)), ("check this".into(), lines + 1), "{place}: one line");
        if place == "row" { assert_eq!(picked(&app), Some(2), "the click still selects its row"); }
        assert!(steps(&app, 0).0 > count);
        for _ in 0..4 { idle(&ctx, &mut app); undo_key(&ctx, &mut app); }
        assert_eq!(note_of(&app, 1), "", "{place}: undo");
    }
}

#[test]
fn an_unchanged_note_writes_nothing_and_esc_drops_the_text() {
    let ctx = egui::Context::default();
    let (_guard, dir, mut app) = notes_app(&ctx, "leave_same");
    let lines = line_count(&dir);
    type_note(&ctx, &mut app, "");
    let row2 = cells_of(&ctx, &mut app, 2)[1];
    tap(&ctx, &mut app, row2);
    assert!(app.comment_edit.is_none());
    type_note(&ctx, &mut app, "dropped");
    press(&ctx, &mut app, Key::Escape);
    assert!(app.comment_edit.is_none());
    until_saved(&ctx, &mut app);
    assert_eq!((note_of(&app, 1), line_count(&dir)), (String::new(), lines));
    type_note(&ctx, &mut app, "entered");
    press(&ctx, &mut app, Key::Enter);
    until_saved(&ctx, &mut app);
    assert_eq!((on_disk(&dir, 1), line_count(&dir)), ("entered".into(), lines + 1));
}

#[test]
fn typed_frames_are_stored_when_left() {
    let ctx = egui::Context::default();
    let (_guard, dir, mut app) = notes_app(&ctx, "leave_frames");
    let cell = cells_of(&ctx, &mut app, 1)[1];
    double_click(&ctx, &mut app, cell);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Frames));
    type_over(&ctx, &mut app, "1");
    let at = empty_3d(&app);
    click_at(&ctx, &mut app, at);
    until_saved(&ctx, &mut app);
    let saved = tak_core::takm::read_comments(&dir.join("a.takm")).unwrap().comments();
    assert_eq!((saved.get(1).unwrap().start, saved.get(1).unwrap().end), (1, 5));
}

#[test]
fn a_typed_note_is_stored_before_another_file_opens_and_before_the_window_closes() {
    for close in [false, true] {
        let ctx = egui::Context::default();
        let (_guard, dir, mut app) = notes_app(&ctx, "leave_close");
        type_note(&ctx, &mut app, "kept");
        if close { app.request_exit(&ctx); } else { app.open_in(&ctx, 0, dir.join("other.tak")); }
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while on_disk(&dir, 1) != "kept" || app.dirty_prompt.is_some() {
            let out = frame_with(&ctx, &mut app, vec![]);
            assert!(text_rects(&out, "Unsaved changes").is_empty() || app.dirty_prompt.as_ref().unwrap().started.elapsed().as_millis() > 290, "no question for a write that is on its way");
            watchdog.pause(|| "the note was not stored".into());
        }
        if close { assert!(app.exit_approved); } else { assert_eq!(app.views[0].target(), Some(dir.join("other.tak").as_path())); }
    }
}

#[test]
fn a_note_that_cannot_be_written_stays_and_says_so() {
    let ctx = egui::Context::default();
    let (_guard, dir, mut app) = notes_app(&ctx, "leave_fail");
    let path = dir.join("a.takm");
    let original = std::fs::read(&path).unwrap();
    type_note(&ctx, &mut app, "keep me");
    std::fs::remove_file(&path).unwrap();
    let at = empty_3d(&app);
    click_at(&ctx, &mut app, at);
    until_saved(&ctx, &mut app);
    assert_eq!(note_of(&app, 1), "keep me", "still in the list");
    assert!(app.notice.as_deref().is_some_and(|n| n.contains("저장하지 못했어요")), "{:?}", app.notice);
    // It is written when the file is back and the box is answered with Save.
    std::fs::write(&path, original).unwrap();
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.is_some());
    app.retry_comments_and_transition(&ctx, 0);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while !app.exit_approved { frame_with(&ctx, &mut app, vec![]); watchdog.pause(|| "no retry".into()); }
    assert_eq!(on_disk(&dir, 1), "keep me");
}

#[test]
fn a_note_changed_elsewhere_meanwhile_keeps_the_typed_text_in_its_cell() {
    let ctx = egui::Context::default();
    let (_guard, dir, mut app) = notes_app(&ctx, "leave_conflict");
    type_note(&ctx, &mut app, "mine");
    let mut other = comment(&app, 1).clone();
    other.text = "theirs".into();
    app.views[0].comments.list.reload_one(1, Some(other));
    let row2 = cells_of(&ctx, &mut app, 2)[1];
    tap(&ctx, &mut app, row2);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.text.as_str()), Some("mine"));
    assert_eq!(note_of(&app, 1), "theirs");
    assert!(app.notice.as_deref().is_some_and(|n| n.contains("changed in another window")));
    app.notice = None;
    frame_with(&ctx, &mut app, vec![]);
    press(&ctx, &mut app, Key::Enter);
    assert!(app.comment_edit.is_none());
    assert_eq!(note_of(&app, 1), "mine");
    drop(dir);
}

/// One edited file; `disk` then does something to it outside the viewer.
fn edited_file(ctx: &egui::Context, tak: bool) -> (TempDir, PathBuf, TakViewerApp) {
    let bytes = tak_core::sample_tak::sample_tak_for_label_assignments();
    let dir = TempDir::new("ux_source_changed");
    let path = dir.join(if tak { "one.tak" } else { "one.takm" });
    if tak { std::fs::write(&path, bytes).unwrap(); }
    else {
        let from = dir.join("from.tak");
        std::fs::write(&from, bytes).unwrap();
        std::fs::rename(tak_core::takm::convert(&from, None).unwrap().out, &path).unwrap();
        std::fs::remove_file(&from).unwrap();
    }
    let mut app = TakViewerApp::build(ctx, None, vec![path.clone()], None, None);
    wait(ctx, &mut app, |app| app.views[0].path() == Some(path.as_path()) && !app.views[0].busy());
    if !tak { wait_comment_ids(ctx, &mut app, 0); }
    app.views[0].select(0, false);
    app.views[0].set_range(3, 7);
    app.views[0].pb.set_frame(5, 0.0);
    frame_with(ctx, &mut app, vec![]);
    press(ctx, &mut app, Key::C);
    wait(ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
    // What only the source holds is kept right after the first edit.
    let id = app.views[0].document_id().unwrap();
    let rescue = app.marker_sessions[&id].rescue.clone().unwrap();
    wait(ctx, &mut app, |_| rescue.missing().is_none());
    (dir, path, app)
}

fn save_as(ctx: &egui::Context, app: &mut TakViewerApp, to: PathBuf) {
    app.save_markers_to(ctx, 0, Some(move |_: &TakViewerApp, _: usize| Some(to)), false);
    wait(ctx, app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
}

fn first_marker_samples(path: &Path) -> usize {
    tak_core::view_data::ViewData::build(tak_core::tak::read_take(path).unwrap()).markers.iter().find(|m| m.name == "A").unwrap().n_samples
}

#[test]
fn edits_can_be_saved_as_after_the_source_was_renamed_deleted_or_rewritten() {
    for tak in [false, true] {
        for event in ["renamed", "other folder", "deleted", "rewritten"] {
            let ctx = egui::Context::default();
            let (dir, path, mut app) = edited_file(&ctx, tak);
            let at = format!("tak {tak}, {event}");
            let edited = snapshot(&app);
            let ext = path.extension().unwrap().to_owned();
            match event {
                "renamed" => std::fs::rename(&path, path.with_file_name("two").with_extension(&ext)).unwrap(),
                "other folder" => {
                    std::fs::create_dir(dir.join("sub")).unwrap();
                    std::fs::rename(&path, dir.join("sub").join(path.file_name().unwrap())).unwrap();
                }
                "deleted" => std::fs::remove_file(&path).unwrap(),
                _ => std::fs::write(&path, tak_core::sample_tak::sample_tak()).unwrap(),
            }
            let on_disk = std::fs::read(&path).ok();
            // Ctrl+S says what works, and touches nothing.
            press_with(&ctx, &mut app, Key::S);
            wait(&ctx, &mut app, |a| !a.marker_saving(0));
            assert!(app.notice.as_deref().is_some_and(|n| n.contains("Save As")), "{at}: {:?}", app.notice);
            assert!(app.views[0].marker_dirty(), "{at}");
            assert_eq!(std::fs::read(&path).ok(), on_disk, "{at}");
            app.notice = None;
            // Choosing the rewritten file itself is refused too.
            if event == "rewritten" && !tak {
                save_as(&ctx, &mut app, path.clone());
                assert!(app.views[0].marker_dirty(), "{at}");
                assert_eq!(std::fs::read(&path).ok(), on_disk, "{at}");
                app.notice = None;
            }
            let out = dir.join("mine.takm");
            save_as(&ctx, &mut app, out.clone());
            assert!(!app.views[0].marker_dirty(), "{at}: {:?} {:?}", app.notice, app.takm_note);
            assert_eq!(app.views[0].path().map(|p| p.file_name().unwrap().to_owned()), Some("mine.takm".into()), "{at}");
            assert_eq!(std::fs::read(&path).ok(), on_disk, "{at}: the changed file stays");
            tak_core::takm::verify_fixed(&out).unwrap();
            let expected = edited.tracks().find(|t| t.name == "A").unwrap().samples.len();
            assert_eq!(first_marker_samples(&out), expected, "{at}");
            // The saved file is an ordinary one: the next edit saves with Ctrl+S.
            undo_key(&ctx, &mut app);
            wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
            press_with(&ctx, &mut app, Key::S);
            wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
            assert!(!app.views[0].marker_dirty(), "{at}: {:?}", app.notice);
            assert_ne!(first_marker_samples(&out), expected, "{at}");
        }
    }
}

fn press_with(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) {
    run_frame(ctx, app, &[(ctrl(), key)]);
}

#[test]
fn save_as_after_only_progress_or_comments_changed_keeps_the_newer_ones() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = edited_file(&ctx, false);
    let mut other = TakViewerApp::build(&ctx, None, vec![path.clone()], None, None);
    wait(&ctx, &mut other, |app| app.views[0].path() == Some(path.as_path()) && !app.views[0].busy());
    wait_comment_ids(&ctx, &mut other, 0);
    other.add_comment(&ctx, 0, vec!["B".into()], 2, 3);
    until_saved(&ctx, &mut other);
    let now = std::fs::File::open(&path).unwrap();
    let progress = |file: &std::fs::File| tak_core::tak::progress::read(file, file.metadata().unwrap().len(), || true).unwrap().0;
    let before = progress(&now);
    drop(now);
    tak_core::edit::save::save_progress(&path, before, Some(4), None, None).unwrap();
    let on_disk = std::fs::read(&path).unwrap();
    let out = dir.join("mine.takm");
    save_as(&ctx, &mut app, out.clone());
    assert!(!app.views[0].marker_dirty(), "{:?}", app.notice);
    assert_eq!(progress(&std::fs::File::open(&out).unwrap()), Some(4));
    assert_eq!(app.views[0].take_progress().map(|s| s.0), Some(Some(4)), "shown too");
    assert_eq!(tak_core::takm::read_comments(&out).unwrap().comments().len(), 1);
    assert_eq!(app.views[0].comments.list.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), on_disk);
}

#[test]
fn save_as_takes_along_a_comment_that_could_not_be_written() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = edited_file(&ctx, false);
    std::fs::remove_file(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["A".into()], 3, 4);
    until_saved(&ctx, &mut app);
    assert!(app.views[0].comments.failed.is_some());
    let out = dir.join("mine.takm");
    save_as(&ctx, &mut app, out.clone());
    assert!(!app.views[0].marker_dirty(), "{:?}", app.notice);
    assert_eq!(tak_core::takm::read_comments(&out).unwrap().comments().list()[0].markers, ["A"]);
    assert!(app.comment_failed.is_empty() && app.views[0].comments.failed.is_none());
    // New Comments go to the new file.
    wait_comment_ids(&ctx, &mut app, 0);
    app.add_comment(&ctx, 0, vec!["B".into()], 5, 5);
    until_saved(&ctx, &mut app);
    assert_eq!(tak_core::takm::read_comments(&out).unwrap().comments().len(), 2);
}

#[test]
fn a_source_changed_before_its_measurements_were_kept_says_what_is_missing() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("ux_source_missing");
    let path = dir.join("one.tak");
    std::fs::write(&path, tak_core::sample_tak::sample_tak_with_devices()).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![path.clone()], None, None);
    wait(&ctx, &mut app, |app| app.views[0].path() == Some(path.as_path()) && !app.views[0].busy());
    app.views[0].select(0, false);
    app.views[0].set_range(3, 4);
    // The change comes in before the background read.
    app.keep_source_paused = true;
    press(&ctx, &mut app, Key::Delete);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
    std::fs::remove_file(&path).unwrap();
    let out = dir.join("mine.takm");
    save_as(&ctx, &mut app, out.clone());
    assert!(!out.exists() && app.views[0].marker_dirty());
    assert!(app.notice.as_deref().is_some_and(|n| n.contains("EMG·힘판")), "{:?}", app.notice);
}

#[test]
fn shift_range_in_the_unlabeled_list_follows_its_two_columns() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = legs_app(&ctx, true);
    app.views[0].range = None;
    for name in ["LKNE", "RKNE", "LTIB", "RTIB"] {
        let at = list_row(&ctx, &mut app, name);
        click_at(&ctx, &mut app, at);
        idle(&ctx, &mut app);
        run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::D)]);
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        idle(&ctx, &mut app);
    }
    app.refresh_marker_ui(0);
    let names: Vec<String> = app.marker_ui[0].labeling.unlabeled.iter().map(|r| r.name.clone()).collect();
    assert_eq!(names.len(), 5, "{names:?}");
    let mut rows: Vec<_> = names.iter().map(|n| (list_row(&ctx, &mut app, n), n.clone())).collect();
    rows.sort_by_key(|(at, _)| ((at.x / 100.) as i32, at.y as i32));
    assert!(rows[4].0.x > rows[0].0.x + 100., "two columns");
    let shown: Vec<_> = rows.into_iter().map(|r| r.1).collect();
    let part = |r: std::ops::RangeInclusive<usize>| sorted(&shown[r].iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(row_range(&ctx, &mut app, &shown[0], &shown[2]), part(0..=2), "down the left column");
    assert_eq!(row_range(&ctx, &mut app, &shown[1], &shown[3]), part(1..=3), "then down the right");
}
