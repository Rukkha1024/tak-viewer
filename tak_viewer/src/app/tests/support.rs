use crate::app::*;
use eframe::Storage;

/// eframe's settings file in memory. Like eframe's `FileStorage`, a value marks the file
/// changed only when it differs, and `flush` writes (counted here) only then.
#[derive(Default)]
pub(super) struct FileLike {
    pub(super) kv: BTreeMap<String, String>,
    dirty: bool,
    pub(super) writes: usize,
}

impl Storage for FileLike {
    fn get_string(&self, key: &str) -> Option<String> {
        self.kv.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        if self.kv.get(key) != Some(&value) {
            self.kv.insert(key.to_owned(), value);
            self.dirty = true;
        }
    }
    fn flush(&mut self) {
        if self.dirty {
            self.writes += 1;
            self.dirty = false;
        }
    }
}

pub(super) fn window_app() -> TakViewerApp {
    TakViewerApp::build(&egui::Context::default(), None, vec![], None, None)
}

/// The old panel arrangement for one-view tests that need covered tabs or taller panels.
pub(super) fn use_v6_panels(app: &mut TakViewerApp) {
    assert_eq!(dock::views(&app.dock), [0]);
    app.dock = dock::v6_layout();
    dock::ensure_layout_strip(&mut app.dock, 0);
}

/// Width of the floating graph's name for the sample marker "M".
pub(super) fn marker_name_w(ctx: &egui::Context) -> f32 {
    ctx.fonts(|f| f.layout_no_wrap("M".to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE)).size().x
}

/// egui_dock's tab of view `k` as egui saw it in the last frame (under the view's name tag
/// when the view is alone in its place).
pub(super) fn view_tab_response(ctx: &egui::Context, app: &TakViewerApp, k: u8) -> egui::Response {
    let (surface, node, tab) = app.dock.find_tab(&Pane::View(k)).expect("the view is in the layout");
    // egui_dock 0.14's id of a tab (`show/leaf.rs`, `tabs`) inside `DockArea::id("panes")`.
    let id = egui::Id::new("panes").with((surface, "surface")).with((node, "node")).with((tab.0, "tab"));
    ctx.read_response(id).expect("the tab was drawn")
}

/// Where view `k`'s tab is, as egui hit-tests it.
pub(super) fn view_tab(ctx: &egui::Context, app: &TakViewerApp, k: u8) -> egui::Rect {
    let r = view_tab_response(ctx, app, k).rect;
    let place = place_of(app, Pane::View(k));
    assert!(place.contains(r.center()) && (r.height() - dock::TAB_H).abs() < 0.5, "the tab is within its view: {r:?} in {place:?}");
    r
}

/// One view with file a.tak (markers "M", "N"), marker 0 selected (its graph floats).
/// Return the file tab after egui has its settled hit rectangle.
pub(super) fn one_view_with_graph(ctx: &egui::Context) -> (TakViewerApp, egui::Rect) {
    let mut app = one_view(ctx);
    app.set_graph_float(true);
    app.views[0].select(0, false);
    // Drawing uses this frame's geometry; egui hits widgets from the previous frame.
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    assert!(app.graph_floats() && !dock::has(&app.dock, Pane::Graph));
    let tab = view_tab(ctx, &app, 0);
    (app, tab)
}

/// `n` views side by side, files a.tak, b.tak … with markers "M", "N" and force plates "P1",
/// "P2" (forces read, `views::sample_with_plates`), marker 0 selected in each (its graph
/// floats), view 0 active, each 3D turned around P1 (it is in the middle of the 3D). Drawn
/// three times.
pub(super) fn views_with_plates(ctx: &egui::Context, n: usize) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.set_graph_float(true);
    for k in 1..n {
        dock::add_view(&mut app.dock, k as u8, dock::NOMINAL_AREA);
    }
    for k in 0..n {
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[k].show(views::sample_with_plates(["a.tak", "b.tak", "c.tak", "d.tak"][k], &["M", "N"]), rx, 10 + k, 1.0, 0.0);
        app.views[k].select(0, false);
    }
    app.activate(0);
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    for v in &mut app.views[..n] {
        v.cam.pivot = v3(-0.35, 0.0, 0.0);
    }
    frame_with(ctx, &mut app, vec![]);
    app
}

/// Force plates of view `k` as drawn in the last frame.
pub(super) fn plate_quads(app: &TakViewerApp, k: usize) -> Vec<scene::PlateQuad> {
    let v = &app.views[k];
    let view = v.cam.view(v.scene_rect);
    let d = v.data.as_ref().expect("a file");
    let quad = |(pi, p): (usize, &tak_core::view_data::PlateView)| {
        let c: Vec<egui::Pos2> = p.corners.iter().filter_map(|&c| view.project(c).map(|x| x.0)).collect();
        (c.len() == 4).then(|| scene::PlateQuad { plate: pi, corners: [c[0], c[1], c[2], c[3]] })
    };
    d.plates.iter().enumerate().filter_map(quad).collect()
}

/// Middle of plate `pi` of view `k` on screen; nothing else to click there (no marker).
pub(super) fn plate_middle(app: &TakViewerApp, k: usize, pi: usize) -> egui::Pos2 {
    let q = plate_quads(app, k).into_iter().find(|q| q.plate == pi).expect("the plate is on screen");
    let at = q.corners.iter().fold(egui::Pos2::ZERO, |s, c| s + c.to_vec2() / 4.0);
    assert_eq!(markers_at(app, k, at), None, "no marker there");
    at
}

/// The marker of view `k` a click at `at` would pick.
pub(super) fn markers_at(app: &TakViewerApp, k: usize, at: egui::Pos2) -> Option<usize> {
    let v = &app.views[k];
    let d = v.data.as_ref().unwrap();
    scene::pick(&scene::project_markers(&v.cam.view(v.scene_rect), d, v.pb.frame, &app.settings.scene, &v.selected), at)
}

/// Frames without input for longer than egui's double-click time (1/60 s each), so the next
/// click is a click of its own.
pub(super) fn idle(ctx: &egui::Context, app: &mut TakViewerApp) {
    for _ in 0..30 {
        frame_with(ctx, app, vec![]);
    }
}

/// Width of a floating graph's name.
pub(super) fn name_w(ctx: &egui::Context, name: &str) -> f32 {
    ctx.fonts(|f| f.layout_no_wrap(name.to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE)).size().x
}

/// One UI frame on a 1600×960 screen with these keys tapped: each pressed and let go in the
/// same frame (as `--headless` runs frames). Since v0.15.0 a key is also let go, so egui does
/// not take the next press of it as an auto-repeat; `key_down` / `key_up` hold a key over
/// several frames.
pub(super) fn run_frame(ctx: &egui::Context, app: &mut TakViewerApp, keys: &[(Modifiers, Key)]) {
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let events = keys
        .iter()
        .flat_map(|&(modifiers, key)| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }))
        .collect();
    let modifiers = keys.first().map_or(Modifiers::NONE, |k| k.0);
    let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, modifiers, events, ..Default::default() };
    eframe::App::raw_input_hook(app, ctx, &mut raw);
    let _ = ctx.run(raw, |ctx| app.frame(ctx));
}

/// Rectangle of the place (tab row included) a pane is in, as last drawn.
pub(super) fn place_of(app: &TakViewerApp, pane: Pane) -> egui::Rect {
    let (node, _) = app.dock.main_surface().find_tab(&pane).expect("pane is in the main window");
    app.dock.main_surface()[node].rect().expect("a place")
}

pub(super) fn assert_window_above_strip(ctx: &egui::Context, key: &str) {
    let strip = frame::layout_strip_layer();
    let window = egui::LayerId::new(egui::Order::Middle, egui::Id::new(key));
    assert!(ctx.memory(|m| m.layer_ids().filter(|l| *l == strip || *l == window)
        .eq([strip, window])), "{key}");
}

/// One frame with these input events; returns what was painted.
pub(super) fn frame_with(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
    eframe::App::raw_input_hook(app, ctx, &mut raw);
    ctx.run(raw, |ctx| app.frame(ctx))
}

/// View `slot` shows the exact motion (not a still or sparse preview) and its devices are in.
fn exact_motion_ready(app: &TakViewerApp, slot: usize) -> bool {
    let view = &app.views[slot];
    view.loading.is_none()
        && view.analog_rx.is_none()
        && view.data.as_ref().is_some_and(|data| !data.is_preview() && !data.analog_pending)
}

/// Frames until view `slot` shows the exact motion and its devices.
pub(in crate::app) fn wait_for_exact_motion(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize) {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while !exact_motion_ready(app, slot) {
        frame_with(ctx, app, vec![]);
        if exact_motion_ready(app, slot) { return; }
        watchdog.pause(|| format!("view {slot} exact motion: data={}, preview={:?}, loading={}, analog_rx={}, analog_pending={:?}, note={:?}",
            app.views[slot].data.is_some(),
            app.views[slot].data.as_ref().map(|data| data.is_preview()),
            app.views[slot].loading.is_some(),
            app.views[slot].analog_rx.is_some(),
            app.views[slot].data.as_ref().map(|data| data.analog_pending),
            app.takm_note));
    }
}

/// The whole 1600 × 960 window as a PNG at `path`.
pub(super) fn save_window_picture(ctx: &egui::Context, app: &mut TakViewerApp, path: &Path) {
    // A fresh font atlas, so this frame's texture delta holds every glyph.
    ctx.set_fonts(egui::FontDefinitions::default());
    frame_with(ctx, app, vec![]);
    theme::install_fonts(ctx);
    let out = frame_with(ctx, app, vec![]);
    let mut textures = crate::pictures::soft_render::Textures::default();
    textures.set(&out.textures_delta);
    let ppp = out.pixels_per_point;
    let size = [(1600.0 * ppp).round() as usize, (960.0 * ppp).round() as usize];
    let primitives = ctx.tessellate(out.shapes, ppp);
    let image = crate::pictures::soft_render::paint(&primitives, &textures, size, ppp, egui::Color32::from_rgb(25, 25, 25));
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    crate::pictures::shot::save_png(path, size[0], size[1], &rgba).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Mouse over `at`, press, release, then one more frame (its output is returned).
pub(super) fn click_at(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) -> egui::FullOutput {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![button(true)]);
    frame_with(ctx, app, vec![button(false)]);
    frame_with(ctx, app, vec![])
}

/// Where a text was painted (every place it appears).
pub(super) fn text_rects(out: &egui::FullOutput, text: &str) -> Vec<egui::Rect> {
    fn walk(shape: &egui::Shape, text: &str, found: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => found.push(egui::Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, text, &mut found));
    found
}

/// Two views with files a.tak (0) and b.tak (1) side by side, drawn twice.
pub(super) fn two_views(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    for (k, name) in [(0, "a.tak"), (1, "b.tak")] {
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[k].show(views::sample_data(name, &["M"]), rx, 10 + k, 1.0, 0.0);
    }
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    app
}

/// Press at `from`, move in steps to `to`, rest there, let go (the release frame is the
/// last one run).
pub(super) fn drag(ctx: &egui::Context, app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2) {
    drag_with(ctx, app, from, to, egui::PointerButton::Primary);
}

/// `drag` with another mouse button.
pub(super) fn drag_with(ctx: &egui::Context, app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2, button: egui::PointerButton) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![egui::Event::PointerMoved(from)]);
    frame_with(ctx, app, vec![button(from, true)]);
    for i in 1..=12 {
        frame_with(ctx, app, vec![egui::Event::PointerMoved(from.lerp(to, i as f32 / 12.0))]);
    }
    for _ in 0..3 {
        frame_with(ctx, app, vec![egui::Event::PointerMoved(to)]);
    }
    frame_with(ctx, app, vec![button(to, false)]);
}

/// Where the timeline of view `k`'s playback bar is: x of frame `f` (frames 0–9 of the
/// sample file), and the middle heights of the seek zone and of the band strip.
pub(super) struct Bar {
    pub(super) left: f32,
    pub(super) width: f32,
    pub(super) seek_y: f32,
    pub(super) band_y: f32,
}

impl Bar {
    pub(super) fn of(app: &TakViewerApp, k: usize) -> Bar {
        // The bar is right under the 3D, as wide; frames run 6 + 6 pt in from its sides.
        let r = app.views[k].scene_rect;
        let top = r.bottom() + 4.0;
        Bar { left: r.left() + 12.0, width: r.width() - 24.0, seek_y: top + playback::SEEK_H / 2.0, band_y: top + playback::SEEK_H + playback::BAND_H / 2.0 }
    }
    pub(super) fn seek(&self, f: f32) -> egui::Pos2 {
        egui::pos2(self.left + f / 9.0 * self.width, self.seek_y)
    }
    pub(super) fn band(&self, f: f32) -> egui::Pos2 {
        egui::pos2(self.left + f / 9.0 * self.width, self.band_y)
    }
}

/// One view showing a.tak (frames 0–9), drawn twice.
pub(super) fn one_view(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("a.tak", &["M", "N"]), rx, 10, 1.0, 0.0);
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    app
}

// ───────────── Comments (v0.14.0) ─────────────

/// A fresh folder under the system temp folder (outside the repository) for comment files.
pub(super) fn comment_dir(name: &str) -> tak_core::test_support::TempDir {
    tak_core::test_support::TempDir::new(&format!("tak_viewer_comments_{name}"))
}

/// Bytes of a v2 `.takm` made from `tak_core`'s sample TAK (made once per test run).
fn fixture_takm() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let _temp = tak_core::test_support::TempDir::new("tak_viewer_fixture_takm");
        let d = _temp.to_path_buf();
        std::fs::write(d.join("fixture.tak"), tak_core::sample_tak::sample_tak()).unwrap();
        let made = tak_core::takm::convert(&d.join("fixture.tak"), None).unwrap();
        let bytes = std::fs::read(made.out).unwrap();
        bytes
    })
}

/// A `.takm` at `path` (made from the fixture, no Comments) unless one is there.
pub(super) fn make_takm(path: &Path) {
    if !path.exists() {
        std::fs::write(path, fixture_takm()).unwrap();
    }
}

/// An explicit layout 1 fixture for the legacy Comment path.
pub(super) fn make_v1_takm(path: &Path) {
    let mut file = std::fs::File::create(path).unwrap();
    tak_core::takm::write(&mut file, &tak_core::sample_tak::sample_tak(), "fixture.tak", "2026-11-13T14:05:09Z").unwrap();
    drop(file);
    tak_core::takm::read_index_path(path).expect("layout 1 fixture");
}

/// `file_a` of lines written for this fixture (`<name>|<fixed length>`).
pub(super) fn takm_label(path: &Path) -> String {
    let name = path.file_name().unwrap().to_str().unwrap();
    let fixed = tak_core::takm::fixed_len(path).unwrap();
    format!("{name}|{fixed}")
}

/// The physical prefix covered by the seal in either layout.
pub(super) fn fixed_part(path: &Path) -> Vec<u8> {
    let mut bytes = std::fs::read(path).unwrap();
    bytes.truncate(tak_core::takm::fixed_len(path).unwrap() as usize);
    bytes
}

pub(super) fn assert_fixed_part_preserved(path: &Path, original: &[u8]) {
    assert!(fixed_part(path) == original, "fixed bytes are untouched");
    tak_core::takm::verify_fixed(path).unwrap();
}

/// The Comments of a `.takm` as the comment file's read gave them (None: no such file).
pub(super) fn tail_read(path: &Path) -> std::io::Result<Option<comments::Parsed>> {
    if !path.exists() {
        return Ok(None);
    }
    tak_core::takm::read_comments(path).map(Some).map_err(|e| std::io::Error::other(e.to_string()))
}

/// Append events to the tail of the `.takm` at `path` (made from the fixture if needed).
pub(super) fn tail_append(path: &Path, events: &[comments::Event]) -> std::io::Result<()> {
    make_takm(path);
    tak_core::takm::append_events(path, events).map_err(|e| std::io::Error::other(e.to_string()))
}

/// No Comment was written to the `.takm` at `path` (none there, or a tail without events).
pub(super) fn no_events(path: &Path) -> bool {
    tail_read(path).unwrap().is_none_or(|p| p.events.is_empty())
}

/// `CommentsLoad::read` of `path`, a `.takm` made from the fixture first if it is missing.
pub(super) fn load_c(path: &Path) -> views::CommentsLoad {
    if tak_core::takm::is_takm_path(path) {
        make_takm(path);
    }
    views::CommentsLoad::read(path)
}

/// One view showing `<dir>/a.takm` (markers M and N, frames 0–9) with its Comments read
/// the way a real open does (`CommentsLoad::read`), drawn twice. (A TAK takes no Comments
/// since `.takm` step ③: the Comment tests run on a `.takm` made from the fixture.)
pub(super) fn comment_app(ctx: &egui::Context, dir: &Path, command_run: bool) -> TakViewerApp {
    comment_app_named(ctx, dir, command_run, &["M", "N"])
}

/// `comment_app` with these marker names.
fn comment_app_named(ctx: &egui::Context, dir: &Path, command_run: bool, names: &[&str]) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    if command_run {
        app.set_command_run();
    }
    let tak = dir.join("a.takm");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(tak.to_str().unwrap(), names), rx, 10, 1.0, 0.0);
    app.views[0].comments.take_load(load_c(&tak));
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    if !command_run && matches!(app.views[0].comments.target, Some(Ok(_))) {
        wait_comment_ids(ctx, &mut app, 0);
    }
    app
}

pub(super) fn wait_comment_ids(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize) {
    // Reserving IDs is asynchronous disk work, independent of the rendering budget.
    let started = Instant::now();
    let deadline = started + Duration::from_secs(60);
    loop {
        if app.views[slot].comments.id_pool.as_ref().is_some_and(|ids| !ids.is_empty()) { return; }
        assert!(app.views[slot].comments.id_error.is_none(), "{:?}", app.views[slot].comments.id_error);
        assert!(Instant::now() < deadline,
            "Comment IDs not ready after {:?}: target={:?}, receiving={}, registration={}, error={:?}",
            started.elapsed(), app.views[slot].comments.target,
            app.views[slot].comments.id_rx.is_some(), app.comments.writer_start.is_some(), app.error);
        frame_with(ctx, app, vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Frames until the writer thread has confirmed every write.
pub(super) fn until_saved(ctx: &egui::Context, app: &mut TakViewerApp) {
    // These fixtures await disk completion, including contended UNC I/O. Rendering
    // latency is measured separately; a frame count is not an asynchronous deadline.
    let started = Instant::now();
    let deadline = started + Duration::from_secs(60);
    loop {
        frame_with(ctx, app, vec![]);
        if app.views.iter().all(|v| v.comments.pending == 0) {
            return;
        }
        assert!(Instant::now() < deadline,
            "comment writes not confirmed after {:?}: pending={:?}, outstanding={}, queued={}, registration={}, registration_error={:?}, failed={}, error={:?}",
            started.elapsed(), app.views.iter().enumerate().map(|(slot, view)|
                (slot, view.file_id, view.comments.pending, view.comments.failed.as_deref())).collect::<Vec<_>>(),
            app.comments.outstanding, app.comments.waiting.len(), app.comments.writer_start.is_some(),
            app.comments.writer_start_error, app.comments.failed.len(), app.error);
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn file_events(dir: &Path) -> Vec<comments::Event> {
    tail_read(&dir.join("a.takm")).unwrap().expect("comment file").events
}

pub(super) fn ids(app: &TakViewerApp) -> Vec<u64> {
    app.views[0].comments.list.list().iter().map(|c| c.id).collect()
}

/// `<dir>/a.comments.csv` with comment 1 (N, M; frames 3–6) and comment 2 (M; frame 8),
/// written the way the app writes.
pub(super) fn two_comments_on_disk(dir: &Path) {
    let ev = |id, markers: &[&str], start, end| Event {
        time: "2026-11-13T14:05:09+09:00".into(),
        kind: EventKind::Add,
        id,
        markers: markers.iter().map(|m| m.to_string()).collect(),
        start,
        end,
        comment_type: String::new(),
        text: String::new(),
        shown_a: "1".into(),
        shown_b: String::new(),
        file_a: "a.tak|0".into(),
        file_b: String::new(),
        shown_c: String::new(),
        file_c: String::new(),
        operation: None,
        expected: None,
    };
    tail_append(&dir.join("a.takm"), &[ev(1, &["N", "GONE", "M"], 3, 6), ev(2, &["M"], 8, 8)]).unwrap();
}

/// Right click at `at` (move there, press, let go, one more frame); returns that frame.
pub(super) fn right_click_at(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) -> egui::FullOutput {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![button(true)]);
    frame_with(ctx, app, vec![button(false)]);
    frame_with(ctx, app, vec![])
}

// ───────────── Comment while watching: M held (v0.15.0) ─────────────

pub(super) fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
}

/// One frame in which `key` goes down (and stays down).
pub(super) fn key_down(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) {
    frame_with(ctx, app, vec![key_event(key, true, Modifiers::NONE)]);
}

/// One frame in which `key` goes up.
pub(super) fn key_up(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) {
    frame_with(ctx, app, vec![key_event(key, false, Modifiers::NONE)]);
}

pub(super) fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

pub(super) fn spans(app: &TakViewerApp) -> Vec<(u64, i64, i64)> {
    app.views[0].comments.list.list().iter().map(|c| (c.id, c.start, c.end)).collect()
}

// ───────────── Undo / redo (v0.15.0) ─────────────

/// The comments the file folds into equal the ones in memory.
pub(super) fn file_matches_memory(ctx: &egui::Context, app: &mut TakViewerApp, dir: &Path) {
    until_saved(ctx, app);
    let p = tail_read(&dir.join("a.takm")).unwrap().unwrap_or_default();
    assert_eq!(p.comments().list(), app.views[0].comments.list.list(), "file and memory agree");
    assert_eq!(p.comments().next_id(), app.views[0].comments.list.next_id());
}

pub(super) fn note(app: &TakViewerApp) -> String {
    app.history.note.as_ref().map(|n| n.0.clone()).unwrap_or_default()
}

// ───────────── Undo / redo of the range and the selection too (v0.15.1) ─────────────

pub(super) fn undo_key(ctx: &egui::Context, app: &mut TakViewerApp) {
    run_frame(ctx, app, &[(ctrl(), Key::Z)]);
}

pub(super) fn redo_key(ctx: &egui::Context, app: &mut TakViewerApp) {
    run_frame(ctx, app, &[(ctrl(), Key::Y)]);
}

/// Ctrl+Shift+T: the view or tab closed last comes back.
pub(super) fn reopen_key(ctx: &egui::Context, app: &mut TakViewerApp) {
    run_frame(ctx, app, &[(Modifiers { shift: true, ..ctrl() }, Key::T)]);
}

/// (undo actions, redo actions) of the app (one history since v0.16.0; `_k` is kept from
/// the per-view v0.15.x tests).
pub(super) fn steps(app: &TakViewerApp, _k: usize) -> (usize, usize) {
    (app.history.undo.len(), app.history.redo.len())
}

/// A marker selected in the active view, nothing while a question is open, then the end of that
/// frame (where the undo history records it).
pub(super) fn label_click(app: &mut TakViewerApp, marker: usize, additive: bool) {
    if app.dirty_prompt.is_none() { app.view_mut().select(marker, additive); }
    app.observe(true);
}

/// (selected markers, primary) of view 0.
pub(super) fn sel(app: &TakViewerApp) -> (Vec<usize>, Option<usize>) {
    (app.views[0].selected.iter().copied().collect(), app.views[0].primary)
}

/// Where marker `m` of view 0 is drawn now.
pub(super) fn marker_on_screen(app: &TakViewerApp, m: usize) -> egui::Pos2 {
    let v = &app.views[0];
    let d = v.data.as_ref().unwrap();
    let p = v.cam.view(v.scene_rect).project(d.markers[m].position(v.pb.frame).unwrap()).unwrap().0;
    assert_eq!(markers_at(app, 0, p), Some(m), "a click there picks marker {m}");
    p
}

/// `click_at` with modifier keys held (e.g. Ctrl+click).
pub(super) fn click_with(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2, modifiers: Modifiers) {
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
        let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), focused: true, modifiers, events, ..Default::default() }, |ctx| app.frame(ctx));
    }
}

// ───────────── Every action, and which of them Ctrl+Z / Ctrl+Y take back ─────────────

/// Do `change`, end the frame, then Ctrl+Z (state back, `undo_note`) and Ctrl+Y (state as
/// after the change). The change must be exactly one new action.
pub(super) fn round_trip<T: PartialEq + std::fmt::Debug>(
    ctx: &egui::Context,
    app: &mut TakViewerApp,
    what: &str,
    change: impl FnOnce(&egui::Context, &mut TakViewerApp),
    state: impl Fn(&TakViewerApp) -> T,
    undo_note: &str,
) {
    frame_with(ctx, app, vec![]);
    let before = state(app);
    let n = app.history.undo.len();
    change(ctx, app);
    frame_with(ctx, app, vec![]);
    let after = state(app);
    assert_ne!(before, after, "{what}: something changed");
    assert_eq!((app.history.undo.len(), app.history.redo.len()), (n + 1, 0), "{what}: one action {:?}", app.history.kinds());
    undo_key(ctx, app);
    assert_eq!(state(app), before, "{what}: undone");
    assert!(note(app).starts_with(undo_note), "{what}: {} (want {undo_note})", note(app));
    redo_key(ctx, app);
    assert_eq!(state(app), after, "{what}: redone");
    assert!(note(app).starts_with("Redo · "), "{}", note(app));
}

/// `round_trip` for what only changes the view: exactly one action, and Ctrl+Z leaves it.
pub(super) fn view_action<T: PartialEq + std::fmt::Debug>(
    ctx: &egui::Context,
    app: &mut TakViewerApp,
    what: &str,
    change: impl FnOnce(&egui::Context, &mut TakViewerApp),
    state: impl Fn(&TakViewerApp) -> T,
) {
    frame_with(ctx, app, vec![]);
    let before = state(app);
    let (n, step) = (app.history.actions.len(), steps(app, 0));
    change(ctx, app);
    frame_with(ctx, app, vec![]);
    let after = state(app);
    assert_ne!(before, after, "{what}: something changed");
    assert_eq!((app.history.actions.len(), steps(app, 0)), (n + 1, step), "{what}: one action, no step {:?}", app.history.actions);
    undo_key(ctx, app);
    assert_eq!(state(app), after, "{what}: stays");
}

/// The file view `k` is reading arrives (a small sample with its path, markers M and N)
/// with its comment file read from disk; two frames. Needs `hold_loads`: no reading thread
/// runs on the stub files (it would fail on them at a random time and close or keep views).
pub(super) fn arrive(ctx: &egui::Context, app: &mut TakViewerApp, k: usize) {
    if let Some(path) = app.views[k].waiting_shared_path().map(Path::to_path_buf) {
        app.promote_shared_waiter(ctx, &path);
    }
    // A closed view can now return with its original live data instead of a new read.
    if app.views[k].loading.is_none() && app.views[k].waiting_shared_path().is_none() && app.views[k].data.is_some() {
        // Conversion switches as soon as markers arrive. Its real Comment reader
        // may still be running, so visible data alone does not complete this fixture.
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while app.views[k].comments_rx.is_some() {
            frame_with(ctx, app, vec![]);
            if app.views[k].comments_rx.is_none() { break; }
            watchdog.pause(|| format!("Comment reader still pending for view {k}: {:?}", app.views[k].path()));
        }
        assert!(app.views[k].comments_rx.is_none(), "the shown file's Comments did not arrive");
        if !app.no_persist && matches!(app.views[k].comments.target, Some(Ok(_))) {
            wait_comment_ids(ctx, app, k);
        }
        return;
    }
    let p = app.views[k].loading.as_ref().expect("a file is being read").0.clone();
    let tx = app.views[k].held.take().expect("a held load (`hold_loads`)");
    tx.send(views::LoadMsg::Markers(Ok((views::sample_data(p.to_str().unwrap(), &["M", "N"]), vec![])))).unwrap();
    let (ctx_tx, comments_rx) = std::sync::mpsc::channel();
    ctx_tx.send(load_c(&p)).unwrap();
    app.views[k].comments_rx = Some(comments_rx);
    frame_with(ctx, app, vec![]);
    frame_with(ctx, app, vec![]);
    if !app.no_persist && matches!(app.views[k].comments.target, Some(Ok(_))) {
        wait_comment_ids(ctx, app, k);
    }
}

/// Every view reading a file gets it (`arrive`).
pub(super) fn arrive_all(ctx: &egui::Context, app: &mut TakViewerApp) {
    for k in 0..MAX_VIEWS {
        if app.views[k].loading.is_some() {
            arrive(ctx, app, k);
        }
    }
}

/// Files that exist (`not a take`: the tests hand the view a sample instead, `arrive`). A
/// `.takm` name gets a real `.takm` made from the fixture (its Comment tail is used).
pub(super) fn take_files(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| {
            let p = dir.join(n);
            if tak_core::takm::is_takm_path(&p) {
                make_takm(&p);
            } else {
                std::fs::write(&p, b"not a take").unwrap();
            }
            p
        })
        .collect()
}

// ───────────── COMMENTS pane (v0.17.0, Comment plan step 4; v0.17.1 select · edit) ─────────────

// These gestures need several visible rows and room for an open type menu.
pub(super) fn expand_lower_pane(app: &mut TakViewerApp) {
    let (surface, node, _) = app.dock.find_tab(&Pane::Comments).unwrap();
    let egui_dock::Node::Vertical { fraction, .. } = &mut app.dock[surface][node.parent().unwrap()] else { panic!() };
    *fraction = 0.67;
}

/// `comment_app` with the COMMENTS pane opened (in front) and drawn; setup is no action.
pub(super) fn comments_tab_app(ctx: &egui::Context, dir: &Path, command_run: bool) -> TakViewerApp {
    tab_app_named(ctx, dir, command_run, &["M", "N"])
}

/// `comments_tab_app` with these marker names.
pub(super) fn tab_app_named(ctx: &egui::Context, dir: &Path, command_run: bool, names: &[&str]) -> TakViewerApp {
    let mut app = comment_app_named(ctx, dir, command_run, names);
    expand_lower_pane(&mut app);
    app.show_pane(Pane::Comments);
    app.quiet();
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    app.quiet();
    app
}

/// A click of its own (not the second of a double click): idle frames, then `click_at`.
pub(super) fn tap(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) {
    idle(ctx, app);
    click_at(ctx, app, at);
}

/// A point in view 0's 3D with no marker and no floating graph under it.
pub(super) fn empty_3d(app: &TakViewerApp) -> egui::Pos2 {
    let v = &app.views[0];
    let r = v.scene_rect.shrink(30.0);
    for i in 1..20 {
        for j in 1..20 {
            let p = egui::pos2(r.left() + r.width() * i as f32 / 20.0, r.top() + r.height() * j as f32 / 20.0);
            let covered = v.graph_rect.is_some_and(|g| g.expand(8.0).contains(p)) || v.plate_rect.is_some_and(|g| g.expand(8.0).contains(p));
            if !covered && markers_at(app, 0, p).is_none() && j > 3 {
                return p;
            }
        }
    }
    panic!("no empty place in the 3D");
}

/// `<dir>/a.comments.csv` with these comments (id, markers, start, end), as the app writes.
pub(super) fn comments_on_disk(dir: &Path, list: &[(u64, &[&str], i64, i64)]) {
    let ev: Vec<Event> = list
        .iter()
        .map(|&(id, markers, start, end)| {
            let c = Comment { id, markers: markers.iter().map(|m| m.to_string()).collect(), start, end, comment_type: String::new(), type_meaning: None, text: String::new() };
            Event::of(EventKind::Add, &c, "2026-11-13T14:05:09+09:00".into(), "a.tak|0".into())
        })
        .collect();
    tail_append(&dir.join("a.takm"), &ev).unwrap();
}

/// The COMMENTS row of comment `id` as drawn now (the first one with that id).
pub(super) fn row_of(ctx: &egui::Context, app: &mut TakViewerApp, id: u64) -> egui::Rect {
    frame_with(ctx, app, vec![]);
    app.comment_rows.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("row {id} shown")).1
}

/// Points of the COMMENTS row of comment `id`: [Markers cell, Frames cell, Comment cell, ✕].
pub(super) fn cells_of(ctx: &egui::Context, app: &mut TakViewerApp, id: u64) -> [egui::Pos2; 4] {
    comment_list::cell_points(row_of(ctx, app, id))
}

/// Comment ids in the order the rows are shown.
pub(super) fn shown_ids(ctx: &egui::Context, app: &mut TakViewerApp) -> Vec<u64> {
    frame_with(ctx, app, vec![]);
    let mut rows = app.comment_rows.clone();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows.into_iter().map(|r| r.0).collect()
}

pub(super) fn header(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) -> egui::Pos2 {
    let out = frame_with(ctx, app, vec![]);
    let place = place_of(app, Pane::Comments);
    text_rects(&out, name).into_iter().find(|t| place.contains(t.center())).unwrap_or_else(|| panic!("column {name}")).center()
}

/// Two clicks at `at` (the first is a plain click), then one more frame.
pub(super) fn double_click(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) {
    let b = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    // Long enough after any click that egui counts neither a double nor a triple click.
    idle(ctx, app);
    idle(ctx, app);
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at), b(true), b(false)]);
    frame_with(ctx, app, vec![b(true), b(false)]);
    frame_with(ctx, app, vec![]);
}

/// Select all in the box with the keyboard and type `text` over it.
pub(super) fn type_over(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) {
    let a = |pressed| egui::Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: ctrl() };
    frame_with(ctx, app, vec![a(true), a(false), egui::Event::Text(text.into())]);
    frame_with(ctx, app, vec![]);
}

pub(super) fn picked(app: &TakViewerApp) -> Option<u64> {
    app.views[0].picked
}

pub(super) fn comment(app: &TakViewerApp, id: u64) -> Comment {
    app.views[0].comments.list.get(id).cloned().expect("comment")
}

pub(super) fn line_count(dir: &Path) -> usize {
    file_events(dir).len()
}

/// Filled rectangles of this color that were painted.
pub(super) fn filled(out: &egui::FullOutput, color: egui::Color32) -> Vec<egui::Rect> {
    fn walk(shape: &egui::Shape, color: egui::Color32, found: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Rect(r) if r.fill == color => found.push(r.rect),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, color, &mut found));
    found
}

// ───────────── dragging a frame number ("hot text", v0.17.3) ─────────────

/// A long file: `<dir>/a.tak`, markers M and N, frames 0–2999, comment 1 (M; 1000–1200) and
/// comment 2 (N; 2500–2900) on disk, the COMMENTS pane in front, the view at frame 1500.
pub(super) fn long_tab_app(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    comments_on_disk(dir, &[(1, &["M"], 1000, 1200), (2, &["N"], 2500, 2900)]);
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let tak = dir.join("a.takm");
    let mut take = views::sample_take(tak.to_str().unwrap(), &["M", "N"]);
    take.end_frame = 2999;
    for (k, t) in take.trajectories.iter_mut().enumerate() {
        t.frames = (0..3000).collect();
        t.xyz = (0..3000).map(|f| [k as f32 * 0.1, 1.0, f as f32 * 0.001]).collect();
    }
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 10, 1.0, 0.0);
    app.views[0].comments.take_load(load_c(&tak));
    expand_lower_pane(&mut app);
    app.show_pane(Pane::Comments);
    for _ in 0..4 {
        frame_with(ctx, &mut app, vec![]);
    }
    app.views[0].pb.set_frame(1500, 0.0);
    app.quiet();
    frame_with(ctx, &mut app, vec![]);
    app.quiet();
    assert_eq!((app.views[0].pb.first, app.views[0].pb.last, app.views[0].pb.frame), (0, 2999, 1500));
    app
}

/// Middle of type button `k` on the strip.
pub(super) fn strip_button(ctx: &egui::Context, app: &mut TakViewerApp, k: usize) -> egui::Pos2 {
    frame_with(ctx, app, vec![]);
    app.type_strip.as_ref().expect("a strip").buttons[k].center()
}

pub(super) fn type_of(app: &TakViewerApp, id: u64) -> String {
    comment(app, id).comment_type
}

/// `<dir>/a.comments.csv` with these comments (id, frames, type), no markers.
pub(super) fn typed_on_disk(dir: &Path, list: &[(u64, i64, &str)]) {
    let ev: Vec<Event> = list
        .iter()
        .map(|&(id, f, t)| {
            let c = Comment { id, markers: vec![], start: f, end: f, comment_type: t.into(), type_meaning: None, text: String::new() };
            Event::of(EventKind::Add, &c, "2026-11-14T10:00:00+09:00".into(), "a.tak|0".into())
        })
        .collect();
    tail_append(&dir.join("a.takm"), &ev).unwrap();
}

// ───────────── The Type box and its list (type-combo) ─────────────

/// Open the type list of comment `id` with one click on its Type box, then one more frame
/// (a list shown for the first time is measured, unseen, in its first frame).
pub(super) fn open_type_list(ctx: &egui::Context, app: &mut TakViewerApp, id: u64) {
    let at = comment_list::type_point(row_of(ctx, app, id));
    tap(ctx, app, at);
    frame_with(ctx, app, vec![]);
}

/// Middle of the item `value` of the type list as drawn now.
pub(super) fn item_at(ctx: &egui::Context, app: &mut TakViewerApp, value: &str) -> egui::Pos2 {
    frame_with(ctx, app, vec![]);
    app.type_items.iter().find(|i| i.0 == value).unwrap_or_else(|| panic!("item {value:?}")).1.center()
}

/// The comment whose type list is open.
pub(super) fn list_open(app: &TakViewerApp) -> Option<u64> {
    app.comment_edit.as_ref().filter(|e| e.field == Field::Type).map(|e| e.id)
}

/// Center of a painted text inside `area`.
pub(super) fn text_in(ctx: &egui::Context, app: &mut TakViewerApp, text: &str, area: egui::Rect) -> egui::Pos2 {
    let out = frame_with(ctx, app, vec![]);
    text_rects(&out, text).into_iter().map(|t| t.center()).find(|c| area.contains(*c)).unwrap_or_else(|| panic!("{text} not painted in {area:?}"))
}

/// Frames until the Explorer has read its folders (the listing runs on its own thread).
pub(super) fn until_listed(ctx: &egui::Context, app: &mut TakViewerApp) {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        frame_with(ctx, app, vec![]);
        if !app.workspace.is_loading() {
            frame_with(ctx, app, vec![]);
            return;
        }
        watchdog.pause(|| format!("folder not listed. Roots: {:?}", app.workspace.roots()));
    }
}

pub(super) fn missing(k: usize) -> PathBuf {
    PathBuf::from(format!("no_such_dir_tak_viewer_test/{k}.tak"))
}

// ───────────── OPEN EDITORS at the top of the Explorer (v0.26.0) ─────────────

/// Texts painted in the Explorer above its WORKSPACE header, top to bottom, left to right:
/// (place, text, first color).
pub(super) fn editor_texts(out: &egui::FullOutput, explorer: egui::Rect) -> Vec<(egui::Rect, String, egui::Color32)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(egui::Rect, String, egui::Color32)>) {
        match shape {
            egui::Shape::Text(t) => {
                let color = t.galley.job.sections.first().map_or(t.fallback_color, |s| s.format.color);
                found.push((egui::Rect::from_min_size(t.pos, t.galley.size()), t.galley.text().to_owned(), color));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found.retain(|t| explorer.contains(t.0.center()));
    let ws_top = found.iter().find(|t| t.1.starts_with("WORKSPACE (")).map_or(f32::INFINITY, |t| t.0.top());
    // (Not the pane's tab title "EXPLORER" above the section.)
    let top = found.iter().find(|t| t.1.starts_with("OPEN EDITORS (")).map_or(f32::NEG_INFINITY, |t| t.0.top());
    found.retain(|t| t.0.center().y < ws_top && t.0.top() >= top);
    found.sort_by(|a, b| (a.0.center().y.round(), a.0.left()).partial_cmp(&(b.0.center().y.round(), b.0.left())).unwrap());
    found
}

/// Where an OPEN EDITORS text is (its middle).
pub(super) fn editor_at(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) -> egui::Pos2 {
    let explorer = place_of(app, Pane::Explorer);
    let out = frame_with(ctx, app, vec![]);
    editor_texts(&out, explorer).into_iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("{text} not in OPEN EDITORS")).0.center()
}

/// The × of the OPEN EDITORS row with this text.
pub(super) fn editor_x(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) -> egui::Pos2 {
    egui::pos2(place_of(app, Pane::Explorer).left() + 26.0, editor_at(ctx, app, text).y)
}

/// a.tak in view 0 with b.tak laid over it, c.tak in view 1 (the active one), all arrived.
pub(super) fn editors_app(ctx: &egui::Context, dir: &Path) -> (TakViewerApp, Vec<PathBuf>) {
    let (mut app, f) = overlay_app(ctx, dir, &["a.tak", "b.tak", "c.tak"]);
    lay_over(ctx, &mut app, &f[1]);
    overlay_arrive(ctx, &mut app, 0);
    app.open_side(ctx, f[2].clone());
    frame_with(ctx, &mut app, vec![]);
    arrive(ctx, &mut app, 1);
    (app, f)
}

// ───────────── Plan step 7: a second file laid over a 3D view ─────────────

/// Files `names` in `dir` (stubs), the first open in view 0 (held loads, it arrived).
pub(super) fn overlay_app(ctx: &egui::Context, dir: &Path, names: &[&str]) -> (TakViewerApp, Vec<PathBuf>) {
    let f = take_files(dir, names);
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app.open(ctx, f[0].clone());
    frame_with(ctx, &mut app, vec![]);
    arrive(ctx, &mut app, 0);
    (app, f)
}

/// A sample take (markers M, N, frames 0–9, 100 Hz) with its last frame and rate changed and
/// marker N moved 5 cm along x (a marker that differs from `sample_data`).
pub(super) fn overlay_take(path: &Path, end_frame: i64, rate: f64) -> tak_core::tak::Take {
    let mut t = views::sample_take(path.to_str().unwrap(), &["M", "N"]);
    t.end_frame = end_frame;
    t.frame_rate = rate;
    for p in &mut t.trajectories[1].xyz {
        p[0] += 0.05;
    }
    t
}

/// The file view `k` is reading for its overlay arrives as `take`; two frames.
pub(super) fn overlay_arrive_as(ctx: &egui::Context, app: &mut TakViewerApp, k: usize, take: tak_core::tak::Take) {
    overlay_arrive_at(ctx, app, k, 0, take);
}

pub(super) fn overlay_arrive_at(ctx: &egui::Context, app: &mut TakViewerApp, k: usize, index: usize, take: tak_core::tak::Take) {
    let tx = app.views[k].overlay_loads[index].as_mut().expect("an overlay being read").held.take().expect("a held overlay load");
    tx.send(views::LoadMsg::Markers(Ok((tak_core::view_data::ViewData::build(take), vec![])))).unwrap();
    frame_with(ctx, app, vec![]);
    frame_with(ctx, app, vec![]);
}

/// The overlay of view `k` arrives fitting its file (10 frames, 100 Hz).
pub(super) fn overlay_arrive(ctx: &egui::Context, app: &mut TakViewerApp, k: usize) {
    let p = app.views[k].overlay_loads[0].as_ref().expect("an overlay being read").path.clone();
    overlay_arrive_as(ctx, app, k, overlay_take(&p, 9, 100.0));
}

/// Lay `path` over the active view the way the Explorer menu does, then one frame.
pub(super) fn lay_over(ctx: &egui::Context, app: &mut TakViewerApp, path: &Path) {
    app.explorer_action(ctx, WsAction::Overlay(path.to_path_buf()));
    frame_with(ctx, app, vec![]);
}

/// (filled circles, white rings) painted around `at` (within 1 pt of the center).
pub(super) fn circles_at(out: &egui::FullOutput, at: egui::Pos2) -> (usize, usize) {
    fn walk(shape: &egui::Shape, at: egui::Pos2, found: &mut (usize, usize)) {
        match shape {
            egui::Shape::Circle(c) if c.center.distance(at) < 1.0 => {
                if c.fill != egui::Color32::TRANSPARENT {
                    found.0 += 1;
                } else if c.stroke.color == theme::OVERLAY_RING && c.stroke.width == scene::OVERLAY_RING_W {
                    found.1 += 1;
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, at, found)),
            _ => {}
        }
    }
    let mut found = (0, 0);
    out.shapes.iter().for_each(|s| walk(&s.shape, at, &mut found));
    found
}

/// Where marker `m` of view `k`'s overlay is drawn now.
pub(super) fn ring_on_screen(app: &TakViewerApp, k: usize, m: usize) -> egui::Pos2 {
    let v = &app.views[k];
    let o = v.overlays[0].as_ref().expect("an overlay");
    v.cam.view(v.scene_rect).project(o.data.markers[m].position(v.overlay_frame().unwrap()).unwrap()).unwrap().0
}

/// Where marker `m` of view `k`'s own file is drawn now (no pick check).
pub(super) fn dot_on_screen(app: &TakViewerApp, k: usize, m: usize) -> egui::Pos2 {
    let v = &app.views[k];
    let d = v.data.as_ref().unwrap();
    v.cam.view(v.scene_rect).project(d.markers[m].position(v.pb.frame).unwrap()).unwrap().0
}

/// Every shape painted, in paint order (nested lists flattened).
pub(super) fn painted(out: &egui::FullOutput) -> Vec<egui::Shape> {
    fn walk(s: &egui::Shape, all: &mut Vec<egui::Shape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, all)),
            s => all.push(s.clone()),
        }
    }
    let mut all = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut all));
    all
}

// ───────────── Plan step 9: the second file's curves dashed in the graph ─────────────

/// A sample take with markers `names` (frames 0–9, 100 Hz), all labeled but "U". `second`:
/// marker N is 5 cm further along x and has no samples at frames 4–5.
pub(super) fn pair_take(path: &Path, names: &[&str], second: bool) -> tak_core::tak::Take {
    let mut t = views::sample_take(path.to_str().unwrap(), names);
    for tr in t.trajectories.iter_mut().filter(|tr| tr.name != "U") {
        tr.kind = tak_core::tak::MarkerKind::OtherParent;
        tr.parent_uid = Some([0xAA; 16]);
    }
    if second {
        let n = t.trajectories.iter_mut().find(|tr| tr.name == "N").unwrap();
        let keep: Vec<usize> = (0..n.frames.len()).filter(|&i| !(4..=5).contains(&n.frames[i])).collect();
        n.frames = keep.iter().map(|&i| n.frames[i]).collect();
        n.xyz = keep.iter().map(|&i| [n.xyz[i][0] + 0.05, n.xyz[i][1], n.xyz[i][2]]).collect();
    }
    t
}

/// a.tak (markers M, N, U, Q) open in view 0 (held load), b.tak a stub to lay over it.
pub(super) fn pair_app(ctx: &egui::Context, dir: &Path) -> (TakViewerApp, Vec<PathBuf>) {
    pair_app_named(ctx, dir, "a.tak")
}

/// `pair_app` with the first file named `first` (a `.takm` takes Comments, a `.tak` does not).
pub(super) fn pair_app_named(ctx: &egui::Context, dir: &Path, first: &str) -> (TakViewerApp, Vec<PathBuf>) {
    let f = take_files(dir, &[first, "b.tak"]);
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app.open(ctx, f[0].clone());
    frame_with(ctx, &mut app, vec![]);
    let tx = app.views[0].held.take().expect("a held load (`hold_loads`)");
    tx.send(views::LoadMsg::Markers(Ok((tak_core::view_data::ViewData::build(pair_take(&f[0], &["M", "N", "U", "Q"], false)), vec![])))).unwrap();
    let (ctx_tx, comments_rx) = std::sync::mpsc::channel();
    ctx_tx.send(load_c(&f[0])).unwrap();
    app.views[0].comments_rx = Some(comments_rx);
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    (app, f)
}

/// Curves of the marker graph on screen: the floating one, or the first cell of GRAPH.
pub(super) fn marker_curves(app: &TakViewerApp, slot: usize) -> &graph::lanes::LaneCache {
    let view = &app.views[slot];
    if app.graph_floats() { &view.lanes } else { view.graph.markers(0).unwrap_or(&view.lanes) }
}

/// One of the ready layouts of the shape menu, in the first view.
pub(super) fn set_graph(app: &mut TakViewerApp, layout: graph::tracks::Layout) {
    app.views[0].graph.layout = Some(crate::model::graph_cells::Layout::of(layout));
}

pub(super) fn wait_marker_graph(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize) -> egui::FullOutput {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let out = frame_with(ctx, app, vec![]);
        let pass = ctx.cumulative_pass_nr() - 1;
        if marker_curves(app, slot).painted_marker_graph(pass) {
            return out;
        }
        let view = &app.views[slot];
        watchdog.pause(|| format!("view {slot} (float={}, selected={:?}, pass={pass}) marker graph: {}",
            app.settings.graph_float, view.selected, marker_curves(app, slot).marker_graph_state()));
    }
}

pub(super) fn marker_index(app: &TakViewerApp, name: &str) -> usize {
    app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.name == name).unwrap()
}

pub(super) fn takm_note(app: &TakViewerApp) -> String {
    app.takm_note.as_ref().map(|n| n.0.clone()).unwrap_or_default()
}

/// A new empty layout tab, shown. Returns its id.
pub(in crate::app) fn next_empty_tab(app: &mut TakViewerApp) -> layout_tabs::TabId {
    let previous = app.layout_tabs.active_id().unwrap();
    let next = app.layout_tabs.add(Some(LayoutRuntime::default()));
    app.layout_tabs.activate(previous);
    assert!(app.switch_layout_tab_internal(next));
    next
}
