use super::*;

#[test]
fn v2c_13_click_keeps_displaced_point_when_target_shape_differs() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::unusual_label_target());
    let b = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, b);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    names_picture(&ctx, &mut app, "13");
    let edited = snapshot(&app);
    let free = edited.tracks().find(|track| track.label.is_none());
    assert_eq!(free.map(|t| t.samples.len()), Some(3), "{:?}", app.takm_note);
}

// A wrong click must not rename a whole track. QuickLabel starts off and is one window-wide
// choice. These tests read only what the pane shows and what a click does.

pub(super) fn press(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) {
    run_frame(ctx, app, &[(Modifiers::NONE, key)]);
}

/// The mode the Labeling pane of the active view shows.
pub(super) fn shown_mode(app: &mut TakViewerApp) -> LabelingMode {
    let slot = app.active;
    app.refresh_marker_ui(slot);
    app.marker_ui[slot].labeling.mode
}

/// A plain press on a named row of the Labeling pane, as drawn in the window.
fn list_click(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) {
    let pane = place_of(app, Pane::Labeling);
    let out = frame_with(ctx, app, vec![]);
    let row = text_rects(&out, name).into_iter().find(|r| pane.contains(r.center())).expect("a Labeling row");
    click_at(ctx, app, row.center());
    idle(ctx, app);
}

fn second_file(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::copy(dir.join("labels.takm"), &path).unwrap();
    path
}

fn open_and_wait(ctx: &egui::Context, app: &mut TakViewerApp, path: &Path) {
    app.open(ctx, path.to_path_buf());
    let slot = app.active;
    wait(ctx, app, |app| app.views[slot].path() == Some(path) && !app.views[slot].busy());
}

#[test]
fn quicklabel_mode_starts_off_and_a_list_click_then_a_3d_click_only_selects() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    assert_eq!(shown_mode(&mut app), LabelingMode::Select);
    app.views[0].armed_label = None;
    app.views[0].range = None;
    let before = snapshot(&app).revision();

    list_click(&ctx, &mut app, "A");
    assert_eq!(app.views[0].armed_label, Some(KEY_A), "the row click still arms its name");
    let b = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, b);
    assert!(!app.marker_job_running(0));
    assert_eq!(snapshot(&app).revision(), before);
    assert!(!snapshot(&app).is_loaded(), "no edit was prepared");
    assert!(!app.views[0].marker_dirty());
    assert_eq!(app.views[0].ordered_selection(), [1]);
    assert_eq!(app.views[0].armed_label, Some(KEY_A));

    // Asking for it with Q assigns the same name with the same click.
    idle(&ctx, &mut app);
    press(&ctx, &mut app, Key::Q);
    assert_eq!(shown_mode(&mut app), LabelingMode::QuickLabel);
    click_at(&ctx, &mut app, b);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    assert_ne!(snapshot(&app).revision(), before, "{:?}", app.takm_note);
}

#[test]
fn quicklabel_mode_carries_over_to_the_next_file_in_the_same_view() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    for (n, expected) in [LabelingMode::QuickLabel, LabelingMode::Select].into_iter().enumerate() {
        press(&ctx, &mut app, Key::Q);
        let next = second_file(&dir, &format!("next{n}.takm"));
        open_and_wait(&ctx, &mut app, &next);
        assert_eq!(shown_mode(&mut app), expected, "file {n}");
    }
}

#[test]
fn quicklabel_mode_is_shared_by_views_and_tabs() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.activate(0);
    assert_eq!(shown_mode(&mut app), LabelingMode::Select);
    press(&ctx, &mut app, Key::Q);
    app.activate(1);
    assert_eq!(shown_mode(&mut app), LabelingMode::QuickLabel, "the other view");

    let first = app.layout_tabs.active_id().unwrap();
    app.new_layout_tab();
    app.open(&ctx, PathBuf::from("a.tak"));
    assert_eq!(shown_mode(&mut app), LabelingMode::QuickLabel, "a new tab");
    press(&ctx, &mut app, Key::Q);
    app.switch_layout_tab(first);
    for slot in [0, 1] {
        app.activate(slot);
        assert_eq!(shown_mode(&mut app), LabelingMode::Select, "back in the first tab, view {slot}");
    }
}

#[test]
fn quicklabel_mode_toggle_is_one_action_for_every_view_and_stays_after_ctrl_z() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.activate(0);
    let count = app.history.actions.len();
    press(&ctx, &mut app, Key::D);
    assert_eq!(app.history.actions[count..], ["LabelingMode"]);
    undo_key(&ctx, &mut app);
    assert_eq!(shown_mode(&mut app), LabelingMode::QuickLabel, "it stays");

    // Turned off from the other view: that reaches both.
    app.activate(1);
    app.quiet();
    press(&ctx, &mut app, Key::Q);
    for slot in [0, 1] {
        app.activate(slot);
        assert_eq!(shown_mode(&mut app), LabelingMode::Select, "view {slot}");
    }
}

#[test]
fn quicklabel_mode_is_not_saved_and_the_next_start_is_off() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    let saved = |app: &TakViewerApp| ron::to_string(&app.settings).unwrap();
    press(&ctx, &mut app, Key::Q);
    app.quiet();
    let on = saved(&app);
    press(&ctx, &mut app, Key::Q);
    app.quiet();
    assert_eq!(saved(&app), on, "the settings hold no trace of the mode");
    let (_dir, mut next) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    assert_eq!(shown_mode(&mut next), LabelingMode::Select);
}
