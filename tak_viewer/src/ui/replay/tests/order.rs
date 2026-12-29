//! Several inputs in one frame, as on a slow computer: each one sees what the one before did.
use super::*;

const ALL: Modifiers = Modifiers::NONE;
fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
}
fn down(k: Key) -> Event {
    key(k, ALL, true)
}
fn press(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}
fn wheel(lines: f32) -> Event {
    Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0., lines), modifiers: ALL }
}
/// Three parts of three seconds.
fn three() -> Test {
    let mut a = Test::new();
    a.s = Studio::new(vec![], 9000., [1200., 760.]);
    assert!(a.s.cut(3000.) && a.s.cut(6000.));
    (a.ed, a.t) = (Default::default(), 1000.);
    a.frame(vec![]);
    a
}

/// Edits before Ctrl+W count, input after it does not.
#[test]
fn nothing_happens_after_a_close() {
    let mut a = three();
    a.ed.selected = Some(1);
    a.frame(vec![key(Key::W, held(2), true), key(Key::W, held(2), false), down(Key::Delete), key(Key::Delete, ALL, false)]);
    assert_eq!((a.sent.clone(), a.parts().len()), (vec![R::Close], 3));
    let mut a = three();
    a.ed.selected = Some(1);
    a.frame(vec![down(Key::Delete), key(Key::W, held(2), true), key(Key::K, held(2), true)]);
    assert_eq!((a.sent.last(), a.parts().len()), (Some(&R::Close), 2));
}

/// Repeats of a held key all count, in the window and in a field.
#[test]
fn every_repeat_counts() {
    let again = |k| Event::Key { key: k, physical_key: None, pressed: true, repeat: true, modifiers: ALL };
    let mut a = three();
    a.frame(vec![down(Key::ArrowRight), again(Key::ArrowRight), again(Key::ArrowRight)]);
    assert_eq!(a.t, 1030.);
    a.ed.selected = Some(0);
    a.key(Key::R, held(2));
    a.text("200123");
    a.frame(vec![down(Key::Backspace), again(Key::Backspace), again(Key::Backspace)]);
    a.tap(Key::Enter);
    assert_eq!(a.parts()[0], (0., 3000., 2.));
}

/// OK in the frame of the last digit: the digit counts.
#[test]
fn ok_right_behind_a_digit_takes_it() {
    let ime = |t: &str| vec![Event::Ime(egui::ImeEvent::Enabled), Event::Ime(egui::ImeEvent::Commit(t.into()))];
    for (late, speed) in [(vec![down(Key::Num0), Event::Text("0".into())], 2.), (ime("0"), 2.), (ime("x"), 1.)] {
        let mut a = three();
        a.ed.selected = Some(0);
        a.key(Key::R, held(2));
        a.text("20");
        let p = a.find(Hit::Close(true)).center();
        a.frame([late, vec![Event::PointerMoved(p), press(p, true, ALL), press(p, false, ALL)]].concat());
        assert_eq!((a.parts()[0].2, a.ed.dialog.is_some()), (speed, false));
    }
    // The blue time too, and the press still does what it is for.
    let mut a = three();
    a.click(Hit::Clock(true));
    a.text("4");
    let p = a.find(Hit::Do(Act::Snap)).center();
    a.frame(vec![Event::Text(".5".into()), Event::PointerMoved(p), press(p, true, ALL), press(p, false, ALL)]);
    assert_eq!((a.t, a.ed.clock.is_some(), a.ed.snap_off), (4500., false, true));
}

/// Text right behind the click that opens a field goes into the field, whatever opened it.
#[test]
fn text_behind_the_opening_click_counts() {
    let mut a = three();
    let p = a.find(Hit::Clock(false)).center();
    a.frame(vec![Event::PointerMoved(p), press(p, true, ALL), press(p, false, ALL), down(Key::Num1), Event::Text("1".into())]);
    a.text(".2");
    a.tap(Key::Enter);
    assert_eq!((a.t, a.ed.clock.is_some()), (1200., false));
    // A click without text still marks all of the old time.
    a.at(p);
    a.text("7");
    a.tap(Key::Enter);
    assert_eq!(a.t, 7000.);
    // Speed/Duration from its menu.
    a.right(a.row(1500.));
    let p = a.find(Hit::Do(Act::Speed)).center();
    a.frame(vec![Event::PointerMoved(p), press(p, true, ALL), press(p, false, ALL), Event::Text("2".into())]);
    a.text("00");
    a.tap(Key::Enter);
    assert_eq!(a.parts()[0], (0., 3000., 2.));
}

/// Enter closes a field. What comes behind it in the same frame is for the timeline, what comes before it is not.
#[test]
fn keys_behind_the_closing_enter_count() {
    let mut a = three();
    a.click(Hit::Clock(true));
    a.text("5");
    a.frame(vec![down(Key::Enter), key(Key::Enter, ALL, false), down(Key::I), Event::Text("i".into())]);
    assert_eq!((a.t, a.ed.marks), (5000., [Some(5000.), None]));
    a.t = 8000.;
    a.tap(Key::O);
    a.tap(Key::Quote);
    assert_eq!(a.parts(), [(0., 3000., 1.), (3000., 5000., 1.), (8000., 9000., 1.)]);
    // Speed/Duration, opened before or in the same frame.
    for early in [true, false] {
        let mut a = three();
        a.ed.selected = Some(0);
        let mut events = vec![Event::Text("200".into()), down(Key::Backspace), Event::Text("0".into()), down(Key::Enter), down(Key::C)];
        if early {
            a.key(Key::R, held(2));
        } else {
            events.insert(0, key(Key::R, held(2), true));
        }
        a.frame(events);
        assert_eq!((a.parts()[0], a.parts().len(), a.ed.tool), ((0., 3000., 2.), 3, Tool::Razor), "{early}");
    }
    // Escape drops the text. Backspace before it was for the field.
    let mut a = three();
    a.ed.selected = Some(0);
    a.click(Hit::Clock(true));
    a.frame(vec![Event::Text("7".into()), down(Key::Backspace), down(Key::Escape), down(Key::B)]);
    assert_eq!((a.t, a.parts().len(), a.ed.tool), (1000., 3, Tool::Ripple));
}

/// The view goes past the start and one step back: one step from the start. Wheel steps are not summed up.
#[test]
fn each_wheel_step_has_its_end() {
    let mut a = three();
    a.tap(Key::Equals);
    a.ed.from = 0.;
    let p = a.row(1000.);
    a.frame(vec![Event::PointerMoved(p)]);
    a.frame(vec![wheel(-1.)]);
    let step = a.ed.from;
    assert!(step > 0.);
    a.ed.from = 0.;
    a.frame(vec![wheel(3.), Event::PointerMoved(p + vec2(1., 0.)), wheel(-1.)]);
    assert_eq!(a.ed.from, step);
}

/// A click belongs to what was drawn. After a wheel step in the same frame it does nothing.
#[test]
fn a_click_on_an_old_picture_is_dropped() {
    let mut a = three();
    a.tap(Key::Equals);
    a.ed.tool = Tool::Razor;
    a.ed.from = 0.;
    let p = a.row(1000.);
    a.frame(vec![Event::PointerMoved(p)]);
    a.frame(vec![wheel(-2.), press(p, true, ALL), press(p, false, ALL)]);
    assert_eq!(a.parts().len(), 3);
    a.at(p);
    assert_eq!(a.parts().len(), 4);
    // Two clicks in one frame: the first cuts, the second finds other parts than it was aimed at.
    let q = p + vec2(200., 0.);
    a.frame(vec![Event::PointerMoved(p + vec2(100., 0.)), press(p + vec2(100., 0.), true, ALL), press(p + vec2(100., 0.), false, ALL),
        Event::PointerMoved(q), press(q, true, ALL), press(q, false, ALL)]);
    assert_eq!(a.parts().len(), 5);
}

/// Shift was held when the pointer moved, not any more when the frame came.
#[test]
fn shift_counts_as_it_was() {
    let mut a = Test::new();
    a.s = Studio::new(vec![action(4000., 0., Who::Mouse, "", "x")], 10_000., [1200., 760.]);
    (a.ed, a.t) = (Default::default(), 0.);
    a.frame(vec![]);
    let y = a.find(Hit::Ruler).center().y;
    let at = |a: &Test, t: f64| pos2(a.row(t).x, y);
    let (p, q) = (at(&a, 3000.), at(&a, 4040.));
    a.frame(vec![Event::PointerMoved(p), press(p, true, held(1)), Event::PointerMoved(q)]);
    assert_eq!(a.t, 4000.);
    a.frame(vec![press(q, false, ALL)]);
    assert_eq!(a.t, 4000.);
}

/// Mouse and Shift go up together: the last movement still snaps.
#[test]
fn the_last_movement_keeps_its_shift() {
    let mut a = Test::new();
    a.s = Studio::new(vec![action(4000., 0., Who::Mouse, "", "x")], 10_000., [1200., 760.]);
    (a.ed, a.t) = (Default::default(), 0.);
    let y = a.find(Hit::Ruler).center().y;
    let at = |a: &Test, t: f64| pos2(a.row(t).x, y);
    let (p, q) = (at(&a, 3000.), at(&a, 4050.));
    for (mods, t) in [(1, 4000.), (0, 4050.)] {
        a.held = held(1 - mods);
        a.frame(vec![Event::PointerMoved(p), press(p, true, a.held)]);
        a.frame(vec![Event::PointerMoved(p + vec2(20., 0.))]);
        // What the frame says is the state after all of it.
        a.frame(vec![Event::PointerMoved(q), press(q, false, held(mods))]);
        assert_eq!(a.t, t);
        a.held = ALL;
        a.frame(vec![]);
    }
}

/// While it plays the view turns its page. A click in that moment means what was on the page before.
#[test]
fn a_click_while_the_page_turns_means_the_old_page() {
    let page = |t: f64| {
        let mut a = Test::new();
        a.s = Studio::new(vec![], 20_000., [1200., 760.]);
        (a.ed, a.t) = (Default::default(), 0.);
        a.frame(vec![]);
        a.ed.scale = 0.4;
        (a.ed.fitted, a.ed.snap_off, a.ed.tool, a.rate, a.t) = (false, true, Tool::Razor, 1., t);
        a.frame(vec![]);
        assert_eq!(a.ed.from, 0.);
        a
    };
    let click = |p| vec![Event::PointerMoved(p), press(p, true, ALL), press(p, false, ALL)];
    let mut a = page(2900.);
    let p = a.row(1000.);
    a.t = 3000.;
    a.frame(click(p));
    assert_eq!(a.parts()[0].1, 1000.);
    a.frame(vec![]);
    assert!(a.ed.from > 2000., "then the page turns");
    // The ruler, and a jump instead of playback.
    let mut a = page(2900.);
    (a.rate, a.ed.tool) = (0., Tool::Select);
    let p = pos2(a.row(1000.).x, a.find(Hit::Ruler).center().y);
    a.frame(vec![down(Key::End)]);
    a.frame(click(p));
    assert_eq!((a.t, a.ed.from), (1000., 0.));
}

/// The window closes and the button goes up in one frame. The trim was not finished when the close came.
#[test]
fn a_release_behind_the_close_does_not_finish_the_drag() {
    for gone in [false, true] {
        let mut a = three();
        a.ed.snap_off = true;
        a.frame(vec![]);
        let p = a.row(9000.) - vec2(1., 0.);
        a.button(p, PointerButton::Primary, true);
        let q = p - vec2(90., 0.);
        a.frame(vec![Event::PointerMoved(q)]);
        assert!(a.parts()[2].1 < 9000.);
        let mut raw = egui::RawInput::default();
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        raw.events = if gone { vec![] } else { vec![Event::PointerMoved(q), press(q, false, ALL), key(Key::K, held(2), true)] };
        a.take(raw);
        // An edit of the closing frame is an edit. The drag is none.
        assert_eq!((a.parts().last().unwrap().1, a.parts().len()), (9000., 3 + !gone as usize));
        assert!(!a.s.dragging());
    }
}

/// Cut at hundredths of a slowed clip, a part is shorter than a trim leaves. Rounding must not turn its limits around.
#[test]
fn a_short_slow_part_takes_a_pull_from_both_sides() {
    for right in [false, true] {
        let mut a = Test::new();
        a.s = Studio::new(vec![], 9000., [1200., 760.]);
        assert!(a.s.set_speed(0, 0.55));
        (a.ed, a.t) = (Default::default(), 0.);
        a.frame(vec![]);
        for t in ["0.35", "0.85"] {
            a.click(Hit::Clock(false));
            a.text(t);
            a.tap(Key::Enter);
            a.key(Key::K, held(2));
        }
        a.ed.look(0.4, 0.);
        a.frame(vec![]);
        let before = a.parts();
        assert_eq!(before.len(), 3);
        let p = a.row(if right { 850. } else { 350. }) + vec2(if right { -2. } else { 2. }, 0.);
        a.drag(p, p + vec2(if right { -40. } else { 40. }, 0.));
        assert_eq!(a.parts(), before);
    }
}

/// A blue time that opens and closes within a frame or two leaves the keys to the window.
#[test]
fn a_time_field_never_stays_without_focus() {
    for (together, end) in [(true, Key::Enter), (false, Key::Enter), (true, Key::Escape), (false, Key::Escape)] {
        let mut a = three();
        let p = a.find(Hit::Clock(true)).center();
        if together {
            a.frame(vec![Event::PointerMoved(p), press(p, true, ALL), down(end), key(end, ALL, false)]);
        } else {
            a.frame(vec![Event::PointerMoved(p), press(p, true, ALL)]);
            a.frame(vec![down(end), key(end, ALL, false)]);
        }
        a.frame(vec![press(p, false, ALL)]);
        // Open with the focus, or closed. Then the end key closes it.
        a.tap(end);
        assert!(a.ed.clock.is_none(), "{together} {end:?}");
        a.tap(Key::C);
        assert_eq!((a.ed.tool, a.t), (Tool::Razor, 1000.), "{together} {end:?}");
    }
}

/// Cut names no key. Only a key that is sure does something, and never Delete by default.
#[test]
fn a_cut_in_doubt_does_nothing() {
    let up = |k, m| key(k, held(m), false);
    // Held at the end of the frame before and of this one, then what went up behind the Cut.
    for (before, now, after, marks, parts) in [
        (0, 0, vec![], 2, 3), (0, 0, vec![up(Key::X, 0)], 2, 3), (1, 1, vec![], 2, 3), (1, 1, vec![up(Key::X, 1)], 2, 3),
        (2, 2, vec![], 2, 3), (0, 0, vec![up(Key::X, 2)], 2, 3), (3, 3, vec![], 0, 3), (0, 0, vec![up(Key::X, 3)], 0, 3),
        (0, 0, vec![up(Key::Delete, 1)], 2, 2),
        // Shift or Ctrl went up a little before the key.
        (3, 0, vec![up(Key::X, 2)], 0, 3), (3, 0, vec![up(Key::X, 0)], 0, 3), (3, 2, vec![], 0, 3),
        (1, 0, vec![up(Key::Delete, 0)], 2, 2),
        // Windows makes a Cut of Delete only with Shift.
        (0, 0, vec![up(Key::Delete, 0)], 2, 2),
        // With Ctrl it means nothing here, also when Ctrl went up first.
        (3, 0, vec![up(Key::Delete, 0)], 2, 3), (2, 0, vec![up(Key::Delete, 1)], 2, 3), (0, 0, vec![up(Key::Delete, 3)], 2, 3)] {
        let mut a = three();
        a.ed.marks = [Some(1000.), Some(2000.)];
        a.ed.selected = Some(1);
        a.held = held(before);
        a.frame(vec![]);
        a.held = held(now);
        let what = format!("{before} {now} {after:?}");
        a.frame([vec![Event::Cut], after].concat());
        assert_eq!((a.ed.marks.iter().flatten().count(), a.parts().len()), (marks, parts), "{what}");
    }
    // Nothing went up yet: Windows knows if Delete is down.
    let still = |m, delete| input::cut_key(&[Event::Cut], ALL, held(m), delete);
    assert_eq!([still(1, true), still(1, false), still(3, false), still(2, false), still(0, true), still(2, true)],
        [Some(Act::Delete), None, Some(Act::ClearMarks), None, Some(Act::Delete), None]);
}

/// The button went up outside and nobody said so. Where the pointer comes back in does not count.
#[test]
fn a_move_after_a_lost_release_is_not_part_of_the_drag() {
    for press_again in [false, true] {
        let mut a = three();
        a.ed.snap_off = true;
        a.frame(vec![]);
        let p = a.row(9000.) - vec2(1., 0.);
        a.button(p, PointerButton::Primary, true);
        a.frame(vec![Event::PointerMoved(p - vec2(50., 0.))]);
        let trimmed = a.parts();
        assert!(trimmed[2].1 < 9000.);
        a.frame(vec![Event::PointerGone]);
        // What the window does when it finds the button up.
        a.ctx.input_mut(|i| i.pointer = Default::default());
        let q = p - vec2(150., 0.);
        let mut events = vec![Event::PointerMoved(q)];
        if press_again {
            events.push(press(q, true, ALL));
        }
        a.frame(events);
        assert_eq!(a.parts(), trimmed, "press again: {press_again}");
        a.frame(vec![press(q, false, ALL)]);
        assert!(a.s.undo() && !a.s.dragging());
        assert_eq!(a.parts(), [(0., 3000., 1.), (3000., 6000., 1.), (6000., 9000., 1.)]);
    }
}

/// Pulled inward, a short part keeps its length, also with something to snap to just outside.
#[test]
fn snapping_never_lengthens_an_inward_trim() {
    let short = |t: f64| {
        let mut a = Test::new();
        a.s = Studio::new(vec![action(t, 0., Who::Mouse, "", "x")], 3000., [1200., 760.]);
        (a.ed, a.t) = (Default::default(), 0.);
        a
    };
    let mut a = short(1105.);
    assert!(a.s.cut(1000.) && a.s.extract(1100., 1800.));
    a.frame(vec![]);
    let p = a.row(1100.) - vec2(3., 0.);
    a.drag(p, p - vec2(4., 0.));
    assert_eq!(a.parts()[1], (1000., 1100., 1.));
    let mut a = short(1895.);
    assert!(a.s.cut(2000.) && a.s.extract(1200., 1900.));
    a.frame(vec![]);
    let p = a.row(1200.) + vec2(3., 0.);
    a.drag(p, p + vec2(4., 0.));
    assert_eq!(a.parts()[1], (1900., 2000., 1.));
    // Outward it still snaps.
    a.drag(p, p - vec2(4., 0.));
    assert_eq!(a.parts()[1], (1895., 2000., 1.));
}

/// Of many parts within three points one stripe tells that a speed changed, whichever part it is.
#[test]
fn a_group_of_slivers_shows_its_changed_speed() {
    let stripes = |a: &mut Test| {
        fn count(s: &Shape) -> usize {
            match s {
                Shape::Vec(v) => v.iter().map(count).sum(),
                Shape::Rect(r) => (r.fill == theme::ACCENT) as usize,
                _ => 0,
            }
        }
        a.frame(vec![]).shapes.iter().map(|s| count(&s.shape)).sum::<usize>()
    };
    for fast in [None, Some(0), Some(1), Some(2)] {
        let mut a = Test::new();
        a.s = Studio::new(vec![], 3_600_000., [1200., 760.]);
        for t in [1000., 2000., 3000.] {
            assert!(a.s.cut(t));
        }
        if let Some(i) = fast {
            assert!(a.s.set_speed(i, 2.));
        }
        (a.ed, a.t) = (Default::default(), 0.);
        assert_eq!(stripes(&mut a), fast.is_some() as usize, "{fast:?}");
    }
}
