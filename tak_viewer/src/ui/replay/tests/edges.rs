//! Tiny parts, keys that change on their way, lost buttons, dense rows.
use super::*;

const ALL: Modifiers = Modifiers::NONE;
fn down(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}
fn up(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: ALL }
}
fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: ALL }
}
fn with(s: Studio) -> Test {
    let mut a = Test::new();
    (a.s, a.ed, a.t) = (s, Default::default(), 0.);
    a.frame(vec![]);
    a
}
fn plain(length: f64) -> Studio {
    Studio::new(vec![], length, [1200., 760.])
}
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}
/// All painted rectangles with one fill.
fn filled(o: &egui::FullOutput, color: Color) -> Vec<Rect> {
    fn walk(s: &Shape, color: Color, clip: Rect, out: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, clip, out)),
            Shape::Rect(r) if r.fill == color => out.push(r.rect.intersect(clip)),
            _ => {}
        }
    }
    let mut out = vec![];
    o.shapes.iter().for_each(|s| walk(&s.shape, color, s.clip_rect, &mut out));
    out
}
const CLIP: Color = rgb(0x1b2a5c);

/// A recording that ended at once still holds its action. There is no part and nothing to draw.
#[test]
fn zero_length_with_an_action_stays_open() {
    for who in [Who::Shortcut, Who::Mouse, Who::Agent] {
        let mut a = with(Studio::new(vec![action(0., 0., who, "C", "x")], 0., [1200., 760.]));
        for (mods, key, ..) in KEYS {
            a.key(key, held(mods));
        }
        a.tap(Key::V);
        for y in [700., 800., 850., 880.] {
            a.at(pos2(245., y));
            a.right(pos2(245., y));
            a.tap(Key::Escape);
            a.drag(pos2(245., y), pos2(400., y));
        }
        assert_eq!((a.s.output_len(), a.s.clips().len()), (0., 0));
    }
}

/// The playhead can stand less than half a millisecond after a cut. That cut is still the nearest one.
#[test]
fn cuts_beside_the_playhead_count() {
    let mut a = with(plain(6000.));
    assert!(a.s.cut(2999.) && a.s.set_speed(0, 3.) && a.s.set_speed(1, 3.));
    a.seek(1000.);
    assert_eq!(a.t, 3000.);
    a.tap(Key::ArrowUp);
    assert_eq!(a.t, 2999.);
    a.seek(1000.);
    a.tap(Key::Q);
    assert!(near(a.s.output_len(), 5999. / 3.), "{}", a.s.output_len());
    assert_eq!(a.parts(), [(0., 2999., 3.), (3000., 6000., 3.)]);

    let mut a = with(Studio::new(vec![action(3999., 0., Who::Shortcut, "C", "x")], 10_000., [1200., 760.]));
    assert!(a.s.cut(4000.) && a.s.set_speed(0, 4.));
    a.key(Key::M, held(1));
    assert_eq!((a.t, a.now()), (3999., 999.75));
    a.tap(Key::ArrowDown);
    assert_eq!(a.t, 4000.);
    a.t = 3999.;
    a.tap(Key::W);
    assert_eq!(a.parts(), [(0., 3999., 4.), (4000., 10_000., 1.)]);
    // An action just ahead is the next one, too.
    let mut a = with(Studio::new(vec![action(1000., 0., Who::Shortcut, "C", "x"), action(5000., 0., Who::Shortcut, "C", "x")], 9000., [1200., 760.]));
    a.t = 999.7;
    a.key(Key::M, held(1));
    assert_eq!(a.t, 1000.);
}

/// In and Out on one spot hold no time. They stay and Extract has nothing to do.
#[test]
fn equal_marks_are_an_empty_range() {
    for keys in [[Key::I, Key::O], [Key::O, Key::I]] {
        let mut a = with(plain(10_000.));
        a.seek(5000.);
        for k in keys { a.tap(k); }
        assert_eq!(a.ed.marks, [Some(5000.); 2]);
        assert!(!a.shown(Hit::Do(Act::Extract)));
        a.tap(Key::Quote);
        assert_eq!((a.s.output_len(), a.ed.marks), (10_000., [Some(5000.); 2]));
        // The right time shows the empty range, not the recording.
        assert!(words(&a.frame(vec![])).iter().any(|w| w.0 == "0:00.00" && w.1 == 26.));
        // Moving on makes a range again.
        a.seek(7000.);
        a.tap(Key::O);
        a.tap(Key::Quote);
        assert_eq!(a.s.output_len(), 8000.);
    }
}

/// A trim never makes a short part longer when it is pulled inward. It may grow and come back.
#[test]
fn inward_trim_of_a_short_part_adds_nothing() {
    let mut a = with(plain(3000.));
    assert!(a.s.cut(1000.) && a.s.extract(1100., 1800.));
    a.ed.snap_off = true;
    a.frame(vec![]);
    let scale = a.ed.scale;
    let px = move |ms: f64| vec2((ms * scale) as f32, 0.);
    let p = a.row(1100.) - vec2(3., 0.);
    a.button(p, PointerButton::Primary, true);
    for ms in [-20., -60., -500.] {
        a.frame(vec![Event::PointerMoved(p + px(ms))]);
        assert_eq!(a.parts()[1], (1000., 1100., 1.), "{ms}");
    }
    a.frame(vec![Event::PointerMoved(p + px(150.))]);
    assert_eq!(a.parts()[1], (1000., 1250., 1.));
    a.frame(vec![Event::PointerMoved(p + px(50.))]);
    assert_eq!(a.parts()[1], (1000., 1150., 1.));
    a.button(p + px(-50.), PointerButton::Primary, false);
    assert_eq!(a.parts()[1], (1000., 1100., 1.));
    // The other edge.
    let mut a = with(plain(3000.));
    assert!(a.s.cut(2000.) && a.s.extract(1200., 1900.));
    a.ed.snap_off = true;
    a.frame(vec![]);
    assert_eq!(a.parts()[1], (1900., 2000., 1.));
    let p = a.row(1200.) + vec2(3., 0.);
    a.drag(p, p + px(80.));
    assert_eq!(a.parts()[1], (1900., 2000., 1.));
}

/// A stretch that comes back to where it began changes nothing: no undo step, redo stays, the cut still joins.
#[test]
fn a_drag_back_to_its_start_is_no_edit() {
    for tool in [Tool::Stretch, Tool::Ripple] {
        let mut a = with(plain(10_000.));
        assert!(a.s.cut(5000.) && a.s.set_speed(0, 1.7) && a.s.set_speed(1, 1.7));
        assert!(a.s.cut(8000.) && a.s.undo());
        a.ed.tool = tool;
        a.ed.snap_off = true;
        a.frame(vec![]);
        let before = a.s.encode().unwrap();
        let p = a.row(5000. / 1.7) - vec2(3., 0.);
        a.button(p, PointerButton::Primary, true);
        for x in [-70., 40., 0.] {
            a.frame(vec![Event::PointerMoved(p + vec2(x, 0.))]);
        }
        a.button(p, PointerButton::Primary, false);
        assert_eq!(a.s.encode().unwrap(), before, "{tool:?}");
        assert_eq!(a.s.joint(1), Joint::Through);
        assert!(a.s.can_redo());
    }
}

/// The button and what it does agree, whatever was cut before.
#[test]
fn clean_up_is_on_only_when_it_does_something() {
    let mut a = with(plain(10_000.));
    assert!(a.s.extract(0., 850.));
    assert!(a.shown(Hit::Do(Act::CleanUp)));
    a.click(Hit::Do(Act::CleanUp));
    // 50 ms before the idle part are too short for a part of their own. It gets 60.
    assert_eq!(a.parts(), [(850., 910., 1.), (910., 10_000., 8.)]);
    assert!(!a.shown(Hit::Do(Act::CleanUp)));

    let mut seed = 7_u64;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut on = 0;
    for _ in 0..300 {
        let mut s = sample();
        for _ in 0..next(6) {
            let t = next(19_000) as f64;
            match next(3) {
                0 => { s.cut(t); }
                1 => { s.extract(t, t + 50. + next(3000) as f64); }
                _ => { let i = next(s.clips().len() as u64) as usize; s.set_speed(i, [0.5, 1., 2., 4., 8.][next(5) as usize]); }
            }
        }
        let mut a = with(s);
        let shown = a.shown(Hit::Do(Act::CleanUp));
        let before = a.parts();
        a.s.clean_up();
        assert_eq!(shown, a.parts() != before, "{before:?}");
        assert!(a.parts().iter().zip(a.parts().iter().skip(1)).all(|(l, r)| l.1 <= r.0));
        assert!(!a.shown(Hit::Do(Act::CleanUp)), "one press does all: {before:?}");
        on += shown as u32;
    }
    assert!((60..300).contains(&on), "{on}");
}

/// End, then W: nothing follows the end. Two extracts in a row: the second sees the first.
#[test]
fn keys_in_one_frame_follow_each_other() {
    let mut a = with(plain(10_000.));
    a.seek(5000.);
    a.frame(vec![down(Key::End, ALL), down(Key::W, ALL)]);
    assert_eq!((a.s.output_len(), a.now()), (10_000., 10_000.));
    a.seek(5000.);
    a.frame(vec![down(Key::I, ALL), down(Key::ArrowRight, held(1)), down(Key::O, ALL), down(Key::Quote, ALL)]);
    assert_eq!((a.s.output_len(), a.ed.marks), (9950., [None; 2]));
}

/// Undo and a right-click in one frame: the menu belongs to the part that lies there after the undo.
#[test]
fn a_menu_after_undo_means_the_part_under_it() {
    let mut a = with(plain(12_000.));
    assert!(a.s.cut(4000.) && a.s.cut(8000.) && a.s.cut(2000.));
    a.frame(vec![]);
    let p = a.row(6000.);
    a.frame(vec![down(Key::Z, held(2)), Event::PointerMoved(p), button(p, PointerButton::Secondary, true), button(p, PointerButton::Secondary, false)]);
    // Aimed at the parts before the undo, so it opens nothing. The next one does.
    assert_eq!((a.parts().len(), a.ed.menu), (3, None));
    a.right(p);
    a.click(Hit::Do(Act::Delete));
    assert_eq!(a.parts(), [(0., 4000., 1.), (8000., 12_000., 1.)]);
}

/// Speed/Duration takes everything from the moment it opens, also in the same frame.
#[test]
fn a_dialog_blocks_the_click_right_behind_its_key() {
    let mut a = with(plain(12_000.));
    assert!(a.s.cut(6000.));
    a.frame(vec![]);
    let p = a.row(9000.);
    a.at(p);
    a.tap(Key::C);
    let p = a.row(3000.);
    a.frame(vec![down(Key::R, held(2)), Event::PointerMoved(p), button(p, PointerButton::Primary, true), button(p, PointerButton::Primary, false), up(Key::R)]);
    assert_eq!(a.parts().len(), 2);
    a.frame(vec![Event::Text("200".into()), down(Key::Enter, ALL), up(Key::Enter)]);
    assert_eq!(a.parts(), [(0., 6000., 1.), (6000., 12_000., 2.)]);
    // All of it at once.
    a.tap(Key::V);
    let p = a.row(3000.);
    a.at(p);
    a.frame(vec![down(Key::R, held(2)), down(Key::Num5, ALL), Event::Text("5".into()), down(Key::Num0, ALL), Event::Text("0".into()), down(Key::Enter, ALL)]);
    assert_eq!(a.parts()[0], (0., 6000., 0.5));
}

/// Text that is no number changes nothing, whatever was typed on the way.
#[test]
fn a_speed_that_is_no_number_changes_nothing() {
    for (field, typed) in [(0, ["2", "2x"]), (0, ["50", ""]), (0, ["50", "50 0"]), (1, ["1", "1:"])] {
        let mut a = with(plain(8000.));
        a.ed.selected = Some(0);
        a.key(Key::R, held(2));
        a.frame(vec![]);
        if field == 1 {
            a.tap(Key::Tab);
        }
        for text in typed {
            for key in [Key::A, Key::Backspace] {
                a.key(key, if key == Key::A { held(2) } else { ALL });
            }
            a.text(text);
        }
        a.tap(Key::Enter);
        assert!(a.ed.dialog.is_none());
        assert_eq!((a.parts(), a.s.can_undo()), (vec![(0., 8000., 1.)], false), "{typed:?}");
    }
}

/// On Windows, egui-winit sends Ctrl+Shift+X and Shift+Delete as one Cut event without a key.
#[test]
fn cut_events_are_keys_of_the_table() {
    let cut = |a: &mut Test, m: u8| {
        a.held = held(m);
        let key = if m == 1 { Key::Delete } else { Key::X };
        a.frame(vec![Event::Cut, Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: held(m) }]);
        a.held = ALL;
        a.frame(vec![]);
    };
    let mut a = with(plain(9000.));
    assert!(a.s.cut(3000.) && a.s.cut(6000.));
    a.ed.marks = [Some(1000.), Some(2000.)];
    a.ed.selected = Some(1);
    a.frame(vec![]);
    cut(&mut a, 2);
    assert!(a.ed.marks[0].is_some() && a.parts().len() == 3, "Ctrl+X has no meaning here");
    cut(&mut a, 3);
    assert_eq!((a.ed.marks, a.parts().len()), ([None; 2], 3));
    cut(&mut a, 1);
    assert_eq!(a.parts(), [(0., 3000., 1.), (6000., 9000., 1.)]);
    // In a field it cuts text.
    a.ed.selected = Some(0);
    a.key(Key::R, held(2));
    a.frame(vec![]);
    cut(&mut a, 1);
    assert!(a.ed.dialog.is_some() && a.parts().len() == 2);
}

/// One step per press, also when the key stays down.
#[test]
fn held_escape_is_one_step() {
    let mut a = with(plain(9000.));
    a.ed.tool = Tool::Ripple;
    a.ed.selected = Some(0);
    a.ed.watch = true;
    for _ in 0..5 {
        a.press(Key::Escape, ALL, true);
    }
    assert_eq!((a.ed.selected, a.ed.tool, a.ed.watch), (None, Tool::Ripple, true));
    a.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: ALL }]);
    a.press(Key::Escape, ALL, false);
    assert_eq!((a.ed.tool, a.ed.watch), (Tool::Select, true));
}

/// Shift snaps on the press itself, not only on the moves after it.
#[test]
fn shift_click_on_the_ruler_snaps() {
    let mut a = with(Studio::new(vec![action(4000., 0., Who::Mouse, "", "x")], 10_000., [1200., 760.]));
    let p = pos2(a.row(4050.).x, a.find(Hit::Ruler).center().y);
    for (mods, t) in [(ALL, 4050.), (held(1), 4000.)] {
        a.held = mods;
        a.frame(vec![Event::PointerMoved(p)]);
        // No move after the press.
        for pressed in [true, false] {
            a.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: mods }]);
        }
        assert_eq!(a.t, t);
    }
}

/// A right-click during a drag does nothing. The drag goes on and ends as one step.
#[test]
fn right_click_during_a_drag_is_ignored() {
    let mut a = with(plain(10_000.));
    a.ed.snap_off = true;
    a.frame(vec![]);
    let p = a.row(9999.);
    let to = a.row(7000.);
    a.button(p, PointerButton::Primary, true);
    a.frame(vec![Event::PointerMoved(to)]);
    let end = a.parts()[0].1;
    // On the cut that the drag just made.
    let at = to - vec2(3., 0.);
    a.frame(vec![button(at, PointerButton::Secondary, true)]);
    a.frame(vec![button(at, PointerButton::Secondary, false)]);
    assert!(a.ed.menu.is_none() && a.ed.drag.is_some());
    a.button(to, PointerButton::Primary, false);
    a.frame(vec![Event::PointerMoved(a.row(3000.))]);
    assert_eq!(a.parts()[0].1, end);
    assert!(a.s.undo() && !a.s.undo());
}

/// An action beside a cut takes a click. A drag that starts on it still moves the edge.
#[test]
fn an_action_beside_a_cut_takes_the_click() {
    let mut a = with(Studio::new(vec![action(3950., 0., Who::Shortcut, "C", "x")], 10_000., [1200., 760.]));
    assert!(a.s.cut(4000.));
    a.ed.snap_off = true;
    let r = a.find(Hit::Event(0));
    let p = r.center();
    let x = a.ed.axis.unwrap();
    assert_eq!(x.clip(p, &a.s), Some((0, 1)), "the edge lies under the block");
    a.at(p);
    assert_eq!((a.t, a.ed.tab, a.ed.selected), (3950., 1, None));
    assert!(!a.s.edited() || a.parts() == [(0., 4000., 1.), (4000., 10_000., 1.)]);
    a.drag(p, p - vec2(60., 0.));
    assert!(a.parts()[0].1 < 3700. && a.ed.selected == Some(0), "{:?}", a.parts());
}

/// Escape puts a slider back to where the drag took it.
#[test]
fn escape_puts_sliders_back() {
    let mut a = Test::new();
    a.s.cursor.size = 30.;
    a.s.label_size = 25.;
    a.key(Key::Equals, ALL);
    for (h, tab) in [(Handle::Size, 0), (Handle::Label, 1), (Handle::Scale, 0), (Handle::Scroll, 0)] {
        a.ed.tab = tab;
        let r = a.find(Hit::Slide(h));
        let look = |a: &Test| (a.s.cursor.size, a.s.label_size, a.ed.scale, a.ed.from, a.ed.fitted);
        let before = look(&a);
        a.button(r.lerp_inside(vec2(0.8, 0.5)), PointerButton::Primary, true);
        a.frame(vec![Event::PointerMoved(r.lerp_inside(vec2(0.95, 0.5)))]);
        assert_ne!(look(&a), before, "{h:?}");
        a.tap(Key::Escape);
        assert_eq!(look(&a), before, "{h:?}");
        a.frame(vec![Event::PointerMoved(r.lerp_inside(vec2(0.1, 0.5)))]);
        a.button(r.lerp_inside(vec2(0.1, 0.5)), PointerButton::Primary, false);
        assert_eq!(look(&a), before, "{h:?}");
    }
}

/// A part of a third of a point must not hide the hour after it. Its own speed stays visible.
#[test]
fn a_sliver_does_not_hide_the_part_after_it() {
    let mut a = with(plain(3_600_000.));
    assert!(a.s.cut(1000.));
    let o = a.frame(vec![]);
    let widest = |o: &egui::FullOutput| filled(o, CLIP).iter().map(|r| r.width()).fold(0., f32::max);
    assert!(widest(&o) > 1100., "{:?}", filled(&o, CLIP));
    // Many slivers in front, then long ones.
    let mut a = with(plain(3_600_000.));
    for i in 1..200 {
        assert!(a.s.cut(i as f64 * 100.));
    }
    assert!(a.s.cut(1_800_000.));
    let o = a.frame(vec![]);
    assert_eq!(filled(&o, CLIP).iter().filter(|r| r.width() > 500.).count(), 2 * 2, "two parts, two rows");
    // The stripe of a changed speed at any width.
    let mut a = with(plain(3_600_000.));
    assert!(a.s.cut(1000.) && a.s.set_speed(0, 2.));
    let o = a.frame(vec![]);
    assert!(!filled(&o, theme::ACCENT).is_empty());
}

/// Seconds a frame takes. The best of several, so that other programs do not count.
fn cost(mut f: impl FnMut()) -> f64 {
    (0..15).map(|_| {
        let t = std::time::Instant::now();
        f();
        t.elapsed().as_secs_f64()
    }).fold(f64::MAX, f64::min)
}
/// One action per second, each removed on its own, except the first.
fn holes(n: usize) -> Studio {
    let length = n as f64 * 1000.;
    let mut s = Studio::new((0..n).map(|i| action(i as f64 * 1000. + 500., 0., Who::Mouse, "", "x")).collect(), length, [1200., 760.]);
    let clips: Vec<_> = (0..n).map(|i| {
        let a = i as f64 * 1000.;
        serde_json::json!({"start": if i < 2 { a } else { a - 300. }, "end": if i == 0 { a + 1000. } else { a + 400. }, "speed": 1.0, "removed": false})
    }).collect();
    let mut block: serde_json::Value = serde_json::from_slice(&s.encode().unwrap()).unwrap();
    block["clips"] = clips.into();
    s.decode(block.to_string().as_bytes()).unwrap();
    s
}
/// Removed actions cost nothing to draw, zoomed in or out.
#[test]
fn removed_actions_do_not_slow_the_drawing() {
    let time = |n: usize, scale: f64| {
        let mut a = with(holes(n));
        assert!(a.s.kept(500.) && !a.s.kept(5500.));
        if scale > 0. {
            (a.ed.scale, a.ed.fitted, a.ed.from) = (scale, false, a.s.output_len() - 2000.);
        }
        a.frame(vec![]);
        cost(|| { a.frame(vec![]); })
    };
    for scale in [0., 0.4] {
        let (few, many) = (time(1000, scale), time(64_000, scale));
        println!("REMOVED scale {scale}: 1,000 {:.3} ms, 64,000 {:.3} ms", few * 1e3, many * 1e3);
        assert!(many < few * 3. + 3e-4, "{scale}: {few} {many}");
    }
    // The one that is left shows.
    let mut a = with(holes(1000));
    assert!(a.shown(Hit::Event(0)));
}

/// Moving an edge costs the same with 200 and with 50,000 parts.
#[test]
fn an_edge_drag_does_not_grow_with_the_parts() {
    let time = |n: usize| {
        let mut s = holes(n);
        s.begin_drag();
        let c = s.clips()[1];
        let mut end = c.end;
        let ms = cost(|| for _ in 0..40 {
            end = if end == c.end { c.end - 50. } else { c.end };
            R::Trim(1, c.start, end).apply(&mut s);
            R::Speed(1, 1. + (end - c.start) / 1000.).apply(&mut s);
            std::hint::black_box((s.output_len(), s.output_at(5000.), s.kept(5000.)));
        });
        s.end_drag();
        ms / 40.
    };
    let (few, many) = (time(200), time(50_000));
    println!("DRAG 200 parts {:.2} us, 50,000 parts {:.2} us", few * 1e6, many * 1e6);
    assert!(many < few * 8. + 5e-6, "{few} {many}");
}

/// The handle of the scroll bar stays on its track, which takes the pointer.
#[test]
fn scroll_handle_stays_on_its_track() {
    let mut a = with(plain(3_600_000.));
    (a.ed.scale, a.ed.fitted) = (0.4, false);
    a.tap(Key::End);
    let track = a.find(Hit::Slide(Handle::Scroll));
    let handle = |o: &egui::FullOutput| *filled(o, rgb(0x3a3a3f)).iter().find(|r| near(r.height() as f64, 5.) && r.width() < 25.).unwrap();
    let o = a.frame(vec![]);
    let r = handle(&o);
    assert!(r.width() >= 19.9 && track.expand(0.5).contains_rect(r), "{r:?} {track:?}");
    // Grab its right end and pull to the start.
    a.drag(r.right_center() - vec2(1., 0.), track.left_center());
    assert_eq!(a.ed.from, 0.);
    let o = a.frame(vec![]);
    assert!(near(handle(&o).left() as f64, track.left() as f64));
}

/// Only a text field asks for the input method. winit keeps it off the window otherwise, so Hangul cannot
/// be composed over the timeline.
#[test]
fn the_input_method_is_for_fields_only() {
    let mut a = with(plain(12_000.));
    let asks = |a: &mut Test| a.frame(vec![]).platform_output.ime.is_some();
    assert!(!asks(&mut a));
    a.ed.selected = Some(0);
    a.key(Key::R, held(2));
    assert!(asks(&mut a), "Speed/Duration");
    a.tap(Key::Escape);
    assert!(!asks(&mut a));
    a.click(Hit::Clock(true));
    assert!(asks(&mut a), "time field");
    a.tap(Key::Escape);
    assert!(!asks(&mut a));
}

/// A press while a drag still waits for its release ends that drag first.
#[test]
fn a_press_ends_an_older_drag() {
    let mut a = with(plain(12_000.));
    assert!(a.s.cut(6000.));
    a.frame(vec![]);
    let edge = a.row(6000.) - vec2(2., 0.);
    a.frame(vec![Event::PointerMoved(edge), button(edge, PointerButton::Primary, true), Event::PointerMoved(edge - vec2(80., 0.))]);
    let trimmed = a.parts();
    assert!(trimmed[0].1 < 6000.);
    let p = a.row(1000.);
    a.frame(vec![button(p, PointerButton::Primary, true), Event::PointerMoved(p + vec2(60., 0.)), button(p, PointerButton::Primary, false)]);
    assert_eq!(a.parts(), trimmed);
    assert!(!a.s.dragging());
    a.act(Act::Undo);
    assert_eq!(a.parts(), [(0., 6000., 1.), (6000., 12_000., 1.)], "one step");
}

/// An input method hides the character. Shift and = is still the + key.
#[test]
fn plus_without_its_character() {
    assert_eq!(Act::of(held(1), Key::Equals), Some(Act::Bigger(true)));
    assert_eq!(Act::of(held(1), Key::Minus), None);
}
