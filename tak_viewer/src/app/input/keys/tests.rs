use super::*;
use crate::app::comment::hold_keys;
use crate::app::explorer_menu_app::clipboard_keys;

/// One way to read a key: the modifiers it uses a press up with, and whether a held key runs
/// its function again. Letters: Alt, Ctrl, Shift, macOS Cmd, `C` = egui's platform command.
struct Rule {
    name: &'static str,
    read: fn(&egui::Context) -> bool,
    takes: &'static str,
    held_runs: bool,
}

const KEY: Key = Key::K;

const RULES: &[Rule] = &[
    Rule { name: "exact", read: |ctx| exact_key(ctx, KEY, false, false, false).is_some(), takes: "- m", held_runs: true },
    Rule { name: "exact Ctrl", read: |ctx| exact_key(ctx, KEY, true, false, false).is_some(), takes: "c cm C cC mC cmC", held_runs: true },
    Rule { name: "exact Shift", read: |ctx| exact_key(ctx, KEY, false, true, false).is_some(), takes: "s sm", held_runs: true },
    Rule { name: "exact Ctrl+Shift", read: |ctx| exact_key(ctx, KEY, true, true, false).is_some(), takes: "cs csm sC csC smC csmC", held_runs: true },
    Rule { name: "exact Ctrl+Alt", read: |ctx| exact_key(ctx, KEY, true, false, true).is_some(), takes: "ac acm aC acC amC acmC", held_runs: true },
    Rule { name: "exact Shift+Alt", read: |ctx| exact_key(ctx, KEY, false, true, true).is_some(), takes: "as asm", held_runs: true },
    Rule { name: "Ctrl or Cmd", read: |ctx| ctrl_key(ctx, KEY).is_some(), takes: "C cC mC cmC", held_runs: true },
    Rule { name: "once per press", read: |ctx| plain_key_once(ctx, KEY).is_some(), takes: "-", held_runs: false },
    Rule { name: "plain", read: |ctx| plain_key(ctx, KEY).is_some(), takes: "-", held_runs: true },
    Rule { name: "egui", read: |ctx| loose_key(ctx, KEY).is_some(), takes: "- a s as m am sm asm", held_runs: true },
];

fn all_modifiers() -> impl Iterator<Item = (Modifiers, String)> {
    (0..32_u8).map(|bits| {
        let on = |bit: u8| bits & (1 << bit) != 0;
        let modifiers = Modifiers { alt: on(0), ctrl: on(1), shift: on(2), mac_cmd: on(3), command: on(4) };
        let letters: String = "acsmC".chars().enumerate().filter(|(bit, _)| on(*bit as u8)).map(|(_, letter)| letter).collect();
        (modifiers, if letters.is_empty() { "-".into() } else { letters })
    })
}

fn event(key: Key, pressed: bool, repeat: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: Some(key), pressed, repeat, modifiers }
}

/// The answer of `read` for `events`, and the events it leaves. egui decides about repeats when
/// a frame starts, so the events go in after that.
fn left_by<T>(events: &[egui::Event], read: impl Fn(&egui::Context) -> T) -> (T, Vec<egui::Event>) {
    let ctx = egui::Context::default();
    let mut result = None;
    let _ = ctx.run(Default::default(), |ctx| {
        ctx.input_mut(|input| input.events = events.to_vec());
        let answer = read(ctx);
        result = Some((answer, ctx.input_mut(|input| std::mem::take(&mut input.events))));
    });
    result.unwrap()
}

#[test]
fn every_key_rule_uses_up_only_its_own_presses() {
    let others = [
        egui::Event::Text("k".into()),
        egui::Event::Text("ㅏ".into()),
        egui::Event::Ime(egui::ImeEvent::Preedit("가".into())),
        egui::Event::Ime(egui::ImeEvent::Commit("각".into())),
        egui::Event::Copy,
        egui::Event::Cut,
        egui::Event::Paste("k".into()),
        egui::Event::PointerMoved(egui::pos2(3.0, 4.0)),
        egui::Event::WindowFocused(true),
    ];
    for rule in RULES {
        let takes: Vec<_> = rule.takes.split(' ').collect();
        let mut events = Vec::new();
        let mut rest = Vec::new();
        for (index, (modifiers, letters)) in all_modifiers().enumerate() {
            for (key, pressed, repeat) in [(KEY, true, false), (KEY, true, true), (KEY, false, false), (Key::J, true, false)] {
                let event = event(key, pressed, repeat, modifiers);
                let taken = key == KEY && pressed && takes.contains(&letters.as_str());
                let left = if taken { vec![] } else { vec![event.clone()] };
                let ran = taken && (!repeat || rule.held_runs);
                assert_eq!(left_by(std::slice::from_ref(&event), rule.read), (ran, left.clone()), "{} {letters} {event:?}", rule.name);
                events.push(event);
                rest.extend(left);
            }
            events.push(others[index % others.len()].clone());
            rest.push(others[index % others.len()].clone());
        }
        assert_eq!(left_by(&events, rule.read), (true, rest), "{} with everything in one frame", rule.name);
        assert_eq!(left_by(&others, rule.read), (false, others.to_vec()), "{} without a key", rule.name);
    }
}

/// `Ctrl+W` closes a view. Only the real Ctrl key counts, macOS Cmd belongs to the system.
#[test]
fn closing_a_view_needs_ctrl_alone() {
    for (modifiers, letters) in all_modifiers() {
        for repeat in [false, true] {
            let press = event(Key::W, true, repeat, modifiers);
            let ran = matches!(letters.as_str(), "c" | "cC");
            let left = if ran { vec![] } else { vec![press.clone()] };
            assert_eq!(left_by(&[press], |ctx| close_view_key(ctx).is_some()), (ran, left), "{letters}");
        }
    }
}

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..CTRL };
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..CTRL };

fn name(stroke: Option<Stroke>) -> String {
    stroke.map_or_else(|| "none".into(), |stroke| stroke.to_string())
}

/// What the action log asks: a held key runs undo, gap and file steps again, so it has a stroke.
#[test]
fn a_held_key_gives_the_same_stroke_as_its_first_press() {
    type Read = fn(&egui::Context) -> Option<Stroke>;
    let reads: [(Key, Modifiers, Read, &str); 10] = [
        (Key::Z, CTRL, |ctx| ctrl_key(ctx, Key::Z), "Ctrl+Z"),
        (Key::Z, CTRL_ALT, |ctx| exact_key(ctx, Key::Z, true, false, true), "Ctrl+Alt+Z"),
        (Key::Z, CTRL_SHIFT, |ctx| exact_key(ctx, Key::Z, true, true, false), "Ctrl+Shift+Z"),
        (Key::Y, CTRL, |ctx| ctrl_key(ctx, Key::Y), "Ctrl+Y"),
        (Key::Z, Modifiers::NONE, |ctx| exact_key(ctx, Key::Z, false, false, false), "Z"),
        (Key::Z, Modifiers::SHIFT, |ctx| exact_key(ctx, Key::Z, false, true, false), "Shift+Z"),
        (Key::PageDown, Modifiers::NONE, |ctx| exact_key(ctx, Key::PageDown, false, false, false), "PageDown"),
        (Key::PageUp, Modifiers::NONE, |ctx| exact_key(ctx, Key::PageUp, false, false, false), "PageUp"),
        // Fits the camera one frame later. The stroke is known only here.
        (Key::F, Modifiers::SHIFT, |ctx| exact_key(ctx, Key::F, false, true, false), "Shift+F"),
        (Key::W, CTRL, close_view_key, "Ctrl+W"),
    ];
    for (key, modifiers, read, stroke) in reads {
        for repeat in [false, true] {
            assert_eq!(name(left_by(&[event(key, true, repeat, modifiers)], read).0), stroke, "repeat={repeat}");
        }
        assert_eq!(name(left_by(&[event(key, false, false, modifiers)], read).0), "none", "{stroke} on its way up");
    }
    // Once per press: only the first one has a stroke.
    let once = |ctx: &egui::Context| plain_key_once(ctx, Key::T);
    assert_eq!(name(left_by(&[event(Key::T, true, false, Modifiers::NONE)], once).0), "T");
    assert_eq!(left_by(&[event(Key::T, true, true, Modifiers::NONE)], once), (None, vec![]));
}

/// Two functions can run in one frame. Each gets its own stroke.
#[test]
fn keys_of_one_frame_keep_their_own_strokes() {
    let events = [event(Key::C, true, false, Modifiers::NONE), event(Key::Space, true, false, Modifiers::NONE), event(Key::Z, true, true, CTRL)];
    let (strokes, left) = left_by(&events, |ctx| {
        [exact_key(ctx, Key::Space, false, false, false), ctrl_key(ctx, Key::Z), exact_key(ctx, Key::C, false, false, false)].map(name)
    });
    assert_eq!((strokes.each_ref().map(String::as_str), left), (["Space", "Ctrl+Z", "C"], vec![]));
}

#[test]
fn ctrl_tab_is_told_apart_from_the_page_key_it_becomes() {
    let next = |ctx: &egui::Context| exact_key(ctx, Key::PageDown, true, false, false);
    let previous = |ctx: &egui::Context| exact_key(ctx, Key::PageUp, true, false, false);
    for physical_key in [None, Some(Key::Tab)] {
        for (key, modifiers, strokes) in [
            (Key::Tab, CTRL, ["Ctrl+Tab", "none"]),
            (Key::Tab, CTRL_SHIFT, ["none", "Ctrl+Shift+Tab"]),
            (Key::PageDown, CTRL, ["Ctrl+PageDown", "none"]),
            (Key::PageUp, CTRL, ["none", "Ctrl+PageUp"]),
        ] {
            let ctx = egui::Context::default();
            let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
            let physical_key = physical_key.filter(|_| key == Key::Tab).or((key != Key::Tab).then_some(key));
            let mut raw = egui::RawInput {
                events: vec![egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers }],
                ..Default::default()
            };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
            let mut found = None;
            let _ = ctx.run(raw, |ctx| found = Some([next(ctx), previous(ctx)].map(name)));
            assert_eq!(found.unwrap(), strokes);
        }
    }
}

/// A held Comment saves when `M` goes up, so the key-up has a stroke too.
#[test]
fn a_held_comment_key_has_a_stroke_down_and_up() {
    let m = |pressed, repeat, modifiers| event(Key::M, pressed, repeat, modifiers);
    let read = |typing| move |ctx: &egui::Context| {
        hold_keys(ctx, typing).into_iter().map(|(stroke, pressed, repeat)| (stroke.to_string(), pressed, repeat)).collect::<Vec<_>>()
    };
    let hold = [m(true, false, Modifiers::NONE), m(true, true, Modifiers::NONE), m(false, false, Modifiers::NONE)];
    let named = |name: &str, pressed, repeat| (name.to_owned(), pressed, repeat);
    let all = vec![named("M", true, false), named("M", true, true), named("M", false, false)];
    assert_eq!(left_by(&hold, read(false)), (all, vec![]));
    // While typing, the presses are text.
    assert_eq!(left_by(&hold, read(true)), (vec![named("M", false, false)], hold[..2].to_vec()));
    let other = [m(true, false, Modifiers::SHIFT), m(true, false, CTRL), m(false, false, CTRL)];
    assert_eq!(left_by(&other, read(false)), (vec![named("Shift+M", true, false), named("Ctrl+M", false, false)], vec![other[1].clone()]));
}

/// Explorer gets Ctrl+C, X and V as clipboard events, not as key presses.
#[test]
fn clipboard_events_give_the_stroke_behind_them() {
    let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    let read = |ctx: &egui::Context| {
        let taken = clipboard_keys(ctx);
        ([taken.copy, taken.cut, taken.paste].map(name), taken.v_up.map(name))
    };
    let none = || "none".to_owned();
    for (index, event, letter) in [(0, egui::Event::Copy, "C"), (1, egui::Event::Cut, "X"), (2, egui::Event::Paste("text".into()), "V")] {
        let mut strokes = [none(), none(), none()];
        strokes[index] = format!("{command}+{letter}");
        assert_eq!(left_by(&[event], read), ((strokes, None), vec![]));
    }
    // With an empty clipboard only the key-up arrives.
    for (modifiers, stroke) in [(CTRL, "Ctrl+V"), (Modifiers::NONE, "none"), (CTRL_SHIFT, "none"), (CTRL_ALT, "none")] {
        assert_eq!(left_by(&[event(Key::V, false, false, modifiers)], read), (([none(), none(), none()], Some(stroke.into())), vec![]));
    }
    let press = [event(Key::V, true, false, CTRL)];
    assert_eq!(left_by(&press, read), (([none(), none(), none()], None), press.to_vec()));
}
