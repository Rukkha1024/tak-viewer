//! Pictures of the whole replay window in the states of its screen draft, and its time per frame.
use super::*;
use crate::anatomy::offscreen;
use egui::{Event, Key, PointerButton};

const MOUSE: &str = "mouse";
/// A recording made of rows: a real first screen, then actions at exact times.
fn recording(dir: &Path, ms: u64, rows: impl IntoIterator<Item = Value>) -> Recording {
    takes(&dir.join("w"));
    let mut run = begin(&dir.join("w"), "a.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 3);
    run.app.toggle_action_log(&ctx);
    let path = finish(&mut run);
    let id = Recording::load(&path, None).unwrap().id.unwrap();
    let bytes = tak_core::takm::actions::read(&path, &id).unwrap();
    // The writer hides the path of the file once more.
    let first = String::from_utf8_lossy(&bytes).lines().next().unwrap().replace("\"this file\"", &json!(path).to_string());
    let mut text = format!("{first}\n");
    let mut seq = 1;
    for mut row in rows {
        seq += 1;
        row["seq"] = json!(seq);
        text.push_str(&format!("{row}\n"));
    }
    text.push_str(&format!("{}\n", json!({"kind":"stop","seq":seq+1,"elapsed_ms":ms,"details":{}})));
    action_log_writer::embed_test_session(&path, text.as_bytes());
    Recording::load(&path, None).unwrap()
}
fn row(ms: u64, by: &str, text: &str) -> Value {
    let source = match by {
        MOUSE => json!({"actor":"user","by":"mouse","rect":[560,330,580,350]}),
        "agent" => json!({"actor":"agent","by":"command"}),
        key => json!({"actor":"user","by":"keyboard","shortcut":key}),
    };
    json!({"kind":"menu","elapsed_ms":ms,"text":text,"source":source,"details":{}})
}
fn span(kind: &str, by: &str, gesture: u64, from: u64, to: u64) -> [Value; 2] {
    let mut a = row(from, by, "orbit");
    a["kind"] = json!(format!("{kind}_start"));
    a["details"] = json!({"gesture":gesture,"context":{"view":1},"before":{"yaw":1}});
    let mut b = a.clone();
    b["kind"] = json!(format!("{kind}_end"));
    b["elapsed_ms"] = json!(to);
    b["details"] = json!({"gesture":gesture,"before":{"yaw":1},"after":{"yaw":1.1}});
    [a, b]
}
/// The 19 seconds of the draft.
fn sample() -> Vec<Value> {
    let [play, stop] = span("playback", "Space", 1, 1200, 4200);
    let [turn, turned] = span("camera", MOUSE, 2, 8300, 9200);
    let [again, end] = span("playback", MOUSE, 3, 10200, 13000);
    vec![play, stop, row(4200, "Space", "Pause"), row(5300, MOUSE, "Picked LASI"), row(6200, "C", "Fill gaps"),
        row(7100, "Ctrl+Z", "Undo"), turn, turned, again, row(11500, "agent", "Selected LTOE"), end,
        row(13000, MOUSE, "Pause"), row(17600, MOUSE, "Fill Selected")]
}

struct Stage {
    p: Player,
    outer: egui::Context,
    window: offscreen::Context,
    pic: picture::Picture,
    size: [usize; 2],
    t: f64,
    out: PathBuf,
    held: Modifiers,
}
impl Stage {
    fn new(r: Recording, size: [usize; 2], out: &Path) -> Self {
        let mut window = offscreen::Context::new(size).unwrap();
        let outer = egui::Context::default();
        theme::install_fonts(&outer);
        theme::apply(&outer);
        let pic = picture::Picture::new(&outer, window.gl.clone(), |t| window.painter.register_native_texture(t)).unwrap();
        let mut p = Player::new(&pic.ctx, r);
        p.playing = false;
        let mut s = Self { p, outer, window, pic, size, t: 0., out: out.to_owned(), held: Modifiers::NONE };
        let wait = Instant::now();
        while s.p.app.view().data.is_none() || s.p.app.view().busy() {
            assert!(wait.elapsed().as_secs() < 30, "{} {} {:?}", s.p.warning, s.p.film.seek(0)["views"].to_string().chars().take(900).collect::<String>(), s.p.files);
            s.draw(vec![]);
            std::thread::sleep(Duration::from_millis(5));
        }
        s
    }
    fn draw(&mut self, events: Vec<Event>) -> f64 {
        self.t += 1. / 60.;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(self.size[0] as f32, self.size[1] as f32))),
            time: Some(self.t), events, modifiers: self.held, ..Default::default()
        };
        let start = Instant::now();
        let output = self.outer.run(raw, |c| self.p.present(c, Some(&mut self.pic)));
        self.window.draw(&self.outer, output);
        start.elapsed().as_secs_f64() * 1000.
    }
    /// Let the pointer rest, so tooltips show, and save the window.
    fn save(&mut self, name: &str) {
        self.draw(vec![]);
        self.t += 1.;
        for _ in 0..3 { self.draw(vec![]); }
        save(&self.out.join(format!("{name}.png")), &self.window.image());
    }
    fn to(&mut self, x: f32, y: f32) { self.draw(vec![Event::PointerMoved(Pos2::new(x, y))]); }
    fn button(&mut self, x: f32, y: f32, button: PointerButton, pressed: bool) {
        let pos = Pos2::new(x, y);
        self.draw(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed, modifiers: self.held }]);
    }
    fn click(&mut self, x: f32, y: f32) {
        for pressed in [true, false] { self.button(x, y, PointerButton::Primary, pressed); }
    }
    fn right(&mut self, x: f32, y: f32) {
        for pressed in [true, false] { self.button(x, y, PointerButton::Secondary, pressed); }
    }
    fn press(&mut self, key: Key, modifiers: Modifiers, pressed: bool) {
        self.draw(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] { self.press(key, modifiers, pressed); }
    }
    fn tap(&mut self, key: Key) { self.key(key, Modifiers::NONE); }
    fn text(&mut self, t: &str) { self.draw(vec![Event::Text(t.into())]); }
    fn seek(&mut self, output: f64) { self.p.at = self.p.studio.recorded_at(output); self.draw(vec![]); }
    /// 80 points per second, as in the strips of the draft, with `from` seconds at the left end.
    fn strip(&mut self, from: f64) { self.p.editor.look(0.08, from * 1000.); self.draw(vec![Event::PointerGone]); }
    /// Start again without any edit.
    fn fresh(&mut self) {
        while self.p.studio.undo() {}
        self.p.editor = Default::default();
        self.draw(vec![]);
    }
}
/// Screen x of an output time at 80 points per second.
fn x(output: f64, from: f64) -> f32 { (240. + (output - from) * 80.) as f32 }
const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::CTRL;
/// Rows of the 1440 x 900 window.
const MOUSE_ROW: f32 = 826.;
const AGENT_ROW: f32 = 877.;

#[test]
#[ignore = "pass {out}/pictures. Draws the states of the screen draft"]
fn replay_draft_pictures() {
    let out = std::env::args_os().map(PathBuf::from).find(|p| p.is_absolute() && p.ends_with("pictures")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let dir = TempDir::new("draft");
    let mut s = Stage::new(recording(&dir, 19000, sample()), [1440, 900], &out);

    // Window: 8 to 11 removed, 5 to 7 at half speed, idle parts sped up.
    let edited = |s: &mut Stage| {
        s.fresh();
        assert!(s.p.studio.extract(8000., 11000.) && s.p.studio.cut(5000.) && s.p.studio.cut(7000.));
        assert!(s.p.studio.set_speed(1, 0.5) && s.p.studio.clean_up());
        s.draw(vec![]);
        s.p.editor = Default::default();
        s.seek(6900.);
    };
    edited(&mut s);
    assert!((s.p.studio.output_len() - 14762.5).abs() < 0.01);
    s.save("window");
    s.click(1104., 128.);
    s.to(700., 300.);
    s.save("settings_shortcuts");

    // 1. In, Out, Extract.
    s.fresh();
    println!("notice {:?}", s.p.editor.notice);
    s.strip(3.6);
    s.seek(8000.);
    s.click(538. - 214., 604.);
    s.save("strip1a");
    s.seek(11000.);
    s.tap(Key::O);
    s.to(538. + 166., 604.);
    s.save("strip1b");
    s.click(538. + 166., 604.);
    s.to(700., 300.);
    s.save("strip1c");
    assert_eq!(s.p.studio.output_len(), 16000.);

    // 2. Razor, select, delete.
    s.fresh();
    s.strip(3.6);
    s.seek(5900.);
    s.tap(Key::C);
    s.click(x(8., 3.6), AGENT_ROW);
    s.to(x(11., 3.6), MOUSE_ROW);
    s.save("strip2a");
    s.click(x(11., 3.6), AGENT_ROW);
    s.tap(Key::V);
    s.click(x(9.6, 3.6), AGENT_ROW);
    s.save("strip2b");
    s.key(Key::Delete, SHIFT);
    s.to(700., 300.);
    s.save("strip2c");

    // 3. Speed/Duration.
    let cuts = |s: &mut Stage| {
        s.fresh();
        assert!(s.p.studio.cut(5000.) && s.p.studio.cut(7000.));
        s.strip(2.6);
        s.seek(3900.);
    };
    cuts(&mut s);
    s.right(x(6.2, 2.6), 848.);
    s.to(x(6.2, 2.6) + 90., 833.);
    s.save("strip3a");
    s.click(x(6.2, 2.6) + 90., 833.);
    s.draw(vec![]);
    s.text("50");
    // The dialog stands beside the clip.
    s.to(x(7., 2.6) + 8. + 259., 712. + 146.);
    s.save("strip3b");
    s.tap(Key::Enter);
    s.to(700., 300.);
    s.save("strip3c");
    assert_eq!(s.p.studio.clips()[1].speed, 0.5);

    // 4. Rate stretch.
    cuts(&mut s);
    s.tap(Key::R);
    s.to(x(7., 2.6) - 3., MOUSE_ROW);
    s.save("strip4a");
    s.button(x(7., 2.6) - 3., MOUSE_ROW, PointerButton::Primary, true);
    s.to(x(9., 2.6) - 3., MOUSE_ROW);
    s.save("strip4b");
    s.to(x(6., 2.6) - 3., MOUSE_ROW);
    s.save("strip4c");
    s.button(x(6., 2.6) - 3., MOUSE_ROW, PointerButton::Primary, false);

    // 5. Clean Up.
    s.fresh();
    s.strip(10.8);
    s.seek(12100.);
    s.to(1167., 664.);
    s.save("strip5a");
    s.click(1167., 664.);
    s.to(x(14.1, 10.8), MOUSE_ROW);
    s.save("strip5b");
    s.click(x(14.1, 10.8), MOUSE_ROW);
    s.key(Key::R, CTRL);
    s.to(700., 300.);
    s.save("strip5c");
    s.tap(Key::Escape);

    // 6. Seeking.
    edited(&mut s);
    s.strip(4.3);
    s.button(x(6.9, 4.3), 715., PointerButton::Primary, true);
    s.to(x(11.3, 4.3), 715.);
    s.save("strip6a");
    s.button(x(11.3, 4.3), 715., PointerButton::Primary, false);
    s.to(700., 300.);
    s.seek(6900.);
    s.press(Key::ArrowDown, Modifiers::NONE, true);
    s.save("strip6b");
    s.press(Key::ArrowDown, Modifiers::NONE, false);
    s.seek(6900.);
    s.press(Key::M, SHIFT, true);
    s.save("strip6c");
    s.press(Key::M, SHIFT, false);

    // 7. Getting it back.
    s.fresh();
    assert!(s.p.studio.extract(8000., 11000.));
    s.strip(3.6);
    s.seek(5900.);
    s.tap(Key::B);
    s.button(x(8., 3.6) - 3., MOUSE_ROW, PointerButton::Primary, true);
    s.to(x(11., 3.6) - 3., MOUSE_ROW);
    s.save("strip7a");
    s.button(x(11., 3.6) - 3., MOUSE_ROW, PointerButton::Primary, false);
    assert_eq!(s.p.studio.output_len(), 19000.);
    s.key(Key::Z, CTRL);
    s.tap(Key::V);
    s.to(x(8., 3.6) + 3., MOUSE_ROW);
    s.save("strip7b_hover");
    s.right(x(8., 3.6) + 3., 842.);
    s.to(x(8., 3.6) + 120., 865.);
    s.save("strip7b");
    s.tap(Key::Escape);
    s.fresh();
    assert!(s.p.studio.cut(8000.));
    s.strip(3.6);
    s.seek(5900.);
    s.right(x(8., 3.6) + 3., 842.);
    s.to(x(8., 3.6) + 120., 865.);
    s.save("strip7c");
    s.tap(Key::Escape);

    // Watch mode, then the smallest window.
    edited(&mut s);
    s.click(1378., 23.);
    s.to(700., 300.);
    s.save("watch");
    s.pic.destroy();
    // Windows keeps one offscreen window at a time.
    drop(s);
    let dir = TempDir::new("draft_small");
    let mut s = Stage::new(recording(&dir, 19000, sample()), [1120, 700], &out);
    assert!(s.p.studio.extract(8000., 11000.));
    s.seek(6900.);
    s.save("small_window");
    s.pic.destroy();
}

/// 30 minutes with 6,000 actions, one part removed and two at other speeds.
fn long(dir: &Path) -> Recording {
    let n = 6000;
    let mut r = recording(dir, 1_800_000, (0..n).map(|i| {
        let ms = i * 1_800_000 / n;
        match i % 10 { 0..=4 => row(ms, ["C", "Space", "Ctrl+Z"][i as usize % 3], "Fill gaps"), 9 => row(ms, "agent", "Edit"), _ => row(ms, MOUSE, "Save") }
    }));
    let s = &mut r.studio;
    assert!(s.cut(600_000.) && s.cut(700_000.) && s.cut(1_200_000.) && s.remove_clip(1));
    assert!(s.set_speed(0, 2.));
    r
}

#[test]
#[ignore = "pass {out}/pictures. 30 minutes: pictures and time per frame"]
fn replay_long_recording() {
    let out = std::env::args_os().map(PathBuf::from).find(|p| p.is_absolute() && p.ends_with("pictures"));
    if let Some(out) = &out { std::fs::create_dir_all(out).unwrap(); }
    let dir = TempDir::new("draft_long");
    let mut s = Stage::new(long(&dir), [1440, 900], out.as_deref().unwrap_or(Path::new("")));
    let film = s.p.film.rows.len();
    println!("LONG {} actions, {film} rows, {:.0} s shown", s.p.studio.actions().len(), s.p.studio.output_len() / 1000.);
    s.seek(400_000.);
    if out.is_some() { s.save("long_whole"); }
    s.p.editor.look(0.08, 399_000.);
    s.draw(vec![]);
    if out.is_some() { s.save("long_zoomed"); }
    // The window alone, without the replayed scene.
    for (name, scale, from) in [("whole", 0., 0.), ("80 points per second", 0.08, 390_000.)] {
        for mode in ["still", "play", "drag"] {
            s.p.editor = Default::default();
            s.draw(vec![]);
            if scale > 0. { s.p.editor.look(scale, from); }
            s.seek(395_000.);
            if mode == "drag" { s.button(700., 715., PointerButton::Primary, true); }
            let mut ms = vec![];
            for i in 0..200 {
                let events = match mode {
                    "drag" => vec![Event::PointerMoved(Pos2::new(300. + i as f32 * 5., 715.))],
                    "still" => vec![],
                    _ => { s.p.at += 16.; vec![] }
                };
                s.t += 1. / 60.;
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1440., 900.))),
                    time: Some(s.t), events, ..Default::default() };
                let start = Instant::now();
                let output = s.outer.run(raw, |c| s.p.edit_frame(c, None, s.t));
                std::hint::black_box(s.outer.tessellate(output.shapes, 1.));
                ms.push(start.elapsed().as_secs_f64() * 1000.);
            }
            if mode == "drag" { s.button(700., 715., PointerButton::Primary, false); }
            ms.sort_by(f64::total_cmp);
            println!("LONG window {name}, {mode}: median {:.2} p95 {:.2} worst {:.2} ms", ms[100], ms[190], ms[199]);
        }
    }
    // Everything, as on the screen.
    for (mode, rate) in [("play", 1.), ("backwards", -1.), ("back at 8", -8.)] {
        s.p.editor = Default::default();
        s.seek(395_000.);
        let from = s.p.at;
        s.p.rate = rate;
        s.p.playing = true;
        let mut ms: Vec<f64> = (0..200).map(|_| s.draw(vec![])).collect();
        ms.sort_by(f64::total_cmp);
        assert!(s.p.playing && (s.p.at < from) == (rate < 0.));
        println!("LONG whole frame, {mode}: median {:.2} p95 {:.2} worst {:.2} ms", ms[100], ms[190], ms[199]);
    }
    s.pic.destroy();
}

/// The same recording with 380 and with 5,000 parts: every frame of an edge drag, its start and its end by
/// themselves, and the autosaves after it.
#[test]
#[ignore = "timing"]
fn replay_long_edits() {
    let dir = TempDir::new("draft_edits");
    for cuts in [400, 5400] {
        let mut r = long(&dir);
        for i in 1..cuts { r.studio.cut(i as f64 * 1_796_000. / cuts as f64 + 7.); }
        let mut s = Stage::new(r, [1440, 900], Path::new(""));
        println!("EDITS {} actions, {} parts", s.p.studio.actions().len(), s.p.studio.clips().len());
        for whole in [false, true] { edits(&mut s, whole); }
        s.pic.destroy();
    }
}
fn edits(s: &mut Stage, whole: bool) {
    let frame = |s: &mut Stage, events: Vec<Event>| {
        if whole { return s.draw(events); }
        s.t += 1. / 60.;
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1440., 900.))),
            time: Some(s.t), events, ..Default::default() };
        let start = Instant::now();
        let output = s.outer.run(raw, |c| s.p.edit_frame(c, None, s.t));
        std::hint::black_box(s.outer.tessellate(output.shapes, 1.));
        start.elapsed().as_secs_f64() * 1000.
    };
    let say = |what: &str, mut ms: Vec<f64>| {
        ms.sort_by(f64::total_cmp);
        println!("EDITS {}, {what}: median {:.2} p95 {:.2} worst {:.2} ms of {} frames", if whole { "whole frame" } else { "window alone" },
            ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1], ms.len());
    };
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for (name, scale, from) in [("whole recording", 0., 0.), ("20 points per second", 0.02, 500_000.)] {
        s.p.editor = Default::default();
        s.draw(vec![]);
        if scale > 0. { s.p.editor.look(scale, from); }
        s.draw(vec![]);
        // The right end of a part near the middle.
        let i = s.p.studio.clips().partition_point(|c| s.p.studio.output_at(c.start) < 530_000.);
        let end = s.p.studio.clips()[i].end;
        let scale = if scale > 0. { scale } else { 1180. / s.p.studio.output_len() };
        let at = Pos2::new((240. + (s.p.studio.output_at(end) - from) * scale) as f32 - 0.4, 870.);
        let way = |k: usize| at - Vec2::new(30. * (1. - (k as f32 / 20.).cos()) / 2. + 3.5, 0.);
        let [mut still, mut first, mut moves, mut release, mut escape] = [(); 5].map(|_| vec![]);
        // An edge of a part under 3 points cannot be grabbed.
        let wide = s.p.studio.clips()[i].duration() * scale > 3.;
        for turn in 0..20 {
            still.push(frame(s, vec![]));
            if !wide { continue; }
            s.button(at.x, at.y, PointerButton::Primary, true);
            first.push(frame(s, vec![Event::PointerMoved(way(1))]));
            assert!(s.p.studio.dragging() && s.p.studio.clips().iter().filter(|c| c.end == end).count() == 0, "no drag at {at:?} of part {i}");
            for k in 2..22 { moves.push(frame(s, vec![Event::PointerMoved(way(k))])); }
            if turn % 2 == 0 {
                release.push(frame(s, vec![button(at, false)]));
                assert!(s.p.studio.undo());
            } else {
                escape.push(frame(s, vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]));
                s.button(at.x, at.y, PointerButton::Primary, false);
            }
            s.draw(vec![]);
        }
        for (what, ms) in [("no input", still), ("edge drag, first move", first), ("edge drag, further moves", moves), ("edge drag, release", release), ("edge drag, Escape", escape)].into_iter().filter(|v| !v.1.is_empty()) {
            say(&format!("{name}, {what}"), ms);
        }
    }
    // What the frames above spend in the model.
    let c = s.p.studio.clips()[2];
    let mut model = |f: &mut dyn FnMut(&mut Studio) -> f64| {
        let mut ms: Vec<f64> = (0..50).map(|_| f(&mut s.p.studio)).collect();
        ms.sort_by(f64::total_cmp);
        (ms[25], ms[49])
    };
    let timed = |s: &mut Studio, f: &dyn Fn(&mut Studio)| { let t = Instant::now(); f(s); t.elapsed().as_secs_f64() * 1000. };
    let pull = move |s: &mut Studio| assert!(s.trim(2, c.start, c.end - 5.));
    let copy = model(&mut |s| { s.begin_drag(); let ms = timed(s, &pull); s.cancel_drag(); ms });
    let rebuild = model(&mut |s| { s.begin_drag(); pull(s); let ms = timed(s, &|s| s.end_drag()); s.undo(); ms });
    let clean = model(&mut |s| { s.begin_drag(); pull(s); s.end_drag(); let ms = timed(s, &|s| { s.can_clean(); }); s.undo(); ms });
    println!("EDITS model, median and worst: first copy {:.3} {:.3}, rebuild on release {:.3} {:.3}, Clean Up check after it {:.3} {:.3} ms",
        copy.0, copy.1, rebuild.0, rebuild.1, clean.0, clean.1);
    let (mut save, mut after) = (vec![], vec![]);
    for n in 0..20 {
        s.p.studio.label_size = 20. + n as f32;
        s.p.dirty = Some(s.t);
        s.t += 1.;
        save.push(frame(s, vec![]));
        assert!(s.p.dirty.is_none());
        while s.p.storage == "Saving edits…" { after.push(frame(s, vec![])); }
        assert!(s.p.storage.is_empty(), "{}", s.p.storage);
    }
    say("frame that starts an autosave", save);
    say("frames while it is written", after);
}
