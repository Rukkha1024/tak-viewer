//! The recordings in the status bar and their list, clicked as egui widgets.
use super::*;
use super::final_store::{start, wait};
use tak_core::takm::actions;
use egui::{Color32, Event, PointerButton, Shape};

pub(super) type Texts = Vec<(String, Rect)>;

pub(super) struct Drawn { pub texts: Texts, pub fills: Vec<(Rect, Color32, usize)>, pub lines: Vec<Rect>, pub output: egui::FullOutput }

impl Drawn {
    pub(super) fn all(&self, text: &str) -> Vec<Rect> { self.texts.iter().filter(|t| t.0 == text).map(|t| t.1).collect() }
    pub(super) fn has(&self, text: &str) -> bool { !self.all(text).is_empty() }
    pub(super) fn at(&self, text: &str) -> Rect { *self.all(text).last().unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts.iter().map(|t| &t.0).collect::<Vec<_>>())) }
    /// Texts inside an area.
    fn inside(&self, area: Rect) -> Texts { self.texts.iter().filter(|t| area.contains(t.1.center())).cloned().collect() }
    /// Texts of the open list, without those it covers.
    pub(super) fn list(&self, run: &Run) -> Texts {
        let rect = list_rect(run);
        let first = self.fills.iter().rfind(|f| f.0 == rect).expect("list background").2;
        self.texts[first..].iter().filter(|t| rect.contains(t.1.center())).cloned().collect()
    }
    pub(super) fn fill_at(&self, r: Rect) -> Color32 { self.fills.iter().filter(|f| f.0.contains_rect(r)).last().unwrap().1 }
}

/// One frame on a window of this size.
pub(super) fn draw(run: &mut Run, size: [f32; 2], events: Vec<Event>, dt: f64) -> Drawn {
    run.t += dt;
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::from(size));
    let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, time: Some(run.t), ..Default::default() };
    eframe::App::raw_input_hook(&mut run.app, &run.ctx, &mut raw);
    drawn(run.ctx.run(raw, |ctx| run.app.frame(ctx)))
}

pub(super) fn drawn(output: egui::FullOutput) -> Drawn {
    fn walk(s: &Shape, clip: Rect, texts: &mut Texts, fills: &mut Vec<(Rect, Color32, usize)>, lines: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, texts, fills, lines)),
            Shape::Text(t) if clip.intersects(t.visual_bounding_rect()) => texts.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
            Shape::Rect(r) if r.fill != Color32::TRANSPARENT => fills.push((r.rect, r.fill, texts.len())),
            Shape::LineSegment { points, .. } => lines.push(Rect::from_two_pos(points[0], points[1])),
            _ => {}
        }
    }
    let (mut texts, mut fills, mut lines) = (vec![], vec![], vec![]);
    for s in &output.shapes { walk(&s.shape, s.clip_rect, &mut texts, &mut fills, &mut lines); }
    Drawn { texts, fills, lines, output }
}

pub(super) const SIZE: [f32; 2] = [1600., 960.];
/// The items come together with Comments, or after 0.3 s without them.
pub(super) fn show(run: &mut Run) -> Drawn {
    for _ in 0..30 {
        if run.app.view().data.is_none() || run.app.view().comments.target.is_some() { break; }
        draw(run, SIZE, vec![], 1. / 60.);
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..3 { draw(run, SIZE, vec![], 1. / 60.); }
    draw(run, SIZE, vec![], 1. / 60.)
}

pub(super) fn press(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: mods(0) }
}
pub(super) fn click_at(run: &mut Run, at: Pos2) {
    draw(run, SIZE, vec![Event::PointerMoved(at)], 0.5);
    draw(run, SIZE, vec![press(at, true)], 1. / 60.);
    draw(run, SIZE, vec![press(at, false)], 1. / 60.);
}
pub(super) fn click_text(run: &mut Run, text: &str) {
    let at = show(run).at(text).center();
    click_at(run, at);
}

pub(super) fn record(path: &Path, ms: u64, complete: bool) -> String {
    let mut r = actions::Recording::open(path).unwrap();
    if complete { r.finish(0, ms, b"{}\n").unwrap(); } else { r.append(0, ms, b"{}\n").unwrap(); }
    let id = r.id().to_owned();
    std::thread::sleep(Duration::from_millis(3));
    id
}

/// `a.takm` open with these recordings, oldest first. Downloads is an empty folder.
pub(super) fn opened(root: &TempDir, made: &[(u64, bool)]) -> (Run, PathBuf, Vec<String>) {
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("a.takm");
    let ids = made.iter().map(|&(ms, whole)| record(&path, ms, whole)).collect();
    let mut run = begin(&dir, "a.takm");
    run.app.action_log.recordings.list.root = Some(root.join("logs"));
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == made.len())));
    (run, path, ids)
}

fn list_state(run: &mut Run) -> Value { run.app.live_view(&Default::default(), 0., &run.ctx).unwrap()["recording_list"].clone() }
pub(super) fn list_rect(run: &Run) -> Rect { run.app.action_log.recordings.list.rect.expect("list is open") }
pub(super) fn is_open(run: &Run) -> bool { run.app.action_log.recordings.list.open }
fn name(run: &Run, index: usize) -> String { format!("Recording {}", run.app.active_recordings().unwrap()[index].number) }
fn bar_top(run: &Run) -> f32 { let _ = run; SIZE[1] - 22. }

/// No two texts of a set touch, and every one lies in the area.
pub(super) fn tidy(texts: &Texts, area: Rect) {
    for (n, (a, r)) in texts.iter().enumerate() {
        assert!(area.expand(1.).contains_rect(*r), "{a:?} {r:?} leaves {area:?}");
        for (b, s) in &texts[n + 1..] { assert!(!r.shrink(0.5).intersects(s.shrink(0.5)), "{a:?} {r:?} over {b:?} {s:?}"); }
    }
}

#[test]
fn bar_list_place_and_rows() {
    let root = TempDir::new("bar_rows");
    let (mut run, _, _) = opened(&root, &[(185_000, true), (47_200, false), (84_000, true), (16_100, true)]);
    let before = show(&mut run);
    let button = before.at("Recordings 4");
    let comments = before.at("Comments 0");
    assert!((button.left() - comments.right() - 16.).abs() < 1.5, "{comments:?} {button:?}");
    assert!((comments.left() - before.at("100 Hz").right() - 16.).abs() < 1.5 && (before.at("100 Hz").left() - before.at("Empty").right() - 16.).abs() < 1.5);
    assert!((before.at("Watch").left() - button.right() - 7. - 14. - 4. - 19.).abs() < 1.5);
    assert_eq!(list_state(&mut run), json!({"open": false, "old_logs_open": false}));
    click_text(&mut run, "Recordings 4");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    let out = show(&mut run);
    assert_eq!(list_state(&mut run), json!({"open": true, "old_logs_open": false}));
    let rect = list_rect(&run);
    assert_eq!((rect.width(), rect.bottom()), (444., bar_top(&run) - 4.));
    assert!((rect.left() - button.left() + 6.).abs() < 1.5);
    assert_eq!(rect.height(), 14. + 22. + 4. * 24. + 9. + 22.);
    let texts = out.list(&run);
    tidy(&texts, rect);
    let names: Vec<_> = (0..4).map(|n| name(&run, n)).collect();
    assert_eq!(names, ["Recording 4", "Recording 3", "Recording 2", "Recording 1"], "the oldest keeps 1");
    let row = |n: usize| texts.iter().find(|t| t.0 == names[n]).unwrap().1;
    assert!((0..3).all(|n| (row(n + 1).center().y - row(n).center().y - 24.).abs() < 0.1), "newest on top");
    let lengths: Vec<_> = ["00:17", "01:24", "00:48", "03:05"].map(|s| out.at(s)).into();
    for (n, r) in lengths.iter().enumerate() {
        assert!((r.right() - rect.right() + 41.).abs() < 1.5, "{r:?}");
        assert!((r.center().y - row(n).center().y).abs() < 2.);
    }
    let starts: Vec<_> = texts.iter().filter(|t| t.0.starts_with("20")).map(|t| t.1).collect();
    assert_eq!(starts.len(), 4);
    assert!(starts.iter().all(|r| (r.left() - rect.right() + 31. + 170.).abs() < 1.5), "{starts:?}");
    let cut = out.at("끝이 잘렸어요");
    // The fonts of a plain test context differ in height.
    assert!((cut.center().y - row(2).center().y).abs() < 5. && cut.left() > row(2).right(), "{cut:?} {:?}", row(2));
    assert!(out.has("THIS FILE (4)") && out.has("OLD LOGS IN DOWNLOADS (0)"));
    assert_eq!(out.fill_at(row(0)), crate::ui::explorer::ACTIVE_SEL_BG);
    // The highlight follows the pointer.
    let at = row(1).center();
    let out = { draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 1. / 60.); draw(&mut run, SIZE, vec![], 1. / 60.) };
    assert_eq!(out.fill_at(row(1)), crate::ui::explorer::ACTIVE_SEL_BG);
    assert_ne!(out.fill_at(row(0)), crate::ui::explorer::ACTIVE_SEL_BG);
}

#[test]
fn bar_empty_file() {
    let root = TempDir::new("bar_empty");
    let (mut run, _, _) = opened(&root, &[]);
    assert!(!show(&mut run).has("Watch"));
    click_text(&mut run, "Recordings 0");
    let out = show(&mut run);
    let rect = list_rect(&run);
    assert_eq!(rect.height(), 14. + 22. + 50. + 9. + 22.);
    tidy(&out.list(&run), rect);
    for s in ["THIS FILE (0)", "이 파일에는 녹화가 없어요.", "View → Record my actions를 누르면 녹화를 시작해요."] { assert!(out.has(s), "{s}"); }
}

#[test]
fn bar_ways_to_open_and_close() {
    let root = TempDir::new("bar_ways");
    let (mut run, _, _) = opened(&root, &[(1000, true)]);
    let ctx = run.ctx.clone();
    run.app.quiet();
    let undo = run.app.history.undo.len();
    click_text(&mut run, "Recordings 1");
    show(&mut run);
    let first = list_rect(&run);
    click_text(&mut run, "Recordings 1");
    assert!(!is_open(&run), "the button closes it too");
    click_text(&mut run, "View");
    click_text(&mut run, "Watch a recording…");
    show(&mut run);
    assert_eq!(list_rect(&run), first, "same list in the same place");
    // Esc closes the list and nothing else.
    run.app.show_settings = true;
    show(&mut run);
    let esc = |pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: mods(0) };
    draw(&mut run, SIZE, vec![esc(true)], 1. / 60.);
    draw(&mut run, SIZE, vec![esc(false)], 1. / 60.);
    assert!(!is_open(&run) && run.app.show_settings);
    run.app.show_settings = false;
    click_text(&mut run, "Recordings 1");
    show(&mut run);
    // A click on the list itself keeps it. One beside it does not.
    let rect = list_rect(&run);
    let selected = run.app.views[0].ordered_selection();
    click_at(&mut run, rect.left_top() + egui::vec2(100., 14.));
    assert!(is_open(&run));
    assert_eq!(run.app.views[0].ordered_selection(), selected);
    click_at(&mut run, rect.right_top() + egui::vec2(60., -60.));
    assert!(!is_open(&run));
    assert!(run.app.action_log.recordings.played.is_empty());
    run.app.quiet();
    assert_eq!(run.app.history.undo.len(), undo, "no undo step");
    assert!(!run.app.views[0].marker_dirty());
    drop(ctx);
}

#[test]
fn bar_clicks_play_and_reach_the_log() {
    let root = TempDir::new("bar_play");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true), (3000, true)]);
    let old = root.join("logs").join("20260103-040506_secret_walk");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("actions.jsonl"), "{\"elapsed_ms\":1800}\n").unwrap();
    let ctx = run.ctx.clone();
    run.app.start_test_action_log(&ctx, root.join("log"));
    click_text(&mut run, "Watch");
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((path.clone(), Some(ids[2].clone()))));
    click_text(&mut run, "Recordings 3");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    let oldest = name(&run, 2);
    click_text(&mut run, &oldest);
    assert!(!is_open(&run));
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((path, Some(ids[0].clone()))));
    click_text(&mut run, "View");
    click_text(&mut run, "Watch a recording…");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    click_text(&mut run, "OLD LOGS IN DOWNLOADS (1)");
    click_text(&mut run, "secret_walk");
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((old.join("actions.jsonl"), None)));
    let log = std::fs::read_to_string(finish(&mut run)).unwrap();
    assert!(!log.contains("secret_walk"));
    // A recording can be deleted later. Its ID must not stay behind here.
    for id in &ids { assert!(!log.contains(id.as_str()), "{log}"); }
    let rows: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let numbers = |text: &str| rows.iter().filter(|r| r["kind"] == "recordings" && r["text"].as_str().is_some_and(|t| t.starts_with(text)))
        .map(|r| r.pointer("/details/data/recordings").cloned().unwrap_or_else(|| panic!("{r}"))).collect::<Vec<_>>();
    assert_eq!((numbers("Watch newest"), numbers("Watch a recording")), (vec![json!(3)], vec![json!(1), Value::Null]));
    for (text, via) in [("Watch newest recording", "button"), ("Open recordings", "button"), ("Watch a recording", "list"), ("Watch a recording", "menu"), ("Old logs", "button")] {
        assert!(rows.iter().any(|r| r["text"].as_str().unwrap_or("").starts_with(&format!("{text} [")) && r["source"]["by"] == "mouse" && r["source"]["via"] == via), "{text} {via}\n{log}");
    }
}

#[test]
fn bar_old_logs() {
    assert_eq!(bar::log_name("20260102-030405_01_walk_21"), ("01_walk_21".into(), 202601020304));
    for odd in ["check", "2026-1_a", "20260102-030405", "가나다라-마바사_x"] { assert_eq!(bar::log_name(odd).0, odd); }
    for (ms, text) in [(0, "00:00"), (1, "00:01"), (800, "00:01"), (1000, "00:01"), (11_600, "00:12"), (3_725_000, "62:05")] { assert_eq!(bar::length(ms), text); }
    let root = TempDir::new("bar_logs");
    for (dir, ms, cut) in [("20260101-020304_gait", 1600, false), ("20260103-040506_long_name_of_a_take_that_never_ends_in_this_row_at_all", 11_600, true), ("20260102-030405_sample", 800, false)] {
        let dir = root.join("logs").join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("actions.jsonl"), format!("{{\"elapsed_ms\":{ms}}}\n")).unwrap();
        if cut { std::fs::write(dir.join("incomplete"), "").unwrap(); }
    }
    let (mut run, _, _) = opened(&root, &[(17_000, true)]);
    click_text(&mut run, "Recordings 1");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    assert!(!show(&mut run).has("sample"), "folded at start");
    click_text(&mut run, "OLD LOGS IN DOWNLOADS (3)");
    let out = show(&mut run);
    assert_eq!(list_state(&mut run), json!({"open": true, "old_logs_open": true}));
    let rect = list_rect(&run);
    assert_eq!(rect.height(), 14. + 22. + 24. + 9. + 22. + 4. * 24.);
    let texts = out.list(&run);
    tidy(&texts, rect);
    assert!(out.at("sample").top() < out.at("gait").top() && out.at("gait").top() < out.at("Choose a log…").top());
    for s in ["2026-01-02 03:04", "00:12", "00:02", "끝이 잘렸어요"] { assert!(out.has(s), "{s} {texts:?}"); }
    run.ctx.data_mut(|d| d.insert_temp(egui::Id::new("test_choose_log"), root.join("other.jsonl")));
    click_text(&mut run, "Choose a log…");
    assert_eq!(run.app.action_log.recordings.played, [(root.join("other.jsonl"), None)]);
    assert!(!is_open(&run));
}

#[test]
fn bar_many_rows_scroll() {
    let root = TempDir::new("bar_many");
    let (mut run, path, ids) = opened(&root, &[(1000, true); 100]);
    click_text(&mut run, "Recordings 100");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    show(&mut run);
    let rect = list_rect(&run);
    assert!(rect.top() >= 79. && rect.bottom() <= bar_top(&run), "{rect:?}");
    let last = name(&run, 99);
    assert!(!show(&mut run).has(&last));
    for _ in 0..80 {
        draw(&mut run, SIZE, vec![Event::PointerMoved(rect.center()), Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., -200.), modifiers: mods(0) }], 1. / 60.);
    }
    let out = show(&mut run);
    assert!(rect.contains_rect(out.at(&last)));
    assert!(out.has("OLD LOGS IN DOWNLOADS (0)"));
    click_text(&mut run, &last);
    assert_eq!(run.app.action_log.recordings.played, [(path, Some(ids[0].clone()))]);
}

#[test]
fn bar_narrow_window() {
    let root = TempDir::new("bar_narrow");
    let (mut run, _, _) = opened(&root, &[(1000, true)]);
    let version = format!("TAK Viewer v{}", crate::platform::version::VERSION);
    for note in [None, Some("행동 기록을 저장할 수 없어요. 파일을 다른 프로그램이 쓰고 있어요. 파일을 닫고 다시 녹화해 주세요.")] {
        for width in (200..=1600).step_by(20) {
            let size = [width as f32, 700.];
            run.app.action_log.note = note.map(|s| (s.to_owned(), run.t));
            for _ in 0..3 { draw(&mut run, size, vec![], 0.); }
            let out = draw(&mut run, size, vec![], 0.);
            let bar = Rect::from_min_max(Pos2::new(0., 678.), Pos2::new(size[0], 700.));
            let texts = out.inside(bar);
            tidy(&texts, bar);
            let has = |s: &str| texts.iter().any(|t| t.0 == s);
            assert!(has("Recordings 1") && has("Watch"), "{width}: {texts:?}");
            assert!(texts.iter().all(|t| !t.0.is_empty()));
            if has("a.takm") { assert!(has("Comments 0"), "{width}: {texts:?}"); }
            if width >= 700 && note.is_none() { for s in ["a.takm", "Comments 0", &version] { assert!(has(s), "{width} {s}: {texts:?}"); } }
            if note.is_some() && width >= 300 { assert!(texts.iter().any(|t| t.0.starts_with("행동 기록")), "{width}: {texts:?}"); }
            // The list stays in the window.
            run.app.action_log.recordings.open(&run.ctx.clone());
            for _ in 0..3 { draw(&mut run, size, vec![], 0.); }
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::from(size));
            assert!(screen.contains_rect(list_rect(&run)), "{width}: {:?}", list_rect(&run));
            run.app.action_log.recordings.list.open = false;
        }
    }
}

#[test]
fn bar_second_file_and_none() {
    let root = TempDir::new("bar_files");
    let (mut run, path, _) = opened(&root, &[(1000, true), (1000, true)]);
    let other = path.with_file_name("b.takm");
    let id = record(&other, 5000, true);
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, other.clone());
    run.settle(mods(0));
    run.app.activate(1);
    assert!(wait(&mut run, "b", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    click_text(&mut run, "Watch");
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((other, Some(id))));
    run.app.activate(0);
    assert!(wait(&mut run, "a", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    click_text(&mut run, "Recordings 2");
    assert!(show(&mut run).has("THIS FILE (2)"));
    run.app.action_log.recordings.list.open = false;
    // A file on a server has no recordings here. The old logs stay in the View menu.
    run.app.views[0].remote = Some(crate::storage::ssh::RemoteLocation { host: "host".into(), path: "/a.takm".into() });
    let none = |run: &mut Run| {
        let out = show(run);
        assert!(!out.has("Watch") && !out.texts.iter().any(|t| t.0.starts_with("Recordings ")));
        click_text(run, "View");
        click_text(run, "Watch a recording…");
        let out = show(run);
        assert!(!out.texts.iter().any(|t| t.0.starts_with("THIS FILE")));
        assert!(out.has("여기에 녹화가 없어요.") && out.texts.iter().any(|t| t.0.starts_with("OLD LOGS")));
        tidy(&out.list(run), list_rect(run));
        run.app.action_log.recordings.list.open = false;
    };
    none(&mut run);
    run.app.views[0].remote = None;
    let dir = root.join("w");
    drop(run);
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut run = Run { ctx, app, t: 10. };
    run.app.action_log.recordings.list.root = Some(dir.join("none"));
    none(&mut run);
}

/// Record, stop, wait: the running one is no row yet, then `Watch` is white with its note.
#[test]
fn bar_while_recording_and_just_stopped() {
    let root = TempDir::new("bar_stop");
    let (mut run, path, _) = opened(&root, &[(1000, true)]);
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    // The recorder writes its first part after five seconds.
    assert!(wait(&mut run, "part", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    let out = show(&mut run);
    assert!(out.has("Recordings 2") && out.texts.iter().any(|t| t.0.starts_with("● Recording 0")), "red sign, counted from its first part");
    assert_eq!(out.fill_at(out.at("Watch")), crate::ui::explorer::BUTTON_BG);
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "stop", |a| a.action_log.recordings.saved.is_some() && a.active_recordings().is_some_and(|r| r.len() == 2 && r[0].complete)));
    const NOTE: &str = "녹화를 이 파일에 저장했어요.";
    let out = show(&mut run);
    assert!(out.has("Recordings 2"));
    assert_eq!(out.fill_at(out.at("Watch")), Color32::WHITE);
    assert!((out.at(NOTE).left() - out.at("Watch").right() - 7. - 10.).abs() < 1.5);
    let out = draw(&mut run, SIZE, vec![], 13.);
    assert!(!out.has(NOTE));
    assert_eq!(out.fill_at(out.at("Watch")), crate::ui::explorer::BUTTON_BG);
    click_text(&mut run, "Watch");
    let id = actions::list(&path).unwrap()[0].id.clone();
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((path, Some(id))));
}

#[test]
fn bar_after_save_as() {
    let root = TempDir::new("bar_as");
    let (mut run, path, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    assign(&mut run, 0, 0, 1);
    let save = |run: &mut Run, to: &Path| {
        let pick = to.to_owned();
        let c = run.ctx.clone();
        run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
        assert!(wait(run, "save as", |a| !a.marker_saving(0)));
        assert!(wait(run, "stop", |a| a.action_log.finishing_paths().next().is_none() && a.active_recordings().is_some()));
    };
    let new = path.with_file_name("new.takm");
    save(&mut run, &new);
    let id = actions::list(&path).unwrap()[0].id.clone();
    let count = actions::list(&new).unwrap().len();
    println!("recordings in the new file: {count}");
    assert_eq!(count, 0, "saved before the first part");
    assert!(show(&mut run).has("Recordings 0"));
    click_text(&mut run, "Watch");
    let played = |run: &mut Run| {
        let (p, i) = run.app.action_log.recordings.played.pop().unwrap();
        (std::fs::canonicalize(p).unwrap(), i)
    };
    let want = (std::fs::canonicalize(&path).unwrap(), Some(id.clone()));
    assert_eq!(played(&mut run), want);
    click_text(&mut run, "Recordings 0");
    assert!(wait(&mut run, "rows", |a| !a.action_log.recordings.list.previous.is_empty()));
    let out = show(&mut run);
    assert!(out.has("PREVIOUS FILE (1) · a.takm"));
    let row = out.texts.iter().find(|t| t.0.starts_with("Recording ") && list_rect(&run).contains(t.1.center())).unwrap().1;
    click_at(&mut run, row.center());
    assert_eq!(played(&mut run), want);
    // Once more under another name, then a recording of its own.
    assign(&mut run, 0, 2, 3);
    save(&mut run, &path.with_file_name("newer.takm"));
    click_text(&mut run, "Watch");
    assert_eq!(played(&mut run), want);
    let own = record(&path.with_file_name("newer.takm"), 1000, true);
    assert!(wait(&mut run, "own", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    click_text(&mut run, "Watch");
    assert_eq!(run.app.action_log.recordings.played.pop().unwrap().1, Some(own));
}

/// Record in one file, stop while another is shown. The open list follows the shown file.
#[test]
fn bar_note_names_the_other_file() {
    let root = TempDir::new("bar_note");
    let (mut run, path, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    let other = path.with_file_name("b.takm");
    for _ in 0..2 { record(&other, 1000, true); }
    run.app.open_side(&ctx, other);
    run.settle(mods(0));
    run.app.activate(0);
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    run.app.activate(1);
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "stop", |a| a.action_log.recordings.saved.is_some() && a.active_recordings().is_some()));
    let out = show(&mut run);
    assert_eq!(out.fill_at(out.at("Watch")), crate::ui::explorer::BUTTON_BG, "white only beside its own file");
    assert!(out.has("Recordings 2") && out.has("녹화를 a.takm에 저장했어요.") && !out.has(bar::SAVED_HERE));
    click_text(&mut run, "Recordings 2");
    run.app.activate(0);
    assert!(!draw(&mut run, SIZE, vec![], 1. / 60.).has("THIS FILE (2)"), "rows of the other file");
    assert!(wait(&mut run, "a", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let out = show(&mut run);
    assert!(is_open(&run) && out.has("THIS FILE (1)") && out.has(bar::SAVED_HERE));
    assert_eq!(out.fill_at(out.at("Watch")), Color32::WHITE);
}

/// White `Watch` and the note come in the same frame. So does the count, unless a first part of the
/// recording was in the list before.
#[test]
fn bar_stop_changes_all_at_once() {
    let root = TempDir::new("bar_once");
    let (mut run, _, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    for (n, long) in [(0, false), (1, true)] {
        let what = format!("recording {}", n + 1);
        run.app.toggle_action_log(&ctx);
        if long { assert!(wait(&mut run, "part", |a| a.active_recordings().is_some_and(|r| r.len() == n + 1))); }
        else { assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some())); }
        run.app.toggle_action_log(&ctx);
        let begun = Instant::now();
        let mut last = begun;
        loop {
            // The note waits two seconds for the row. Real ones, a slow machine needs them.
            let now = Instant::now();
            let out = draw(&mut run, SIZE, vec![], (now - last).as_secs_f64());
            last = now;
            let (old, new) = (out.has(&format!("Recordings {n}")), out.has(&format!("Recordings {}", n + 1)));
            let white = out.has("Watch") && out.fill_at(out.at("Watch")) == Color32::WHITE;
            assert!(old != new && white == out.has(bar::SAVED_HERE) && new == (white || long), "{what}: old {old} new {new} white {white}");
            assert!(!out.has("끝이 잘렸어요"));
            if white { break; }
            assert!(begun.elapsed().as_secs() < 20, "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    // A file that cannot be read does not hold the note for good.
    run.app.action_log.recordings.settling = Some("f".repeat(48));
    assert!(!draw(&mut run, SIZE, vec![], 1.).has(bar::SAVED_HERE));
    draw(&mut run, SIZE, vec![], 1.5);
    assert!(draw(&mut run, SIZE, vec![], 1. / 60.).has(bar::SAVED_HERE));
}

/// Another window goes on recording into the same file.
#[test]
fn bar_watch_takes_the_finished_one() {
    let root = TempDir::new("bar_two");
    let (mut run, path, ids) = opened(&root, &[(1000, true)]);
    let mut other = actions::Recording::open(&path).unwrap();
    other.append(0, 5000, b"{}\n").unwrap();
    assert!(wait(&mut run, "two", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    click_text(&mut run, "Watch");
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((path, Some(ids[0].clone()))));
}

/// The new file only has the older recording. The one just made is in the old file.
#[test]
fn bar_early_save_as_with_an_older_recording() {
    let root = TempDir::new("bar_early");
    let (mut run, path, _) = opened(&root, &[(1000, true)]);
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    assign(&mut run, 0, 0, 1);
    let pick = path.with_file_name("new.takm");
    run.app.save_markers_to(&ctx, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    assert!(wait(&mut run, "save as", |a| !a.marker_saving(0)));
    assert!(wait(&mut run, "stop", |a| a.action_log.finishing_paths().next().is_none() && a.active_recordings().is_some()));
    click_text(&mut run, "Watch");
    let (played, id) = run.app.action_log.recordings.played.pop().unwrap();
    assert_eq!(std::fs::canonicalize(played).unwrap(), std::fs::canonicalize(&path).unwrap());
    assert_eq!(id, Some(actions::list(&path).unwrap()[0].id.clone()));
}

/// Pointer on `Watch` until its text comes, then a click. Before any other click: in this frame
/// loop no item, `Comments` neither, shows its text after one.
fn hover_then_click(run: &mut Run) -> (String, (PathBuf, Option<String>)) {
    let at = show(run).at("Watch").center();
    let before: Vec<_> = show(run).texts.into_iter().map(|t| t.0).collect();
    draw(run, SIZE, vec![Event::PointerMoved(at)], 0.1);
    for _ in 0..70 { draw(run, SIZE, vec![], 1. / 60.); }
    let new: Vec<_> = show(run).texts.into_iter().map(|t| t.0).filter(|t| !before.contains(t)).collect();
    assert_eq!(new.len(), 1, "{new:?}");
    click_at(run, at);
    (new[0].clone(), run.app.action_log.recordings.played.pop().unwrap())
}

#[test]
fn bar_hover_names_what_plays() {
    let start = |run: &Run, n: usize| stamp_text(run.app.active_recordings().unwrap()[n].start);
    let root = TempDir::new("bar_hover");
    let (mut run, path, ids) = opened(&root, &[(61_000, true), (16_100, false)]);
    let want = format!("Recording 1 · {} · 01:01", start(&run, 1));
    assert_eq!(hover_then_click(&mut run), (want, (path, Some(ids[0].clone()))));
    // Only a cut one: it says so.
    let root = TempDir::new("bar_hover_cut");
    let (mut run, path, ids) = opened(&root, &[(5000, false)]);
    let want = format!("Recording 1 · {} · 00:05 · 끝이 잘렸어요", start(&run, 0));
    assert_eq!(hover_then_click(&mut run), (want, (path, Some(ids[0].clone()))));
    // The old file after Save As.
    let root = TempDir::new("bar_hover_old");
    let (mut run, path, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    let pick = path.with_file_name("new.takm");
    assign(&mut run, 0, 0, 1);
    run.app.save_markers_to(&ctx, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    assert!(wait(&mut run, "save as", |a| !a.marker_saving(0)));
    assert!(wait(&mut run, "stop", |a| a.action_log.finishing_paths().next().is_none() && a.newest_recording().is_some()));
    let made = catalog::read(&path).unwrap().remove(0);
    let (tip, (file, id)) = hover_then_click(&mut run);
    assert_eq!(tip, format!("a.takm · {}", stamp_text(made.start)));
    assert_eq!((std::fs::canonicalize(file).unwrap(), id), (std::fs::canonicalize(&path).unwrap(), Some(made.id)));
}

/// Another window's part comes later in the file. This window's own finished one plays, in white.
#[test]
fn bar_white_watch_is_the_saved_one() {
    let root = TempDir::new("bar_white");
    let (mut run, path, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "part", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let own = run.app.active_recordings().unwrap()[0].id.clone();
    let mut other = actions::Recording::open(&path).unwrap();
    other.append(0, 5000, b"{}\n").unwrap();
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "stop", |a| a.action_log.recordings.saved.is_some() && a.active_recordings().is_some_and(|r| r.len() == 2 && r[1].complete)));
    let out = show(&mut run);
    assert_eq!(out.fill_at(out.at("Watch")), Color32::WHITE);
    click_text(&mut run, "Watch");
    assert_eq!(run.app.action_log.recordings.played.pop(), Some((path, Some(own))));
    // The other one ends too: now it is the newest, and not what this window just saved.
    other.finish(1, 9000, b"").unwrap();
    assert!(wait(&mut run, "other", |a| a.active_recordings().is_some_and(|r| r[0].complete)));
    let out = show(&mut run);
    assert_eq!(out.fill_at(out.at("Watch")), crate::ui::explorer::BUTTON_BG);
}

/// Rows read once are there in the first frame after a view change, and never the other file's.
#[test]
fn bar_no_blink_between_views() {
    let root = TempDir::new("bar_blink");
    let (mut run, path, _) = opened(&root, &[(1000, true), (1000, true)]);
    let other = path.with_file_name("b.takm");
    record(&other, 5000, true);
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, other);
    // Never read before: nothing until its own rows are here.
    let begun = Instant::now();
    while run.app.active != 1 || run.app.active_recordings().is_none() {
        run.app.activate(1);
        let ready = run.app.views[1].data.is_some();
        let out = draw(&mut run, SIZE, vec![], 1. / 60.);
        assert!(!out.has("Recordings 2"), "rows of the other file, loaded {ready}");
        assert!(begun.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(show(&mut run).has("Recordings 1"));
    // This is about the rows. A view whose Comments are not read yet has no items for 0.3 s, and that
    // again each time it is shown.
    assert!(wait(&mut run, "comments", |a| a.views[..2].iter().all(|v| v.comments.target.is_some())));
    for n in 0..20 {
        run.app.activate(n % 2);
        for _ in 0..3 {
            let out = draw(&mut run, SIZE, vec![], 1. / 60.);
            assert!(out.has(["Recordings 2", "Recordings 1"][n % 2]) && out.has("Watch"), "{n}");
        }
    }
    // Neither while a save gives the file a new stamp.
    run.app.activate(0);
    assign(&mut run, 0, 0, 1);
    run.app.save_markers(&ctx, 0, false, false);
    let mut frames = 0;
    while run.app.marker_saving(0) || frames < 200 {
        assert!(draw(&mut run, SIZE, vec![], 1. / 60.).has("Recordings 2"), "frame {frames}");
        frames += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!run.app.views[0].marker_dirty());
}

/// Comments of one view take long. Its items stay when it is shown again.
#[test]
fn bar_no_blink_while_comments_are_read() {
    let root = TempDir::new("bar_blink_late");
    let (mut run, path, _) = opened(&root, &[(1000, true), (1000, true)]);
    assert!(wait(&mut run, "a", |a| a.views[0].comments.target.is_some()));
    let other = path.with_file_name("b.takm");
    record(&other, 5000, true);
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, other);
    run.settle(mods(0));
    run.app.activate(1);
    assert!(wait(&mut run, "b", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let (_never, rx) = std::sync::mpsc::channel();
    run.app.views[1].comments.target = None;
    run.app.views[1].comments_rx = Some(rx);
    for _ in 0..30 { draw(&mut run, SIZE, vec![], 1. / 60.); }
    for n in 0..6 {
        run.app.activate(n % 2);
        for _ in 0..3 { assert!(draw(&mut run, SIZE, vec![], 1. / 60.).has(["Recordings 2", "Recordings 1"][n % 2]), "{n}"); }
    }
}

/// A TAK with a TAKM of the same name: its own, one of another take, and one that cannot be read.
#[test]
fn bar_tak_beside_a_takm() {
    let root = TempDir::new("bar_tak");
    for case in ["own", "renamed", "other", "one_byte", "broken"] {
        let dir = root.join(case);
        std::fs::create_dir_all(&dir).unwrap();
        let (tak, takm) = (dir.join("walk.tak"), dir.join("walk.takm"));
        std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
        match case {
            "own" => { tak_core::takm::convert(&tak, None).unwrap(); }
            "renamed" => {
                let old = dir.join("before.tak");
                std::fs::rename(&tak, &old).unwrap();
                std::fs::rename(tak_core::takm::convert(&old, None).unwrap().out, &takm).unwrap();
                std::fs::rename(&old, &tak).unwrap();
            }
            "one_byte" => {
                tak_core::takm::convert(&tak, None).unwrap();
                let mut raw = std::fs::read(&tak).unwrap();
                *raw.last_mut().unwrap() ^= 1;
                std::fs::write(&tak, raw).unwrap();
            }
            "other" => { tak_core::takm::write(&mut std::fs::File::create(&takm).unwrap(), &tak_core::sample_tak::sample_tak_for_legs(), "walk.tak", "").unwrap(); }
            _ => std::fs::write(&takm, b"no recording at all").unwrap(),
        }
        if case != "broken" { record(&takm, 1000, true); }
        let mut run = begin(&dir, "walk.tak");
        run.app.action_log.recordings.list.root = Some(root.join("none"));
        assert!(wait(&mut run, case, |a| a.active_rows().is_some()));
        let out = show(&mut run);
        match case {
            "own" | "renamed" => {
                assert!(out.has("Recordings 1") && out.has("Watch"), "{case}");
                // The recorder asks the same.
                assert!(start(&mut run), "{case}: {:?}", run.app.takm_note);
                assert_eq!(run.app.view().path(), Some(takm.as_path()));
            }
            "other" | "one_byte" => assert!(out.has("Recordings 0") && !out.has("Watch")),
            _ => {
                assert!(!out.has("Watch") && !out.texts.iter().any(|t| t.0.starts_with("Recordings ")));
                click_text(&mut run, "View");
                click_text(&mut run, "Watch a recording…");
                let out = show(&mut run);
                assert!(out.has("녹화를 읽을 수 없어요.") && out.has("파일이 손상됐거나 다른 프로그램이 쓰고 있어요.") && !out.has("녹화를 읽고 있어요."));
                tidy(&out.list(&run), list_rect(&run));
                // Whole again: the rows come by themselves.
                std::fs::remove_file(&takm).unwrap();
                tak_core::takm::convert(&tak, None).unwrap();
                record(&takm, 1000, true);
                assert!(wait(&mut run, "repaired", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
            }
        }
    }
}

#[test]
#[ignore = "synthetic late worker guard"]
fn late_workers_first_click() {
    use crate::platform::work_queue::late;
    let root = TempDir::new("late_workers");
    let dir = root.join("w");
    takes(&dir);
    record(&dir.join("a.takm"), 1000, true);
    let seed = late::seed();
    {
        let ctx = egui::Context::default();
        let app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
        let mut run = Run { ctx, app, t: 10. };
        run.app.action_log.recordings.list.root = Some(root.join("logs"));
        let start = Instant::now();
        let next = |run: &mut Run, events| {
            assert!(start.elapsed().as_secs() < 20, "waiting for bar, seed={seed}");
            std::thread::sleep(Duration::from_millis(1));
            draw(run, SIZE, events, 1. / 60.)
        };
        let mut point = None;
        loop {
            let out = next(&mut run, vec![]);
            if seed == 0 { break; }
            if seed == 6 {
                assert!(!out.has("Recordings 1"));
                if out.has("Comments 0") { break; }
            } else if out.has("Recordings 1") {
                assert!(!out.has("Comments 0"));
                let at = out.at("Recordings 1").center();
                next(&mut run, vec![Event::PointerMoved(at)]);
                point = Some(at);
                break;
            }
        }
        // Let the other reply through. Keep the original pointer position for the click.
        late::release();
        let (at, after) = loop {
            let out = next(&mut run, vec![]);
            if out.has("Recordings 1") && run.app.view().comments.target.is_some() {
                let now = out.at("Recordings 1").center();
                break (point.unwrap_or(now), now);
            }
        };
        next(&mut run, vec![Event::PointerMoved(at), press(at, true)]);
        next(&mut run, vec![press(at, false)]);
        eprintln!("seed={seed} before={at:?} after={after:?} open={}", is_open(&run));
        assert!(is_open(&run), "lost first click: seed={seed} {at:?} -> {after:?}");
        assert_eq!(at, after, "button moved under pointer: seed={seed}");
    }
}

/// The first click counts, from the first frame that shows the item, however press and release fall.
#[test]
fn bar_first_click_opens() {
    let root = TempDir::new("bar_first");
    let dir = root.join("w");
    takes(&dir);
    for _ in 0..3 { record(&dir.join("a.takm"), 1000, true); }
    for frames_before in [0, 1, 5] {
        for apart in [0, 1, 4] {
            for step in [0., 1. / 60., 0.4] {
                let what = format!("{frames_before} before, {apart} apart, {step} s");
                let ctx = egui::Context::default();
                let app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
                let mut run = Run { ctx, app, t: 10. };
                run.app.action_log.recordings.list.root = Some(root.join("logs"));
                let begun = Instant::now();
                let at = loop {
                    let out = draw(&mut run, SIZE, vec![], 1. / 60.);
                    if let Some(r) = out.all("Recordings 3").first() { break r.center(); }
                    assert!(begun.elapsed().as_secs() < 20, "{what}");
                    std::thread::sleep(Duration::from_millis(1));
                };
                for _ in 0..frames_before { draw(&mut run, SIZE, vec![], 1. / 60.); }
                if apart == 0 {
                    draw(&mut run, SIZE, vec![Event::PointerMoved(at), press(at, true), press(at, false)], step);
                } else {
                    draw(&mut run, SIZE, vec![Event::PointerMoved(at), press(at, true)], step);
                    for _ in 1..apart { draw(&mut run, SIZE, vec![], 1. / 60.); }
                    draw(&mut run, SIZE, vec![press(at, false)], step);
                }
                assert!(is_open(&run), "{what}");
                for _ in 0..30 { draw(&mut run, SIZE, vec![], 1. / 60.); std::thread::sleep(Duration::from_millis(1)); }
                assert!(is_open(&run) && show(&mut run).has("THIS FILE (3)"), "closed again: {what}");
            }
        }
    }
}

/// The same with Comments that are read late: before, between and after press and release, or never.
/// 1,620 first clicks that move and press in one frame, 1,620 that press in the next. None lost.
#[test]
fn bar_first_click_with_late_comments() {
    let counts = tak_core::test_support::lanes(6, |lane| {
        let root = TempDir::new("bar_late");
        let dir = root.join("w");
        takes(&dir);
        for _ in 0..3 { record(&dir.join("a.takm"), 1000, true); }
        let (mut clicks, mut lost, mut waited, mut came) = (0, vec![], 0, 0);
        for round in (0..120).filter(|r| r % 6 == lane) {
            let moves_first = round >= 60;
            for (frames_before, apart, step) in [0, 1, 5].into_iter().flat_map(|f| [0, 1, 4].into_iter().flat_map(move |a| [0., 1. / 60., 0.4].map(|s| (f, a, s)))) {
                let ctx = egui::Context::default();
                let app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
                let mut run = Run { ctx, app, t: 10. };
                run.app.action_log.recordings.list.root = Some(root.join("logs"));
                // Frames from the first one that knows the recordings to the one that gets the Comments.
                // `Comments …` comes after 0.3 s, which is 18 frames.
                let mut late = [0, 1, 2, 5, 10, 17, 18, 19, 20, 22, 25, usize::MAX][round / 6 % 10 + usize::from(round % 7 == 0) * 2];
                let (mut held, mut never) = (None, None);
                let mut places = vec![];
                let mut frame = |run: &mut Run, events: Vec<Event>, dt: f64| {
                    let view = &mut run.app.views[0];
                    if held.is_none() && never.is_none() {
                        held = view.comments_rx.take();
                        if held.is_some() { let (tx, rx) = std::sync::mpsc::channel(); never = Some(tx); view.comments_rx = Some(rx); }
                    }
                    if run.app.active_recordings().is_some() {
                        if late == 0 { if let Some(rx) = held.take() { run.app.views[0].comments_rx = Some(rx); } }
                        late = late.saturating_sub(usize::from(late != usize::MAX));
                    }
                    let out = draw(run, SIZE, events, dt);
                    let at = out.all("Recordings 3").first().copied();
                    if let Some(r) = at { places.push((r, out.at("Watch"), out.has("Comments …"))); }
                    at
                };
                let begun = Instant::now();
                let at = loop {
                    if let Some(r) = frame(&mut run, vec![], 1. / 60.) { break r.center(); }
                    assert!(begun.elapsed().as_secs() < 20);
                    std::thread::sleep(Duration::from_millis(1));
                };
                for _ in 0..frames_before { frame(&mut run, vec![], 1. / 60.); }
                if moves_first { frame(&mut run, vec![Event::PointerMoved(at)], 1. / 60.); }
                let arrived = Event::PointerMoved(at);
                if apart == 0 {
                    frame(&mut run, vec![arrived, press(at, true), press(at, false)], step);
                } else {
                    frame(&mut run, vec![arrived, press(at, true)], step);
                    for _ in 1..apart { frame(&mut run, vec![], 1. / 60.); }
                    frame(&mut run, vec![press(at, false)], step);
                }
                clicks += 1;
                if !is_open(&run) { lost.push((round, frames_before, apart, step)); }
                for _ in 0..12 { frame(&mut run, vec![], 1. / 60.); }
                // From the frame before the pointer came.
                let under = &places[frames_before..];
                assert!(under.iter().all(|p| (p.0, p.1) == (under[0].0, under[0].1)), "moved: {under:?}");
                // Its threads hold lock files while they wait. On a slow disk those of a thousand windows
                // are more than a process may open.
                while run.app.views[0].comments.id_rx.is_some() { draw(&mut run, SIZE, vec![], 1. / 60.); std::thread::sleep(Duration::from_millis(1)); }
                waited += usize::from(places[0].2);
                came += usize::from(places[0].2 && !places.last().unwrap().2);
            }
        }
        (clicks, lost, waited, came)
    });
    println!("{counts:?}");
    assert_eq!(counts.iter().map(|c| c.0).sum::<usize>(), 3240);
    let lost: Vec<_> = counts.iter().flat_map(|c| &c.1).collect();
    assert!(lost.is_empty(), "{} lost: {lost:?}", lost.len());
    assert!(counts.iter().map(|c| c.2).sum::<usize>() > 500 && counts.iter().map(|c| c.3).sum::<usize>() > 300, "Comments did come late: {counts:?}");
}

fn bar_texts(run: &mut Run, size: [f32; 2], events: Vec<Event>) -> Texts {
    draw(run, size, events, 0.);
    draw(run, size, vec![], 0.);
    let area = Rect::from_min_max(Pos2::new(0., size[1] - 22.), Pos2::new(size[0], size[1]));
    let texts = draw(run, size, vec![], 0.).inside(area);
    tidy(&texts, area);
    texts
}

fn left_of(texts: &Texts, text: &str) -> Option<f32> { texts.iter().find(|t| t.0 == text).map(|t| t.1.left()) }

/// 16 between the texts up to `Recordings N`, as in v0.137.0.
fn normal(texts: &Texts) {
    let end = texts.iter().position(|t| t.0.starts_with("Recordings ")).expect("in the bar");
    // The ink of `…` ends 2 before its room.
    for pair in texts[..=end].windows(2) { assert!((pair[1].1.left() - pair[0].1.right() - 16.).abs() < 3., "{texts:?}"); }
    assert!((texts[0].1.left() - 10.).abs() < 1.5, "{texts:?}");
}

/// Under the pointer nothing that comes or goes by itself moves the two items. Away from it the bar
/// has its normal spacing in the same state, without a gap.
#[test]
fn bar_items_keep_their_place() {
    let root = TempDir::new("bar_place");
    let (mut run, _, _) = opened(&root, &[(1000, true)]);
    assert!(wait(&mut run, "comments", |a| a.views[0].comments.target.is_some()));
    let target = run.app.views[0].comments.target.clone();
    let t = run.t;
    let states: Vec<(&str, Box<dyn Fn(&mut TakViewerApp)>)> = vec![
        ("refused", Box::new(|a| a.views[0].comments.target = Some(Err("읽을 수 없어요.".into())))),
        ("saving", Box::new(|a| a.views[0].comments.pending = 1)),
        ("saved", Box::new(move |a| a.views[0].comments.saved_at = Some(t))),
        ("not saved", Box::new(|a| a.views[0].comments.failed = Some("디스크가 가득 찼어요.".into()))),
        ("short note", Box::new(move |a| a.takm_note = Some(("짧아요.".into(), t)))),
        ("long note", Box::new(move |a| a.takm_note = Some(("행동 기록을 저장할 수 없어요. 파일을 다른 프로그램이 쓰고 있어요. 파일을 닫고 다시 녹화해 주세요.".into(), t)))),
        ("progress", Box::new(|a| a.views[0].set_take_progress(crate::storage::take_progress::State(Some(1)), 0))),
        ("update", Box::new(|a| a.updater.set_updating(true))),
    ];
    let clear = |a: &mut TakViewerApp| {
        let c = &mut a.views[0].comments;
        (c.target, c.pending, c.saved_at, c.failed) = (target.clone(), 0, None, None);
        a.takm_note = None;
        a.views[0].set_take_progress(crate::storage::take_progress::State(Some(0)), 0);
        a.updater.set_updating(false);
    };
    let mut shorter = 0;
    for width in (200..=1600).step_by(20) {
        let size = [width as f32, 700.];
        clear(&mut run.app);
        let plain = bar_texts(&mut run, size, vec![Event::PointerGone]);
        normal(&plain);
        let x = |t: &Texts| (left_of(t, "Recordings 1"), left_of(t, "Watch"));
        for (what, set) in &states {
            clear(&mut run.app);
            let first = bar_texts(&mut run, size, vec![Event::PointerGone]);
            assert_eq!(first, plain, "{width} {what}: back to the same");
            let at = Pos2::new(left_of(&plain, "Recordings 1").unwrap() + 20., 690.);
            draw(&mut run, size, vec![Event::PointerMoved(at)], 0.);
            set(&mut run.app);
            // The change is there in the first frame that has the pointer, too.
            let held = bar_texts(&mut run, size, vec![]);
            assert_eq!(x(&held), x(&plain), "{width} {what}: {held:?}");
            let away = bar_texts(&mut run, size, vec![Event::PointerGone]);
            normal(&away);
            shorter += usize::from(held != away);
            // It was cleared while the pointer is there: the same place again.
            draw(&mut run, size, vec![Event::PointerMoved(Pos2::new(x(&away).0.unwrap() + 20., 690.))], 0.);
            clear(&mut run.app);
            assert_eq!(x(&bar_texts(&mut run, size, vec![])), x(&away), "{width} {what} ends");
        }
    }
    assert!(shorter > 200, "{shorter}");
}

/// Another file: its own layout at once, but not between press and release. Another width too. The
/// open list holds the place without the pointer, and texts stay true for as long as it takes.
#[test]
fn bar_place_ends_with_the_file_or_the_window() {
    let root = TempDir::new("bar_ends");
    let (mut run, path, _) = opened(&root, &[(1000, true); 9]);
    let other = path.with_file_name("a_much_longer_name_than_that.takm");
    std::fs::copy(&path, &other).unwrap();
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, other);
    run.settle(mods(0));
    run.app.activate(1);
    assert!(wait(&mut run, "b", |a| a.active_recordings().is_some_and(|r| r.len() == 9) && a.views[1].comments.target.is_some()));
    let place = |run: &mut Run, events| left_of(&bar_texts(run, SIZE, events), "Recordings 9").unwrap();
    let long = place(&mut run, vec![Event::PointerGone]);
    run.app.activate(0);
    let short = place(&mut run, vec![Event::PointerGone]);
    assert!(long > short + 100.);
    let at = Pos2::new(short + 10., 950.);
    assert_eq!(place(&mut run, vec![Event::PointerMoved(at)]), short);
    run.app.activate(1);
    assert_eq!(place(&mut run, vec![]), long, "another file");
    run.app.activate(0);
    assert_eq!(place(&mut run, vec![Event::PointerMoved(at)]), short);
    draw(&mut run, SIZE, vec![press(at, true)], 0.);
    run.app.activate(1);
    assert_eq!(place(&mut run, vec![]), short, "the button is down");
    draw(&mut run, SIZE, vec![press(at, false)], 0.);
    assert!(is_open(&run));
    run.app.action_log.recordings.list.open = false;
    run.app.activate(0);
    place(&mut run, vec![Event::PointerGone]);

    // Hours later the number is right, `Watch` stands where it was.
    let watch = |run: &mut Run| left_of(&bar_texts(run, SIZE, vec![]), "Watch").unwrap();
    draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 0.);
    let before = watch(&mut run);
    record(&path, 1000, true);
    assert!(wait(&mut run, "ten", |a| a.active_recordings().is_some_and(|r| r.len() == 10)));
    // `wait` draws a window of another size.
    bar_texts(&mut run, SIZE, vec![Event::PointerGone]);
    assert!(watch(&mut run) > before + 3.);

    // The open list holds the place. The pointer is on the list, not on the bar.
    click_text(&mut run, "Recordings 10");
    let x = left_of(&bar_texts(&mut run, SIZE, vec![Event::PointerMoved(Pos2::new(700., 300.))]), "Recordings 10").unwrap();
    run.app.updater.set_updating(true);
    let texts = bar_texts(&mut run, SIZE, vec![]);
    assert_eq!(left_of(&texts, "Recordings 10"), Some(x));
    run.app.action_log.recordings.list.open = false;
    let texts = bar_texts(&mut run, SIZE, vec![]);
    assert!(left_of(&texts, "Recordings 10").unwrap() > x + 40. && texts.iter().any(|t| t.0 == "Updating…"));
    normal(&texts);
    // A narrower window while the pointer is there.
    bar_texts(&mut run, SIZE, vec![Event::PointerMoved(Pos2::new(x + 10., 950.))]);
    for width in [600., 400., 260.] { normal(&bar_texts(&mut run, [width, 960.], vec![])); }
}

/// More or fewer texts on their left while the button is down: `Recordings N` and `Watch` have IDs of
/// their own, so the click is still theirs.
#[test]
fn bar_click_survives_other_texts() {
    let root = TempDir::new("bar_ids");
    let (mut run, path, ids) = opened(&root, &[(1000, true)]);
    assert!(wait(&mut run, "comments", |a| a.views[0].comments.target.is_some()));
    for (item, more) in [("Recordings 1", true), ("Watch", true), ("Recordings 1", false), ("Watch", false)] {
        let texts = |run: &mut Run, more: bool| {
            let t = run.t;
            // Longer than the room: the name is cut, which takes another widget.
            run.app.views[0].set_take_progress(crate::storage::take_progress::State(Some(i64::from(more))), 0);
            run.app.updater.set_updating(more);
            run.app.takm_note = more.then(|| ("짧아요.".into(), t));
        };
        texts(&mut run, !more);
        draw(&mut run, SIZE, vec![Event::PointerGone], 0.5);
        let at = show(&mut run).at(item).center();
        draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 0.);
        draw(&mut run, SIZE, vec![press(at, true)], 0.);
        texts(&mut run, more);
        for _ in 0..2 { draw(&mut run, SIZE, vec![], 0.); }
        draw(&mut run, SIZE, vec![press(at, false)], 0.);
        if item == "Watch" { assert_eq!(run.app.action_log.recordings.played.pop(), Some((path.clone(), Some(ids[0].clone()))), "{more}"); }
        else { assert!(is_open(&run), "{more}"); run.app.action_log.recordings.list.open = false; }
    }
}

/// The replay shows the bar and the list of that moment, not what the file holds today.
#[test]
fn bar_replay_shows_the_recorded_moment() {
    let root = TempDir::new("bar_replay");
    let logs = root.join("logs").join("20260103-040506_secret_walk");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("actions.jsonl"), "{\"elapsed_ms\":1800}\n").unwrap();
    let (mut run, path, _) = opened(&root, &[]);
    let ctx = run.ctx.clone();
    let moment = |run: &mut Run| {
        for _ in 0..4 { draw(run, SIZE, vec![], 1. / 60.); std::thread::sleep(Duration::from_millis(30)); }
        let ms = run.app.action_log.elapsed().unwrap().as_millis() as u64;
        std::thread::sleep(Duration::from_millis(60));
        ms
    };
    run.app.toggle_action_log(&ctx);
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    let none = moment(&mut run);
    record(&path, 2000, true);
    assert!(wait(&mut run, "one", |a| a.active_recordings().is_some_and(|r| r.iter().any(|r| r.elapsed_ms == 2000))));
    let one = moment(&mut run);
    click_text(&mut run, "Recordings 1");
    assert!(wait(&mut run, "logs", |a| a.action_log.recordings.list.logs.is_some()));
    let list = moment(&mut run);
    click_text(&mut run, "OLD LOGS IN DOWNLOADS (1)");
    let old = moment(&mut run);
    let rect = list_rect(&run);
    finish(&mut run);
    let own = actions::list(&path).unwrap().into_iter().find(|r| r.elapsed_ms != 2000).unwrap().id;
    let raw = String::from_utf8(actions::read(&path, &own).unwrap()).unwrap();
    assert!(!raw.contains("secret_walk"));
    for _ in 0..3 { record(&path, 9000, true); }
    let mut player = Show::new(Recording::load_choice(&path, None, Some(&format!("id={own}"))).unwrap(), SIZE, 1.);
    let mut at = |ms| super::last::texts(&player.to(ms));
    let count = |t: &[String]| t.iter().filter(|t| t.starts_with("Recordings ")).cloned().collect::<Vec<_>>();
    for _ in 0..2 {
        let t = at(old);
        assert!(t.iter().any(|t| t == "2026-01-03 04:05") && t.iter().any(|t| t == "Choose a log…") && !t.iter().any(|t| t.contains("secret")));
        let t = at(none);
        assert_eq!(count(&t), ["Recordings 0"]);
        assert!(!t.iter().any(|t| t == "Watch" || t.starts_with("THIS FILE")));
        let t = at(one);
        assert_eq!(count(&t), ["Recordings 1"]);
        assert!(t.iter().any(|t| t == "Watch") && !t.iter().any(|t| t.starts_with("THIS FILE")));
        let t = at(list);
        assert!(t.iter().any(|t| t == "THIS FILE (1)") && t.iter().any(|t| t == "00:02") && t.iter().any(|t| t == "OLD LOGS IN DOWNLOADS (1)"));
        assert!(!t.iter().any(|t| t == "Choose a log…"));
    }
    at(old);
    drop(at);
    assert!(player.p.missing.contains(&"other file names"));
    assert_eq!(player.p.app.action_log.recordings.list.rect, Some(rect.translate(egui::vec2(0., -102.))), "above the panel of the test");
    assert!(player.p.app.active_rows().is_none(), "the replay read the file");
    // Made before the bar was kept: neither item.
    let old_log = root.join("before.jsonl");
    let rows: Vec<String> = raw.lines().map(|l| {
        let mut row: Value = serde_json::from_str(l).unwrap();
        if let Some(p) = row.pointer_mut("/details/state/panels").and_then(Value::as_object_mut) { p.remove("recordings"); }
        row.to_string().replace("\"this file\"", &json!(path).to_string())
    }).collect();
    std::fs::write(&old_log, rows.join("\n")).unwrap();
    let mut player = Show::new(Recording::load(&old_log, None).unwrap(), SIZE, 1.);
    for ms in [none, list] {
        let t = super::last::texts(&player.to(ms));
        assert!(t.iter().any(|t| t.starts_with("Comments")));
        assert!(!t.iter().any(|t| t == "Watch" || t.starts_with("Recordings ") || t.contains("OLD LOGS")), "{t:?}");
    }
}

/// `-- bar_away_pictures {out}/bar_away` saves the bar with the pointer elsewhere, in every state.
#[test]
fn bar_away_pictures() {
    let Some(out) = std::env::args().find(|s| s.ends_with("/bar_away")).map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let root = TempDir::new("bar_away");
    let dir = root.join("w");
    takes(&dir);
    record(&dir.join("a.takm"), 1000, true);
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
    let mut run = Run { ctx, app, t: 10. };
    run.app.action_log.recordings.list.root = Some(root.join("logs"));
    let mut textures = soft_render::Textures::default();
    let begun = Instant::now();
    // The first frames bring the letters.
    while run.app.active_recordings().is_none() || run.app.views[0].comments.target.is_none() {
        assert!(begun.elapsed().as_secs() < 20);
        textures.set(&draw(&mut run, SIZE, vec![], 1. / 60.).output.textures_delta);
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut lines = String::new();
    for state in ["plain", "saving", "saved", "not_saved", "note", "progress", "update", "list_open"] {
        let t = run.t;
        let a = &mut run.app;
        a.views[0].comments.pending = usize::from(state == "saving") as _;
        a.views[0].comments.saved_at = (state == "saved").then_some(t);
        a.views[0].comments.failed = (state == "not_saved").then(|| "디스크가 가득 찼어요.".into());
        a.takm_note = (state == "note").then(|| ("파일을 다른 프로그램이 쓰고 있어요. 파일을 닫고 다시 해 주세요.".into(), t));
        a.views[0].set_take_progress(crate::storage::take_progress::State(Some(i64::from(state == "progress"))), 0);
        a.updater.set_updating(state == "update");
        a.action_log.recordings.list.open = state == "list_open";
        for width in [1920., 700.] {
            let size = [width, 700.];
            for n in 0..4 {
                let d = draw(&mut run, size, vec![Event::PointerGone], 0.);
                textures.set(&d.output.textures_delta);
                if n < 3 { continue; }
                let area = Rect::from_min_max(Pos2::new(0., 678.), Pos2::new(width, 700.));
                for (text, r) in d.inside(area) { lines += &format!("{state} {width} {text} {:.2} {:.2}\n", r.left(), r.right()); }
                let prims = run.ctx.tessellate(d.output.shapes, 1.);
                let px = size.map(|s| s as usize);
                let image = soft_render::paint(&prims, &mut textures, px, 1., Color32::BLACK);
                crate::pictures::shot::save_png(&out.join(format!("{state}_{width}.png")), px[0], px[1], &crate::pictures::pixels::rgba_bytes(&image)).unwrap();
            }
        }
    }
    std::fs::write(out.join("texts.txt"), lines).unwrap();
}

/// `-- bar_pictures {out}/bar_pictures` saves the drawn states as PNG.
#[test]
fn bar_pictures() {
    let Some(out) = std::env::args().find(|s| s.ends_with("/bar_pictures")).map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    const SCREEN: [f32; 2] = [1920., 1080.];
    let shot = |run: &mut Run, textures: &mut soft_render::Textures, name: &str, size: [f32; 2], at: Option<Pos2>| {
        for n in 0..60 {
            let events = if n == 0 { vec![at.map_or(Event::PointerGone, Event::PointerMoved)] } else { vec![] };
            let d = draw(run, size, events, 1. / 60.);
            textures.set(&d.output.textures_delta);
            if n == 59 {
                let prims = run.ctx.tessellate(d.output.shapes, 1.);
                let px = size.map(|s| s as usize);
                let image = soft_render::paint(&prims, textures, px, 1., Color32::BLACK);
                crate::pictures::shot::save_png(&out.join(name), px[0], px[1], &crate::pictures::pixels::rgba_bytes(&image)).unwrap();
            }
        }
    };
    let root = TempDir::new("bar_pictures");
    for (dir, ms) in [("20260107-080910_sample_walk_21_001", 11_600), ("20260106-070809_check", 10_000), ("20260105-060708_walk_01", 1800),
        ("20260102-030405_sample", 800), ("20260102-030201_sample", 900), ("20260101-020305_sample_walk_20_002", 2500), ("20260101-020304_gait", 1600)] {
        let dir = root.join("logs").join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("actions.jsonl"), format!("{{\"elapsed_ms\":{ms}}}\n")).unwrap();
    }
    let dir = root.join("w");
    takes(&dir);
    let start = |file: &str, made: &[(u64, bool)]| {
        let path = dir.join(file);
        std::fs::copy(dir.join("a.takm"), &path).unwrap();
        for &(ms, whole) in made { record(&path, ms, whole); }
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        theme::apply(&ctx);
        let app = TakViewerApp::build(&ctx, None, vec![path], None, None);
        let mut run = Run { ctx, app, t: 10. };
        run.app.action_log.recordings.list.root = Some(root.join("logs"));
        let mut textures = soft_render::Textures::default();
        let from = Instant::now();
        while !run.app.active_recordings().is_some_and(|r| r.len() == made.len()) || run.app.views[0].comments.target.is_none() {
            assert!(from.elapsed().as_secs() < 30);
            textures.set(&draw(&mut run, SCREEN, vec![], 1. / 60.).output.textures_delta);
            std::thread::sleep(Duration::from_millis(5));
        }
        (run, textures)
    };
    let open = |run: &mut Run, textures: &mut soft_render::Textures| {
        run.app.action_log.recordings.open(&run.ctx.clone());
        while run.app.action_log.recordings.list.logs.is_none() { textures.set(&draw(run, SCREEN, vec![], 1. / 60.).output.textures_delta); }
    };
    let one = [(17_000, true)];
    let (mut run, mut t) = start("sample_walk_30_002.takm", &one);
    let d = draw(&mut run, SCREEN, vec![], 1. / 60.);
    t.set(&d.output.textures_delta);
    shot(&mut run, &mut t, "a1.png", SCREEN, Some(d.at("Watch").center()));
    let button = d.at("Recordings 1").center();
    open(&mut run, &mut t);
    shot(&mut run, &mut t, "a2.png", SCREEN, Some(button));
    run.app.action_log.recordings.list.old_open = true;
    shot(&mut run, &mut t, "a6.png", SCREEN, Some(button));
    run.app.action_log.recordings.list.open = false;
    let path = run.app.view().path().unwrap().to_owned();
    run.app.action_log.recordings.saved = Some(bar::Saved { path, id: Some(run.app.active_recordings().unwrap()[0].id.clone()), at: run.t });
    run.app.action_log.note = Some(("녹화를 이 파일에 저장했어요.".into(), run.t));
    shot(&mut run, &mut t, "a5.png", SCREEN, None);
    shot(&mut run, &mut t, "narrow_620.png", [620., 700.], None);
    shot(&mut run, &mut t, "narrow_360.png", [360., 700.], None);
    let (mut run, mut t) = start("sample_walk_30_003.takm", &[(185_000, true), (47_200, false), (84_000, true), (17_000, true)]);
    open(&mut run, &mut t);
    shot(&mut run, &mut t, "a3.png", SCREEN, Some(button));
    let (mut run, mut t) = start("sample_walk_30_004.takm", &[]);
    open(&mut run, &mut t);
    shot(&mut run, &mut t, "a4.png", SCREEN, Some(button));
    let (mut run, mut t) = start("sample_walk_30_005.takm", &[(17_000, true); 60]);
    open(&mut run, &mut t);
    shot(&mut run, &mut t, "many.png", SCREEN, Some(button));
}
