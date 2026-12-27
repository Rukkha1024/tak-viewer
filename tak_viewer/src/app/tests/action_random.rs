//! Fixed input bursts through the real event dispatcher. No clipboard events or native dialogs.
use super::support::*;
use super::shortcut_routes::{record, finish};
use crate::app::*;
use std::collections::BTreeMap;
use serde_json::Value;

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn pos(&mut self) -> egui::Pos2 {
        loop {
            let p = egui::pos2(self.next(1600) as f32, self.next(960) as f32);
            // File and Help menus reach dialogs, processes and the network.
            if p.y < 26.0 && (p.x < 60.0 || p.x > 85.0 && p.x < 160.0) { continue; }
            return p;
        }
    }
}

const KEYS: &[(Key, u8)] = &[
    (Key::Space, 0), (Key::Space, 0), (Key::ArrowRight, 0), (Key::ArrowLeft, 0), (Key::ArrowUp, 0), (Key::ArrowDown, 0), (Key::Home, 0), (Key::End, 0),
    (Key::V, 0), (Key::B, 0), (Key::V, 2), (Key::B, 2), (Key::Z, 0), (Key::Z, 2), (Key::Num1, 0), (Key::Num2, 0), (Key::T, 0), (Key::L, 0), (Key::G, 0),
    (Key::F, 0), (Key::F, 2), (Key::Q, 0), (Key::D, 2), (Key::S, 0), (Key::A, 0), (Key::C, 0), (Key::C, 2), (Key::X, 0), (Key::X, 2),
    (Key::OpenBracket, 0), (Key::CloseBracket, 0), (Key::OpenBracket, 2), (Key::Escape, 0), (Key::Escape, 0), (Key::Enter, 0), (Key::Enter, 0), (Key::Tab, 0),
    (Key::Delete, 0), (Key::Z, 1), (Key::Z, 1), (Key::Y, 1), (Key::B, 1), (Key::J, 1), (Key::B, 5), (Key::Tab, 1),
    (Key::PageDown, 1), (Key::PageUp, 1), (Key::PageDown, 0), (Key::A, 1), (Key::M, 0), (Key::F2, 0), (Key::W, 1), (Key::T, 1),
];

fn mods(m: u8) -> Modifiers {
    Modifiers { ctrl: m & 1 != 0, command: m & 1 != 0, shift: m & 2 != 0, alt: m & 4 != 0, mac_cmd: false }
}

fn frame(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>, m: Modifiers) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, modifiers: m, events, ..Default::default() };
    eframe::App::raw_input_hook(app, ctx, &mut raw);
    ctx.run(raw, |ctx| app.frame(ctx))
}

/// One user action. Returns its frames and a name.
fn mouse(rng: &mut Rng) -> (Vec<(Vec<egui::Event>, u8)>, String) {
    use egui::{Event::*, PointerButton::*};
    let at = rng.pos();
    let m = if rng.next(8) == 0 { [1u8, 2][rng.next(2)] } else { 0 };
    let press = |pos, button, pressed| PointerButton { pos, button, pressed, modifiers: mods(m) };
    match rng.next(10) {
        0..=3 => (vec![(vec![PointerMoved(at)], m), (vec![press(at, Primary, true)], m), (vec![press(at, Primary, false)], m)], format!("click {at:?} m{m}")),
        4 => { let mut f = vec![(vec![PointerMoved(at)], m)]; for _ in 0..2 { f.push((vec![press(at, Primary, true)], m)); f.push((vec![press(at, Primary, false)], m)); } (f, format!("double {at:?}")) }
        5 => (vec![(vec![PointerMoved(at)], 0), (vec![press(at, Secondary, true)], 0), (vec![press(at, Secondary, false)], 0)], format!("right {at:?}")),
        6 | 7 => {
            let which = [Primary, Primary, Secondary, Middle][rng.next(4)];
            let to = rng.pos();
            let mut f = vec![(vec![PointerMoved(at)], 0), (vec![press(at, which, true)], 0)];
            for i in 1..=6 { f.push((vec![PointerMoved(at.lerp(to, i as f32 / 6.0))], 0)); }
            f.push((vec![press(to, which, false)], 0));
            (f, format!("drag {which:?} {at:?} {to:?}"))
        }
        _ => {
            let y = [-60.0, 60.0, 20.0][rng.next(3)];
            let mut f = vec![(vec![PointerMoved(at)], 0)];
            for _ in 0..3 { f.push((vec![MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, y), modifiers: mods(0) }], 0)); }
            (f, format!("wheel {at:?} {y}"))
        }
    }
}

fn keyboard(rng: &mut Rng) -> (Vec<(Vec<egui::Event>, u8)>, String) {
    let (k, m) = KEYS[rng.next(KEYS.len())];
    let hold = [1, 1, 4][rng.next(3)];
    let mut f = vec![(vec![key_event(k, true, mods(m))], m)];
    for _ in 1..hold {
        let mut e = key_event(k, true, mods(m));
        if let egui::Event::Key { repeat, .. } = &mut e { *repeat = true; }
        f.push((vec![e], m));
    }
    f.push((vec![key_event(k, false, mods(m))], m));
    f.push((vec![], 0));
    (f, format!("key {k:?} m{m} x{hold}"))
}

fn button(at: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }
}
const L: egui::PointerButton = egui::PointerButton::Primary;

// Build the expected name from the original event, before Ctrl+Tab and other rewrites.
fn pressed(events: &[egui::Event]) -> Option<String> {
    events.iter().find_map(|e| {
        let egui::Event::Key { key, modifiers: m, pressed: true, .. } = e else { return None };
        let mut name = String::new();
        if m.ctrl { name.push_str("Ctrl+"); }
        if m.alt { name.push_str("Alt+"); }
        if m.shift { name.push_str("Shift+"); }
        name.push_str(key.name());
        Some(name)
    })
}

fn direct(row: &Value, burst: &[Value], device: &str, name: &str, stroke: Option<&str>) -> bool {
    let s = &row["source"];
    let kind = row["kind"].as_str().unwrap();
    let has = |kind: &str| burst.iter().any(|r| r["kind"] == kind);
    let automatic = match kind {
        "graph_follow" | "playback_wrap" => true,
        // Follow can update the graph, tab switches can resume playback, and
        // layout changes move the camera rectangle and scroll the tab strip.
        "graph_time" => has("graph_follow"),
        "playback_start" => has("tab_switch") || has("tab_lifecycle"),
        "path" => match row["details"]["what"].as_str() {
            Some("camera") => !has("camera") && !has("fit_view") && !has("camera_start"),
            Some("scroll") => row["details"]["fields"][2] == "tabs" && !name.starts_with("wheel "),
            Some("graph_time") => has("graph_follow"),
            _ => false,
        },
        _ => false,
    };
    if automatic {
        return s["actor"] == "program" && s["by"].is_null() && s["shortcut"].is_null();
    }
    s["actor"] == "user" && s["by"] == device &&
        if s["via"] == "shortcut" {
            stroke.is_some() && s["shortcut"].as_str() == stroke
        } else {
            s["shortcut"].is_null() && (device == "mouse" || matches!(stroke, Some("Enter" | "Space" | "Escape" | "Tab"))
                || matches!(s["via"].as_str(), Some("text_field" | "panel" | "list" | "dialog")))
        }
}

fn run(seeds: std::ops::RangeInclusive<u64>, steps: usize) {
    let total = seeds.clone().count() * steps;
    let mut counts = BTreeMap::<String, [usize; 3]>::new();
    for seed in seeds {
        let ctx = egui::Context::default();
        let dir = comment_dir("vsource_fuzz");
        two_comments_on_disk(&dir);
        let mut held = None;
        let mut app = match seed % 3 {
            0 => comments_tab_app(&ctx, &dir, false),
            1 => super::graph_cells::cells_app(&ctx, false),
            _ => { let (t, a) = super::label_assignment::fixture(&ctx); held = Some(t); a }
        };
        let _log = record(&ctx, &mut app, "random_action");
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut bursts = vec![];
        for _ in 0..steps {
            let device = if rng.next(2) == 0 { "mouse" } else { "keyboard" };
            let from = app.recorded_seq();
            let on_bar = device == "mouse" && rng.next(5) == 0 && app.view().scene_rect.is_positive();
            let (frames, name) = if on_bar {
                let bar = Bar::of(&app, app.active);
                let f = rng.next(10) as f32;
                let at = if rng.next(3) == 0 { bar.band(f) } else { bar.seek(f) };
                (vec![(vec![egui::Event::PointerMoved(at)], 0u8), (vec![button(at, L, true)], 0), (vec![button(at, L, false)], 0)], format!("bar click {f}"))
            } else if device == "mouse" { mouse(&mut rng) } else { keyboard(&mut rng) };
            let stroke = pressed(&frames[0].0);
            for (events, m) in frames { frame(&ctx, &mut app, events, mods(m)); }
            for _ in 0..30 { frame_with(&ctx, &mut app, vec![]); }
            if app.marker_job_running(0) || app.marker_saving(0) {
                for _ in 0..200 { std::thread::sleep(std::time::Duration::from_millis(1)); frame_with(&ctx, &mut app, vec![]); if !app.marker_job_running(0) && !app.marker_saving(0) { break; } }
            }
            app.notice = None;
            bursts.push((from, app.recorded_seq(), device, name, stroke));
        }
        let rows = finish(&mut app, false);
        drop(held);
        let mut gestures = BTreeMap::new();
        let mut requests = BTreeMap::new();
        for row in &rows {
            let seq = row["seq"].as_u64().unwrap();
            let kind = row["kind"].as_str().unwrap();
            let s = &row["source"];
            requests.insert(seq, s);
            let id = row["details"]["gesture"].as_u64().unwrap_or(0);
            if id != 0 && kind.ends_with("_start") {
                assert!(gestures.insert(id, s).is_none());
            }
            let Some((from, to, device, name, stroke)) = bursts.iter().find(|b| seq > b.0 && seq <= b.1) else { continue };
            if matches!(kind, "state" | "notice") { continue; }
            let key = if kind == "path" { format!("path.{}", row["details"]["what"].as_str().unwrap()) }
                else { kind.to_owned() };
            let count = counts.entry(key).or_default();
            let inherited = if let Some(cause) = s["cause"].as_u64() {
                assert!(cause < seq);
                Some(requests[&cause])
            } else if id != 0 && !kind.ends_with("_start") {
                Some(gestures[&id])
            } else { None };
            if (s["actor"] == "unknown" || s["actor"] == "user") && s["by"] == "unknown" && s["shortcut"].is_null() {
                count[1] += 1;
                continue;
            }
            let ok = match inherited {
                Some(start) => ["actor", "by", "via", "shortcut"].iter().all(|&k| start[k] == s[k]),
                None => {
                    let after = |seq: &u64| rows.partition_point(|r| r["seq"].as_u64().unwrap() <= *seq);
                    direct(row, &rows[after(from)..after(to)], device, name, stroke.as_deref())
                }
            };
            if ok { count[0] += 1; } else {
                count[2] += 1;
                println!("WRONG seed={seed} seq={seq} {kind} after {name}, expected {stroke:?} or {inherited:?}, got {s} {}", row["text"]);
            }
        }
    }
    let mut wrong = 0;
    for (kind, [right, unknown, errors]) in counts {
        println!("RANDOM {kind} right={right} unknown={unknown} wrong={errors}");
        wrong += errors;
    }
    println!("RANDOM steps={total} wrong={wrong}");
    assert_eq!(wrong, 0);
}

#[test]
fn random_checker_rejects_each_wrong_source_field() {
    let row = serde_json::json!({"kind":"selection", "source":{
        "actor":"user", "by":"keyboard", "via":"shortcut", "shortcut":"Ctrl+A"
    }});
    let check = |r: &Value| direct(r, &[], "keyboard", "key A", Some("Ctrl+A"));
    assert!(check(&row));
    for (field, wrong) in [("actor", "agent"), ("actor", "program"), ("by", "mouse"), ("shortcut", "A")] {
        let mut changed = row.clone();
        changed["source"][field] = Value::from(wrong);
        assert!(!check(&changed), "{field}");
    }
    let mut missing = row;
    missing["source"]["shortcut"] = Value::Null;
    assert!(!check(&missing));
}

#[test]
fn action_random_short() {
    run(201..=203, 32);
}

#[test]
#[ignore = "20,240 real input bursts"]
fn action_random_long() {
    run(201..=292, 220);
}
