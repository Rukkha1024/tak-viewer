use super::*;
use super::scene_marker_menu::{hover, menu_item, open};
use eframe::egui::{Event, PointerButton};

fn picture(ctx: &egui::Context, app: &mut TakViewerApp, step: usize) {
    if let Some(path) = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with("additional-shots")) {
        // Keep both group headings in the comparison pictures, even after the last row is revealed.
        app.marker_ui[0].labeling.scroll_to = Some(key(0));
        if matches!(step, 3 | 6 | 8 | 9 | 12 | 15 | 18) {
            let data = app.views[0].data.as_ref().unwrap();
            let i = data.markers.iter().position(|m| m.name == "LMEL").unwrap();
            let pos = marker_on_screen(app, i);
            hover(ctx, app, pos);
        }
        save_window_picture(ctx, app, &path.with_file_name(format!("{step:02}.png")));
    }
}

fn row_menu(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::FullOutput {
    let out = frame_with(ctx, app, vec![]);
    let at = ["Unlabeled 5009", "5009"].iter().flat_map(|name| text_rects(&out, name))
        .max_by(|a,b| a.left().total_cmp(&b.left())).unwrap().center();
    assert!(place_of(app, Pane::Labeling).contains(at));
    frame_with(ctx, app, vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        frame_with(ctx, app, vec![Event::PointerButton {
            pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
        }]);
    }
    frame_with(ctx, app, vec![])
}

fn scene(ctx: &egui::Context, groups: &[&str]) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture_as_opened(ctx, tak_core::sample_tak::sample_additional_sets(groups));
    ctx.style_mut(|s| s.animation_time = 0.0);
    app.settings.graph_float = false;
    app.settings.label_split = 0.53;
    app.settings.scene.unlabeled = true;
    app.hide_pane(Pane::EditTools);
    app.hide_pane(Pane::Comments);
    app.show_pane(Pane::Labeling);
    let view = &mut app.views[0];
    view.range = None;
    view.armed_label = None;
    view.pb.set_frame(0, 0.);
    view.clear_selection();
    idle(ctx, &mut app);
    (dir, app)
}

#[test]
fn additional_long_set_names() {
    let ctx = egui::Context::default();
    let old = "Existing long set ".repeat(24);
    let new = "New long set ".repeat(32);
    let (_dir, mut app) = scene(&ctx, &[&old]);
    let row = row_menu(&ctx, &mut app);
    click_at(&ctx, &mut app, menu_item(&row, "Add Additional…").center());
    idle(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![Event::Text("LMEL".into())]);
    picture(&ctx, &mut app, 23);
    let press = |app: &mut TakViewerApp, key| run_frame(&ctx, app, &[(Modifiers::NONE, key)]);
    press(&mut app, Key::Tab);
    press(&mut app, Key::ArrowDown);
    idle(&ctx, &mut app);
    picture(&ctx, &mut app, 24);
    press(&mut app, Key::ArrowDown);
    press(&mut app, Key::Enter);
    idle(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![Event::Paste(new.clone())]);
    idle(&ctx, &mut app);
    picture(&ctx, &mut app, 25);
    press(&mut app, Key::Enter);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    let groups = &app.views[0].data.as_ref().unwrap().take.label_groups;
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, old);
    assert_eq!(groups[1].name, new);
    assert_eq!(groups[1].labels[0].0, "LMEL");
    picture(&ctx, &mut app, 26);
}

#[test]
fn additional_shots_same_set_names() {
    let ctx = egui::Context::default();
    let long = "Right shoulder cluster ";
    let (first, second) = (format!("{long}before"), format!("{long}after"));
    let (_dir, mut app) = scene(&ctx, &["Arms", "Legs", "Arms", &first, &second]);
    let row = row_menu(&ctx, &mut app);
    click_at(&ctx, &mut app, menu_item(&row, "Add Additional…").center());
    idle(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![Event::Text("LMEL".into())]);
    let press = |app: &mut TakViewerApp, key| run_frame(&ctx, app, &[(Modifiers::NONE, key)]);
    press(&mut app, Key::Tab);
    for _ in 0..3 { press(&mut app, Key::ArrowDown); }
    let list = frame_with(&ctx, &mut app, vec![]);
    for name in ["1 · Arms", "Legs", "3 · Arms", "New set…"] { menu_item(&list, name); }
    picture(&ctx, &mut app, 27);
    press(&mut app, Key::Enter);
    menu_item(&frame_with(&ctx, &mut app, vec![]), "3 · Arms");
    picture(&ctx, &mut app, 28);
}

#[test]
fn additional_shots_create_or_choose_a_set() {
    for (groups, base) in [(vec![], 10), (vec!["Legs", "Arms"], 13), (vec!["Additional"], 16)] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = scene(&ctx, &groups);
        let key = |a: &mut TakViewerApp, k| run_frame(&ctx, a, &[(Modifiers::NONE, k)]);
        let root = row_menu(&ctx, &mut app);
        let target = menu_item(&root, "Add Additional…").center();
        hover(&ctx, &mut app, target);
        if groups.len() != 1 { picture(&ctx, &mut app, base); }
        click_at(&ctx, &mut app, target);
        idle(&ctx, &mut app);
        frame_with(&ctx, &mut app, vec![Event::Text("LMEL".into())]);
        if !groups.is_empty() {
            if groups.len() == 2 {
                menu_item(&frame_with(&ctx, &mut app, vec![]), "Select set");
                picture(&ctx, &mut app, 20);
            }
            key(&mut app, Key::Tab);
            key(&mut app, Key::ArrowDown);
            key(&mut app, Key::ArrowDown);
            menu_item(&frame_with(&ctx, &mut app, vec![]), "New set…");
            picture(&ctx, &mut app, if groups.len() == 1 { base } else { base + 1 });
            key(&mut app, Key::Enter);
            if groups.len() == 1 {
                picture(&ctx, &mut app, 21);
                frame_with(&ctx, &mut app, vec![Event::Text("Additional".into())]);
                key(&mut app, Key::Enter);
                menu_item(&frame_with(&ctx, &mut app, vec![]), "이미 있는 이름입니다.");
                picture(&ctx, &mut app, 19);
                for _ in 0.."Additional".len() { key(&mut app, Key::Backspace); }
                frame_with(&ctx, &mut app, vec![Event::Text("Arms".into())]);
            } else {
                picture(&ctx, &mut app, 22);
            }
        }
        if groups.len() < 2 { picture(&ctx, &mut app, base + 1); }
        key(&mut app, Key::Enter);
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        let data = app.views[0].data.as_ref().unwrap();
        let expected = if groups.is_empty() { "Additional" } else { "Arms" };
        let group = data.take.label_groups.last().unwrap();
        assert_eq!(group.name, expected);
        assert_eq!(group.labels.last().unwrap().0, "LMEL");
        assert_eq!(data.markers[app.views[0].primary.unwrap()].parent, Some(group.uid));
        picture(&ctx, &mut app, base + 2);
    }
}

#[test]
fn additional_shots_both_menus_and_second_fragment() {
    for (list, base) in [(false, 1), (true, 4)] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = scene(&ctx, &["Additional"]);
        let index = |a: &TakViewerApp, name: &str| a.views[0].data.as_ref().unwrap().markers
            .iter().position(|m| m.name == name).unwrap();
        let item = "Add Additional…";
        let point = marker_on_screen(&app, index(&app, "Unlabeled 5009"));
        let root = if list { row_menu(&ctx, &mut app) } else { open(&ctx, &mut app, point) };
        let target = menu_item(&root, item);
        if list {
            assert!(target.top() < menu_item(&root, "Remove Marker").top());
        } else {
            assert!(target.top() > menu_item(&root, "Label Marker").top());
        }
        hover(&ctx, &mut app, target.center());
        picture(&ctx, &mut app, base);
        click_at(&ctx, &mut app, target.center());
        idle(&ctx, &mut app);
        menu_item(&frame_with(&ctx, &mut app, vec![]), "Add Additional");
        if !list {
            frame_with(&ctx, &mut app, vec![Event::Text("LMKN".into())]);
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
            menu_item(&frame_with(&ctx, &mut app, vec![]), "이미 있는 이름입니다.");
            picture(&ctx, &mut app, 7);
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
            assert!(!app.views[0].marker_dirty());
            idle(&ctx, &mut app);
            let root = open(&ctx, &mut app, point);
            click_at(&ctx, &mut app, menu_item(&root, item).center());
            idle(&ctx, &mut app);
        }
        frame_with(&ctx, &mut app, vec![Event::Text("LMEL".into())]);
        picture(&ctx, &mut app, base + 1);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        let ready = |a: &TakViewerApp| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none();
        wait(&ctx, &mut app, ready);
        assert_eq!(app.views[0].primary, Some(index(&app, "LMEL")));
        let count = |a: &TakViewerApp| snapshot(a).tracks().find(|t| t.name == "LMEL").unwrap().samples.len();
        assert_eq!(count(&app), 340);
        app.quiet();
        picture(&ctx, &mut app, base + 2);
        if list { continue; }

        app.views[0].pb.set_frame(340, 0.);
        idle(&ctx, &mut app);
        let next = marker_on_screen(&app, index(&app, "Unlabeled 5010"));
        let root = open(&ctx, &mut app, next);
        let labels = hover(&ctx, &mut app, menu_item(&root, "Label Marker").center());
        click_at(&ctx, &mut app, menu_item(&labels, "Additional_LMEL").center());
        wait(&ctx, &mut app, ready);
        assert_eq!(count(&app), 350);
        app.views[0].pb.set_frame(0, 0.);
        picture(&ctx, &mut app, 8);
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, ready);
        assert_eq!(count(&app), 340);
        assert_eq!(snapshot(&app).tracks().find(|t| t.name == "Unlabeled 5010").unwrap().samples.len(), 10);
        app.views[0].pb.set_frame(0, 0.);
        picture(&ctx, &mut app, 9);
    }
}
