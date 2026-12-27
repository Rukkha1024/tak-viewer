//! Repeated synthetic input must give identical document, undo and view state with logging on or off.
use crate::app::*;
use std::hash::{Hash, Hasher};
use std::collections::hash_map::DefaultHasher;

pub(in crate::app) struct Rng(pub(in crate::app) u64);
impl Rng {
    pub(in crate::app) fn next(&mut self, n: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 11) as usize % n }
}
pub(in crate::app) fn mods(m: u8) -> Modifiers { Modifiers { ctrl: m & 1 != 0, command: m & 1 != 0, shift: m & 2 != 0, alt: m & 4 != 0, mac_cmd: false } }
type Frames = Vec<(Vec<egui::Event>, u8)>;

const EDIT: &[(Key, u8)] = &[(Key::C, 0), (Key::C, 0), (Key::C, 2), (Key::X, 0), (Key::X, 2), (Key::D, 2), (Key::D, 2), (Key::Delete, 0), (Key::Delete, 0),
    (Key::S, 0), (Key::A, 0), (Key::Q, 0), (Key::Z, 0), (Key::Z, 2), (Key::V, 0), (Key::B, 0), (Key::V, 2), (Key::B, 2), (Key::A, 1), (Key::M, 0), (Key::T, 0), (Key::T, 0),
    (Key::K, 4), (Key::K, 6), (Key::Num1, 0)];
const VIEW: &[(Key, u8)] = &[(Key::Space, 0), (Key::ArrowRight, 0), (Key::ArrowLeft, 0), (Key::ArrowUp, 0), (Key::Home, 0), (Key::End, 0), (Key::L, 0), (Key::G, 0),
    (Key::F, 0), (Key::F, 2), (Key::OpenBracket, 0), (Key::CloseBracket, 0), (Key::OpenBracket, 2), (Key::Escape, 0), (Key::Escape, 0), (Key::Enter, 0), (Key::Tab, 0),
    (Key::B, 1), (Key::J, 1), (Key::B, 5), (Key::Tab, 1), (Key::PageDown, 1), (Key::PageDown, 0), (Key::PageUp, 0), (Key::F2, 0), (Key::W, 1), (Key::T, 1), (Key::T, 3)];

pub(in crate::app) struct Run { pub(in crate::app) ctx: egui::Context, pub(in crate::app) app: TakViewerApp, pub(in crate::app) t: f64 }

impl Run {
    pub(in crate::app) fn frame(&mut self, events: Vec<egui::Event>, m: Modifiers, dt: f64) -> egui::FullOutput {
        self.t += dt;
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
        let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, modifiers: m, events, time: Some(self.t), ..Default::default() };
        eframe::App::raw_input_hook(&mut self.app, &self.ctx, &mut raw);
        self.ctx.run(raw, |ctx| self.app.frame(ctx))
    }
    fn busy(&self) -> bool {
        self.app.views.iter().enumerate().any(|(k, v)| v.busy() || v.comments.pending != 0 || v.edit_refresh.is_some() || self.app.marker_job_running(k) || self.app.marker_saving(k)
            || (self.app.open_views().contains(&k) && v.data.is_some() && v.comments.target.as_ref().is_some_and(Result::is_ok)
                && v.comments.id_pool.is_none() && v.comments.id_error.is_none()))
    }
    /// Time stands still while workers finish, so both sides see the same clock.
    pub(in crate::app) fn settle(&mut self, m: Modifiers) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.busy() { if Instant::now() > end { println!("VF STUCK note {:?}", self.app.takm_note); break; } std::thread::sleep(Duration::from_millis(1)); self.frame(vec![], m, 0.0); }
    }
    fn state(&self) -> [String; 4] {
        let a = &self.app;
        let (mut tracks, mut words) = (vec![], String::new());
        for (k, v) in a.views.iter().enumerate() {
            let Some(d) = &v.data else { continue };
            for t in &d.take.trajectories {
                let mut h = DefaultHasher::new();
                (k, t.slot, t.frames.len()).hash(&mut h);
                if t.slot.is_some() { t.name.hash(&mut h); }
                for (f, p) in t.frames.iter().zip(t.xyz.iter()) { (f, p.map(f32::to_bits)).hash(&mut h); }
                tracks.push(h.finish());
            }
            if let Some(doc) = &v.edit_document {
                let doc = doc.lock().unwrap();
                words += &format!(" d{k}{}", u8::from(doc.is_dirty()));
                for t in doc.snapshot().tracks() {
                    let mut h = DefaultHasher::new();
                    (k, 7, t.label.map(|l| l.slot)).hash(&mut h);
                    for s in t.samples.iter() { (s.frame(), s.xyz().map(f32::to_bits)).hash(&mut h); }
                    tracks.push(h.finish());
                }
            }
        }
        tracks.sort_unstable();
        let mut h = DefaultHasher::new(); tracks.hash(&mut h);
        let comments: Vec<_> = a.views.iter().enumerate().flat_map(|(k, v)| v.comments.list.list().iter().map(move |c| format!("{k}:{}:{:?}:{}-{}:{}:{}", c.id, c.markers, c.start, c.end, c.comment_type, c.text))).collect();
        let undo = a.history.kinds();
        let view: Vec<_> = a.views.iter().filter(|v| v.data.is_some()).map(|v| {
            let mut h = DefaultHasher::new(); format!("{:?}", v.cam).hash(&mut h);
            format!("f{} r{:?} w{:?} s{:?} p{} c{:x} a{:?} o{:?}", v.pb.frame, v.range, v.pb.working_range(), v.ordered_selection(), v.pb.playing, h.finish() & 0xffff, v.armed_label.map(|l| l.slot), v.shown)
        }).collect();
        let mut opts = DefaultHasher::new(); format!("{:?}{:?}", a.settings.scene, a.settings.graph_float).hash(&mut opts);
        [format!("{:016x} n{}{words}", h.finish(), tracks.len()), comments.join("|"),
         format!("undo{} redo{} open{} {:?}", undo.len(), a.history.redo.len(), a.history.merge_open, undo.iter().rev().take(6).collect::<Vec<_>>()),
         format!("act{} tabs{} dock{:?} set{:x} edit{} {}", a.active, a.layout_tabs.tabs().len(), a.open_views(), opts.finish() & 0xffff, a.comment_edit.is_some(), view.join(" / "))]
    }
}

fn key(k: Key, m: u8, repeat: bool, down: bool) -> egui::Event {
    egui::Event::Key { key: k, physical_key: Some(k), pressed: down, repeat, modifiers: mods(m) }
}
fn but(at: egui::Pos2, b: egui::PointerButton, down: bool, m: u8) -> egui::Event { egui::Event::PointerButton { pos: at, button: b, pressed: down, modifiers: mods(m) } }
use egui::{Event::PointerMoved, PointerButton::{Primary, Secondary, Middle}};

fn tap(k: Key, m: u8, hold: usize) -> Frames {
    let mut f = vec![(vec![key(k, m, false, true)], m)];
    for _ in 1..hold { f.push((vec![key(k, m, true, true)], m)); }
    f.push((vec![key(k, m, false, false)], m)); f.push((vec![], 0)); f
}

impl Run {
    fn anywhere(&self, r: &mut Rng) -> egui::Pos2 { egui::pos2(r.next(1600) as f32, 28.0 + r.next(930) as f32) }
    fn marker(&self, r: &mut Rng) -> Option<egui::Pos2> {
        let v = &self.app.views[self.app.active];
        let d = v.data.as_ref()?;
        let n = d.markers.len();
        if n == 0 || !v.scene_rect.is_positive() { return None; }
        let i = r.next(n);
        let p = v.cam.view(v.scene_rect).project(d.markers[i].position(v.pb.frame)?)?.0;
        v.scene_rect.contains(p).then_some(p)
    }
    pub(in crate::app) fn action(&self, r: &mut Rng) -> (Frames, String) {
        let n = r.next(100);
        let place = |r: &mut Rng| self.marker(r).unwrap_or_else(|| self.anywhere(r));
        match n {
            0..=29 => { let (k, m) = EDIT[r.next(EDIT.len())]; let h = [1, 1, 1, 3][r.next(4)]; (tap(k, m, h), format!("edit {k:?} m{m} x{h}")) }
            30..=39 => { let (k, m) = [(Key::Z, 1), (Key::Z, 1), (Key::Y, 1), (Key::Z, 3)][r.next(4)]; (tap(k, m, 1), format!("history {k:?} m{m}")) }
            40..=42 => (tap(Key::S, 1, 1), "save".into()),
            43..=54 => { let (k, m) = VIEW[r.next(VIEW.len())]; let h = [1, 1, 5][r.next(3)]; (tap(k, m, h), format!("view {k:?} m{m} x{h}")) }
            55..=66 => { let at = place(r); let m = [0, 0, 0, 1, 2][r.next(5)]; (vec![(vec![PointerMoved(at)], m), (vec![but(at, Primary, true, m)], m), (vec![but(at, Primary, false, m)], m)], format!("marker {at:?} m{m}")) }
            67..=81 => {
                // Keys while a mouse button is down.
                let at = if r.next(3) == 0 { self.anywhere(r) } else { place(r) };
                let b = [Primary, Primary, Secondary, Middle][r.next(4)];
                let to = if r.next(2) == 0 { at } else { self.anywhere(r) };
                let mut f = vec![(vec![PointerMoved(at)], 0), (vec![but(at, b, true, 0)], 0)];
                let mut name = format!("held {b:?} {at:?} {to:?}");
                for i in 1..=3 {
                    f.push((vec![PointerMoved(at.lerp(to, i as f32 / 3.0))], 0));
                    let (k, m) = if r.next(2) == 0 { EDIT[r.next(EDIT.len())] } else { [(Key::Z, 1), (Key::Y, 1), (Key::T, 0), (Key::ArrowRight, 0), (Key::Space, 0), (Key::A, 1), (Key::L, 0), (Key::S, 1), (Key::K, 4)][r.next(9)] };
                    f.push((vec![key(k, m, false, true)], m)); f.push((vec![key(k, m, false, false)], m));
                    name += &format!(" {k:?} m{m}");
                }
                f.push((vec![but(to, b, false, 0)], 0));
                (f, name)
            }
            82..=84 => { let (a, b) = (EDIT[r.next(EDIT.len())], EDIT[r.next(EDIT.len())]); (vec![(vec![key(a.0, a.1, false, true), key(b.0, b.1, false, true)], a.1), (vec![key(a.0, a.1, false, false), key(b.0, b.1, false, false)], 0)], format!("two {a:?} {b:?}")) }
            85..=88 => { let mut f = vec![]; for c in ["1", "2", "a", "ㅊ", "x"].iter().take(1 + r.next(5)) { f.push((vec![egui::Event::Text(c.to_string())], 0)); } f.extend(tap([Key::Enter, Key::Escape, Key::Tab][r.next(3)], 0, 1)); (f, "type".into()) }
            89..=92 => { let at = place(r); (vec![(vec![PointerMoved(at)], 0), (vec![but(at, Secondary, true, 0)], 0), (vec![but(at, Secondary, false, 0)], 0)], format!("right {at:?}")) }
            93..=94 => { let at = self.anywhere(r); let y = [-60.0, 60.0][r.next(2)]; (vec![(vec![PointerMoved(at)], 0), (vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), modifiers: mods(0) }], 0)], format!("wheel {at:?}")) }
            _ => { let at = self.anywhere(r); let c = 1 + r.next(2); let mut f = vec![(vec![PointerMoved(at)], 0)]; for _ in 0..c { f.push((vec![but(at, Primary, true, 0)], 0)); f.push((vec![but(at, Primary, false, 0)], 0)); } (f, format!("click {at:?} x{c}")) }
        }
    }
    fn undo_all(&mut self, k: Key, out: &mut Vec<(String, [String; 4])>) {
        for i in 0..500 {
            let left = if k == Key::Z { self.app.history.undo.len() } else { self.app.history.redo.len() };
            if left == 0 { break; }
            for (e, m) in tap(k, 1, 1) { self.frame(e, mods(m), 1.0 / 60.0); self.settle(mods(m)); }
            let now = if k == Key::Z { self.app.history.undo.len() } else { self.app.history.redo.len() };
            out.push((format!("all {k:?} {i}"), self.state()));
            if now == left { break; }
        }
    }
}

fn sessions(rec: bool, seed: u64, steps: usize, dir: &Path) -> (Vec<(String, [String; 4])>, Option<PathBuf>) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    for (name, bytes) in [("a.takm", tak_core::sample_tak::sample_tak_for_label_walk()), ("b.takm", tak_core::sample_tak::sample_tak_for_legs())] {
        tak_core::takm::write(&mut std::fs::File::create(dir.join(name)).unwrap(), &bytes, "synthetic.tak", "").unwrap();
    }
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
    app.workspace.add_root(dir.to_path_buf());
    app.settings.comment_hotkeys.insert("Range OK".into(), "Alt+K".into());
    app.settings.comment_hotkeys.insert("Range bad".into(), "Alt+Shift+K".into());
    let mut run = Run { ctx, app, t: 10.0 };
    for _ in 0..3 { run.frame(vec![], mods(0), 0.0); }
    run.settle(mods(0));
    // Workspace listing arrives on its own thread.
    for _ in 0..40 { std::thread::sleep(Duration::from_millis(5)); run.frame(vec![], mods(0), 0.0); }
    if seed % 3 == 0 { run.app.show_pane(Pane::Comments); }
    if seed % 4 == 1 { run.app.show_pane(Pane::Graph); }
    run.app.labeling_mode = if seed % 2 == 0 { crate::ui::labeling::LabelingMode::QuickLabel } else { Default::default() };
    run.app.views[0].select(0, false);
    for _ in 0..5 { run.frame(vec![], mods(0), 1.0 / 60.0); }
    run.app.quiet();
    if rec { run.app.start_test_action_log(&run.ctx.clone(), dir.with_extension("log")); }
    run.frame(vec![], mods(0), 1.0 / 60.0);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut out = vec![];
    for _ in 0..steps {
        let (frames, name) = run.action(&mut rng);
        for (e, m) in frames { run.frame(e, mods(m), 1.0 / 60.0); run.settle(mods(m)); }
        // Past the double click time.
        for _ in 0..22 { run.frame(vec![], mods(0), 1.0 / 60.0); }
        run.settle(mods(0));
        run.app.notice = None;
        out.push((name, run.state()));
    }
    for _ in 0..3 { for (e, m) in tap(Key::Escape, 0, 1) { run.frame(e, mods(m), 1.0 / 60.0); run.settle(mods(m)); } }
    run.undo_all(Key::Z, &mut out);
    run.undo_all(Key::Y, &mut out);
    let log = if rec { run.app.finish_action_log().unwrap() } else { None };
    // What is on disk now.
    let mut left: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    left.sort();
    for p in left.iter().filter(|p| p.extension().is_some_and(|e| e == "takm")) {
        let ctx = egui::Context::default();
        let app = TakViewerApp::build(&ctx, None, vec![p.clone()], None, None);
        let mut r = Run { ctx, app, t: 10.0 };
        for _ in 0..3 { r.frame(vec![], mods(0), 0.0); }
        r.settle(mods(0));
        let s = r.state();
        out.push((format!("disk {}", p.file_name().unwrap().to_string_lossy()), [s[0].clone(), s[1].clone(), String::new(), String::new()]));
    }
    out.push(("files".into(), [format!("{:?}", left.iter().map(|p| p.file_name().unwrap().to_owned()).collect::<Vec<_>>()), String::new(), String::new(), String::new()]));
    (out, log)
}

fn seeds() -> std::ops::RangeInclusive<u64> { 1..=16 }
const STEPS: usize = 250;

fn many<T: Send>(run: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicU64::new(*seeds().start());
    let got = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| for _ in 0..8 { s.spawn(|| loop {
        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if seed > *seeds().end() { break; }
        let v = run(seed); got.lock().unwrap().push((seed, v));
    }); });
    let mut got = got.into_inner().unwrap(); got.sort_by_key(|g| g.0);
    got.into_iter().map(|g| g.1).collect()
}

#[test]
#[ignore = "16 synthetic sessions, each repeated three times"]
fn vfinal_on_off() {
    let dir = tak_core::test_support::TempDir::new("viewer_paired");
    // off, off again (is the harness steady?), on
    let got = many(|s| {
        let d = dir.join(format!("s{s}"));
        let a = sessions(false, s, STEPS, &d).0; let b = sessions(false, s, STEPS, &d).0; let (c, log) = sessions(true, s, STEPS, &d);
        (a, b, c, log)
    });
    for (i, (a, b, c, _log)) in got.into_iter().enumerate() {
        let seed = i + 1;
        let normalized = |xs: &Vec<(String, [String; 4])>| {
            let mut result = xs.clone();
            for (_, row) in &mut result {
                row[1] = row[1].split('|').map(|s| {
                    if let Some((slot, tail)) = s.split_once(':') {
                        if let Some((id, body)) = tail.split_once(':') {
                            if id.parse::<u64>().is_ok() { return format!("{slot}:{body}"); }
                        }
                    }
                    s.to_owned()
                }).collect::<Vec<_>>().join("|");
            }
            result
        };
        let (a,b,c) = (normalized(&a), normalized(&b), normalized(&c));
        let first = |x: &Vec<(String, [String; 4])>, y: &Vec<(String, [String; 4])>| x.iter().zip(y).position(|(p, q)| p != q).or((x.len() != y.len()).then_some(x.len().min(y.len())));
        let by_part: Vec<usize> = (0..4).map(|p| a.iter().zip(&c).filter(|(x, y)| x.1[p] != y.1[p]).count()).collect();
        println!("VFON seed {seed} rows {} steady {:?} on-vs-off first {:?} parts data/comments/undo/view {by_part:?}", a.len(), first(&a, &b), first(&a, &c));
        if let Some(n) = first(&a, &c) { for m in n.saturating_sub(1)..(n + 2).min(a.len()).min(c.len()) { println!("VFON   {m} {}\nVFON     off {:?}\nVFON     on  {:?}", a[m].0, a[m].1, c[m].1); } }
        assert!(a == b && a == c);
    }
}
