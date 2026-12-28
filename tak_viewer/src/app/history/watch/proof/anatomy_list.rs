//! The Anatomy list in a recording and its replay, and under the list of recordings.
use super::*;
use super::bar_tests::{draw, drawn, is_open, list_rect, opened, Drawn, Texts};
use crate::anatomy::panel::Catalog;
use egui::{Event, PointerButton};
use tak_core::takm::actions;

/// So low that the rows of the panel do not fit and reach under the list of recordings.
const SIZE: [f32; 2] = [1600., 520.];

/// A body at rest. The made-up take has no static, so the pose worker stays out: see `calm`.
fn give_body(app: &mut TakViewerApp) -> std::sync::Arc<crate::anatomy::Renderer> {
    let model = std::sync::Arc::new(tak_core::anatomy::Model::bundled().unwrap());
    let v = &mut app.views[0];
    let mut scene = crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame);
    scene.original = crate::anatomy::Frame::new(&model, scene.frame.pose.clone());
    scene.renderer = crate::anatomy::Renderer::new(model);
    let renderer = scene.renderer.clone();
    app.anatomy.panel.file_id = Some(v.file_id);
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![]));
    v.anatomy = Some(scene);
    renderer
}

/// Without a painted marker pattern the frame does not ask for a pose.
fn calm(app: &mut TakViewerApp) { for state in &mut app.marker_ui { state.pattern_painted_file = None; } }

fn step(run: &mut Run, events: Vec<Event>) -> Drawn {
    calm(&mut run.app);
    draw(run, SIZE, events, 0.1)
}

fn click(run: &mut Run, at: Pos2, modifiers: egui::Modifiers) {
    step(run, vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        step(run, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }]);
    }
    step(run, vec![]);
}

/// Turn the wheel at a place. The motion runs out over some frames.
fn wheel(run: &mut Run, at: Pos2, y: f32) {
    step(run, vec![Event::PointerMoved(at),
        Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., y), modifiers: mods(0) }]);
    for _ in 0..8 { step(run, vec![]); }
}

/// The panel on the left, a body, a recording under way.
fn start(root: &TempDir) -> (Run, PathBuf, std::sync::Arc<crate::anatomy::Renderer>) {
    use egui_dock::{DockState, Node, NodeIndex, Split};
    let (mut run, path, _) = opened(root, &[(2000, true)]);
    run.app.dock = DockState::new(vec![Pane::View(0)]);
    run.app.dock.main_surface_mut().split(NodeIndex::root(), Split::Left, 0.4, Node::leaf(Pane::Anatomy));
    run.app.settings.scene.anatomy = true;
    let renderer = give_body(&mut run.app);
    run.app.toggle_action_log(&run.ctx.clone());
    let begun = Instant::now();
    while run.app.action_log.elapsed().is_none() {
        assert!(begun.elapsed().as_secs() < 20, "no recording");
        step(&mut run, vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    (run, path, renderer)
}

/// What is on the screen now, and the moment to look for it in the recording.
fn moment(run: &mut Run) -> (u64, Drawn) {
    for _ in 0..3 { step(run, vec![]); std::thread::sleep(Duration::from_millis(20)); }
    let seen = step(run, vec![]);
    let ms = run.app.action_log.elapsed().unwrap().as_millis() as u64;
    std::thread::sleep(Duration::from_millis(60));
    (ms, seen)
}

fn log(run: &mut Run, path: &Path) -> (String, String) {
    finish(run);
    let own = actions::list(path).unwrap().into_iter().find(|r| r.elapsed_ms != 2000).unwrap().id;
    let raw = String::from_utf8(actions::read(path, &own).unwrap()).unwrap();
    (own, raw)
}

/// The rows of the panel with their places, and what stands in its search field.
fn list(catalog: &Catalog, d: &Drawn) -> (Texts, bool) {
    // Buttons above it have names of rows too.
    let top = d.texts.iter().find(|t| t.0 == "Name").map_or(f32::MAX, |t| t.1.bottom());
    (d.texts.iter().filter(|t| t.1.left() < 600. && t.1.top() > top && catalog.rows.iter().any(|r| r.name == t.0)).cloned().collect(),
        d.texts.iter().any(|t| t.0 == "Search"))
}

/// A replay with the captions under a window of the recorded size, looked at with a body.
fn look(show: &mut Show, ms: u64) -> Drawn {
    show.p.app.views[0].anatomy = None;
    show.to(ms);
    give_body(&mut show.p.app);
    // Once: a second call would hear that there is no static.
    show.p.app.update_anatomy(&show.ctx.clone());
    for _ in 0..4 {
        calm(&mut show.p.app);
        show.draw(1. / 60.);
    }
    calm(&mut show.p.app);
    drawn(show.draw(1. / 60.))
}

#[test]
fn a_replay_shows_the_list_as_it_stood() {
    let root = TempDir::new("replayed_list");
    let (mut run, path, renderer) = start(&root);
    let catalog = &renderer.catalog;
    let mut seen = vec![("start", moment(&mut run))];
    let quads = seen[0].1.1.at("Quads").center();
    click(&mut run, quads, mods(0));
    run.app.anatomy.panel.choose_ids(catalog, "soleus_r,gluteus_maximus_l,sacrum").unwrap();
    seen.push(("groups of three parts", moment(&mut run)));
    wheel(&mut run, quads, -170.);
    seen.push(("turned", moment(&mut run)));
    run.app.anatomy.panel.search = "soleus".into();
    seen.push(("search", moment(&mut run)));
    run.app.anatomy.panel.search = "private words".into();
    seen.push(("nothing found", moment(&mut run)));
    run.app.anatomy.panel.search.clear();
    seen.push(("search cleared", moment(&mut run)));
    let rows = |n: usize| list(catalog, &seen[n].1.1).0;
    assert!(rows(0) != rows(1) && rows(1) != rows(2) && rows(3).len() == 3 && rows(4).is_empty());
    let chosen = run.app.anatomy.panel.chosen.clone();
    let (own, raw) = log(&mut run, &path);
    assert!(!raw.contains("private words"), "typed words that name no part");
    let load = || Recording::load_choice(&path, None, Some(&format!("id={own}"))).unwrap();
    let mut show = Show::new(load(), [SIZE[0], SIZE[1] + 102.], 1.);
    // Forward and backward.
    for n in [0, 1, 2, 3, 4, 5, 3, 2, 1, 0] {
        let (what, (ms, live)) = &seen[n];
        let replayed = look(&mut show, *ms);
        assert_eq!(list(catalog, &replayed), list(catalog, live), "{what}");
        if n > 0 { assert_eq!(show.p.app.anatomy.panel.chosen, chosen, "{what}"); }
    }
    // Older recordings kept nothing of the list: the groups of the chosen parts open.
    let before = root.join("before.jsonl");
    let rows: Vec<String> = raw.lines().map(|l| {
        let mut row: Value = serde_json::from_str(l).unwrap();
        if let Some(p) = row.pointer_mut("/details/state/panels").and_then(Value::as_object_mut) {
            for new in ["anatomy_list", "anatomy_scroll"] { p.remove(new); }
        }
        row.to_string().replace("\"this file\"", &json!(path).to_string())
    }).filter(|l| !l.contains("\"anatomy\"]")).collect();
    assert!(!rows.concat().contains("anatomy_list"));
    std::fs::write(&before, rows.join("\n")).unwrap();
    let mut show = Show::new(Recording::load(&before, None).unwrap(), [SIZE[0], 1500.], 1.);
    for _ in 0..2 {
        let names = |d: Drawn| list(catalog, &d).0.into_iter().map(|t| t.0).collect::<std::collections::BTreeSet<_>>();
        let open = names(look(&mut show, seen[3].1.0));
        for name in ["Soleus", "Gluteus maximus", "Sacrum"] { assert!(open.contains(name), "{name} in {open:?}"); }
        assert!(!open.contains("Rectus femoris"), "a group without a chosen part stays closed");
        let closed = names(look(&mut show, seen[0].1.0));
        assert!(closed.contains("Quads") && !closed.contains("Soleus") && !closed.contains("Pelvis"), "{closed:?}");
    }
}

/// Each of the two lists keeps its own clicks, wheel and Esc, and a replay shows both.
#[test]
fn the_list_of_recordings_over_the_panel() {
    let root = TempDir::new("anatomy_bar");
    let (mut run, path, renderer) = start(&root);
    let catalog = &renderer.catalog;
    let escape = |run: &mut Run| for pressed in [true, false] {
        step(run, vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: mods(0) }]);
    };
    let chosen = |run: &Run| run.app.anatomy.panel.chosen.clone();
    let rows = |d: &Drawn| list(catalog, d).0;
    run.app.anatomy.panel.expand_named(catalog, "Quads");
    let three = catalog.choice("rectus_femoris_r,vastus_lateralis_l,soleus");
    run.app.anatomy.panel.chosen = three.clone();
    let (_, before) = moment(&mut run);
    let button = before.at("Recordings 1").center();
    click(&mut run, button, mods(0));
    let begun = Instant::now();
    while run.app.action_log.recordings.list.logs.is_none() {
        assert!(begun.elapsed().as_secs() < 20, "no old logs");
        step(&mut run, vec![]);
    }
    let open = step(&mut run, vec![]);
    assert!(is_open(&run) && chosen(&run) == three);
    // The head line of the list: a click there plays nothing and closes nothing. Under it a box of the panel.
    let at = egui::pos2(before.at("L").center().x, open.at("THIS FILE (1)").center().y);
    assert!(list_rect(&run).contains(at));
    let under = rows(&before);
    assert!(under.iter().any(|t| (t.1.center().y - at.y).abs() < 14.), "no row at {at:?} in {under:?}");
    for modifiers in [mods(0), egui::Modifiers::CTRL] {
        click(&mut run, at, modifiers);
        assert!(is_open(&run) && chosen(&run) == three, "{modifiers:?}: the row under the list took the click");
    }
    wheel(&mut run, at, -60.);
    let (shown, seen) = moment(&mut run);
    assert_eq!(rows(&seen), under, "the panel turned under the list");
    // Esc: first the list, then the muscles.
    escape(&mut run);
    assert!(!is_open(&run) && chosen(&run) == three);
    escape(&mut run);
    assert!(chosen(&run).is_empty());
    // With the list away the same place is the panel's again.
    click(&mut run, at, mods(0));
    assert!(!chosen(&run).is_empty());
    wheel(&mut run, at, -60.);
    assert_ne!(rows(&step(&mut run, vec![])), under, "nothing to turn, so the check above says nothing");
    // One click beside the list closes it and chooses, as in every other pane.
    click(&mut run, button, mods(0));
    let quads = step(&mut run, vec![]).at("Quads").center();
    assert!(is_open(&run) && !list_rect(&run).contains(quads));
    click(&mut run, quads, mods(0));
    assert!(!is_open(&run));
    let mut parts = catalog.parts(catalog.rows.iter().position(|r| r.name == "Quads").unwrap(), None);
    parts.sort_unstable();
    assert!(chosen(&run).iter().eq(parts));
    assert!(run.app.action_log.recordings.played.is_empty());
    let (own, _) = log(&mut run, &path);
    let mut show = Show::new(Recording::load_choice(&path, None, Some(&format!("id={own}"))).unwrap(), [SIZE[0], SIZE[1] + 102.], 1.);
    let replayed = look(&mut show, shown);
    assert_eq!(rows(&replayed), under);
    assert_eq!(show.p.app.anatomy.panel.chosen, three);
    for text in ["THIS FILE (1)", "Watch"] { assert_eq!(replayed.at(text), open.at(text)); }
}
