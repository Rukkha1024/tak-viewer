use super::*;

/// Did the key start work on markers or a Comment? The refusal note otherwise.
fn cells_key(ctx: &egui::Context, app: &mut TakViewerApp, key: Key, modifiers: Modifiers) -> Result<(), String> {
    app.takm_note = None;
    let log = app.history.undo.len();
    frame_with(ctx, app, vec![key_event(key, true, modifiers)]);
    let note = app.takm_note.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
    let ran = app.marker_job_running(0) || app.hold.is_some() || app.history.undo.len() > log || !note.contains("누른 그래프의 마커와 달라서");
    frame_with(ctx, app, vec![key_event(key, false, modifiers)]);
    if ran { Ok(()) } else { Err(note) }
}
fn cells_delete_runs(ctx: &egui::Context, app: &mut TakViewerApp) -> bool {
    app.takm_note = None;
    frame_with(ctx, app, vec![delete_focus_event()]);
    app.marker_job_running(0)
}

/// Click LHEE's curve (RHEE selected), then the cell at that place becomes another one.
#[test]
fn an_edit_puts_another_cell_under_the_clicked_place() {
    for (case, delete_first) in [("refused Delete", true), ("immediate edit", false)] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].select(1, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[1]));
        app.quiet();
        let lhee = cells_markers(&app, &[0]).cells[0].clone().unwrap();
        cells_edit(&mut app, crate::ui::graph::cells::Edit::Drop(0, vec![lhee]));
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let at = cells_plot(&ctx, &app, 0).center();
        click_at(&ctx, &mut app, at);
        if delete_first {
            assert!(!cells_delete_runs(&ctx, &mut app), "{case}: LHEE clicked, RHEE selected");
            frame_with(&ctx, &mut app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);
        }
        let rhee = cells_markers(&app, &[1]).cells[0].clone().unwrap();
        cells_edit(&mut app, crate::ui::graph::cells::Edit::Drop(0, vec![rhee]));
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        if !delete_first {
            assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0), "{case}");
            assert!(!app.edit_key_refused(&ctx, "Fill"), "{case}: the other edit keys work");
        }
        assert!(!cells_delete_runs(&ctx, &mut app), "{case}: Delete ran on RHEE; the user's last click was on LHEE's curve");
    }
}

/// Click and Delete arrive in one pass: the cell under this click decides, not the one before.
#[test]
fn click_and_delete_in_one_pass_act_on_the_clicked_cell() {
    for (before, at, runs) in [(1, 0, true), (0, 1, false)] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].select(0, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1]));
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let place = cells_plot(&ctx, &app, before).center();
        click_at(&ctx, &mut app, place);
        assert_eq!(key_focus::target(&ctx), key_focus::Target::Graph(0, before));
        app.takm_note = None;
        let mut events = delete_focus_click(cells_plot(&ctx, &app, at).center());
        events.push(delete_focus_event());
        frame_with(&ctx, &mut app, events);
        assert_eq!(key_focus::target(&ctx), key_focus::Target::Graph(0, at));
        assert_eq!(app.marker_job_running(0), runs, "cell {at} clicked, marker 0 selected");
        assert_eq!(app.takm_note.as_ref().is_some_and(|(note, _)| note.contains("누른 그래프의 마커와 달라서")), !runs);
    }
}

/// × on the LHEE cell: RHEE's cell moves up to its place, without the click.
#[test]
fn closing_a_cell_gives_its_click_to_no_other() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1]));
    app.views[0].select(1, false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let cross = cells_texts(&app, &out, "×")[0].center();
    click_at(&ctx, &mut app, cross);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0));
    assert!(!cells_delete_runs(&ctx, &mut app));
    assert!(app.takm_note.as_ref().is_some_and(|(note, _)| note.contains("지우지 않았어요")), "Delete says why");
}

/// Whatever takes the place of the clicked cell does not get its click, and the cell itself keeps it
/// when it only moved.
#[test]
fn the_click_stays_with_its_cell_through_every_arrangement_change() {
    use crate::ui::graph::cells::Edit;
    use key_focus::Target::{Graph, GraphTools};
    let load = |app: &TakViewerApp, markers: &[usize]| Edit::Load(cells_markers(app, markers));
    // Cells LHEE, RHEE, LTOE. RHEE's curve is clicked and selected.
    type Change = Box<dyn Fn(&TakViewerApp) -> Edit>;
    let changes: Vec<(&str, Change, key_focus::Target)> = vec![
        ("swap with the first", Box::new(|_| Edit::Move(1, 0)), Graph(0, 0)),
        ("another two swapped", Box::new(|_| Edit::Move(0, 2)), Graph(0, 1)),
        ("the first closed", Box::new(|_| Edit::Close(0)), Graph(0, 0)),
        ("itself closed", Box::new(|_| Edit::Close(1)), GraphTools(0)),
        ("replaced", Box::new(move |app| Edit::Drop(1, vec![cells_markers(app, &[3]).cells[0].clone().unwrap()])), GraphTools(0)),
        ("a shape without room for it", Box::new(|_| Edit::Reshape(1, 1)), GraphTools(0)),
        ("another shape", Box::new(|_| Edit::Reshape(2, 2)), Graph(0, 1)),
        ("Fill grid", Box::new(|_| Edit::Fill(2)), GraphTools(0)),
        ("a saved layout without it", Box::new(move |app| load(app, &[0, 2])), GraphTools(0)),
        ("a saved layout with it elsewhere", Box::new(move |app| load(app, &[1, 0])), Graph(0, 0)),
    ];
    for (name, change, want) in changes {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1, 2]));
        app.views[0].select(1, false);
        app.quiet();
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let plot = cells_plot(&ctx, &app, 1).center();
        click_at(&ctx, &mut app, plot);
        assert_eq!(key_focus::target(&ctx), Graph(0, 1), "{name}");
        let edit = change(&app);
        cells_edit(&mut app, edit);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), want, "{name}");
        assert!(!app.edit_key_refused(&ctx, "Fill"), "{name}: RHEE clicked and selected");
        // Back and forth: a cell that comes back is not clicked again by itself.
        let undone = if want == GraphTools(0) { want } else { Graph(0, 1) };
        let edit = load(&app, &[0, 1, 2]);
        cells_edit(&mut app, edit);
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), undone, "{name}, back");
        let edit = change(&app);
        cells_edit(&mut app, edit);
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), want, "{name}, again");
        assert!(!app.edit_key_refused(&ctx, "Fill"), "{name}, again");
    }
}

/// Another file in the view, opened without a click: does the old click still arm Delete?
#[test]
fn file_switch_with_a_clicked_cell() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut data = cell_model::tests::gait();
    data.take.path = "other.takm".into();
    app.views[0].show(data, rx, 77, 1.0, 0.0);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0));
    app.views[0].select(0, false);
    assert!(!cells_delete_runs(&ctx, &mut app));
}

/// Today's single graph: everything the graph follows, clicked and edited.
#[test]
fn the_selected_cell_takes_edits_of_its_own_selection() {
    let mut refused = vec![];
    for detached in [false, true] {
        for count in [1usize, 2, 8, 9, 40] {
            for (name, key, modifiers) in [("Delete", Key::Delete, Modifiers::NONE), ("Unlabel", Key::D, Modifiers::SHIFT), ("Fill", Key::C, Modifiers::NONE),
                ("Smooth all", Key::X, Modifiers { alt: true, ..ctrl() }), ("Comment", Key::M, Modifiers::NONE)] {
                let ctx = egui::Context::default();
                let mut app = cells_app(&ctx, detached);
                let (_tx, rx) = std::sync::mpsc::channel();
                let names: Vec<String> = (0..count).map(|i| format!("M{i}")).collect();
                app.views[0].show(views::sample_data("many.takm", &names.iter().map(String::as_str).collect::<Vec<_>>()), rx, 40, 1.0, 0.0);
                app.views[0].select_many((0..count).collect(), Some(0), false);
                for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
                let at = cells_plot(&ctx, &app, 0).center();
                click_at(&ctx, &mut app, at);
                assert_eq!(app.views[0].selected.len(), count);
                if let Err(note) = cells_key(&ctx, &mut app, key, modifiers) { refused.push(format!("detached {detached}, {count} selected, {name}: {note}")); }
            }
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// After a click in a plate cell the way back must not cost the selection.
#[test]
fn other_places_free_the_keys() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::items(d, 0)[0].clone()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].select_many(vec![0, 1], Some(0), false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let plot = cells_plot(&ctx, &app, 0).center();
    let scene = app.views[0].scene_rect;
    let view = place_of(&app, Pane::View(0));
    let graph = cells_pane(&app);
    for (name, at) in [("3D empty corner", scene.left_top() + egui::vec2(6.0, scene.height() * 0.5)), ("bar under the 3D", egui::pos2(view.center().x, view.bottom() - 12.0)),
        ("GRAPH strip", egui::pos2(plot.x, graph.bottom() - 8.0)), ("GRAPH toolbar", egui::pos2(graph.right() - 6.0, graph.top() + dock::TAB_H + 8.0))] {
        app.views[0].select_many(vec![0, 1], Some(0), false);
        click_at(&ctx, &mut app, plot);
        assert!(app.edit_key_refused(&ctx, "Fill"), "{name}: plate cell refuses");
        click_at(&ctx, &mut app, at);
        // The strip leaves the clicked cell as it was.
        assert_eq!(app.edit_key_refused(&ctx, "Fill"), name == "GRAPH strip" && !app.views[0].selected.is_empty(), "{name}");
    }
}

/// Two views: a cell clicked in one, the other made active, keys then.
#[test]
fn two_views_and_keys() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.activate(0);
    for k in 0..2 { app.views[k].select(0, false); }
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    let before = key_focus::target(&ctx);
    app.activate(1);
    // The very next key, before anything is drawn for the other view.
    frame_with(&ctx, &mut app, vec![delete_focus_event()]);
    assert_eq!(before, key_focus::Target::Graph(0, 0));
    assert!(!app.marker_ui[0].has_marker_job() && !app.marker_ui[1].has_marker_job());
}

/// A rename, then the next file in the same view before any save of the settings.
#[test]
fn a_rename_is_remembered_when_the_next_file_opens() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let heel = cells_markers(&app, &[0]).cells[0].clone().unwrap();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(heel));
    frame_with(&ctx, &mut app, vec![]);
    let mut take = app.views[0].data.as_ref().unwrap().take.clone();
    take.trajectories[0].name = "L_HEEL".into();
    let mut data = tak_core::view_data::ViewData::build(take.clone());
    data.edit_revision = Some(tak_core::edit::EditDocument::unloaded("another.takm".into()).revision());
    app.views[0].data = Some(std::sync::Arc::new(data));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    // The next file has the new name too.
    take.path = "next.takm".into();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 78, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let names: Vec<_> = cells_filled(&app).iter().map(|c| c.saved_name().to_owned()).collect();
    app.sync_settings();
    assert_eq!(names, ["Selected", "L_HEEL"]);
}

/// The other way round: LHEE's chip dragged onto RHEE's cell. RHEE is selected.
#[test]
fn a_moved_chip_keeps_the_marker_it_names() {
    for (chip, refused) in [("LHEE", true), ("RHEE", false)] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1]));
        app.views[0].select(1, false);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let out = frame_with(&ctx, &mut app, vec![]);
        let from = cells_texts(&app, &out, chip)[0].center();
        let to = cells_plot(&ctx, &app, usize::from(chip == "LHEE")).center();
        drag(&ctx, &mut app, from, to);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.edit_key_refused(&ctx, "Smooth"), refused, "{chip} dragged, RHEE selected");
    }
}

/// Random clicks, arrangement edits, undo, redo, selection, file switch. The keys are refused exactly
/// when the clicked cell is still there and shows other markers than the selected ones.
#[test]
fn the_click_stays_with_its_cell_through_random_changes() {
    use crate::ui::graph::cells::Edit;
    let (mut on_cell, mut refusals, mut gone) = (0, 0, 0);
    for seed in 1..=150u64 {
        let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, seed % 3 == 0);
        let data = app.views[0].data.clone().unwrap();
        let some = |r: &mut Dice| match r.n(7) {
            0 => Cell::Selected { axes: Axes::default() },
            1 | 2 | 3 => cell_model::marker_cell(&data, r.n(4), if r.n(3) == 0 { Axes::only(r.n(3)) } else { Axes::default() }).unwrap(),
            4 => Cell::Combined,
            5 => cell_model::items(&data, r.n(2))[0].clone(),
            _ => cell_model::channel(&data, 2, r.n(16)).unwrap(),
        };
        let mut clicked: Option<Cell> = None;
        let mut trail = vec![];
        for step in 0..40 {
            let what = r.n(14);
            match what {
                0..=2 => {
                    let cells = cells_layout(&app).cells;
                    let at = r.n(cells.len());
                    if let (Some(cell), Some(plot)) = (cells[at].clone(), ctx.read_response({ let e = graph::tracks::graph_id(app.views[0].file_id); if at == 0 { e } else { e.with(("cell", at)) } }.with("plot"))) {
                        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
                        if app.views[0].graph.enlarged.is_none() && plot.rect.width() > 4.0 && plot.rect.height() > 4.0 {
                            click_at(&ctx, &mut app, plot.rect.center());
                            if matches!(key_focus::target(&ctx).cell(), Some((0, a)) if a == at) { clicked = Some(cell); trail.push(format!("click {at}")); } else { clicked = None; }
                        }
                    }
                }
                3 => { let c = some(&mut r); cells_edit(&mut app, Edit::Click(c)); }
                4 => cells_edit(&mut app, Edit::Close(r.n(6))),
                5 => cells_edit(&mut app, Edit::Move(r.n(6), r.n(6))),
                6 => { let c = some(&mut r); cells_edit(&mut app, Edit::Drop(r.n(6), vec![c])); }
                7 => cells_edit(&mut app, Edit::Reshape(r.n(3) + 1, r.n(3) + 1)),
                8 => { undo_key(&ctx, &mut app); }
                9 => { redo_key(&ctx, &mut app); }
                10 if r.n(4) == 0 => cells_edit(&mut app, Edit::Fill(2)),
                _ => { let m = r.n(4); app.views[0].select(m, r.n(3) == 0); }
            }
            trail.push(format!("{what}"));
            for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
            let refused = app.edit_key_refused(&ctx, "Fill");
            let selected = app.views[0].selected.clone();
            match key_focus::target(&ctx).cell() {
                Some((0, at)) => {
                    let now = cells_layout(&app).cells[at].clone().expect("a cell there");
                    let want = clicked.clone().unwrap_or_else(|| panic!("seed {seed} step {step}: focus on {at} without a click: {trail:?}"));
                    let same = match (&now, &want) { (Cell::Marker { name: a, .. }, Cell::Marker { name: b, .. }) => a == b, (Cell::Plate { device: a, .. }, Cell::Plate { device: b, .. }) => a == b, (Cell::Selected { .. }, Cell::Selected { .. }) => true, _ => now == want };
                    assert!(same, "seed {seed} step {step}: clicked {want:?}, focus is on {now:?}: {trail:?}");
                    let shown = match &now { Cell::Marker { .. } => now.marker(&data).into_iter().collect(), Cell::Selected { .. } | Cell::Combined => selected.clone(), _ => BTreeSet::new() };
                    assert_eq!(refused, shown != selected, "seed {seed} step {step}: {now:?} selected {selected:?}: {trail:?}");
                    on_cell += 1; refusals += usize::from(refused);
                }
                _ => { if clicked.take().is_some() { gone += 1; } assert!(!refused, "seed {seed} step {step}: refused without a clicked cell"); }
            }
        }
    }
    assert!(on_cell > 1000 && refusals > 500 && gone > 50, "{on_cell} {refusals} {gone}");
}

/// Range drag, flag drag or click on the time strip, then Delete. The strip leaves the clicked cell
/// as it was; with none clicked it stands for the cell that follows the selection.
#[test]
fn a_press_on_the_strip_never_allows_more_than_the_clicked_cell() {
    let layouts = |app: &TakViewerApp| {
        let fixed = |m| cells_from(app, |d| vec![cell_model::marker_cell(d, m, Axes::default()).unwrap()])[0].clone();
        let selected = Cell::Selected { axes: Axes::default() };
        let devices = cells_from(app, |d| vec![cell_model::items(d, 0)[0].clone(), cell_model::channel(d, 2, 0).unwrap()]);
        // RHEE is selected. Cells, the one clicked before, does Delete act?
        vec![
            ("Selected, none clicked", vec![selected.clone()], None, true),
            ("Combined, none clicked", vec![Cell::Combined], None, true),
            ("Selected below another marker, none clicked", vec![fixed(0), selected.clone()], None, true),
            ("another marker clicked", vec![fixed(0), selected.clone()], Some(0), false),
            ("Selected clicked", vec![fixed(0), selected.clone()], Some(1), true),
            ("its own marker clicked", vec![fixed(1), fixed(0)], Some(0), true),
            ("EMG clicked, Selected beside it", vec![devices[1].clone(), selected], Some(0), false),
            ("another marker only, none clicked", vec![fixed(0)], None, false),
            ("plate and EMG, none clicked", devices.clone(), None, false),
            ("plate and EMG, plate clicked", devices, Some(0), false),
        ]
    };
    let count = layouts(&cells_app(&egui::Context::default(), false)).len();
    for case in 0..count {
        for (how, toolbar_between) in [("click", false), ("flag", false), ("flag", true)] {
            let ctx = egui::Context::default();
            let mut app = cells_app(&ctx, false);
            let (name, cells, clicked, acts) = layouts(&app).swap_remove(case);
            let shown = cells.len();
            app.views[0].select(1, false);
            app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
            for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
            if let Some(at) = clicked {
                let plot = cells_plot(&ctx, &app, at);
                drag(&ctx, &mut app, plot.center() - egui::vec2(60.0, 0.0), plot.center() + egui::vec2(60.0, 0.0));
            } else {
                app.views[0].set_range(2, 6);
                // The keys are somewhere else.
                let explorer = place_of(&app, Pane::Explorer);
                click_at(&ctx, &mut app, egui::pos2(explorer.center().x, explorer.bottom() - 20.0));
            }
            assert!(app.views[0].range.is_some(), "{name}");
            frame_with(&ctx, &mut app, vec![]);
            let pane = cells_pane(&app);
            if toolbar_between { click_at(&ctx, &mut app, egui::pos2(pane.right() - 6.0, pane.top() + dock::TAB_H + 8.0)); }
            app.views[0].select(1, false);
            let y = pane.bottom() - 8.0;
            let x = |app: &TakViewerApp, frame: i64| {
                let plot = cells_plot(&ctx, app, shown - 1);
                let extent = graph::tracks::zoom_extent(&ctx, app.views[0].file_id).unwrap_or((-0.5, 9.5));
                plot.left() + ((frame as f64 - extent.0) / (extent.1 - extent.0)) as f32 * plot.width()
            };
            let before = app.views[0].range.unwrap();
            if how == "flag" {
                let (from, to) = (x(&app, before.0), x(&app, before.0 + 1));
                drag(&ctx, &mut app, egui::pos2(from, y), egui::pos2(to, y));
                assert_ne!(app.views[0].range, Some(before), "{name}: the flag moved");
            } else {
                let at = egui::pos2(x(&app, (before.0 + before.1) / 2), y);
                click_at(&ctx, &mut app, at);
            }
            app.takm_note = None;
            assert_eq!(cells_delete_runs(&ctx, &mut app), acts, "{name}, {how}, toolbar {toolbar_between}: focus {:?}", key_focus::target(&ctx));
            if !acts { assert!(app.takm_note.as_ref().is_some_and(|(n, _)| n.contains("않았어요")), "{name}, {how}: a note"); }
        }
    }
}
