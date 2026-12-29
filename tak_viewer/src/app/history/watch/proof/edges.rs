//! Saving and closing at the edges, and input that the window system changes or loses.
use super::*;
use super::final_store::replay_sample;
use egui::{Event, Key, Modifiers, PointerButton, ViewportCommand};
use tak_core::takm::actions::{self, EditBlock};

fn down(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}
/// A finished recording of ten seconds inside a take.
fn recorded(root: &Path, archive: bool) -> (PathBuf, String) {
    let path = replay_sample(root, archive);
    let mut rec = actions::Recording::open(&path).unwrap();
    rec.finish(0, 10_000, br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":[0,0,1200,760],"views":[]}}}
{"kind":"stop","seq":2,"elapsed_ms":10000,"details":{}}
"#).unwrap();
    let id = rec.id().to_owned();
    (path, id)
}
fn load(path: &Path) -> Recording {
    Recording::load(path, None).unwrap()
}

/// The replay window without its picture: the same steps in the same order as `Window`.
struct Win { ctx: egui::Context, p: Player, t: f64 }
impl Win {
    fn new(path: &Path) -> Self {
        let mut p = Player::new(&egui::Context::default(), load(path));
        p.playing = false;
        let mut w = Self { ctx: Default::default(), p, t: 0. };
        w.send(vec![]);
        w
    }
    fn turn(&mut self, mut raw: egui::RawInput) -> Vec<ViewportCommand> {
        self.t += 1. / 60.;
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1440., 900.)));
        raw.time = Some(self.t);
        crate::app::input::scene_modes::cancel_lost_drag(&self.ctx, &raw, true);
        let out = self.ctx.run(raw, |c| { self.p.present(c, None); self.p.close_input(c); });
        out.viewport_output[&egui::ViewportId::ROOT].commands.clone()
    }
    fn send(&mut self, events: Vec<Event>) -> Vec<ViewportCommand> {
        self.turn(egui::RawInput { events, ..Default::default() })
    }
    fn tap(&mut self, key: Key, modifiers: Modifiers) -> Vec<ViewportCommand> {
        let out = self.send(vec![down(key, modifiers)]);
        self.send(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }]);
        out
    }
    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.send(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    /// Until the autosave is written.
    fn idle(&mut self) {
        self.t += 2.;
        for _ in 0..3 { self.send(vec![]); }
        while self.p.storage == "Saving edits…" {
            std::thread::sleep(Duration::from_millis(3));
            self.send(vec![]);
        }
        assert!(self.p.storage.is_empty(), "{}", self.p.storage);
    }
    /// As eframe does: one more frame that asks for the close, then the end.
    fn end(mut self, how: Vec<ViewportCommand>) {
        if how.iter().any(|c| matches!(c, ViewportCommand::Close)) {
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            let last = self.turn(raw);
            assert!(!last.iter().any(|c| matches!(c, ViewportCommand::CancelClose)));
        }
        self.p.finish();
        assert!(self.p.storage.is_empty(), "{}", self.p.storage);
    }
}
fn closes(out: &[ViewportCommand]) -> bool {
    out.iter().any(|c| matches!(c, ViewportCommand::Close))
}

/// The last edit reaches the file, also when the close command comes with it.
#[test]
fn an_edit_right_before_closing_is_saved() {
    let root = TempDir::new("close_edit");
    for archive in [false, true] {
        let (path, _) = recorded(&root, archive);
        // Undo and Ctrl+W together.
        let mut w = Win::new(&path);
        w.p.at = 5000.;
        w.tap(Key::K, Modifiers::COMMAND);
        w.idle();
        assert_eq!(load(&path).studio.clips().len(), 2);
        let out = w.send(vec![down(Key::Z, Modifiers::COMMAND), down(Key::W, Modifiers::COMMAND)]);
        assert!(closes(&out));
        w.end(out);
        assert_eq!(load(&path).studio.clips().len(), 1, "archive={archive}: the undo is lost");
        // A cut and Ctrl+W together, after an earlier save.
        let mut w = Win::new(&path);
        w.p.at = 5000.;
        w.tap(Key::K, Modifiers::COMMAND);
        w.idle();
        w.p.at = 7000.;
        let out = w.send(vec![down(Key::K, Modifiers::COMMAND), down(Key::W, Modifiers::COMMAND)]);
        w.end(out);
        assert_eq!(load(&path).studio.clips().len(), 3, "archive={archive}: the cut is lost");
        // The same with the button of the window, and with a cut in the frame after the command.
        let mut w = Win::new(&path);
        w.p.at = 1000.;
        w.tap(Key::K, Modifiers::COMMAND);
        w.idle();
        w.p.at = 2000.;
        let mut raw = egui::RawInput { events: vec![down(Key::K, Modifiers::COMMAND)], ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        w.turn(raw);
        w.p.at = 3000.;
        w.send(vec![Event::Key { key: Key::K, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND }]);
        w.send(vec![down(Key::K, Modifiers::COMMAND)]);
        w.end(vec![]);
        assert_eq!(load(&path).studio.clips().len(), 6, "archive={archive}: a cut is lost");
        // The frame that closes takes no more input. The close came first.
        let mut w = Win::new(&path);
        assert!(closes(&w.send(vec![down(Key::W, Modifiers::COMMAND)])));
        w.p.at = 6000.;
        let mut raw = egui::RawInput { events: vec![down(Key::K, Modifiers::COMMAND)], ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        assert!(!w.turn(raw).iter().any(|c| matches!(c, ViewportCommand::CancelClose)));
        w.end(vec![]);
        assert_eq!(load(&path).studio.clips().len(), 6, "archive={archive}: an edit after the close");
        std::fs::remove_file(&path).unwrap();
    }
}

/// Escape during a drag writes nothing. Another window can still save, and a damaged edit stays as it is.
#[test]
fn a_cancelled_drag_writes_nothing() {
    let root = TempDir::new("cancelled");
    let (path, id) = recorded(&root, false);
    let drag = |w: &mut Win| {
        // Right end of the only part.
        let x = w.p.editor.edge_x();
        w.button(Pos2::new(x - 1., 877.), true);
        w.send(vec![Event::PointerMoved(Pos2::new(x - 300., 877.))]);
        assert!(w.p.studio.clips()[0].end < 9000.);
        w.send(vec![down(Key::Escape, Modifiers::NONE)]);
        w.button(Pos2::new(x - 300., 877.), false);
        assert_eq!(w.p.studio.clips()[0].end, 10_000.);
    };
    let (mut a, mut b) = (Win::new(&path), Win::new(&path));
    let before = std::fs::read(&path).unwrap();
    drag(&mut a);
    a.idle();
    assert!(std::fs::read(&path).unwrap() == before, "a cancelled drag was written");
    b.p.at = 5000.;
    b.tap(Key::K, Modifiers::COMMAND);
    b.idle();
    assert_eq!(load(&path).studio.clips().len(), 2);
    a.end(vec![]);
    assert_eq!(load(&path).studio.clips().len(), 2);
    b.end(vec![]);

    actions::write_edits(&path, &id, 1, b"bad").unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut a = Win::new(&path);
    assert!(a.p.storage.contains("손상"));
    drag(&mut a);
    a.t += 2.;
    for _ in 0..3 { a.send(vec![]); }
    a.p.finish();
    assert!(std::fs::read(&path).unwrap() == before);
    assert!(matches!(actions::read_edits(&path, &id, 1).unwrap(), EditBlock::Damaged | EditBlock::Readable { .. }));
    assert!(load(&path).storage.contains("손상"));
}

/// Where nothing can be saved, nothing can be edited. The reason stands in the title bar.
#[test]
fn a_protected_or_read_only_file_opens_for_playing_only() {
    let root = TempDir::new("protected");
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    std::fs::create_dir_all(root.join("input")).unwrap();
    let (made, _) = recorded(&root, false);
    let inside = root.join("input").join("one.takm");
    std::fs::copy(&made, &inside).unwrap();
    let locked = root.join("locked.takm");
    std::fs::copy(&made, &locked).unwrap();
    let mut mode = locked.metadata().unwrap().permissions();
    let open = mode.clone();
    mode.set_readonly(true);
    std::fs::set_permissions(&locked, mode).unwrap();
    for path in [&inside, &locked] {
        let before = std::fs::read(path).unwrap();
        let mut w = Win::new(path);
        w.p.at = 5000.;
        w.tap(Key::K, Modifiers::COMMAND);
        assert_eq!(w.p.studio.clips().len(), 1, "{path:?} takes edits it cannot keep");
        assert!(!w.p.storage.is_empty() && w.p.editor.notice.contains(&w.p.storage) && !w.p.editor.failed);
        w.tap(Key::Space, Modifiers::NONE);
        assert!(w.p.playing);
        w.p.finish();
        assert!(std::fs::read(path).unwrap() == before);
    }
    std::fs::set_permissions(&locked, open).unwrap();
    assert!(load(&made).writable);
}

/// At the end of a recording whose rest was removed stands the last picture that is left.
#[test]
fn the_end_shows_the_last_kept_moment() {
    let state = |open: bool| json!({"inner":[0,0,1200,760],"views":[],"active_view":1,"panels":{"windows":{"settings":open}}});
    let dir = TempDir::new("last_moment");
    let log = dir.join("actions.jsonl");
    std::fs::write(&log, [
        json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":state(false)}}),
        json!({"kind":"state","seq":2,"elapsed_ms":5000,"details":{"state":state(true),"full":true}}),
        json!({"kind":"stop","seq":3,"elapsed_ms":10000,"details":{}}),
    ].map(|v| v.to_string()).join("\n")).unwrap();
    let ctx = egui::Context::default();
    let mut p = Player::new(&ctx, load(&log));
    let mut shown = |p: &mut Player, at: f64| {
        p.at = at;
        let _ = ctx.run(egui::RawInput::default(), |c| p.scene(c, true));
        p.missing.contains(&"open window or menu")
    };
    assert!(!shown(&mut p, 4999.) && shown(&mut p, 5000.) && shown(&mut p, 10_000.));
    assert!(p.studio.extract(5000., 10_000.));
    let end = p.studio.recorded_at(p.studio.output_len());
    assert!(!shown(&mut p, end), "the end shows what was removed");
}

/// Ctrl+W follows the rules of the other keys: exact, and not into a field, menu, dialog or drag.
#[test]
fn ctrl_w_waits_for_fields_menus_and_drags() {
    let root = TempDir::new("ctrl_w");
    let (path, _) = recorded(&root, false);
    let mut w = Win::new(&path);
    let ctrl = Modifiers::COMMAND;
    assert!(!closes(&w.tap(Key::W, ctrl | Modifiers::SHIFT)), "Ctrl+Shift+W is another key");
    assert_eq!(w.p.studio.clips().len(), 1);
    // The dialog.
    w.button(Pos2::new(600., 877.), true);
    w.button(Pos2::new(600., 877.), false);
    w.tap(Key::R, ctrl);
    w.send(vec![]);
    assert!(!closes(&w.tap(Key::W, ctrl)));
    w.tap(Key::Escape, Modifiers::NONE);
    // A menu.
    let at = Pos2::new(700., 877.);
    w.send(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
    assert!(!closes(&w.tap(Key::W, ctrl)));
    w.tap(Key::Escape, Modifiers::NONE);
    // A drag.
    let x = w.p.editor.edge_x();
    w.button(Pos2::new(x - 1., 877.), true);
    w.send(vec![Event::PointerMoved(Pos2::new(x - 200., 877.))]);
    assert!(!closes(&w.tap(Key::W, ctrl)));
    w.button(Pos2::new(x - 200., 877.), false);
    // Held down it closes once.
    assert!(closes(&w.send(vec![down(Key::W, ctrl)])));
    assert!(!closes(&w.send(vec![down(Key::W, ctrl)])));
}

/// egui-winit drops a release that comes while the pointer is outside. The drag ends when the pointer is back.
#[test]
fn a_release_lost_outside_ends_the_drag() {
    let root = TempDir::new("lost_release");
    let (path, _) = recorded(&root, false);
    let mut w = Win::new(&path);
    let x = w.p.editor.edge_x();
    w.button(Pos2::new(x - 1., 877.), true);
    w.send(vec![Event::PointerMoved(Pos2::new(x - 200., 877.))]);
    let end = w.p.studio.clips()[0].end;
    assert!(end < 9000.);
    w.send(vec![Event::PointerGone]);
    // The button goes up here. No event.
    for x in [900., 600., 300.] { w.send(vec![Event::PointerMoved(Pos2::new(x, 877.))]); }
    assert_eq!(w.p.studio.clips()[0].end, end, "goes on trimming without a button");
    w.idle();
    assert_eq!(load(&path).studio.clips()[0].end, end, "the autosave waits for a button that is up");
}

/// The drawing thread hands an autosave over. The writer's thread turns it into bytes.
#[test]
fn an_autosave_does_not_wait_for_its_bytes() {
    use crate::model::action_studio::{Action, Who};
    let root = TempDir::new("autosave_time");
    let (path, id) = recorded(&root, false);
    let actions = (0..100_000).map(|i| Action { seq: i, start: i as f64 * 10., length: 0., who: Who::Mouse, keys: String::new(),
        caption: String::new(), target: Some([1., 2.]) }).collect();
    let studio = Studio::new(actions, 1_000_000., [1200., 760.]);
    let time = |f: &mut dyn FnMut()| (0..5).map(|_| { let t = std::time::Instant::now(); f(); t.elapsed() }).min().unwrap();
    let whole = time(&mut || { std::hint::black_box(studio.encode().unwrap()); });
    let recording = load(&path);
    let mut writer = saves::Writer::new(path.clone(), id, recording.revision, recording.token.unwrap());
    let hand = time(&mut || { writer.queue(studio.snapshot()); });
    println!("AUTOSAVE hand over {hand:?}, all bytes {whole:?}");
    assert!(hand * 20 < whole, "{hand:?} of {whole:?}");
    writer.finish(&mut String::new());
}

/// A trim of the only part, with the button still down. Returns where its end was pulled to.
fn pulled(w: &mut Win) -> (f32, f64) {
    let x = w.p.editor.edge_x();
    w.button(Pos2::new(x - 1., 877.), true);
    w.send(vec![Event::PointerMoved(Pos2::new(x - 300., 877.))]);
    let end = w.p.studio.clips()[0].end;
    assert!(end < 9000.);
    (x - 300., end)
}
fn close() -> egui::RawInput {
    let mut raw = egui::RawInput::default();
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    raw
}
fn held_open(out: &[ViewportCommand]) -> bool {
    out.iter().any(|c| matches!(c, ViewportCommand::CancelClose))
}

/// Closing the window in the middle of a drag undoes the drag. Nothing half done reaches the file.
#[test]
fn closing_during_a_drag_undoes_it() {
    let root = TempDir::new("close_drag");
    let (path, _) = recorded(&root, false);
    let before = std::fs::read(&path).unwrap();
    let mut w = Win::new(&path);
    pulled(&mut w);
    assert!(!held_open(&w.turn(close())));
    w.p.finish();
    assert_eq!(w.p.studio.clips()[0].end, 10_000.);
    assert!(std::fs::read(&path).unwrap() == before, "written");
    // An edit before the drag is saved, the drag is not.
    let mut w = Win::new(&path);
    w.p.at = 4000.;
    w.tap(Key::K, Modifiers::COMMAND);
    pulled_last(&mut w);
    assert!(!held_open(&w.turn(close())));
    w.p.finish();
    let s = load(&path).studio;
    assert_eq!(s.clips().iter().map(|c| c.end).collect::<Vec<_>>(), [4000., 10_000.]);
}
fn pulled_last(w: &mut Win) {
    let x = w.p.editor.edge_x();
    w.button(Pos2::new(x - 1., 877.), true);
    w.send(vec![Event::PointerMoved(Pos2::new(x - 100., 877.))]);
    assert!(w.p.studio.dragging() && w.p.studio.clips()[1].end < 9900.);
}

/// Escape came before the window lost the focus: it still undoes the trim.
#[test]
fn escape_before_the_focus_goes_counts() {
    let root = TempDir::new("escape_blur");
    let (path, _) = recorded(&root, false);
    let mut w = Win::new(&path);
    pulled(&mut w);
    w.turn(egui::RawInput { focused: false, events: vec![down(Key::S, Modifiers::NONE), down(Key::Escape, Modifiers::NONE),
        Event::WindowFocused(false)], ..Default::default() });
    for _ in 0..3 { w.turn(egui::RawInput { focused: false, ..Default::default() }); }
    assert_eq!((w.p.studio.clips()[0].end, w.p.studio.can_undo()), (10_000., false));
    // Without Escape the trim stays as it is.
    let mut w = Win::new(&path);
    let (_, end) = pulled(&mut w);
    w.turn(egui::RawInput { focused: false, events: vec![Event::WindowFocused(false)], ..Default::default() });
    assert_eq!((w.p.studio.clips()[0].end, w.p.studio.dragging()), (end, false));
}

/// A check that found everything saved counts for the close it was made for, not for a later one.
#[test]
fn a_later_close_checks_again() {
    let root = TempDir::new("later_close");
    let (path, _) = recorded(&root, false);
    let mut w = Win::new(&path);
    w.p.at = 3000.;
    w.tap(Key::K, Modifiers::COMMAND);
    w.idle();
    assert!(closes(&w.send(vec![down(Key::W, Modifiers::COMMAND)])));
    // The window goes on. Another edit follows, and its autosave fails.
    w.send(vec![]);
    let away = root.join("away.takm");
    std::fs::rename(&path, &away).unwrap();
    w.p.at = 6000.;
    w.tap(Key::K, Modifiers::COMMAND);
    assert_eq!(w.p.studio.clips().len(), 3);
    w.t += 2.;
    for _ in 0..3 { w.send(vec![]); }
    while w.p.storage == "Saving edits…" { std::thread::sleep(Duration::from_millis(3)); w.send(vec![]); }
    assert!(w.p.storage.contains("실패"), "{}", w.p.storage);
    assert!(held_open(&w.turn(close())), "closed over an edit that is not saved");
}

/// The window looks again while an autosave runs, so its result shows without any input.
#[test]
fn an_autosave_asks_for_the_next_look() {
    let root = TempDir::new("look_again");
    let (path, _) = recorded(&root, false);
    let mut w = Win::new(&path);
    w.p.at = 3000.;
    w.tap(Key::K, Modifiers::COMMAND);
    for _ in 0..5 { w.send(vec![]); }
    w.t += 2.;
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1440., 900.))), time: Some(w.t), ..Default::default() };
    let out = w.ctx.run(raw, |c| w.p.present(c, None));
    assert_eq!(w.p.storage, "Saving edits…");
    assert!(out.viewport_output[&egui::ViewportId::ROOT].repaint_delay <= Duration::from_millis(100));
    w.p.finish();
}
