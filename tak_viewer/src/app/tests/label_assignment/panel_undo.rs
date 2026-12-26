use super::*;
use super::quicklabel_mode::press;

// Panel controls run while the dock is being drawn. Their undo must see the real panels,
// so these tests use pointer events through the whole window frame.

type Step = fn(&egui::Context, &mut TakViewerApp);

fn panel_text(ctx: &egui::Context, app: &mut TakViewerApp, pane: Pane, text: &str) -> egui::Pos2 {
    let out = frame_with(ctx, app, vec![]);
    let place = place_of(app, pane);
    text_rects(&out, text).into_iter().map(|r| r.center()).find(|&p| place.contains(p))
        .unwrap_or_else(|| panic!("{text} is not drawn in {pane:?}"))
}

/// The value of the asset list, on the line of `Selected`. The range row above has an `All` too.
pub(super) fn asset_list_at(ctx: &egui::Context, app: &mut TakViewerApp, shown: &str) -> egui::Pos2 {
    let line = panel_text(ctx, app, Pane::Labeling, "Selected").y;
    let out = frame_with(ctx, app, vec![]);
    let place = place_of(app, Pane::Labeling);
    text_rects(&out, shown).into_iter().map(|r| r.center())
        .find(|p| place.contains(*p) && (p.y - line).abs() < 4.)
        .unwrap_or_else(|| panic!("{shown} is not beside Selected"))
}

/// One click of its own (past the double-click time) on a text of a panel.
pub(super) fn panel_click(ctx: &egui::Context, app: &mut TakViewerApp, pane: Pane, text: &str) {
    let at = panel_text(ctx, app, pane, text);
    idle(ctx, app);
    click_at(ctx, app, at);
}

/// Open a list by its shown value, then choose a row of the popup.
fn panel_choose(ctx: &egui::Context, app: &mut TakViewerApp, pane: Pane, shown: &str, row: &str) {
    panel_click(ctx, app, pane, shown);
    choose_row(ctx, app, row);
}

fn choose_row(ctx: &egui::Context, app: &mut TakViewerApp, row: &str) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    let at = text_rects(&out, row).last().unwrap_or_else(|| panic!("no {row} in the list")).center();
    click_at(ctx, app, at);
    idle(ctx, app);
}

fn panel_type(ctx: &egui::Context, app: &mut TakViewerApp, shown: &str, text: &str) {
    panel_click(ctx, app, Pane::EditTools, shown);
    type_over(ctx, app, text);
    panel_click(ctx, app, Pane::EditTools, "Settings");
}

const PANEL_CONTROLS: [(&str, Pane, Step); 10] = [
    ("QuickLabel button", Pane::Labeling, |c, a| panel_click(c, a, Pane::Labeling, "QuickLabel  Q")),
    ("left arrow", Pane::Labeling, |c, a| panel_click(c, a, Pane::Labeling, "←")),
    ("right arrow", Pane::Labeling, |c, a| panel_click(c, a, Pane::Labeling, "→")),
    ("asset filter", Pane::Labeling, |c, a| {
        let name = a.marker_ui[0].labeling.assets[0].name.clone();
        let at = asset_list_at(c, a, "All");
        idle(c, a);
        click_at(c, a, at);
        choose_row(c, a, &name);
    }),
    ("Link", Pane::Labeling, |c, a| panel_click(c, a, Pane::Labeling, "Link to 3D Selection")),
    ("Increment", Pane::Labeling, |c, a| panel_choose(c, a, Pane::Labeling, "Increment", "Do not increment after labeling")),
    ("group fold", Pane::Labeling, |c, a| {
        let title = a.marker_ui[0].labeling.groups[0].title.clone();
        panel_click(c, a, Pane::Labeling, &title);
    }),
    ("Interpolation", Pane::EditTools, |c, a| panel_choose(c, a, Pane::EditTools, "Cubic", "Linear")),
    ("Max. Gap Size", Pane::EditTools, |c, a| panel_type(c, a, "1000", "70")),
    ("Max. Freq", Pane::EditTools, |c, a| panel_type(c, a, "6", "5")),
];

fn panel_settings(app: &TakViewerApp) -> String {
    let (l, t) = (&app.marker_ui[0].labeling, &app.marker_ui[0].tools);
    format!("{:?}", (app.labeling_mode, l.backward, l.forward, l.fragment, l.asset_filter, app.settings.labeling_link,
        app.settings.labeling_increment, &app.views[0].labels.collapsed, t.interpolation, &t.max_gap, &t.max_frequency))
}

fn stack_edit_tools(app: &mut TakViewerApp) {
    let at = app.dock.find_tab(&Pane::EditTools).unwrap();
    app.dock.remove_tab(at);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::Labeling).unwrap();
    app.dock.main_surface_mut().split_below(node, 0.5, vec![Pane::EditTools]);
}

/// The file open with Edit Tools tabbed behind Labeling (`false`) or under it (`true`).
pub(super) fn panel_app(ctx: &egui::Context, apart: bool, front: Pane) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture_as_opened(ctx, tak_core::sample_tak::sample_tak_for_definitions());
    use_v6_panels(&mut app);
    app.settings.graph_float = false;
    if apart {
        stack_edit_tools(&mut app);
        // Room for every field of the lower panel.
        if let Some((node, _)) = app.dock.main_surface().find_tab(&Pane::Selected) {
            let tabs = app.dock.main_surface()[node].tabs().unwrap().to_vec();
            for pane in tabs { dock::hide(&mut app.dock, pane); }
        }
    } else {
        let at = app.dock.find_tab(&front).unwrap();
        app.dock.set_active_tab(at);
    }
    for _ in 0..3 { frame_with(ctx, &mut app, vec![]); }
    app.refresh_marker_ui(0);
    app.quiet();
    app.history.actions.clear();
    (dir, app)
}

#[test]
fn range_all_box_is_locked_by_a_yellow_range_and_one_action_without_it() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = panel_app(&ctx, false, Pane::Labeling);
    assert!(app.views[0].range.is_some(), "the fixture opens with a yellow range");
    // The first `All` of the panel is the box of the range row.
    panel_click(&ctx, &mut app, Pane::Labeling, "All");
    idle(&ctx, &mut app);
    assert!(app.marker_ui[0].labeling.fragment, "locked");
    app.views[0].range = None;
    idle(&ctx, &mut app);
    for all_on in [true, false] {
        let count = app.history.actions.len();
        panel_click(&ctx, &mut app, Pane::Labeling, "All");
        idle(&ctx, &mut app);
        assert_eq!(app.marker_ui[0].labeling.fragment, !all_on);
        assert_eq!((app.history.actions.len(), steps(&app, 0)), (count + 1, (0, 0)), "{:?}", app.history.actions);
    }
}

#[test]
fn panel_undo_every_control_is_one_action_and_keeps_the_panels() {
    for apart in [false, true] {
        for (name, pane, act) in PANEL_CONTROLS {
            let ctx = egui::Context::default();
            let (_dir, mut app) = panel_app(&ctx, apart, pane);
            let (before, panels) = (panel_settings(&app), dock::shape(&app.dock));
            act(&ctx, &mut app);
            idle(&ctx, &mut app);
            let after = panel_settings(&app);
            let at = format!("{name}, apart {apart}, {:?}", app.history.actions);
            assert_ne!(after, before, "{at}");
            assert_eq!((app.history.actions.len(), steps(&app, 0)), (1, (0, 0)), "{at}");
            for key in [undo_key, redo_key] {
                key(&ctx, &mut app);
                idle(&ctx, &mut app);
                assert_eq!(panel_settings(&app), after, "{at}");
                assert_eq!(dock::shape(&app.dock), panels, "{at}: panels stay");
            }
        }
    }

    // The narrow start pane at 1600 × 960 also leaves the Max. Freq field reachable.
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_definitions());
    panel_text(&ctx, &mut app, Pane::EditTools, "Max. Freq (Hz)");
    panel_type(&ctx, &mut app, "6", "5");
    assert_eq!(app.marker_ui[0].tools.max_frequency, "5");

    // The short stacked pane that failed before must still let the user scroll to the field.
    stack_edit_tools(&mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = place_of(&app, Pane::EditTools);
    assert!(text_rects(&out, "Max. Freq (Hz)").iter().all(|r| !place.contains(r.center())));
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(place.center())]);
    frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -500.0), modifiers: Modifiers::NONE,
    }]);
    idle(&ctx, &mut app);
    panel_text(&ctx, &mut app, Pane::EditTools, "Max. Freq (Hz)");
    panel_click(&ctx, &mut app, Pane::EditTools, "5");
    type_over(&ctx, &mut app, "4");
    assert_eq!(app.marker_ui[0].tools.max_frequency, "4");
}

#[test]
fn panel_undo_leaves_a_setting_and_takes_back_the_fill_before_it() {
    for apart in [false, true] {
        for (name, pane, act) in PANEL_CONTROLS {
            let ctx = egui::Context::default();
            let (_dir, mut app) = panel_app(&ctx, apart, pane);
            let samples = |app: &TakViewerApp| app.views[0].data.as_ref().unwrap().markers[0].n_samples;
            let settled = |app: &TakViewerApp| !app.marker_job_running(0) && app.views[0].edit_refresh.is_none();
            let panels = dock::shape(&app.dock);
            press(&ctx, &mut app, Key::C);
            wait(&ctx, &mut app, settled);
            assert_eq!((samples(&app), steps(&app, 0)), (13, (1, 0)), "{name}: {:?}", app.takm_note);
            act(&ctx, &mut app);
            idle(&ctx, &mut app);
            assert_eq!(steps(&app, 0), (1, 0), "{name}, apart {apart}: {:?}", app.history.kinds());
            let setting = panel_settings(&app);
            undo_key(&ctx, &mut app);
            wait(&ctx, &mut app, settled);
            assert_eq!((panel_settings(&app), samples(&app)), (setting, 12), "{name}: the fill, not the setting");
            assert_eq!(dock::shape(&app.dock), panels, "{name}, apart {apart}");
        }
    }
}

#[test]
fn a_real_panel_move_after_a_setting_is_its_own_action() {
    for apart in [false, true] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = panel_app(&ctx, apart, Pane::Labeling);
        let panels = dock::shape(&app.dock);
        panel_click(&ctx, &mut app, Pane::Labeling, "QuickLabel  Q");
        idle(&ctx, &mut app);

        // Drag the Edit Tools title onto the middle of the Explorer.
        let from = panel_text(&ctx, &mut app, Pane::EditTools, "Edit Tools");
        let to = place_of(&app, Pane::Explorer).center();
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(from)]);
        frame_with(&ctx, &mut app, vec![button(from, true)]);
        for i in 1..=12 {
            frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(from.lerp(to, i as f32 / 12.0))]);
        }
        idle(&ctx, &mut app);
        frame_with(&ctx, &mut app, vec![button(to, false)]);
        idle(&ctx, &mut app);
        assert_ne!(dock::shape(&app.dock), panels, "the panel moved");
        assert_eq!(app.history.actions, ["LabelingMode", "Layout"], "apart {apart}");
    }
}

/// Fill, Smooth, Delete and undo that finish while playing: from the frame the edit is in the view,
/// the graph shows the new curve or none.
#[test]
fn an_edit_that_finishes_while_playing_never_leaves_the_old_curve() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = panel_app(&ctx, true, Pane::EditTools);
    dock::show(&mut app.dock, Pane::Graph);
    app.settings.speed = 0.5;
    let quiet = |app: &TakViewerApp| !app.marker_job_running(0) && app.views[0].edit_refresh.is_none();
    let painted = |app: &TakViewerApp| {
        let view = &app.views[0];
        view.graph.markers(0).and_then(|c| c.painted(view.data.as_ref().unwrap(), *view.selected.first().unwrap()))
    };
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while painted(&app).is_none() { frame_with(&ctx, &mut app, vec![]); watchdog.pause(|| "first curve".into()); }
    let check = |app: &mut TakViewerApp, name: &str, act: &dyn Fn(&mut TakViewerApp)| {
        let before = app.views[0].data.as_ref().unwrap().edit_revision;
        app.views[0].pb.play(ctx.input(|i| i.time));
        act(app);
        let (mut changed, mut shown) = (false, false);
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while !(changed && shown && quiet(app)) {
            frame_with(&ctx, app, vec![]);
            changed |= app.views[0].data.as_ref().unwrap().edit_revision != before;
            let now = painted(app);
            assert_ne!(now, Some(false), "{name}: an old curve is on screen");
            shown = now.is_some() || app.views[0].data.as_ref().unwrap().markers[0].n_samples == 0;
            // Undo stops playback; the user goes on.
            app.views[0].pb.play(ctx.input(|i| i.time));
            // Frame and range steps lie above the edit in the history.
            if quiet(app) && !changed && name == "undo" { act(app); }
            watchdog.pause(|| format!("{name}: changed {changed}, shown {shown}, note {:?}", app.takm_note));
        }
    };
    let tap = |app: &mut TakViewerApp, key, modifiers| { frame_with(&ctx, app, vec![key_event(key, true, modifiers)]); frame_with(&ctx, app, vec![key_event(key, false, modifiers)]); };
    check(&mut app, "fill", &|app| tap(app, Key::C, Modifiers::NONE));
    check(&mut app, "smooth", &|app| tap(app, Key::X, Modifiers { alt: true, ..ctrl() }));
    check(&mut app, "delete", &|app| { app.views[0].range = Some((3, 5)); app.request_marker_delete(&ctx, 0); });
    check(&mut app, "undo", &|app| tap(app, Key::Z, ctrl()));
}
