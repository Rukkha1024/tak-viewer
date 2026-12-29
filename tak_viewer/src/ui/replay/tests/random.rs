//! Long runs of random edits through keys, fields, menus and drags, as a person makes them.
use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// 0 to 1.
    fn part(&mut self) -> f64 {
        self.below(10_001) as f64 / 1e4
    }
    fn yes(&mut self) -> bool {
        self.below(2) == 0
    }
}

/// The edits so far. A panic inside the window prints them, too.
#[derive(Debug)]
struct Log(Vec<String>);
impl Drop for Log {
    fn drop(&mut self) {
        if std::thread::panicking() {
            println!("{:?}", self.0);
        }
    }
}

/// Everything that has to hold after every frame.
fn sound(a: &Test, what: &str) {
    let (c, length) = (a.s.clips(), a.s.length());
    assert!(!c.is_empty(), "{what}");
    let (mut end, mut out) = (0., 0.);
    for (i, p) in c.iter().enumerate() {
        // Removed time is at least visible in the numbers, or there is none.
        assert!(p.start == end || p.start - end > 1e-4, "{what}: part {i} starts {:e} after the one before", p.start - end);
        assert!(p.end - p.start >= 60. - 1e-6, "{what}: part {i} has {} ms", p.end - p.start);
        assert!(SPEEDS.contains(&p.speed), "{what}: part {i} at {}", p.speed);
        // One behind the other in the result.
        assert!((a.s.cut_times().at(i) - out).abs() < 1e-6, "{what}: part {i}");
        out += p.duration();
        end = p.end;
    }
    assert!(end == length || length - end > 1e-4, "{what}: the end is {:e} away", length - end);
    assert!((a.s.output_len() - out).abs() < 1e-6, "{what}");
    assert!((0. ..=length).contains(&a.t) && (a.s.kept(a.t) || a.t == end), "{what}: playhead {}", a.t);
    assert!(a.ed.marks.iter().flatten().all(|t| (0. ..=length).contains(t)), "{what}: marks {:?}", a.ed.marks);
    assert!(a.ed.selected.is_none_or(|i| i < c.len()), "{what}: selected {:?}", a.ed.selected);
    assert!(a.ed.scale.is_finite() && a.ed.scale > 0. && a.ed.from.is_finite() && a.ed.from >= 0., "{what}");
}

/// Send the events in one frame, or one after the other.
fn send(a: &mut Test, together: bool, events: Vec<Event>, what: &str) {
    if together {
        a.frame(events);
        return sound(a, what);
    }
    for e in events {
        a.frame(vec![e]);
        sound(a, what);
    }
}
fn key(k: Key, m: u8) -> [Event; 2] {
    [true, false].map(|pressed| Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: held(m) })
}
fn mouse(p: Pos2, button: PointerButton) -> [Event; 3] {
    let b = |pressed| Event::PointerButton { pos: p, button, pressed, modifiers: ALL };
    [Event::PointerMoved(p), b(true), b(false)]
}
const ALL: Modifiers = Modifiers::NONE;

/// One random edit. `short`: mostly cuts and drags near the start, where parts are short.
fn edit(a: &mut Test, r: &mut Rng, short: bool, log: &mut Log) {
    // What the last one left open.
    while a.ed.clock.is_some() || a.ed.dialog.is_some() || a.ed.menu.is_some() {
        send(a, true, key(Key::Escape, 0).to_vec(), "close");
    }
    let x = a.ed.axis.unwrap();
    let together = r.yes();
    // A place in the rows, often close to a cut.
    let spot = |a: &Test, r: &mut Rng| {
        let n = a.s.clips().len() + 1;
        let n = if r.yes() { n.min(4) } else { n };
        let near = x.x(a.s.cut_times().at(r.below(n))) + r.below(17) as f32 - 8.;
        let any = x.left + x.width * r.part() as f32;
        pos2(if near > x.left && near < x.area.right() && r.yes() { near } else { any }, x.rows.bottom() - 10.)
    };
    let kind = if short && r.below(8) > 0 { [0, 12][r.below(2)] } else { r.below(13) };
    let (what, events) = match kind {
        // A time as typed, in hundredths, then often a cut there.
        0..=2 => {
            // Often close to a cut or to the start: that makes short parts.
            let near = a.s.cut_times().at(r.below(a.s.clips().len() + 1)) + (r.below(101) as f64 - 50.) * 10.;
            let t = [near.max(0.), 1000. * r.part(), a.s.output_len() * r.part()][r.below(3)];
            let t = format!("{:.2}", t / 1000.);
            let p = a.find(Hit::Clock(false)).center();
            let mut e = mouse(p, PointerButton::Primary).to_vec();
            e.push(Event::Text(t.clone()));
            e.extend(key(Key::Enter, 0));
            if r.below(3) > 0 {
                e.extend(key(Key::K, 2));
            }
            (format!("time {t}"), e)
        }
        3 => {
            let list = [(Key::I, 0), (Key::O, 0), (Key::X, 0), (Key::Q, 0), (Key::W, 0), (Key::Quote, 0), (Key::Delete, 0), (Key::D, 0)];
            let (k, m) = list[r.below(list.len())];
            (format!("{k:?}"), key(k, m).to_vec())
        }
        4 => {
            let list = [(Key::Z, 2), (Key::Z, 3), (Key::ArrowUp, 0), (Key::ArrowDown, 0), (Key::ArrowLeft, 1), (Key::ArrowRight, 0),
                (Key::Equals, 0), (Key::Minus, 0), (Key::Backslash, 0), (Key::S, 0), (Key::Home, 0), (Key::End, 0), (Key::M, 1)];
            let (k, m) = list[r.below(list.len())];
            (format!("{k:?} {m}"), key(k, m).to_vec())
        }
        5 => {
            let t = [Key::V, Key::B, Key::R, Key::C][r.below(4)];
            (format!("tool {t:?}"), key(t, 0).to_vec())
        }
        6 => {
            // In and Out at two places, then out with it.
            let mut e = vec![];
            for k in [Key::I, Key::O] {
                let p = pos2(x.left + x.width * r.part() as f32, x.area.top() + 5.);
                e.extend(mouse(p, PointerButton::Primary));
                e.extend(key(k, 0));
            }
            e.extend(key(Key::Quote, 0));
            ("extract".into(), e)
        }
        7 => {
            let p = spot(a, r);
            (format!("click {p:?}"), mouse(p, PointerButton::Primary).to_vec())
        }
        8 => {
            let p = spot(a, r);
            send(a, true, key(Key::V, 0).to_vec(), "select tool");
            send(a, true, mouse(p, PointerButton::Primary).to_vec(), "select");
            let text = if r.yes() { format!("{}", 40 + r.below(1600)) } else { format!("{:.2}", 0.05 + 8. * r.part()) };
            let mut e = key(Key::R, 2).to_vec();
            if text.contains('.') && !together {
                e.extend(key(Key::Tab, 0));
            }
            e.push(Event::Text(text.clone()));
            e.extend(key(Key::Enter, 0));
            (format!("speed {text}"), e)
        }
        9 => {
            // Restore, join, or what else the menu has.
            let p = spot(a, r);
            send(a, together, mouse(p, PointerButton::Secondary).to_vec(), "menu");
            let rows: Vec<_> = a.ed.hits.iter().filter(|_| a.ed.menu.is_some()).map(|h| h.0.center()).collect();
            if rows.is_empty() {
                return;
            }
            a.frame(vec![]);
            (format!("menu {:?}", a.ed.menu), mouse(rows[r.below(rows.len())], PointerButton::Primary).to_vec())
        }
        10 if r.below(4) == 0 => ("clean up".into(), key(Key::V, 0).into_iter().chain(a.ed.hits.iter()
            .find(|h| h.1 == Hit::Do(Act::CleanUp)).map(|h| mouse(h.0.center(), PointerButton::Primary)).into_iter().flatten()).collect()),
        // Edges: trim or stretch, there and back, sometimes given up.
        _ => {
            let k = [Key::V, Key::B, Key::R][r.below(3)];
            send(a, true, key(k, 0).to_vec(), "tool");
            let p = spot(a, r);
            let before = a.s.clips().to_vec();
            let mut e = mouse(p, PointerButton::Primary).to_vec();
            let release = e.pop().unwrap();
            let mut to = p;
            for _ in 0..1 + r.below(4) {
                to.x = p.x + (r.part() * 400. - 200.) as f32 * if r.yes() { 0.1 } else { 1. };
                e.push(Event::PointerMoved(to));
            }
            if r.below(6) == 0 {
                e.extend(key(Key::Escape, 0));
            }
            e.push(release);
            let what = format!("drag {k:?} {p:?} to {to:?}");
            log.0.push(what.clone());
            send(a, together, e, "after the last one");
            // A trim leaves 300 ms, or a part that is shorter already as it was.
            if before.len() == a.s.clips().len() {
                for (old, new) in before.iter().zip(a.s.clips()) {
                    let (old, new) = (old.end - old.start, new.end - new.start);
                    assert!(new >= old.min(300.) - 1e-6, "{old} became {new}");
                }
            }
            return;
        }
    };
    log.0.push(what);
    send(a, together, events, "after the last one");
}

/// Nothing breaks, no part ends up under its limit, and undo leads back to the recording.
#[test]
fn random_edits_keep_every_rule() {
    for seed in 1..=RUNS {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut a = Test::new();
        let length = [700., 1500., 9000., 60_000. + r.below(1000) as f64][r.below(4)];
        let actions = (0..12).map(|_| {
            let who = [Who::Shortcut, Who::Mouse, Who::Agent][r.below(3)];
            action((length * r.part()).round(), 0., who, "Space", "x")
        }).collect();
        a.s = Studio::new(actions, length, [1200., 760.]);
        (a.ed, a.t) = (Default::default(), 0.);
        a.frame(vec![]);
        let mut log = Log(vec![format!("seed {seed}, {length} ms")]);
        // Hundredths of a changed speed are no whole recorded ms.
        if r.below(4) > 0 {
            a.s.set_speed(0, (50 + r.below(100)) as f64 / 100.);
        }
        for _ in 0..40 {
            edit(&mut a, &mut r, length < 9000., &mut log);
        }
        // Close what is still open. Then all the way back and forth.
        a.tap(Key::Escape);
        let (last, mut steps) = (a.parts(), 0);
        while a.s.can_undo() {
            steps += 1;
            a.key(Key::Z, held(2));
            sound(&a, "undo");
        }
        assert_eq!(a.parts(), [(0., length, 1.)]);
        for _ in 0..steps {
            a.key(Key::Y, held(2));
            sound(&a, "redo");
        }
        assert_eq!(a.parts(), last);
    }
}
/// Recordings per run of the tests.
const RUNS: u64 = 600;
