use super::*;
use crate::model::action_studio::{Action, Clip};
use egui::{Event, Modifiers, PointerButton};
use keys::KEYS;
use Request as R;
mod edges;
mod order;
mod random;
#[cfg(windows)]
mod real_keys;

struct Test {
    ctx: egui::Context,
    ed: Editor,
    s: Studio,
    t: f64,
    rate: f64,
    size: [usize; 2],
    pointer: Option<Pointer>,
    editable: bool,
    clock: f64,
    held: Modifiers,
    sent: Vec<R>,
}
fn action(time: f64, length: f64, who: Who, keys: &str, caption: &str) -> Action {
    Action { seq: time.to_bits(), start: time, who, length, keys: keys.into(), caption: caption.into(),
        target: (who == Who::Mouse).then_some([300., 300.]) }
}
/// 19 seconds: idle from 13.9 to 17.6, otherwise busy or playing.
fn sample() -> Studio {
    use Who::*;
    let list = [
        (1200., 0., Shortcut, "Space", "Play"), (4200., 0., Shortcut, "Space", "Pause"),
        (5300., 0., Mouse, "", "Picked LASI"), (6200., 0., Shortcut, "C", "Fill the gap"),
        (7100., 0., Shortcut, "Ctrl+Z", "Undo"), (8300., 900., Mouse, "", "Turned the view"),
        (10200., 0., Mouse, "", "Play button"), (11500., 0., Agent, "", "Selected LTOE"),
        (13000., 0., Mouse, "", "Pause button"), (17600., 0., Mouse, "", "Fill Selected"),
    ];
    Studio::with_playback(list.map(|(t, d, w, k, c)| action(t, d, w, k, c)).into(), 19000., [1200., 760.],
        vec![(1200., 4200.), (10200., 13000.)])
}
impl Test {
    fn new() -> Self {
        let mut a = Self { ctx: Default::default(), ed: Default::default(), s: sample(), t: 5000., rate: 0., size: [1440, 900],
            pointer: None, editable: true, clock: 0., held: Modifiers::NONE, sent: vec![] };
        a.frame(vec![]);
        a
    }
    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.take(egui::RawInput { modifiers: self.held, events, ..Default::default() })
    }
    fn take(&mut self, mut raw: egui::RawInput) -> egui::FullOutput {
        self.clock += 1. / 60.;
        raw.screen_rect = Some(rect(0., 0., self.size[0] as f32, self.size[1] as f32));
        raw.time = Some(self.clock);
        let closing = raw.viewport().close_requested();
        let mut f = Frame { studio: &mut self.s, time: self.t, rate: self.rate, picture: None, pointer: self.pointer,
            estimated: true, editable: self.editable, closing, done: vec![], changes: 0 };
        let output = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| self.ed.show(ui, &mut f));
        });
        (self.t, self.rate) = (f.time, f.rate);
        self.sent.extend(f.done);
        output
    }
    fn find(&mut self, h: Hit) -> Rect {
        self.frame(vec![]);
        self.ed.hits.iter().find(|v| v.1 == h).unwrap_or_else(|| panic!("missing {h:?}")).0
    }
    fn shown(&mut self, h: Hit) -> bool {
        self.frame(vec![]);
        self.ed.hits.iter().any(|v| v.1 == h)
    }
    fn button(&mut self, p: Pos2, button: PointerButton, pressed: bool) {
        self.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button, pressed, modifiers: self.held }]);
    }
    fn at(&mut self, p: Pos2) {
        self.button(p, PointerButton::Primary, true);
        self.button(p, PointerButton::Primary, false);
    }
    fn click(&mut self, h: Hit) {
        let p = self.find(h).center();
        self.at(p);
    }
    fn right(&mut self, p: Pos2) {
        self.button(p, PointerButton::Secondary, true);
        self.button(p, PointerButton::Secondary, false);
    }
    fn drag(&mut self, p: Pos2, to: Pos2) {
        self.button(p, PointerButton::Primary, true);
        self.frame(vec![Event::PointerMoved(p.lerp(to, 0.5))]);
        self.frame(vec![Event::PointerMoved(to)]);
        self.button(to, PointerButton::Primary, false);
    }
    fn press(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat, modifiers }]);
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.press(key, modifiers, false);
        self.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }]);
    }
    fn tap(&mut self, key: Key) {
        self.key(key, Modifiers::NONE)
    }
    fn act(&mut self, a: Act) {
        let k = KEYS.iter().find(|k| k.2 == a).unwrap();
        self.key(k.1, held(k.0));
    }
    fn text(&mut self, t: &str) {
        self.frame(vec![Event::Text(t.into())]);
    }
    /// A place in the rows at an output time. The Agent row has no block before 0:11.50.
    fn row(&self, output: f64) -> Pos2 {
        let x = self.ed.axis.unwrap();
        pos2(x.x(output), x.rows.bottom() - 10.)
    }
    fn now(&self) -> f64 {
        self.s.output_at(self.t)
    }
    fn seek(&mut self, output: f64) {
        self.t = self.s.recorded_at(output);
        self.frame(vec![]);
    }
    fn parts(&self) -> Vec<(f64, f64, f64)> {
        self.s.clips().iter().map(|c| (c.start, c.end, c.speed)).collect()
    }
    /// Let the pointer rest and return what the tooltip and the rest of the window say.
    fn rest(&mut self, p: Pos2) -> Vec<String> {
        self.frame(vec![Event::PointerMoved(p)]);
        self.clock += 1.;
        words(&self.frame(vec![])).into_iter().map(|w| w.0).collect()
    }
}
fn held(m: u8) -> Modifiers {
    Modifiers { shift: m & 1 != 0, ctrl: m & 2 != 0, command: m & 2 != 0, ..Modifiers::NONE }
}
fn words(o: &egui::FullOutput) -> Vec<(String, f32)> {
    fn walk(s: &Shape, out: &mut Vec<(String, f32)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => out.push((t.galley.text().to_owned(),
                t.galley.job.sections.iter().map(|s| s.format.font_id.size).fold(f32::MAX, f32::min))),
            _ => {}
        }
    }
    let mut out = vec![];
    o.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

/// One check per row of the key table. A new key needs a new check here.
#[test]
fn every_key_of_the_table() {
    for (mods, key, act, name) in KEYS {
        let mut a = Test::new();
        let press = |a: &mut Test| a.key(key, held(mods));
        match act {
            Act::Tool(t) => {
                a.ed.tool = if t == Tool::Razor { Tool::Select } else { Tool::Razor };
                press(&mut a);
                assert_eq!(a.ed.tool, t, "{name}");
            }
            Act::AddEdit => {
                press(&mut a);
                assert_eq!(a.parts(), [(0., 5000., 1.), (5000., 19000., 1.)]);
                assert!(a.t == 5000. && a.ed.selected.is_none());
            }
            Act::Mark(out) => {
                press(&mut a);
                assert_eq!(a.ed.marks[out as usize], Some(5000.));
            }
            Act::GoMark(out) => {
                a.ed.marks = [Some(2000.), Some(9000.)];
                press(&mut a);
                assert_eq!(a.t, if out { 9000. } else { 2000. });
            }
            Act::ClearMarks => {
                a.ed.marks = [Some(2000.), Some(9000.)];
                press(&mut a);
                assert_eq!(a.ed.marks, [None; 2]);
            }
            Act::MarkClip => {
                a.s.cut(4000.);
                press(&mut a);
                assert_eq!(a.ed.marks, [Some(4000.), Some(19000.)]);
            }
            Act::SelectHere => {
                a.s.cut(4000.);
                press(&mut a);
                assert_eq!(a.ed.selected, Some(1));
            }
            Act::Extract => {
                a.ed.marks = [Some(8000.), Some(11000.)];
                press(&mut a);
                assert_eq!((a.parts(), a.t), (vec![(0., 8000., 1.), (11000., 19000., 1.)], 11000.));
            }
            Act::Delete => {
                a.s.cut(8000.);
                a.ed.selected = Some(0);
                press(&mut a);
                assert_eq!((a.parts(), a.t, a.ed.selected), (vec![(8000., 19000., 1.)], 8000., None), "{name}");
            }
            Act::TrimHere(next) => {
                a.s.cut(4000.);
                a.s.cut(7000.);
                press(&mut a);
                let (left, right) = if next { ((4000., 5000., 1.), 4000. + 1000.) } else { ((5000., 7000., 1.), 4000.) };
                assert_eq!(a.parts(), [(0., 4000., 1.), left, (7000., 19000., 1.)], "{name}");
                assert_eq!(a.now(), right, "the join");
            }
            Act::Speed => {
                a.ed.selected = Some(0);
                press(&mut a);
                assert!(a.ed.dialog.is_some());
            }
            Act::Play => {
                press(&mut a);
                assert_eq!(a.rate, 1.);
                press(&mut a);
                assert_eq!(a.rate, 0.);
            }
            Act::Shuttle(on) => {
                let way = if on { 1. } else { -1. };
                for n in [1., 2., 4., 8., 8.] {
                    press(&mut a);
                    assert_eq!(a.rate, n * way);
                }
                a.rate = -4. * way;
                press(&mut a);
                assert_eq!(a.rate, way, "the other direction starts slow");
            }
            Act::Stop => {
                a.rate = 4.;
                press(&mut a);
                assert_eq!(a.rate, 0.);
            }
            Act::Step(n) => {
                press(&mut a);
                assert_eq!(a.t, 5000. + 10. * n as f64, "{name}");
            }
            Act::Cut(next) => {
                a.s.cut(3000.);
                a.s.cut(7000.);
                press(&mut a);
                assert_eq!(a.t, if next { 7000. } else { 3000. });
                press(&mut a);
                press(&mut a);
                assert_eq!(a.t, if next { 19000. } else { 0. }, "the ends count as cuts");
            }
            Act::End(b) => {
                press(&mut a);
                assert_eq!(a.t, if b { 19000. } else { 0. });
            }
            Act::Action(next) => {
                press(&mut a);
                assert_eq!(a.t, if next { 5300. } else { 4200. });
                press(&mut a);
                assert_eq!(a.t, if next { 6200. } else { 1200. });
            }
            Act::Snap => {
                press(&mut a);
                assert!(a.ed.snap_off);
                press(&mut a);
                assert!(!a.ed.snap_off);
            }
            Act::Bigger(b) => {
                a.act(Act::Bigger(true));
                let old = a.ed.scale;
                press(&mut a);
                assert!(if b { a.ed.scale > old } else { a.ed.scale < old }, "{name}");
            }
            Act::Fit => {
                a.act(Act::Bigger(true));
                let old = (a.ed.scale, a.ed.from);
                press(&mut a);
                assert!((a.ed.scale * 19000. - 1180.).abs() < 0.01 && a.ed.from == 0.);
                press(&mut a);
                assert_eq!((a.ed.scale, a.ed.from), old, "again goes back");
            }
            Act::Undo => {
                a.act(Act::AddEdit);
                press(&mut a);
                assert_eq!(a.parts().len(), 1);
            }
            Act::Redo => {
                a.act(Act::AddEdit);
                a.act(Act::Undo);
                press(&mut a);
                assert_eq!(a.parts().len(), 2, "{name}");
            }
            Act::Close => {
                press(&mut a);
                assert_eq!(a.sent, [R::Close]);
            }
            Act::CleanUp | Act::Watch => unreachable!("no key"),
        }
    }
}

#[test]
fn keys_check_their_modifiers() {
    let mut a = Test::new();
    for (key, m) in [(Key::K, Modifiers::ALT), (Key::Z, Modifiers::NONE), (Key::C, Modifiers::CTRL), (Key::V, Modifiers::SHIFT),
        (Key::W, held(3)), (Key::Delete, held(2))] {
        a.ed.selected = Some(0);
        a.key(key, m);
    }
    assert_eq!((a.parts().len(), a.ed.tool, a.sent.len()), (1, Tool::Select, 0));
    // A held key repeats only where that helps.
    a.press(Key::Space, Modifiers::NONE, false);
    for _ in 0..3 {
        a.press(Key::Space, Modifiers::NONE, true);
    }
    assert_eq!(a.rate, 1.);
    a.press(Key::L, Modifiers::NONE, false);
    for _ in 0..3 {
        a.press(Key::L, Modifiers::NONE, true);
    }
    assert_eq!(a.rate, 2.);
    a.rate = 0.;
    for _ in 0..3 {
        a.press(Key::ArrowRight, Modifiers::NONE, true);
    }
    assert_eq!(a.t, 5030.);
    // Both spellings of Ctrl.
    a.key(Key::K, Modifiers { ctrl: true, ..Modifiers::NONE });
    a.key(Key::Z, Modifiers { command: true, ..Modifiers::NONE });
    assert_eq!(a.sent.iter().filter(|r| matches!(r, R::Cut(_) | R::Undo)).count(), 2);
}

#[test]
fn step_lands_on_whole_hundredths() {
    let mut a = Test::new();
    a.seek(5003.4);
    a.tap(Key::ArrowRight);
    assert_eq!(a.t, 5010.);
    a.seek(3.);
    a.tap(Key::ArrowLeft);
    a.tap(Key::ArrowLeft);
    assert_eq!(a.t, 0.);
    a.seek(18995.);
    a.tap(Key::ArrowRight);
    a.tap(Key::ArrowRight);
    assert_eq!(a.t, 19000.);
}

#[test]
fn play_starts_again_at_the_end() {
    let mut a = Test::new();
    a.s.extract(0., 1000.);
    for key in [Key::Space, Key::L] {
        a.rate = 0.;
        a.seek(18000.);
        a.tap(key);
        assert_eq!((a.t, a.rate), (1000., 1.));
    }
}

#[test]
fn in_out_and_extract_buttons_are_one_step() {
    let mut a = Test::new();
    // Nothing to take out yet.
    assert!(!a.shown(Hit::Do(Act::Extract)) && !a.shown(Hit::Do(Act::GoMark(false))));
    a.seek(8000.);
    a.click(Hit::Do(Act::Mark(false)));
    assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "0:11.00"), "In alone reaches the end");
    a.seek(11000.);
    a.click(Hit::Do(Act::Mark(true)));
    assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "0:03.00"));
    a.ed.selected = Some(0);
    a.click(Hit::Do(Act::Extract));
    assert_eq!((a.s.output_len(), a.now()), (16000., 8000.));
    assert_eq!((a.ed.marks, a.ed.selected), ([None; 2], None));
    a.act(Act::Undo);
    assert_eq!(a.parts(), [(0., 19000., 1.)]);
    assert!(!a.s.can_undo(), "one step");
}

#[test]
fn marks_at_the_edges() {
    let mut a = Test::new();
    // Out alone counts from the start. Out itself stays.
    a.seek(3000.);
    a.act(Act::Mark(true));
    a.act(Act::Extract);
    assert_eq!((a.parts(), a.now()), (vec![(3000., 19000., 1.)], 0.));
    a.act(Act::Undo);
    // The newer mark wins. At the same place both stay.
    for (first, second) in [(false, true), (true, false)] {
        a.ed.marks = [None; 2];
        a.seek(if first { 4000. } else { 9000. });
        a.act(Act::Mark(first));
        a.seek(if first { 9000. } else { 4000. });
        a.act(Act::Mark(second));
        assert_eq!(a.ed.marks[first as usize], None);
        assert!(a.ed.marks[second as usize].is_some());
        a.act(Act::Mark(first));
        assert_eq!(a.ed.marks[0], a.ed.marks[1]);
    }
    // Everything marked: nothing would be left.
    a.ed.marks = [Some(0.), None];
    a.act(Act::Extract);
    assert_eq!((a.parts().len(), a.ed.marks[0]), (1, Some(0.)));
    // Marks hold on to the recording when time before them goes.
    a.ed.marks = [Some(8000.), Some(11000.)];
    a.s.extract(1000., 3000.);
    let x = a.find(Hit::Mark(false));
    assert!((x.center().x - a.ed.axis.unwrap().x(6000.) - 6.5).abs() < 0.1);
    // An Out at a join and an In at the next clip mean the same place.
    a.ed.marks = [Some(3000.), Some(3000.)];
    a.act(Act::Extract);
    assert_eq!(a.s.output_len(), 17000.);
}

#[test]
fn mark_handles_drag_and_stop_at_each_other() {
    let mut a = Test::new();
    a.ed.marks = [Some(8000.), Some(11000.)];
    let at = |a: &Test, t: f64| pos2(a.ed.axis.unwrap().x(t), 732.);
    let p = a.find(Hit::Mark(false)).center();
    let to = at(&a, 9500.);
    a.drag(p, to);
    assert!((a.ed.marks[0].unwrap() - 9500.).abs() < 10.);
    let p = a.find(Hit::Mark(true)).center();
    let to = at(&a, 2000.);
    a.drag(p, to);
    assert!(a.ed.marks[1] > a.ed.marks[0]);
    assert_eq!(a.s.output_len(), 19000.);
    // Escape puts the mark back.
    let before = a.ed.marks;
    let p = a.find(Hit::Mark(true)).center();
    a.button(p, PointerButton::Primary, true);
    a.frame(vec![Event::PointerMoved(p + vec2(200., 0.))]);
    assert_ne!(a.ed.marks, before);
    a.tap(Key::Escape);
    assert_eq!(a.ed.marks, before);
}

#[test]
fn trim_to_the_playhead_keeps_marks_and_has_limits() {
    let mut a = Test::new();
    a.ed.marks = [Some(8000.), Some(11000.)];
    a.tap(Key::Q);
    assert_eq!((a.parts(), a.now()), (vec![(5000., 19000., 1.)], 0.));
    assert_eq!(a.ed.marks, [Some(8000.), Some(11000.)]);
    a.tap(Key::Q);
    assert_eq!(a.parts().len(), 1, "nothing before the start");
    a.seek(4000.);
    a.tap(Key::W);
    assert_eq!((a.parts(), a.now()), (vec![(5000., 9000., 1.)], 4000.));
    a.tap(Key::W);
    assert_eq!(a.s.output_len(), 4000., "nothing after the end");
    a.seek(0.);
    a.tap(Key::W);
    assert_eq!((a.s.output_len(), a.now()), (4000., 0.), "the last part stays");
    for _ in 0..2 {
        a.act(Act::Undo);
    }
    assert!(!a.s.can_undo());
    // A rest under 60 ms goes with it.
    a.seek(18960.);
    a.tap(Key::Q);
    assert_eq!(a.s.output_len(), 19000., "only 40 ms would be left of everything");
}

#[test]
fn selection_tool_click_delete_and_empty_row() {
    let mut a = Test::new();
    a.s.cut(8000.);
    a.s.cut(11000.);
    a.frame(vec![]);
    let p = a.row(9500.);
    a.at(p);
    assert_eq!((a.ed.selected, a.t), (Some(1), 5000.), "the playhead stays");
    a.act(Act::Delete);
    assert_eq!((a.parts(), a.now()), (vec![(0., 8000., 1.), (11000., 19000., 1.)], 8000.));
    // The view keeps its scale. After the end the rows are empty.
    let p = a.row(15000.);
    a.at(p);
    assert_eq!(a.ed.selected, Some(1));
    let p = a.row(17500.);
    a.at(p);
    assert_eq!(a.ed.selected, None);
    // Without a selection, and with one clip left, Delete does nothing.
    a.tap(Key::Delete);
    a.s.remove_clip(1);
    a.ed.selected = Some(0);
    a.tap(Key::Delete);
    assert_eq!(a.parts(), [(0., 8000., 1.)]);
}

#[test]
fn edge_drag_trims_and_the_rest_moves() {
    for tool in [Tool::Select, Tool::Ripple] {
        let mut a = Test::new();
        a.ed.tool = tool;
        a.s.extract(8000., 11000.);
        a.frame(vec![]);
        a.ed.snap_off = true;
        let scale = a.ed.scale;
        let px = |ms: f64| vec2((ms * scale) as f32, 0.);
        // Outward: as far as the removed part, no farther.
        let p = a.row(8000.) - vec2(4., 0.);
        a.button(p, PointerButton::Primary, true);
        a.frame(vec![Event::PointerMoved(p + px(1200.))]);
        assert_eq!(a.parts(), [(0., 9200., 1.), (11000., 19000., 1.)]);
        assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "+0:01.20"));
        a.frame(vec![Event::PointerMoved(p + px(9000.))]);
        assert_eq!(a.parts()[0].1, 11000.);
        a.button(p + px(-2000.), PointerButton::Primary, false);
        assert_eq!((a.parts()[0], a.s.output_len()), ((0., 6000., 1.), 14000.));
        assert_eq!((a.ed.selected, a.t), (Some(0), 5000.));
        assert!(a.s.undo() && a.s.undo() && !a.s.undo(), "one step per drag");
        // Start of the second part, inward. 300 ms stay.
        a.s.redo();
        a.frame(vec![]);
        let p = a.row(8000.) + vec2(4., 0.);
        a.drag(p, p + px(1000.));
        assert_eq!(a.parts(), [(0., 8000., 1.), (12000., 19000., 1.)]);
        let p = a.row(8000.) + vec2(4., 0.);
        a.drag(p, p + px(30000.));
        assert_eq!(a.parts()[1], (18700., 19000., 1.));
        assert_eq!(a.ed.scale, scale, "the timeline does not refit");
    }
}

#[test]
fn trim_moves_by_output_time_in_a_fast_part_and_holds_the_moment() {
    let mut a = Test::new();
    a.s.cut(8000.);
    a.s.set_speed(0, 2.);
    a.ed.snap_off = true;
    a.t = 7000.;
    a.frame(vec![]);
    let scale = a.ed.scale as f32;
    let p = a.row(4000.) - vec2(4., 0.);
    a.button(p, PointerButton::Primary, true);
    a.frame(vec![Event::PointerMoved(p - vec2(1000. * scale, 0.))]);
    assert_eq!(a.parts()[0], (0., 6000., 2.));
    assert_eq!(a.t, 8000., "its moment is cut away for now");
    a.frame(vec![Event::PointerMoved(p - vec2(100. * scale, 0.))]);
    assert_eq!(a.t, 7000., "and comes back");
    // Escape drops the drag.
    a.tap(Key::Escape);
    a.button(p, PointerButton::Primary, false);
    assert_eq!((a.parts()[0], a.t), ((0., 8000., 2.), 7000.));
    assert!(a.s.undo() && a.s.undo() && !a.s.undo());
}

#[test]
fn a_press_without_a_move_changes_nothing() {
    let mut a = Test::new();
    a.s.cut(8000.);
    a.frame(vec![]);
    let p = a.row(8000.) - vec2(3., 0.);
    a.drag(p, p + vec2(2., 0.));
    assert_eq!((a.parts()[0].1, a.ed.selected), (8000., Some(0)));
    assert!(a.s.undo() && !a.s.undo());
}

#[test]
fn rate_stretch_both_edges_and_limits() {
    let mut a = Test::new();
    a.s.cut(5000.);
    a.s.cut(7000.);
    a.t = 3900.;
    a.tap(Key::R);
    a.ed.snap_off = true;
    a.frame(vec![]);
    let scale = a.ed.scale;
    let px = |ms: f64| vec2((ms * scale) as f32, 0.);
    let p = a.row(7000.) - vec2(4., 0.);
    a.button(p, PointerButton::Primary, true);
    // Two seconds longer is half as fast.
    a.frame(vec![Event::PointerMoved(p + px(2000.))]);
    assert_eq!(a.parts()[1], (5000., 7000., 0.5));
    assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "50%"));
    a.frame(vec![Event::PointerMoved(p + px(9000.))]);
    assert_eq!(a.parts()[1].2, 0.5, "slowest");
    a.frame(vec![Event::PointerMoved(p - px(9000.))]);
    assert_eq!(a.parts()[1].2, 16., "fastest");
    a.button(p - px(1000.), PointerButton::Primary, false);
    assert_eq!((a.parts()[1].2, a.s.output_len(), a.t), (2., 18000., 3900.));
    assert!(a.s.undo() && a.parts()[1].2 == 1.);
    // The other edge, mirrored.
    a.frame(vec![]);
    let p = a.row(5000.) + vec2(4., 0.);
    a.drag(p, p - px(2000.));
    assert_eq!((a.parts()[1].2, a.ed.scale), (0.5, scale));
    // Snap finds the recorded speed again.
    a.ed.snap_off = false;
    let p = a.row(9000.) - vec2(4., 0.);
    a.drag(p, p - px(1950.));
    assert_eq!(a.parts()[1].2, 1.);
}

#[test]
fn razor_cuts_where_it_clicks_and_stays() {
    let mut a = Test::new();
    a.tap(Key::C);
    a.ed.selected = Some(0);
    for t in [8000., 11000.] {
        let p = a.row(t);
        a.at(p);
    }
    assert_eq!(a.parts(), [(0., 8000., 1.), (8000., 11000., 1.), (11000., 19000., 1.)]);
    assert_eq!((a.ed.tool, a.ed.selected, a.t), (Tool::Razor, None, 5000.));
    // Not within 60 ms of another cut, not after the end.
    a.ed.snap_off = true;
    let p = a.row(8050.);
    a.at(p);
    a.s.extract(12000., 19000.);
    let p = a.row(13000.);
    a.at(p);
    assert_eq!(a.parts().len(), 4 - 1);
    // On an event block it cuts too.
    let p = a.find(Hit::Event(1)).center();
    a.at(p);
    assert_eq!(a.parts().len(), 4);
}

#[test]
fn snap_catches_actions_cuts_playhead_and_marks() {
    let mut a = Test::new();
    a.tap(Key::C);
    a.t = 9307.;
    a.ed.marks = [Some(14003.), None];
    a.frame(vec![]);
    for (near, exact) in [(6260., 6200.), (9350., 9307.), (14100., 14003.)] {
        let p = a.row(near);
        a.at(p);
        assert!(a.parts().iter().any(|c| c.0 == exact), "{exact} {:?}", a.parts());
    }
    a.tap(Key::S);
    let p = a.row(5250.);
    a.at(p);
    assert!(!a.parts().iter().any(|c| c.0 == 5300.));
    // A trim finds the action that the edge passes, and the playhead.
    let mut a = Test::new();
    a.s.extract(9000., 12000.);
    a.frame(vec![]);
    let p = a.row(9000.) - vec2(4., 0.);
    let to = p - vec2((1850. * a.ed.scale) as f32, 0.);
    a.drag(p, to);
    assert_eq!(a.parts()[0].1, 7100.);
}

#[test]
fn ruler_seeks_and_shift_snaps() {
    let mut a = Test::new();
    let y = a.find(Hit::Ruler).center().y;
    let at = |a: &Test, t: f64| pos2(a.ed.axis.unwrap().x(t), y);
    let (p, to) = (at(&a, 2000.), at(&a, 6250.));
    a.drag(p, to);
    assert!((a.t - 6250.).abs() <= 10. && a.t % 10. == 0.);
    a.held = Modifiers::SHIFT;
    a.drag(p, to);
    assert_eq!(a.t, 6200.);
    a.held = Modifiers::NONE;
    // The grey one shows where it was. Escape goes back there.
    a.button(p, PointerButton::Primary, true);
    let grey = |o: &egui::FullOutput| o.shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c) if c.fill == OLD));
    assert!(grey(&a.frame(vec![])));
    a.tap(Key::Escape);
    assert_eq!(a.t, 6200.);
    assert!(!grey(&a.frame(vec![])));
    // Also while a jump key is down.
    a.press(Key::Home, Modifiers::NONE, false);
    assert!(grey(&a.frame(vec![])));
    a.tap(Key::Home);
    assert!(!grey(&a.frame(vec![])));
}

#[test]
fn clean_up_is_one_step_and_goes_grey() {
    let mut a = Test::new();
    a.ed.selected = Some(0);
    let scale = a.ed.scale;
    let p = a.find(Hit::Do(Act::CleanUp)).center();
    assert!(a.rest(p).contains(&"Speed up idle parts over 2.6 s to 800%".into()));
    a.click(Hit::Do(Act::CleanUp));
    assert_eq!(a.parts(), [(0., 13900., 1.), (13900., 17600., 8.), (17600., 19000., 1.)]);
    assert_eq!((a.ed.selected, a.ed.scale, a.t), (None, scale, 5000.));
    assert!(!a.shown(Hit::Do(Act::CleanUp)));
    assert!(a.rest(p).contains(&"No idle parts over 2.6 s".into()));
    // The part is 0.46 s long: too narrow for words, the tooltip has them.
    let p = a.row(14130.);
    assert!(a.rest(p).contains(&"My actions [800%]   0:00.46".into()));
    a.act(Act::Undo);
    assert_eq!(a.parts().len(), 1);
}

#[test]
fn clip_menu_speed_and_delete() {
    let mut a = Test::new();
    a.s.cut(5000.);
    a.s.cut(7000.);
    a.frame(vec![]);
    let p = a.row(6000.);
    a.right(p);
    assert_eq!(a.ed.selected, Some(1));
    a.click(Hit::Do(Act::Speed));
    assert!(a.ed.dialog.is_some() && a.ed.menu.is_none());
    a.tap(Key::Escape);
    let p = a.row(6000.);
    a.right(p);
    a.click(Hit::Do(Act::Delete));
    assert_eq!(a.parts(), [(0., 5000., 1.), (7000., 19000., 1.)]);
    // One clip left: the row is grey.
    a.s.remove_clip(1);
    a.frame(vec![]);
    let p = a.row(2000.);
    a.right(p);
    assert!(!a.shown(Hit::Do(Act::Delete)) && a.shown(Hit::Do(Act::Speed)));
    // Escape and a click beside it close the menu and do nothing else.
    a.tap(Key::Escape);
    assert!(a.ed.menu.is_none() && a.ed.selected == Some(0));
    a.right(p);
    a.at(pos2(500., 300.));
    assert!(a.ed.menu.is_none() && a.rate == 0.);
}

#[test]
fn restore_and_join_from_the_cut() {
    let mut a = Test::new();
    a.s.extract(8000., 11000.);
    a.frame(vec![]);
    for side in [-5., 5.] {
        let p = a.row(8000.) + vec2(side, 0.);
        a.right(p);
        assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "0:03.00"));
        a.click(Hit::Run(R::Restore(1)));
        assert_eq!((a.parts(), a.t), (vec![(0., 11000., 1.), (11000., 19000., 1.)], 5000.));
        a.act(Act::Undo);
    }
    a.act(Act::Redo);
    let p = a.row(11000.) + vec2(4., 0.);
    a.right(p);
    a.click(Hit::Run(R::Join(1)));
    assert_eq!(a.parts(), [(0., 19000., 1.)]);
    // Both ends of the recording.
    a.s.extract(0., 1000.);
    a.s.extract(18000., 19000.);
    a.frame(vec![]);
    let p = a.row(0.) + vec2(3., 0.);
    a.right(p);
    a.click(Hit::Run(R::Restore(0)));
    let p = a.row(18000.) - vec2(3., 0.);
    a.right(p);
    a.click(Hit::Run(R::Restore(1)));
    assert_eq!(a.parts(), [(0., 19000., 1.)]);
    // A cut between two speeds has nothing to join: the clip's own menu opens.
    a.s.cut(6000.);
    a.s.set_speed(0, 2.);
    a.frame(vec![]);
    let p = a.row(3000.) - vec2(3., 0.);
    a.right(p);
    assert!(a.shown(Hit::Do(Act::Speed)));
}

#[test]
fn view_and_tab_menus() {
    let mut a = Test::new();
    let tools = a.find(Hit::Do(Act::Tool(Tool::Razor))).top();
    for i in 0..3 {
        a.click(Hit::Open(Menu::View));
        a.click(Hit::Row(i));
        assert!(a.ed.hidden[i] && a.ed.menu.is_none());
    }
    // The tools keep their room without any row.
    assert!(a.find(Hit::Do(Act::Tool(Tool::Razor))).bottom() < 892.);
    for i in 0..3 {
        a.click(Hit::Open(Menu::View));
        a.click(Hit::Row(i));
    }
    assert_eq!(a.find(Hit::Do(Act::Tool(Tool::Razor))).top(), tools);
    a.click(Hit::Open(Menu::Tab));
    a.click(Hit::Do(Act::AddEdit));
    assert_eq!(a.parts().len(), 2);
    a.click(Hit::Open(Menu::Tab));
    a.click(Hit::Do(Act::MarkClip));
    assert_eq!(a.ed.marks, [Some(5000.), Some(19000.)]);
    a.click(Hit::Open(Menu::Tab));
    a.click(Hit::Do(Act::ClearMarks));
    assert_eq!(a.ed.marks, [None; 2]);
    a.click(Hit::Open(Menu::Tab));
    a.click(Hit::Do(Act::Undo));
    assert_eq!(a.parts().len(), 1);
    a.click(Hit::Open(Menu::Tab));
    a.click(Hit::Do(Act::Redo));
    assert_eq!(a.parts().len(), 2);
    // No agent, no Agent row and no menu row for it.
    a.s = Studio::new(vec![action(1000., 0., Who::Mouse, "", "x")], 9000., [1200., 760.]);
    a.click(Hit::Open(Menu::View));
    assert!(a.shown(Hit::Row(1)) && !a.shown(Hit::Row(2)));
}

fn dialog(a: &mut Test) {
    a.s.cut(5000.);
    a.s.cut(7000.);
    a.ed.selected = Some(1);
    a.act(Act::Speed);
    a.frame(vec![]);
}
#[test]
fn speed_dialog_links_both_fields() {
    let mut a = Test::new();
    dialog(&mut a);
    let said = |a: &mut Test, t: &str| words(&a.frame(vec![])).iter().any(|w| w.0 == t);
    assert!(said(&mut a, "100") && said(&mut a, "0:02.00"));
    // The field is ready to be typed over.
    a.text("50");
    assert!(said(&mut a, "50") && said(&mut a, "0:04.00"));
    assert_eq!(a.parts()[1].2, 1., "nothing changes before OK");
    a.tap(Key::Enter);
    assert_eq!((a.parts()[1].2, a.ed.selected), (0.5, Some(1)));
    assert!(a.ed.dialog.is_none() && a.s.undo() && a.parts()[1].2 == 1.);
    // Duration gives the speed.
    a.act(Act::Speed);
    a.frame(vec![]);
    a.tap(Key::Tab);
    a.key(Key::A, held(2));
    a.text("0:01.00");
    assert!(said(&mut a, "200"));
    a.click(Hit::Close(true));
    assert_eq!(a.parts()[1].2, 2.);
    // Outside the limits it stops there. Nonsense changes nothing.
    for (typed, speed) in [("9999", 16.), ("1", 0.5), ("-5", 0.5), ("abc", 0.5)] {
        a.act(Act::Speed);
        a.frame(vec![]);
        a.text(typed);
        a.tap(Key::Enter);
        assert_eq!(a.parts()[1].2, speed, "{typed}");
    }
    // Cancel, Escape, and an unchanged OK leave no step.
    let past = a.s.encode().unwrap();
    for close in 0..3 {
        a.act(Act::Speed);
        a.frame(vec![]);
        match close {
            0 => { a.text("300"); a.click(Hit::Close(false)); }
            1 => { a.text("300"); a.tap(Key::Escape); }
            _ => a.click(Hit::Close(true)),
        }
        assert!(a.ed.dialog.is_none());
        assert_eq!(a.s.encode().unwrap(), past);
    }
    assert_eq!(a.ed.selected, Some(1), "Escape closed the dialog only");
}

#[test]
fn dialog_blocks_keys_and_clicks_behind_it() {
    let mut a = Test::new();
    dialog(&mut a);
    let p = a.row(1000.);
    a.at(p);
    a.tap(Key::Space);
    a.tap(Key::Delete);
    assert_eq!((a.ed.selected, a.rate, a.parts().len()), (Some(1), 0., 3));
    let b = a.find(Hit::Close(true));
    for size in [[1440, 900], [1120, 700]] {
        a.size = size;
        let c = a.find(Hit::Close(true));
        assert!(c.right() < size[0] as f32 && c.bottom() < size[1] as f32, "{b:?} {c:?}");
    }
}

#[test]
fn blue_time_takes_a_typed_one() {
    let mut a = Test::new();
    for bar in [false, true] {
        a.click(Hit::Clock(bar));
        a.frame(vec![]);
        a.text("0:07.40");
        a.tap(Key::Space);
        assert_eq!(a.rate, 0., "keys belong to the field");
        a.tap(Key::Enter);
        assert_eq!(a.t, 7400.);
        assert!(a.ed.clock.is_none());
        a.click(Hit::Clock(bar));
        a.frame(vec![]);
        a.text("0:01");
        a.tap(Key::Escape);
        assert_eq!(a.t, 7400.);
        a.click(Hit::Clock(bar));
        a.frame(vec![]);
        a.text("99:00");
        a.tap(Key::Enter);
        assert_eq!(a.t, 19000.);
    }
}

#[test]
fn escape_goes_one_step_at_a_time() {
    let mut a = Test::new();
    a.s.cut(8000.);
    a.tap(Key::B);
    a.ed.selected = Some(0);
    a.ed.watch = true;
    a.tap(Key::Escape);
    assert_eq!((a.ed.selected, a.ed.tool), (None, Tool::Ripple));
    a.tap(Key::Escape);
    assert_eq!((a.ed.tool, a.ed.watch), (Tool::Select, true));
    a.tap(Key::Escape);
    assert!(!a.ed.watch);
    a.tap(Key::Escape);
    assert_eq!(a.parts().len(), 2);
}

#[test]
fn watch_hides_the_editor() {
    let mut a = Test::new();
    a.ed.marks = [Some(1.), None];
    a.click(Hit::Do(Act::Watch));
    assert!(a.ed.watch && a.shown(Hit::Do(Act::Play)) && a.shown(Hit::Do(Act::Step(1))));
    for h in [Hit::Ruler, Hit::Rows, Hit::Tab(0), Hit::Do(Act::Extract), Hit::Do(Act::Tool(Tool::Razor))] {
        assert!(!a.shown(h), "{h:?}");
    }
    a.click(Hit::Do(Act::Watch));
    assert!(!a.ed.watch && a.shown(Hit::Rows));
}

#[test]
fn events_click_hide_and_jump() {
    let mut a = Test::new();
    a.click(Hit::Event(3));
    assert_eq!((a.t, a.ed.tab, a.ed.selected), (6200., 1, None));
    let p = a.find(Hit::Event(0)).center();
    a.right(p);
    a.click(Hit::Run(R::Hide(0, false, true)));
    assert!(a.s.hidden(0) && !a.s.hidden(1));
    let p = a.find(Hit::Event(1)).center();
    a.right(p);
    a.click(Hit::Run(R::Hide(1, true, true)));
    assert!(a.s.hidden(1));
    // The switch of that key in the settings.
    a.click(Hit::Run(R::Hide(0, true, false)));
    assert!(!a.s.hidden(0) && !a.s.hidden(1));
    // A mouse block has no menu.
    let p = a.find(Hit::Event(5)).center();
    a.right(p);
    assert!(a.ed.menu.is_none());
    // Removed actions are neither drawn nor visited.
    a.s.extract(6000., 8000.);
    assert!(!a.shown(Hit::Event(3)) && !a.shown(Hit::Event(4)) && a.shown(Hit::Event(5)));
    a.seek(5300.);
    a.act(Act::Action(true));
    assert_eq!(a.t, 8300.);
    a.act(Act::Action(false));
    assert_eq!(a.t, 5300.);
}

#[test]
fn settings_change_and_reset() {
    let mut a = Test::new();
    a.click(Hit::Slide(Handle::Size));
    assert_eq!(a.s.cursor.size, 35.);
    for effect in [Effect::None, Effect::Filled, Effect::Ring] {
        a.click(Hit::Run(R::Cursor(Cursor { effect, ..a.s.cursor })));
        assert_eq!(a.s.cursor.effect, effect);
    }
    a.click(Hit::Run(R::Cursor(Cursor { show: false, ..a.s.cursor })));
    a.click(Hit::Run(R::Cursor(Cursor { idle: true, ..a.s.cursor })));
    a.click(Hit::Reset);
    assert_eq!(a.s.cursor, Cursor::default());
    a.click(Hit::Tab(1));
    a.click(Hit::Run(R::Visibility(true, false, true)));
    assert!(a.s.caption_at(6300.).unwrap().action.who == Who::Mouse, "the single key is hidden");
    a.click(Hit::Run(R::Visibility(false, false, true)));
    a.click(Hit::Run(R::Visibility(false, false, false)));
    a.click(Hit::Slide(Handle::Label));
    assert_eq!(a.s.label_size, 26.);
    a.click(Hit::Reset);
    assert!(a.s.singles && a.s.label_size == 22.);
}

#[test]
fn scale_scroll_and_follow() {
    let mut a = Test::new();
    let whole = a.ed.scale;
    a.act(Act::Bigger(false));
    assert_eq!(a.ed.scale, whole, "not smaller than the whole recording");
    let r = a.find(Hit::Slide(Handle::Scale));
    a.drag(r.left_center(), r.right_center());
    assert!((a.ed.scale - 0.4).abs() < 1e-9, "400 points per second");
    // Around the playhead.
    let x = a.ed.axis.unwrap();
    assert!((x.left..x.left + x.width).contains(&x.x(5000.)));
    let p = a.row(5000.);
    let from = a.ed.from;
    a.frame(vec![Event::PointerMoved(p), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0., -2.), modifiers: Modifiers::NONE }]);
    assert!((a.ed.from - from - 200.).abs() < 0.01);
    // A jump out of sight brings the view along. So does playback, both ways.
    let visible = |a: &mut Test| { a.frame(vec![]); let x = a.ed.axis.unwrap(); (x.left - 0.1..=x.left + x.width + 0.1).contains(&x.x(a.now())) };
    a.tap(Key::End);
    assert!(visible(&mut a));
    a.tap(Key::Home);
    assert!(visible(&mut a));
    a.t = 9000.;
    a.rate = 1.;
    assert!(visible(&mut a));
    a.t = 2000.;
    a.rate = -1.;
    assert!(visible(&mut a));
    a.rate = 0.;
    let bar = a.find(Hit::Slide(Handle::Scroll));
    a.drag(bar.center(), bar.left_center());
    assert_eq!(a.ed.from, 0.);
    // Its left end is the whole recording.
    let r = a.find(Hit::Slide(Handle::Scale));
    a.at(r.left_center() + vec2(1., 0.));
    assert_eq!(a.ed.scale, whole);
    // A wider window shows the whole recording again if it did before.
    a.act(Act::Fit);
    a.size = [1700, 900];
    a.frame(vec![]);
    assert!((a.ed.scale * 19000. - 1440.).abs() < 0.1);
}

#[test]
fn every_edit_keeps_the_scale() {
    let mut a = Test::new();
    a.act(Act::Bigger(true));
    let old = (a.ed.scale, a.ed.from);
    a.seek(6000.);
    let steps: [&dyn Fn(&mut Test); 9] = [
        &|a| a.act(Act::AddEdit),
        &|a| { a.act(Act::SelectHere); a.act(Act::Speed); a.frame(vec![]); a.text("400"); a.tap(Key::Enter) },
        &|a| a.act(Act::Undo),
        &|a| { a.act(Act::SelectHere); a.act(Act::Delete) },
        &|a| a.act(Act::Undo),
        &|a| { a.act(Act::MarkClip); a.act(Act::Extract) },
        &|a| a.act(Act::Undo),
        &|a| a.click(Hit::Do(Act::CleanUp)),
        &|a| a.act(Act::Redo),
    ];
    for (n, step) in steps.iter().enumerate() {
        step(&mut a);
        a.frame(vec![]);
        assert_eq!((a.ed.scale, a.ed.from), old, "step {n}");
    }
}

#[test]
fn nothing_is_smaller_than_16() {
    let mut a = Test::new();
    a.s.extract(8000., 11000.);
    a.s.set_speed(0, 0.5);
    a.s.label_size = 12.;
    a.ed.marks = [Some(1000.), None];
    a.ed.notice = "첫 번째\n두 번째".into();
    let mut seen = 0;
    for size in [[1440, 900], [1120, 700], [900, 600]] {
        a.size = size;
        for state in 0..7 {
            a.ed.menu = [None, Some(Menu::Clip(0)), Some(Menu::Cut(1)), Some(Menu::Tab), Some(Menu::View), Some(Menu::Event(0)), None][state]
                .map(|m| (m, pos2(400., 700.)));
            a.ed.tab = state % 2;
            a.t = if state == 6 { 6300. } else { 5350. };
            if state == 6 {
                a.ed.selected = Some(0);
                a.act(Act::Speed);
            }
            let p = a.row(1000.);
            a.rest(p);
            for (text, size) in words(&a.frame(vec![])) {
                assert!(size >= 16., "{text} {size}");
                seen += 1;
            }
            a.ed.dialog = None;
            a.ctx.memory_mut(|m| m.focused().map(|id| m.surrender_focus(id)));
        }
    }
    assert!(seen > 500);
}

#[test]
fn clip_name_gives_way_whole() {
    let mut a = Test::new();
    a.s.cut(5000.);
    a.s.cut(9000.);
    a.s.set_speed(1, 2.);
    let name = |a: &mut Test, wide: f64| {
        a.ed.scale = wide / 2000.;
        a.ed.from = 5000.;
        let first = a.ed.axis.unwrap().rows.top() + 18.5;
        let out = a.frame(vec![]);
        let clip = 240.;
        out.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Text(t) if (t.pos.y + t.galley.size().y / 2. - first).abs() < 1.5 && t.pos.x >= clip && t.pos.x < clip + wide as f32 =>
                Some((t.galley.text().to_owned(), t.pos.x + t.galley.size().x)),
            _ => None,
        }).next()
    };
    let p = a.ctx.debug_painter();
    let [long, short] = ["My actions [200%]", "200%"].map(|t| width(&p, t, 16.) as f64);
    for (wide, text) in [(long + 14., Some("My actions [200%]")), (long + 12., Some("200%")), (short + 14., Some("200%")), (short + 12., None)] {
        let found = name(&mut a, wide);
        assert_eq!(found.as_ref().map(|f| f.0.as_str()), text, "{wide}");
        assert!(found.is_none_or(|f| f.1 <= 240. + wide as f32), "cut at {wide}");
    }
}

#[test]
fn work_per_frame_does_not_grow_with_the_recording() {
    let shapes = |n: usize, cuts: usize| {
        let mut a = Test::new();
        let length = 1_800_000.;
        let who = [Who::Shortcut, Who::Mouse, Who::Agent];
        a.s = Studio::new((0..n).map(|i| action(i as f64 * length / n as f64, 0., who[i % 3], "C", "x")).collect(), length, [1200., 760.]);
        for i in 1..=cuts {
            a.s.cut(i as f64 * length / (cuts + 1) as f64);
        }
        a.ed = Default::default();
        a.frame(vec![]);
        let whole = a.frame(vec![]).shapes.len();
        a.ed.scale = 0.4;
        a.ed.fitted = false;
        a.ed.from = 900_000.;
        a.t = 900_000.;
        (whole, a.frame(vec![]).shapes.len())
    };
    let (small, large) = (shapes(5000, 1000), shapes(50_000, 5000));
    println!("shapes at 5,000 actions {small:?}, at 50,000 {large:?}");
    assert!(large.0 < 4000 && large.0 < small.0 * 2, "{small:?} {large:?}");
    assert!(small.1 < 600 && large.1 < 1200);
}

#[test]
fn a_window_that_cannot_save_still_plays() {
    let mut a = Test::new();
    a.editable = false;
    a.ed.selected = Some(0);
    a.ed.marks = [Some(8000.), Some(11000.)];
    for (mods, key, ..) in KEYS {
        a.key(key, held(mods));
    }
    a.ed.marks = [Some(8000.), Some(11000.)];
    a.frame(vec![]);
    for t in [4000., 0., 19000.] {
        let p = a.row(t);
        a.right(p);
        a.drag(p, p + vec2(80., 0.));
    }
    a.click(Hit::Tab(1));
    assert!(!a.shown(Hit::Reset) && !a.shown(Hit::Do(Act::Extract)) && !a.shown(Hit::Do(Act::CleanUp)));
    assert!(!a.shown(Hit::Do(Act::Tool(Tool::Razor))));
    assert!(a.sent.iter().all(|r| matches!(r, R::Seek(_) | R::Play(_) | R::Close)), "{:?}", a.sent);
    assert!(!a.s.edited());
    a.rate = 0.;
    a.click(Hit::Do(Act::Play));
    assert_eq!(a.rate, 1.);
}

#[test]
fn picture_click_plays_and_the_bar_does_not() {
    let mut a = Test::new();
    a.at(pos2(500., 300.));
    assert_eq!(a.rate, 1.);
    a.at(pos2(500., 604.) + vec2(200., 25.));
    assert_eq!(a.rate, 1.);
    a.click(Hit::Do(Act::Play));
    assert_eq!(a.rate, 0.);
}

#[test]
fn focused_text_and_open_menu_take_keys() {
    let mut a = Test::new();
    let id = egui::Id::new("external text");
    a.ctx.memory_mut(|m| m.request_focus(id));
    a.press(Key::B, Modifiers::NONE, false);
    assert_eq!(a.ed.tool, Tool::Select);
    a.ctx.memory_mut(|m| m.surrender_focus(id));
    a.click(Hit::Open(Menu::View));
    a.tap(Key::Space);
    assert_eq!(a.rate, 0.);
    a.tap(Key::Escape);
    assert!(a.ed.menu.is_none());
}

#[test]
fn small_window_wheel_reaches_last_shortcut() {
    let mut a = Test::new();
    a.size = [1120, 700];
    a.s = Studio::new((0..40).map(|i| action(i as f64 * 100., 0., Who::Shortcut, &i.to_string(), "x")).collect(), 6000., [900., 600.]);
    a.click(Hit::Tab(1));
    let m = a.ed.panel_area.unwrap().center();
    a.frame(vec![Event::PointerMoved(m),
        Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0., -3000.), modifiers: Modifiers::NONE }]);
    a.click(Hit::Run(R::Hide(39, true, true)));
    assert!(a.s.hidden(39) && a.ed.panel > 0.);
}

#[test]
fn pointer_idle_press_and_click_effects() {
    let mut a = Test::new();
    let ptr = Pointer { at: [620., 470.], shape: egui::CursorIcon::Default, pressed: false, idle_ms: 1200., click: None };
    a.pointer = Some(ptr);
    a.frame(vec![]);
    let normal = a.frame(vec![]).shapes.len();
    a.s.cursor.idle = true;
    assert!(a.frame(vec![]).shapes.len() < normal);
    a.pointer = Some(Pointer { pressed: true, click: Some((ptr.at, 80.)), ..ptr });
    assert!(a.frame(vec![]).shapes.len() > normal);
    a.s.cursor.effect = Effect::Filled;
    for shape in [egui::CursorIcon::Text, egui::CursorIcon::Move, egui::CursorIcon::ResizeHorizontal, egui::CursorIcon::PointingHand] {
        a.pointer.as_mut().unwrap().shape = shape;
        let output = a.frame(vec![]);
        assert!(!a.ctx.tessellate(output.shapes, 1.).is_empty());
    }
}

#[test]
fn narrow_windows_and_empty_recordings_do_not_break() {
    for empty in [false, true] {
        for w in [900, 300, 150, 140, 120, 60, 10, 1, 0] {
            for h in [900, 300, 60, 1, 0] {
                for watch in [true, false] {
                    let mut a = Test::new();
                    if empty {
                        a.s = Studio::new(vec![], 0., [0.; 2]);
                        a.t = 0.;
                    }
                    a.size = [w, h];
                    a.ed.watch = watch;
                    let p = pos2(w as f32 / 2., h as f32 / 2.);
                    a.at(p);
                    a.right(p);
                    a.tap(Key::Escape);
                    for (mods, key, ..) in KEYS {
                        a.key(key, held(mods));
                    }
                    a.tap(Key::Escape);
                    a.tap(Key::Escape);
                }
            }
        }
    }
}

#[test]
fn percent_and_clock_words() {
    assert_eq!([0.5, 1., 1.505, 2., 16., 0.4993, 1. / 3.].map(percent), ["50", "100", "150.5", "200", "1600", "49.93", "33.33"]);
    assert_eq!([0., 6900., 14762.5, 3_600_000., -5.].map(clock), ["0:00.00", "0:06.90", "0:14.76", "60:00.00", "0:00.00"]);
    let c = Clip { start: 13900., end: 17600., speed: 8. };
    assert_eq!(clock(c.duration()), "0:00.46");
}
