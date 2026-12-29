//! V_studio review. Each test states what should hold.
use super::*;
use crate::model::action_studio::{Action, Who};
use crate::model::action_source::{By, Via};

fn act(start: f64, who: Who) -> Action {
    Action { seq:start.to_bits(), start, length: 100., who, keys: "C".into(), caption: "x".into(),
        target: (who == Who::Mouse).then_some([300., 300.]) }
}
fn studio(n: usize, length: f64) -> Studio {
    Studio::new((0..n).map(|i| act(1000. + i as f64 * 4100., if i % 2 == 0 { Who::Mouse } else { Who::Shortcut })).collect(), length, [1200., 760.])
}
fn write(dir: &Path, rows: &[Value]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("actions.jsonl");
    std::fs::write(&p, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    p
}
fn start(inner: [f32; 4]) -> Value {
    json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":inner,"views":[],"active_view":1}}})
}

/// "당연히 40초 아님?" with a click in the part that was cut off.
#[test]
fn rs1_cut_to_40_seconds_comes_back() {
    let new = || Studio::new(vec![act(5000., Who::Mouse), act(50000., Who::Mouse)], 60000., [1200., 760.]);
    let mut s = new();
    assert!(s.cut(40000.) && s.remove_clip(1));
    assert_eq!(s.output_len(), 40000.);
    let mut next_day = new();
    let r = next_day.decode(&s.encode().unwrap());
    println!("RS cut decode {r:?}, length {}", next_day.output_len());
    assert_eq!(next_day.output_len(), 40000.);
}

#[test]
fn rs1_restored_cut_is_called_edited() {
    let new = || studio(4, 60000.);
    let mut s = new();
    s.cut(20000.); s.set_speed(0, 2.);
    let mut b = new();
    b.decode(&s.encode().unwrap()).unwrap();
    assert!(b.edited(), "a restored cut is called \"Not edited\"");
}

/// Random edits, then the invariants that every screen part relies on.
#[test]
fn rs1_random_edits() {
    let (mut bad, mut tries) = (0, 0);
    for seed in 1..400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let new = || studio(14, 60000.);
        let mut s = new();
        let first = s.encode().unwrap();
        for step in 0..40 {
            let t = rng.next(60001) as f64 + rng.next(8) as f64 / 8.;
            let i = rng.next(s.clips().len());
            match rng.next(13) {
                0..=2 => { s.cut(t); }
                3 => { s.remove_clip(i); }
                4 => { s.pin(rng.next(s.clips().len() + 1)); }
                5 => { s.set_speed(i, [0.5, 1., 1.5, 2., 3., 4., 8., 16.][rng.next(8)]); }
                6 => { let c = s.clips()[i]; s.trim(i, c.start + rng.next(900) as f64, c.end - rng.next(900) as f64); }
                7 => { s.clean_up(); }
                8 | 9 => {
                    let (b, len) = (t + rng.next(9000) as f64, s.output_len());
                    let (x, y) = (s.output_at(t), s.output_at(b));
                    if s.extract(t, b) {
                        // What was marked is gone, with less than 60 ms beside it.
                        let gone = len - s.output_len();
                        assert!(gone >= y - x - 1e-6 && gone <= y - x + 240., "{seed} {step} {gone} {x} {y}");
                    }
                }
                10 => {
                    let i = rng.next(s.clips().len() + 1);
                    let (len, more) = (s.output_len(), s.restored_time(i));
                    if s.restore(i) { assert!((s.output_len() - len - more).abs() < 1e-6 && more > 0.); }
                }
                11 => {
                    let (i, len) = (rng.next(s.clips().len() + 1), s.output_len());
                    if s.join(i) { assert!((s.output_len() - len).abs() < 1e-6); }
                }
                _ => { if rng.next(2) == 0 { s.undo(); } else { s.redo(); } }
            }
            let mut end = 0.;
            for c in s.clips() { assert!(c.start >= end && c.end > c.start, "{seed} {step} {:?}", s.clips()); end = c.end; }
            let sum: f64 = s.clips().iter().map(|c| (c.end - c.start) / c.speed).sum();
            assert!((s.output_len() - sum).abs() < 1e-6);
            let mut last = -1.;
            for k in 0..=50 {
                let o = s.output_len() * k as f64 / 50.;
                let r = s.recorded_at(o);
                assert!(r >= last, "{seed} {step}");
                assert!((s.output_at(r) - o).abs() < 1e-6, "{seed} {step} {o} {r}");
                assert!(s.clips().iter().any(|c| c.start <= r && r <= c.end));
                last = r;
            }
            tries += 1;
            let mut b = new();
            match b.decode(&s.encode().unwrap()) {
                Ok(()) => assert_eq!(b.encode().unwrap(), s.encode().unwrap()),
                Err(_) => bad += 1,
            }
        }
        while s.undo() {}
        assert_eq!(s.encode().unwrap(), first, "{seed}");
    }
    println!("RS random edits: {bad} of {tries} blocks refused");
    assert_eq!(bad, 0);
}

/// A step to an action must show the action, not the picture before it.
#[test]
fn rs1_step_lands_on_the_action() {
    for speed in [0.5, 1., 1.5, 2., 3., 4., 8., 16.] {
        let mut s = studio(2, 60000.);
        s.cut(7000.); s.set_speed(0, speed);
        let early = |a: f64, b: f64| { let mut n = 0; let mut t = a; while t < b {
            let once = s.recorded_at(s.output_at(t)); let at = s.recorded_at(s.output_at(once));
            if (at as u64) < t as u64 { n += 1; } t += 1.; } n };
        println!("RS speed {speed}: early inside the part {} of 7000, after it {} of 53000", early(0., 7000.), early(7000., 60000.));
    }
    // Cuts made with the mouse fall between whole milliseconds.
    let (mut early, mut all) = (0, 0);
    for seed in 1..60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut s = studio(2, 60000.);
        for _ in 0..4 { s.cut(rng.next(60000) as f64 + rng.next(1000) as f64 / 977.); }
        for i in 0..s.clips().len() { s.set_speed(i, [1., 1.5, 2., 3., 8.][rng.next(5)]); }
        for t in (0..60000u64).step_by(37) { let r = s.recorded_at(s.output_at(t as f64)); let r = s.recorded_at(s.output_at(r)); all += 1; if (r as u64) < t { early += 1; } }
    }
    println!("RS cuts between milliseconds: {early} of {all} steps show the moment before");
    assert_eq!(early, 0);
}

fn edit_once(ed: &mut replay::Editor, s: &mut Studio, size: Vec2, pointer: Option<replay::Pointer>, t: f64) -> egui::FullOutput {
    let ctx = egui::Context::default();
    ctx.run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() }, |c| {
        egui::CentralPanel::default().frame(egui::Frame::none()).show(c, |ui| { ed.show(ui, &mut replay::Frame {
            studio: s, time: t, rate: 0., picture: None, pointer, estimated: false, editable: true, closing: false, done: vec![], changes: 0 }); });
    })
}

/// Window made larger during the recording, then a click near its new corner.
#[test]
fn rs1_window_resized_while_recording() {
    let root = TempDir::new("rs1"); let dir = root.join("w"); takes(&dir);
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
    let t0 = Instant::now();
    let step = |app: &mut TakViewerApp, w: f32, h: f32| { let _ = ctx.run(headless::frame_input(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h)), t0, vec![]), |c| app.frame(c)); };
    while app.view().data.is_none() || app.view().busy() { step(&mut app, 1200., 760.); std::thread::sleep(Duration::from_millis(2)); }
    app.start_test_action_log(&ctx, root.join("log"));
    step(&mut app, 1200., 760.);
    let click = |x: f32, y: f32| ActionSource::user(By::Mouse, Some(Via::Button)).widget(Rect::from_center_size(Pos2::new(x, y), Vec2::splat(20.)));
    app.log_action_from(click(600., 380.), "test", "first", || Value::Null);
    step(&mut app, 1200., 760.);
    std::thread::sleep(Duration::from_millis(1200));
    for _ in 0..3 { step(&mut app, 1920., 1080.); }
    std::thread::sleep(Duration::from_millis(30));
    app.log_action_from(click(1800., 1000.), "test", "second", || Value::Null);
    for _ in 0..3 { step(&mut app, 1920., 1080.); }
    let log = app.finish_action_log().unwrap().unwrap();
    let mut r = Recording::load(&log, None).unwrap();
    let a = r.studio.actions().iter().find(|a| a.caption == "second").unwrap();
    let (t, target) = (a.start, a.target.unwrap());
    let inner = r.timeline.seek(t as u64)["inner"].clone();
    let shown = [target[0] / r.studio.size()[0], target[1] / r.studio.size()[1]];
    println!("RS resize: window then {inner}, editor size {:?}, click at 0.9375, 0.9259 of the window, action shown at {shown:?}", r.studio.size());
    assert!((shown[0] - 0.9375).abs() < 0.01 && (shown[1] - 0.9259).abs() < 0.01);
}

fn select_by(source: ActionSource) -> Who {
    let root = TempDir::new("rs1"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    run.app.start_test_action_log(&run.ctx.clone(), root.join("log"));
    run.frame(vec![], mods(0), 1. / 60.);
    run.app.view_mut().pb.frame = 5;
    steps(&mut run, 2);
    let v = run.app.view();
    assert_eq!(v.pb.frame, 5);
    let i = v.data.as_ref().unwrap().markers.iter().position(|m| m.position(v.pb.frame).and_then(|p| v.cam.view(v.scene_rect).project(p))
        .is_some_and(|p| v.scene_rect.contains(p.0))).unwrap();
    let expected = v.cam.view(v.scene_rect).project(v.data.as_ref().unwrap().markers[i].position(5).unwrap()).unwrap().0;
    run.app.view_mut().select(i, false);
    let k = run.app.active;
    run.app.remember_view_source(k, "selection", source);
    steps(&mut run, 3);
    let log = finish(&mut run);
    let r = Recording::load(&log, None).unwrap();
    let picked = r.studio.actions().iter().find(|a| a.caption.starts_with("Picked")).unwrap();
    let [x,y] = picked.target.unwrap();
    assert!(expected.distance(Pos2::new(x as f32,y as f32)) < 0.05, "{expected:?} vs {x},{y}");
    picked.who
}
/// A pick lands in the row of whoever made it, at its place on the screen.
#[test]
fn rs1_pick_goes_to_its_own_row() {
    let mouse = select_by(ActionSource::user(By::Mouse, Some(Via::Scene)));
    let agent = select_by(ActionSource::agent());
    let key = select_by(ActionSource::shortcut("Ctrl+A"));
    assert_eq!((mouse, agent, key), (Who::Mouse, Who::Agent, Who::Shortcut));
}

/// A recorded arrow needs no take. Files are opened with the mouse too.
#[test]
fn rs1_recorded_arrow_without_a_take() {
    let root = TempDir::new("rs1");
    let log = write(&root.join("log"), &[start([0., 0., 1200., 760.]),
        json!({"kind":"path","seq":2,"source":{"by":"mouse"},"details":{"view":0,"what":"pointer","gesture":0,
            "fields":["seq","ms","x","y","shape","buttons"],"samples":[[2,100,400,300,0,0],[3,2000,500,300,0,0]]}}),
        json!({"kind":"stop","seq":4,"elapsed_ms":4000,"details":{}})]);
    let mut count = vec![];
    for show in [true, false] {
        let ctx = egui::Context::default();
        let mut p = Player::new(&ctx, Recording::load(&log, None).unwrap());
        p.playing = false; p.at = 2500.; p.studio.cursor.show = show;
        assert!(p.film.overlay(2500).is_some() && !p.film.pointer_at(2500).estimated);
        let outer = egui::Context::default();
        let out = outer.run(headless::frame_input(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.)), Instant::now(), vec![]), |c| p.edit_frame(c, None, 0.));
        count.push(out.shapes.len());
    }
    println!("RS shapes with cursor on {} and off {}", count[0], count[1]);
    assert!(count[0] > count[1], "the recorded arrow is not drawn");
}

fn pointer_log(root: &Path, press: u64, n: u64) -> Timeline {
    let mut rows = vec![start([0., 0., 1200., 760.])];
    for i in 0..n { rows.push(json!({"kind":"path","seq":i+2,"source":{"by":"mouse"},"details":{"view":0,"what":"pointer","gesture":0,
        "fields":["seq","ms","x","y","shape","buttons"],"samples":[[i+2,(i+1)*16,300+i%200,300,0,(i>=press) as u8]]}})); }
    Timeline::read(&write(root, &rows)).unwrap()
}
#[test]
fn rs1_no_ring_without_a_press() {
    let root = TempDir::new("rs1");
    // Pressed at sample 10 and held. One ring only.
    let film = pointer_log(&root.join("a"), 10, 1400);
    let rings: Vec<_> = (0..1400u64).filter(|i| film.overlay((i+1)*16).is_some_and(|p| p.click.is_some_and(|c| c.1 < 1.))).collect();
    println!("RS held button, a new ring starts at samples {rings:?}");
    // Pressed just before the block ends.
    let film = pointer_log(&root.join("b"), 1020, 1400);
    let seen = (1020..1050u64).filter(|i| film.overlay((i+1)*16).is_some_and(|p| p.click.is_some())).count();
    println!("RS press at sample 1020: ring in {seen} of 30 draws");
    assert_eq!(rings, [10]); assert_eq!(seen, 30);
}

/// Who started it, and for how long the window says so.
#[test]
fn rs1_play_caption_and_unnamed_source() {
    let root = TempDir::new("rs1");
    let key = json!({"actor":"user","by":"keyboard","via":"shortcut","shortcut":"Space"});
    let log = write(&root.join("log"), &[start([0., 0., 1200., 760.]),
        json!({"kind":"playback_start","seq":2,"elapsed_ms":1000,"text":"Playback started","source":key,"details":{"gesture":1}}),
        json!({"kind":"find_markers","seq":3,"elapsed_ms":20000,"text":"Committed marker search","source":{"actor":"user","by":"keyboard","via":"text_field","shortcut":null},"details":{}}),
        json!({"kind":"playback_end","seq":4,"elapsed_ms":61000,"source":key,"details":{"gesture":1}}),
        json!({"kind":"stop","seq":5,"elapsed_ms":62000,"details":{}})]);
    let r = Recording::load(&log, None).unwrap();
    let on: Vec<_> = (0..62).filter(|s| r.studio.caption_at(*s as f64 * 1000. + 500.).is_some_and(|c| c.action.caption == "Play")).collect();
    println!("RS \"Space Play\" is on screen in {} of 62 seconds", on.len());
    let typed = r.studio.actions().iter().find(|a| a.start == 20000.).unwrap();
    println!("RS typed search: {:?}", typed.who);
    // The caption of an unnamed source and of an agent draw the same shapes.
    let shapes = |who| { let mut s = Studio::new(vec![Action { target: None, ..act(1000., who) }, act(4000., Who::Agent)], 5000., [1200., 760.]);
        let o = edit_once(&mut Default::default(), &mut s, Vec2::new(1400., 910.), None, 1500.);
        o.shapes.iter().filter(|s| s.clip_rect.height() < 59. && s.clip_rect.top() > 400. && s.clip_rect.top() < 640.).map(|s| format!("{:?}", s.shape)).collect::<Vec<_>>() };
    let same = shapes(Who::Other) == shapes(Who::Agent) && !shapes(Who::Agent).is_empty();
    println!("RS caption of a typed action equals the agent caption: {same}");
    assert!(on.len() <= 3 && !same);
}

/// Old logs: the arrow must stay in the 3D view of this window, not of the mock-up.
#[test]
fn rs1_old_drag_keeps_the_real_view() {
    let root = TempDir::new("rs1");
    let m = json!({"actor":"user","by":"mouse","via":"scene"});
    let mut s = start([0., 0., 1920., 1080.]);
    s["details"]["state"]["views"] = json!([{"camera":{"rect":[300,60,1600,1000]}}]);
    let mut pick = m.clone(); pick["pos"] = json!([1500, 800]);
    let log = write(&root.join("log"), &[s,
        json!({"kind":"menu","seq":2,"elapsed_ms":1000,"text":"x","source":pick,"details":{}}),
        json!({"kind":"camera_start","seq":3,"elapsed_ms":3000,"text":"orbit","source":m,"details":{"gesture":1,"context":{"view":1},"before":{"yaw":1}}}),
        json!({"kind":"camera_end","seq":4,"elapsed_ms":4000,"source":m,"details":{"gesture":1,"before":{"yaw":1},"after":{"yaw":1.1}}})]);
    let r = Recording::load(&log, None).unwrap();
    let (a, b) = (r.timeline.pointer_at(2000).pos.unwrap(), r.timeline.pointer_at(3000).pos.unwrap());
    println!("RS arrow before the drag {a:?}, at its start {b:?}");
    assert!(a.distance(b) < 2.);
}

/// Editor frame against the number of recorded actions.
#[test]
#[ignore = "timing"]
fn rs1_long_logs() {
    for n in [100usize, 1000, 10_000, 100_000] {
        let mut s = Studio::new((0..n).map(|i| act(i as f64 * 7_200_000. / n as f64, if i % 3 == 0 { Who::Mouse } else { Who::Shortcut })).collect(), 7_200_000., [1200., 760.]);
        let mut ed = replay::Editor::default();
        let ctx = egui::Context::default();
        let mut ms = vec![];
        for i in 0..120 {
            let t = Instant::now();
            let out = ctx.run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.))), ..Default::default() }, |c| {
                egui::CentralPanel::default().frame(egui::Frame::none()).show(c, |ui| { ed.show(ui, &mut replay::Frame {
                    studio: &mut s, time: i as f64 * 60_000., rate: 1., picture: None, pointer: None, estimated: false, editable: true,
                    closing: false, done: vec![], changes: 0 }); });
            });
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            ms.push(t.elapsed().as_secs_f64() * 1000.);
        }
        ms.drain(..5); ms.sort_by(f64::total_cmp);
        println!("RS {n} actions: median {:.2} ms, p95 {:.2} ms, worst {:.2} ms", ms[57], ms[109], ms[114]);
    }
}

/// A window on Linux without a picture. Real egui events go through `present`, like in the window.
struct Bar { ctx: egui::Context, p: Player, t: f64, _dir: TempDir }
impl Bar {
    fn new() -> Self {
        let dir = TempDir::new("rs1");
        let mut rows = vec![start([0., 0., 1200., 760.])];
        for i in 0..5 { rows.push(json!({"kind":"menu","seq":i+2,"elapsed_ms":1000+i*2000,"text":"x","source":{"actor":"user","by":"mouse","rect":[500,300,600,330]},"details":{}})); }
        rows.push(json!({"kind":"stop","seq":9,"elapsed_ms":10000,"details":{}}));
        let ctx = egui::Context::default();
        let mut p = Player::new(&egui::Context::default(), Recording::load(&write(&dir.join("log"), &rows), None).unwrap());
        p.playing = false;
        let mut b = Self { ctx, p, t: 0., _dir: dir };
        b.send(vec![]);
        b
    }
    fn send(&mut self, events: Vec<egui::Event>) {
        self.t += 1. / 60.;
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.))), time: Some(self.t), events, ..Default::default() };
        let _ = self.ctx.run(raw, |c| self.p.present(c, None));
    }
    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.send(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
}
// Window of 1400 x 910 without an Agent row: ruler, Mouse row, and the whole recording from left to right.
const HEAD_Y: f32 = 764.;
const ROW_Y: f32 = 877.;
fn x_of(ms: f32) -> f32 { 240. + 1140. * ms / 10000. }

/// winit on Windows sends CursorLeft (egui PointerGone) at the edge, then goes on with moves while the button is held.
#[test]
fn rs1_drag_goes_on_outside_the_row_and_the_window() {
    use egui::Event::{PointerGone, PointerMoved};
    let mut b = Bar::new();
    b.button(Pos2::new(x_of(2000.), HEAD_Y), true);
    b.send(vec![PointerMoved(Pos2::new(x_of(4000.), 200.))]);
    println!("RS drag above the row: {:.0} (4000)", b.p.at);
    let row = (b.p.at - 4000.).abs() < 20.;
    b.send(vec![PointerMoved(Pos2::new(x_of(5000.), 905.))]);
    b.send(vec![PointerGone, PointerMoved(Pos2::new(x_of(6000.), 960.))]);
    b.send(vec![PointerMoved(Pos2::new(x_of(8000.), 1000.))]);
    println!("RS drag below the window: {:.0} (8000)", b.p.at);
    let window = (b.p.at - 8000.).abs() < 20.;
    b.send(vec![PointerMoved(Pos2::new(2000., 1000.))]);
    println!("RS drag right of the window: {:.0} (10000)", b.p.at);
    // The button goes up outside. Later moves must not drag.
    b.button(Pos2::new(x_of(7000.), 1000.), false);
    b.send(vec![PointerMoved(Pos2::new(x_of(1000.), HEAD_Y))]);
    println!("RS after the release outside: {:.0} (7000 or 10000)", b.p.at);
    assert!(row, "stops above the row");
    assert!(window, "stops at the window edge");
    assert!(b.p.at > 6900., "still drags after the release");
}

#[test]
fn rs1_edge_drag_that_ends_outside_is_one_step() {
    use egui::Event::{PointerGone, PointerMoved};
    let mut b = Bar::new();
    let len = b.p.studio.output_len();
    // Right edge of the only clip, pulled out below the window.
    b.button(Pos2::new(1379., ROW_Y), true);
    b.send(vec![PointerMoved(Pos2::new(x_of(9000.), 905.))]);
    b.send(vec![PointerGone, PointerMoved(Pos2::new(x_of(7000.), 980.))]);
    b.button(Pos2::new(x_of(6000.), 980.), false);
    let end = b.p.studio.clips()[0].end;
    println!("RS clip edge dragged to 6000 outside the window: {end:.0}");
    b.send(vec![PointerMoved(Pos2::new(x_of(2000.), ROW_Y))]);
    assert_eq!(b.p.studio.clips()[0].end, end);
    assert!(b.p.studio.undo());
    assert_eq!(b.p.studio.output_len(), len);
    assert!(!b.p.studio.undo(), "more than one undo step");
    assert!((end - 6000.).abs() < 30.);
}

#[test]
fn rs1_held_space_toggles_once() {
    let mut b = Bar::new();
    let space = |pressed| egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    // winit repeats the press while the key is down. egui marks the repeats itself.
    for _ in 0..40 { b.send(vec![space(true)]); assert!(b.p.playing); }
    b.send(vec![space(false)]);
    assert!(b.p.playing);
    for _ in 0..40 { b.send(vec![space(true)]); assert!(!b.p.playing); }
    println!("RS Space held for 40 draws, twice: two toggles");
}

fn from_source(source: Value) -> Studio {
    let dir = TempDir::new("source");
    let log = write(&dir.join("log"), &[start([0.,0.,1200.,760.]),
        json!({"kind":"menu","seq":42,"elapsed_ms":1000,"text":"test","source":source,"details":{}}),
        json!({"kind":"stop","seq":44,"elapsed_ms":4000,"details":{}})]);
    Recording::load(&log,None).unwrap().studio
}

#[test]
fn replay_shortcut_source() {
    let s = from_source(json!({"actor":"user","by":"keyboard","shortcut":"Ctrl+C"}));
    assert_eq!(s.caption_at(1000.).unwrap().action.who, Who::Shortcut);
}
#[test]
fn replay_agent_source() {
    let s = from_source(json!({"actor":"agent","by":"command"}));
    assert_eq!(s.caption_at(1000.).unwrap().action.who, Who::Agent);
}
#[test]
fn replay_button_centre() {
    let s = from_source(json!({"actor":"user","by":"mouse","rect":[300,300,500,400]}));
    assert_eq!(s.actions()[0].target, Some([400.,350.]));
}
#[test]
fn replay_stable_ids_and_follow_points() {
    let mut s = from_source(json!({"actor":"user","by":"keyboard","shortcut":"Ctrl+C"}));
    assert!(s.set_hidden(0,true));
    let bytes = s.encode().unwrap();
    let mut other = studio(2,4000.);
    other.decode(&bytes).unwrap();
    assert!(!other.hidden(0) && !other.hidden(1));
    let mut shifted = Studio::new(vec![act(0.,Who::Shortcut),Action{seq:42,..act(1000.,Who::Shortcut)}],4000.,[400.,300.]);
    shifted.decode(&other.encode().unwrap()).unwrap();
    assert!(!shifted.hidden(0) && shifted.hidden(1));
    let clicks = from_source(json!({"actor":"user","by":"mouse","rect":[300,300,500,400]}));
    // Click places follow the size of the window that saved them.
    shifted.decode(&clicks.encode().unwrap()).unwrap();
    assert_eq!(shifted.size(),clicks.size());
}
#[test]
fn replay_rewind_clears_window_state() {
    let b = Bar::new();
    let id = egui::Id::new("scroll");
    b.ctx.data_mut(|d| d.insert_temp(id, 47_u32));
    b.p.reset_after_seek(5000.,&b.ctx);
    assert_eq!(b.ctx.data(|d| d.get_temp::<u32>(id)), None);
}
fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key { key, physical_key:None, pressed:true, repeat:false, modifiers:Modifiers::NONE }
}
#[test]
fn replay_skip_removed_head() {
    let mut b = Bar::new();
    assert!(b.p.studio.cut(2000.) && b.p.studio.cut(6000.) && b.p.studio.remove_clip(1));
    b.p.at = 3500.;
    b.send(vec![key(egui::Key::Space)]);
    assert_eq!(b.p.at,6000.);
}
#[test]
fn replay_seek_keeps_playing() {
    let mut b = Bar::new();
    b.p.playing = true;
    b.button(Pos2::new(x_of(2000.),HEAD_Y),true);
    b.button(Pos2::new(x_of(2000.),HEAD_Y),false);
    assert!(b.p.playing && (b.p.at-2000.).abs()<60.);
    b.send(vec![key(egui::Key::ArrowRight)]);
    assert!(b.p.playing && (b.p.at-2010.).abs()<60.);
    b.send(vec![egui::Event::Key { key:egui::Key::K, physical_key:None, pressed:true, repeat:false, modifiers:Modifiers::CTRL }]);
    assert!(b.p.playing && b.p.studio.clips().len()==2);
}

fn pointer_shapes() -> egui::FullOutput {
    let dir = TempDir::new("pointer");
    let log = write(&dir.join("log"), &[start([0.,0.,1200.,760.]),
        json!({"kind":"path","seq":2,"source":{"by":"mouse"},"details":{"view":0,"what":"pointer","gesture":0,
            "fields":["seq","ms","x","y","shape","buttons"],"samples":[[2,100,600,380,0,1],[3,400,900,380,0,0]]}}),
        json!({"kind":"stop","seq":4,"elapsed_ms":4000,"details":{}})]);
    let mut p = Player::new(&egui::Context::default(),Recording::load(&log,None).unwrap());
    p.playing=false;
    p.at=150.;
    egui::Context::default().run(headless::frame_input(Rect::from_min_size(Pos2::ZERO,Vec2::new(1400.,910.)),Instant::now(),vec![]),|c|p.edit_frame(c,None,0.))
}
fn tip() -> Pos2 {
    pointer_shapes().shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Path(path) if path.closed && path.points.len()==7 => Some(path.points[0]),
        _ => None
    }).unwrap()
}
#[test]
fn replay_arrow_position() {
    assert!(tip().distance(Pos2::new(518.,316.5)) < 1., "{:?}",tip());
}
#[test]
fn replay_ring_position() {
    assert!(pointer_shapes().shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.center.distance(Pos2::new(518.,316.5))<1.)));
}
#[test]
fn replay_arrow_clock() {
    assert!(tip().x < 600.);
}

#[test]
fn replay_damaged_replacement_requires_change() {
    use replay::Request;
    for (bytes, writable) in [(b"{".as_slice(), true), (br#"{"version":2}"#.as_slice(), false)] {
        let mut b = Bar::new();
        (b.p.storage,b.p.writable) = restore_block(&mut b.p.studio,bytes);
        assert_eq!(b.p.writable,writable);
        for r in [Request::Begin,Request::End,Request::Undo] {
            assert!(!r.apply(&mut b.p.studio));
        }
        b.p.at=2000.;
        b.send(vec![egui::Event::Key { key:egui::Key::K, physical_key:None, pressed:true, repeat:false, modifiers:Modifiers::CTRL }]);
        // Saved by a newer viewer: nothing can be kept, so nothing can be edited.
        assert_eq!(b.p.studio.clips().len(),1+usize::from(writable));
        assert_eq!(b.p.dirty.is_some(),writable);
    }
}

/// J runs back over a removed part and stops at the start. L and K as in the key table.
#[test]
fn replay_plays_backwards_to_the_start() {
    let mut b = Bar::new();
    assert!(b.p.studio.extract(2000.,8000.));
    b.p.at = 8100.;
    b.send(vec![key(egui::Key::J)]);
    let mut last = b.p.studio.output_at(b.p.at);
    for _ in 0..200 {
        b.send(vec![]);
        let now = b.p.studio.output_at(b.p.at);
        assert!(now <= last && (b.p.at <= 2000. || b.p.at >= 8000.), "{}", b.p.at);
        last = now;
        if !b.p.playing { break; }
    }
    assert!(!b.p.playing && b.p.at==0., "{}", b.p.at);
    for (k,rate) in [(egui::Key::L,Some(1.)),(egui::Key::L,Some(2.)),(egui::Key::K,None),(egui::Key::J,Some(-1.))] {
        b.p.at = 9000.;
        b.send(vec![egui::Event::Key { key:k, physical_key:None, pressed:false, repeat:false, modifiers:Modifiers::NONE }]);
        b.send(vec![key(k)]);
        assert_eq!(b.p.playing.then_some(b.p.rate),rate);
    }
}

/// Save failures come first in the title bar, in red.
#[test]
fn replay_failed_save_is_red() {
    let mut b = Bar::new();
    let dir = TempDir::new("failed_save");
    b.p.writer = Some(saves::Writer::new(dir.join("gone.takm"),"1".into(),0,String::new()));
    b.p.studio.cut(2000.);
    b.p.dirty = Some(0.);
    b.p.save();
    while b.p.storage=="Saving edits…" { std::thread::sleep(Duration::from_millis(5)); b.send(vec![]); }
    b.send(vec![]);
    assert!(b.p.editor.failed && b.p.editor.notice.starts_with("Save failed. "), "{}", b.p.editor.notice);
    assert!(!b.p.editor.notice.contains("편집 저장 실패"));
}

/// A take that already plays when the recording starts, or that an agent plays, is no idle time.
#[test]
fn playback_counts_whoever_started_it() {
    let root = TempDir::new("playing");
    for (n, (actor, ends)) in [("program", true), ("program", false), ("agent", true), ("user", true)].into_iter().enumerate() {
        let who = json!({"actor":actor,"by":"live","via":"command"});
        let mut rows = vec![start([0., 0., 1200., 760.]),
            json!({"kind":"playback_start","seq":2,"elapsed_ms":16,"text":"Playback started","source":who,"details":{"gesture":1}})];
        if ends { rows.push(json!({"kind":"playback_end","seq":3,"elapsed_ms":9800,"source":who,"details":{"gesture":1}})); }
        rows.push(json!({"kind":"stop","seq":4,"elapsed_ms":10000,"details":{}}));
        let mut s = Recording::load(&write(&root.join(n.to_string()), &rows), None).unwrap().studio;
        assert!(!s.can_clean() && !s.clean_up(), "{actor} {ends}");
        // The program still has no caption of its own.
        assert_eq!(s.actions().len(), (actor != "program") as usize);
    }
}
