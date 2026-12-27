use super::*;
use egui::Key;
#[test]
fn map_roundtrip() {
    let m = Mapping {
        area: rect(30., 40., 300., 200.),
        view: View {
            scale: 2.,
            centre: [400., 300.],
        },
        size: [900., 600.],
    };
    let [x, y] = m.window(m.screen([490., 330.]));
    assert!((x - 490.).abs() < 0.00001 && (y - 330.).abs() < 0.00001);
}

use crate::model::action_studio::Action;
use egui::{Event, Modifiers, PointerButton};
use Request as R;
struct Test {
    ctx: egui::Context,
    ed: Editor,
    s: Studio,
    t: f64,
    playing: bool,
    size: [usize; 2],
    pointer: Option<Pointer>,
}
fn action(time: f64, who: Who, keys: &str) -> Action {
    Action {
        seq: time.to_bits(),
        start: time,
        who,
        length: 180.,
        keys: keys.into(),
        caption: "Test".into(),
        target: (who == Who::Mouse).then_some([300., 300.]),
    }
}
impl Test {
    fn new() -> Self {
        Self {
            ctx: Default::default(),
            ed: Default::default(),
            s: Studio::new(
                vec![
                    action(1000., Who::Shortcut, "C"),
                    action(2000., Who::Shortcut, "C"),
                    action(3200., Who::Mouse, ""),
                    action(4000., Who::Agent, ""),
                ],
                10000.,
                [1484., 861.],
            ),
            t: 5000.,
            playing: false,
            size: [1440, 900],
            pointer: None,
        }
    }
    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(rect(0., 0., self.size[0] as f32, self.size[1] as f32)),
            events,
            ..Default::default()
        };
        let mut requests = vec![];
        let output = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    requests = self.ed.show(
                        ui,
                        Frame {
                            studio: &self.s,
                            time: self.t,
                            playing: self.playing,
                            picture: None,
                            film: &[],
                            pointer: self.pointer,
                            estimated: true,
                        },
                    );
                });
        });
        for q in requests {
            match q {
                R::Play(b) => self.playing = b,
                R::Seek(t) => self.t = t,
                _ => q.apply(&mut self.s),
            }
        }
        output
    }
    fn find(&mut self, h: Hit) -> Rect {
        self.frame(vec![]);
        self.ed
            .hits
            .iter()
            .find(|v| v.1 == h)
            .unwrap_or_else(|| panic!("missing {h:?}"))
            .0
    }
    fn press(&mut self, p: Pos2, right: bool, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(p),
            Event::PointerButton {
                pos: p,
                button: if right {
                    PointerButton::Secondary
                } else {
                    PointerButton::Primary
                },
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    fn click(&mut self, h: Hit) {
        let p = self.find(h).center();
        self.press(p, false, true);
        self.press(p, false, false);
    }
    fn context(&mut self, item: Item) {
        let p = self.find(Hit::Track(Some(item), false)).center();
        self.press(p, true, true);
        self.press(p, true, false);
    }
    fn drag(&mut self, p: Pos2, to: Pos2) {
        self.press(p, false, true);
        self.frame(vec![Event::PointerMoved(p.lerp(to, 0.5))]);
        self.press(to, false, false);
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
    fn tap(&mut self, key: Key) {
        self.key(key, Modifiers::NONE)
    }
}
fn clip(i: usize) -> Hit {
    Hit::Track(Some(Item::Clip(i)), false)
}
fn zoom(i: usize) -> Hit {
    Hit::Track(Some(Item::Zoom(i)), false)
}
#[test]
fn holding_space_only_toggles_once() {
    let mut a = Test::new();
    for repeat in [false,true,true] {
        a.frame(vec![Event::Key { key:Key::Space, physical_key:None, pressed:true,
            repeat, modifiers:Modifiers::NONE }]);
        assert!(a.playing);
    }
}
#[test]
fn transport_keys_menus_and_history() {
    let mut a = Test::new();
    a.tap(Key::Space);
    assert!(a.playing);
    a.click(Hit::Play);
    assert!(!a.playing);
    a.click(Hit::Step(false));
    assert_eq!(a.t, 4000.);
    a.click(Hit::Step(true));
    assert_eq!(a.t, 10000.);
    a.tap(Key::ArrowLeft);
    a.tap(Key::ArrowLeft);
    assert_eq!(a.t, 3200.);
    a.tap(Key::ArrowRight);
    assert_eq!(a.t, 4000.);
    a.tap(Key::C);
    assert_eq!(a.s.clips().len(), 2);
    a.key(Key::Z, Modifiers::CTRL);
    assert_eq!(a.s.clips().len(), 1);
    a.key(Key::Z, Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(a.s.clips().len(), 2);
    a.key(Key::Z, Modifiers::CTRL);
    a.key(Key::Y, Modifiers::CTRL);
    assert_eq!(a.s.clips().len(), 2);
    a.tap(Key::Z);
    assert_eq!(a.s.zooms().len(), 2);
    a.tap(Key::Delete);
    assert_eq!(a.s.zooms().len(), 1);
    a.click(Hit::Open(Menu::Add));
    a.tap(Key::Z);
    assert_eq!(a.s.zooms().len(), 1);
    a.click(Hit::Add);
    assert_eq!(a.s.zooms().len(), 2);
    a.tap(Key::Backspace);
    a.click(Hit::Watch);
    assert!(a.ed.watch);
    a.tap(Key::Escape);
    assert!(!a.ed.watch);
    a.click(Hit::Split);
    a.tap(Key::Escape);
    assert!(!a.ed.split);
    for i in 0..4 {
        a.click(Hit::Open(Menu::View));
        a.click(Hit::Row(i));
        assert!(a.ed.hidden[i]);
    }
    a.click(Hit::Run(R::Clean));
    assert_eq!(a.s.pause_count, 0);
}
#[test]
fn cuts_pins_speed_trim_and_scrub() {
    let mut a = Test::new();
    a.click(Hit::Split);
    a.click(clip(0));
    assert_eq!(a.s.clips().len(), 2);
    a.click(Hit::Run(R::Pin(1)));
    assert_eq!(a.s.clips().len(), 1);
    a.context(Item::Clip(0));
    a.click(Hit::Run(R::Cut(5000.)));
    assert_eq!(a.s.clips().len(), 2);
    for v in [0.5, 1., 1.5, 2., 3., 4., 8., 16., 1.] {
        a.context(Item::Clip(0));
        a.click(Hit::Run(R::Speed(0, v)));
        assert_eq!(a.s.clips()[0].speed, v);
    }
    let r = a.find(clip(0));
    a.drag(r.left_center() + vec2(2., 0.), r.center());
    assert!(a.s.clips()[0].start > 2000.);
    a.click(Hit::Run(R::Pin(0)));
    assert_eq!(a.s.clips()[0].start, 0.);
    a.drag(r.right_center() - vec2(2., 0.), r.center());
    assert!(a.s.clips()[0].end < 3000.);
    a.click(Hit::Run(R::Pin(1)));
    assert_eq!(a.s.clips()[0].end, 5000.);
    a.context(Item::Clip(1));
    a.click(Hit::Delete);
    assert_eq!(a.s.output_len(), 5000.);
    a.click(Hit::Run(R::Pin(1)));
    assert_eq!(a.s.output_len(), 10000.);
    let area = a.ed.track.unwrap();
    a.drag(
        area.left_top() + vec2(5., 8.),
        area.center_top() + vec2(0., 8.),
    );
    assert!((a.t - 5000.).abs() < 1.);
    a.click(Hit::Slide(Handle::Scale));
    assert!(a.ed.scale > 3.);
    let bar = a.find(Hit::Slide(Handle::Scroll));
    a.drag(bar.center(), bar.left_center());
    assert_eq!(a.ed.scroll, 0.);
}
#[test]
fn shortcut_cursor_and_panel() {
    let mut a = Test::new();
    a.click(Hit::Slide(Handle::Size));
    assert_eq!(a.s.cursor.size, 35.);
    for effect in [Effect::None, Effect::Filled, Effect::Ring] {
        a.click(Hit::Run(R::Cursor(Cursor {
            effect,
            ..a.s.cursor
        })));
        assert_eq!(a.s.cursor.effect, effect);
    }
    a.click(Hit::Run(R::Cursor(Cursor {
        show: false,
        ..a.s.cursor
    })));
    a.click(Hit::Run(R::Cursor(Cursor {
        idle: true,
        ..a.s.cursor
    })));
    a.click(Hit::Reset);
    assert_eq!(a.s.cursor, Cursor::default());
    a.click(Hit::Track(Some(Item::Action(0)), false));
    assert_eq!(a.ed.tab, 2);
    assert_eq!(a.t, 1250.);
    a.context(Item::Action(0));
    a.click(Hit::Run(R::Hide(0, false, true)));
    assert!(a.s.hidden(0) && !a.s.hidden(1));
    a.context(Item::Action(1));
    a.click(Hit::Run(R::Hide(1, true, true)));
    assert!(a.s.hidden(1));
    a.click(Hit::Run(R::Hide(0, true, false)));
    assert!(!a.s.hidden(0) && !a.s.hidden(1));
    a.click(Hit::Run(R::Visibility(true, false, true)));
    assert!(a.s.caption_at(1200.).is_none());
    a.click(Hit::Run(R::Visibility(false, false, true)));
    a.click(Hit::Run(R::Visibility(false, false, false)));
    a.click(Hit::Slide(Handle::Label));
    assert_eq!(a.s.label_size, 26.);
    a.key(Key::Z, Modifiers::CTRL);
    assert_eq!(a.s.visibility(), (false, false));
    assert!(a.s.hidden(0));
    a.click(Hit::Reset);
    assert!(a.s.singles);
    assert_eq!(a.s.label_size, 22.);
    a.click(Hit::Tab(0));
    a.click(Hit::Tab(2));
}
#[test]
fn zoom_both_handles_pad_and_scroll() {
    let mut a = Test::new();
    a.click(Hit::Tab(1));
    a.click(Hit::Run(R::Zoom(false, Motion::Focused, 2.)));
    a.click(Hit::Run(R::Zoom(false, Motion::Smooth, 2.)));
    a.click(Hit::Slide(Handle::Level(None)));
    a.click(Hit::Reset);
    assert_eq!(a.s.zoom_settings(), (true, Motion::Focused, 2.));
    let b = a.find(zoom(0));
    a.drag(b.center(), b.center() + vec2(100., 0.));
    assert!(a.s.zooms()[0].start > 3000.);
    a.key(Key::Z, Modifiers::CTRL);
    assert_eq!(a.s.zooms()[0].start, 2550.);
    a.drag(
        b.left_center() + vec2(2., 0.),
        b.left_center() + vec2(45., 0.),
    );
    a.drag(
        b.right_center() - vec2(2., 0.),
        b.right_center() - vec2(45., 0.),
    );
    assert!(a.s.zooms()[0].end < 4600.);
    a.click(Hit::Run(R::Aim(0, Some([742., 430.5]))));
    a.click(Hit::Slide(Handle::Level(Some(0))));
    let pad = a.find(Hit::Slide(Handle::Pad(0)));
    a.drag(pad.center(), pad.left_center() + vec2(10., 0.));
    assert!(a.s.zooms()[0].aim.unwrap()[0] < 100.);
    a.click(Hit::Run(R::Aim(0, None)));
    a.click(Hit::Run(R::Disable(0, true)));
    assert_eq!(a.s.zoom_at(3500.).scale, 1.);
    a.context(Item::Zoom(0));
    a.click(Hit::Run(R::Disable(0, false)));
    a.context(Item::Zoom(0));
    a.click(Hit::Delete);
    assert!(a.s.zooms().is_empty());
    a.click(Hit::Track(None, true));
    assert_eq!(a.s.zooms().len(), 1);
    a.size = [900, 600];
    let bar = a.find(Hit::Slide(Handle::Panel));
    a.drag(bar.center(), bar.center_bottom());
    a.click(Hit::Delete);
    assert!(a.s.zooms().is_empty());
}

#[test]
#[ignore = "Run with viewer_run --kind speed"]
fn interactive_benchmark() {
    let mut a = Test::new();
    a.s = Studio::new(
        (0..10000)
            .map(|i| {
                action(
                    i as f64 * 10.,
                    if i % 500 == 200 {
                        Who::Mouse
                    } else {
                        Who::Shortcut
                    },
                    "C",
                )
            })
            .collect(),
        100000.,
        [1484., 861.],
    );
    a.ed.scale = 6.;
    a.s.cut(12000.);
    let mut timings = vec![];
    for (name, h) in [
        ("clip", clip(0)),
        ("zoom", zoom(0)),
        ("playhead", Hit::Track(None, false)),
    ] {
        let r = a.find(h);
        let p = if name == "playhead" {
            r.left_top() + vec2(30., 5.)
        } else {
            r.right_center() - vec2(0.1, 0.)
        };
        a.press(p, false, true);
        let mut ms = vec![];
        for i in 0..100 {
            let t = std::time::Instant::now();
            let frame = a.frame(vec![Event::PointerMoved(
                p + vec2(-4. - (i % 20) as f32, 0.),
            )]);
            std::hint::black_box(a.ctx.tessellate(frame.shapes, frame.pixels_per_point));
            ms.push(t.elapsed().as_secs_f64() * 1000.);
        }
        match name {
            "clip" => assert!(a.s.clips()[0].end < 12000.),
            "zoom" => assert!(a.s.zooms()[0].end < 3500.),
            _ => assert!(a.t < 5000.),
        }
        a.press(p, false, false);
        ms.sort_by(f64::total_cmp);
        eprintln!(
            "{name} median {:.3} p95 {:.3} max {:.3} ms",
            ms[50], ms[95], ms[99]
        );
        timings.push(ms[95]);
    }
    assert!(timings.iter().all(|&ms| ms <= 16.));
}
#[test]
#[ignore = "Needs d1,d2,d4,d5 PNG fixtures in checks/ and REPLAY_OUT"]
fn comparison() {
    use crate::pictures::{pixels::rgba_bytes, shot::save_png, soft_render};
    use egui::ColorImage;
    let out = std::path::PathBuf::from(std::env::var_os("REPLAY_OUT").unwrap());
    let reference = |n| {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../checks/d{n}.png"));
        let mut reader =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
                .read_info()
                .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        ColorImage::from_rgb([info.width as usize, info.height as usize], &data)
    };
    let mut sheet = ColorImage::new([2880, 3600], Color::BLACK);
    let copy = |to: &mut ColorImage, from: &ColorImage, x: usize, y: usize| {
        for j in 0..from.height() {
            let start = (y + j) * to.width() + x;
            to.pixels[start..start + from.width()]
                .copy_from_slice(&from.pixels[j * from.width()..(j + 1) * from.width()]);
        }
    };
    let base = reference(2).region(&rect(168., 65., 814., 472.), Some(1.));
    for (row, n) in [1, 2, 4, 5, 0].into_iter().enumerate() {
        let mut a = Test::new();
        let mut list = vec![];
        let mut push = |t: f64, d: f64, who: Who, k: &str, caption: &str, target: Option<Point>| {
            let mut v = action(t, who, k);
            v.length = d;
            v.caption = caption.into();
            v.target = target;
            list.push(v);
        };
        let source = reference(if n == 0 { 4 } else { n });
        let mut image = base.clone();
        if n == 1 {
            for (t, d, text) in [
                (1196., 784., "Turned the view"),
                (2263., 1000., "Zoomed in"),
                (3532., 180., "Picked LASI, LWRA, LWRB"),
                (4314., 180., "Cleared the selection"),
                (4680., 200., "Moved the view"),
                (5096., 334., "Turned the view"),
                (5747., 317., "Moved the view"),
                (6987., 180., "Picked LASI, LFIN, LWRA, LWRB"),
                (7553., 180., "Cleared the selection"),
            ] {
                push(
                    t,
                    d,
                    Who::Mouse,
                    "",
                    text,
                    text.starts_with("Picked").then_some([742., 430.5]),
                );
            }
            a.s = Studio::new(list, 11652., [1484., 861.]);
            a.t = 3560.;
            image = ColorImage::new([1744, 1012], PAN);
            copy(
                &mut image,
                &source.region(&rect(139., 65., 872., 506.), Some(1.)),
                436,
                253,
            );
        } else {
            for (t, k, text) in [
                (1200., "Space", "Play"),
                (4200., "Space", "Pause"),
                (6200., "C", "Fill the gap"),
                (7100., "Ctrl+Z", "Undo"),
            ] {
                push(t, 220., Who::Shortcut, k, text, None);
            }
            push(
                5300.,
                180.,
                Who::Mouse,
                "",
                "Picked RKNE",
                Some([724., 462.]),
            );
            push(8300., 900., Who::Mouse, "", "Turned the view", None);
            push(11500., 260., Who::Agent, "", "Selected LTOE", None);
            for (t, text, x, y) in [
                (10200., "Play button", 401., 798.),
                (13000., "Pause button", 401., 798.),
                (17600., "Fill Selected", 1402., 116.),
            ] {
                push(t, 220., Who::Mouse, "", text, Some([x, y]));
            }
            a.s = Studio::with_playback(
                list,
                19000.,
                [1484., 861.],
                vec![(1200., 4200.), (10200., 13000.)],
            );
            a.t = 6500.;
            if n == 2 {
                a.t = 7300.;
                a.ed.tab = 2;
            } else if n == 5 {
                a.ed.watch = true;
            } else {
                a.s.cut(5000.);
                a.s.trim(1, 6500., 19000.);
                a.s.set_speed(0, 2.);
                a.s.clean_up();
                assert_eq!(a.s.output_len(), 12567.5);
                assert_eq!(a.s.output_at(6500.), 2500.);
                a.s.aim(0, Some([742., 430.5]));
                a.ed.tab = 1;
                a.ed.selected = Some(Item::Zoom(0));
            }
        }
        if n == 0 {
            a.size = [900, 600];
        }
        crate::ui::theme::install_fonts(&a.ctx);
        let tex = a.ctx.load_texture("window", image, Default::default());
        let thumb = a.ctx.load_texture("film", base.clone(), Default::default());
        let [w, h] = a.size;
        let raw = egui::RawInput {
            screen_rect: Some(rect(0., 0., w as f32, h as f32)),
            ..Default::default()
        };
        let output = a.ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    a.ed.show(
                        ui,
                        Frame {
                            studio: &a.s,
                            time: a.t,
                            playing: false,
                            picture: Some(Picture {
                                pad: None,
                                id: tex.id(),
                                size: a.s.size(),
                            }),
                            film: &[thumb.id(); FILM],
                            // The reference window already contains its cursor.
                            pointer: None,
                            estimated: n == 1,
                        },
                    );
                });
        });
        let mut textures = soft_render::Textures::default();
        textures.set(&output.textures_delta);
        let prims = a.ctx.tessellate(output.shapes, 1.);
        let frame = soft_render::paint(&prims, &textures, [w, h], 1., Color::BLACK);
        if n == 0 {
            save_png(&out.join("small_window.png"), w, h, &rgba_bytes(&frame)).unwrap();
        } else {
            copy(&mut sheet, &source, 0, 900 * row);
            copy(&mut sheet, &frame, 1440, 900 * row);
        }
    }
    save_png(
        &out.join("side_by_side.png"),
        2880,
        3600,
        &rgba_bytes(&sheet),
    )
    .unwrap();
}

#[test]
fn focused_text_and_open_menu_take_keys() {
    let mut a = Test::new();
    a.frame(vec![]);
    let id = egui::Id::new("external text");
    a.ctx.memory_mut(|m| m.request_focus(id));
    a.frame(vec![Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(a.s.clips().len(), 1);
    a.ctx.memory_mut(|m| m.surrender_focus(id));
    a.click(Hit::Open(Menu::View));
    a.tap(Key::Space);
    assert!(!a.playing);
    a.tap(Key::Escape);
    assert!(a.ed.menu.is_none());
    a.click(Hit::Watch);
    a.click(Hit::Watch);
    assert!(!a.ed.watch);
    let p =
        a.ed.hits
            .iter()
            .rev()
            .find(|v| v.1 == Hit::Play)
            .unwrap()
            .0
            .center();
    a.press(p, false, true);
    a.press(p, false, false);
    assert!(a.playing);
}
#[test]
fn small_window_wheel_reaches_last_shortcut() {
    let mut a = Test::new();
    a.size = [900, 600];
    a.s = Studio::new(
        (0..40)
            .map(|i| action(i as f64 * 100., Who::Shortcut, &i.to_string()))
            .collect(),
        6000.,
        [900., 600.],
    );
    a.click(Hit::Tab(2));
    let m = a.ed.panel_area.unwrap().center();
    a.frame(vec![
        Event::PointerMoved(m),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -2000.),
            modifiers: Modifiers::NONE,
        },
    ]);
    a.click(Hit::Run(R::Hide(39, true, true)));
    assert!(a.s.hidden(39));
}

#[test]
fn pointer_idle_press_and_click_effects() {
    let mut a = Test::new();
    let ptr = Pointer {
        at: [620., 470.],
        shape: egui::CursorIcon::Default,
        pressed: false,
        idle_ms: 1200.,
        click: None,
    };
    a.pointer = Some(ptr);
    a.frame(vec![]);
    let normal = a.frame(vec![]).shapes.len();
    a.click(Hit::Run(R::Cursor(Cursor {
        idle: true,
        ..a.s.cursor
    })));
    assert!(a.frame(vec![]).shapes.len() < normal);
    a.pointer = Some(Pointer {
        pressed: true,
        click: Some((ptr.at, 80.)),
        ..ptr
    });
    assert!(a.frame(vec![]).shapes.len() > normal);
    a.click(Hit::Run(R::Cursor(Cursor {
        effect: Effect::Filled,
        ..a.s.cursor
    })));
    for shape in [
        egui::CursorIcon::Text,
        egui::CursorIcon::Move,
        egui::CursorIcon::ResizeHorizontal,
        egui::CursorIcon::PointingHand,
    ] {
        a.pointer.as_mut().unwrap().shape = shape;
        let output = a.frame(vec![]);
        assert!(!a.ctx.tessellate(output.shapes, 1.).is_empty());
    }
}
#[test]
fn clip_delete_restore_and_selected_zoom_reset() {
    let mut a = Test::new();
    a.tap(Key::C);
    a.click(clip(0));
    a.tap(Key::Delete);
    assert_eq!(a.s.output_len(), 5000.);
    a.click(Hit::Run(R::Pin(0)));
    assert_eq!(a.s.output_len(), 10000.);
    a.click(zoom(0));
    a.click(Hit::Run(R::Aim(0, Some([742., 430.5]))));
    a.click(Hit::Slide(Handle::Level(Some(0))));
    a.click(Hit::Reset);
    assert!(a.s.zooms()[0].aim.is_none() && a.s.zooms()[0].level.is_none());
    a.key(Key::Z, Modifiers::CTRL);
    assert!(a.s.zooms()[0].aim.is_some() && a.s.zooms()[0].level.is_some());
}

#[test]
fn rs1_narrow_window_with_zoomed_timeline() {
    let mut a = Test::new();
    a.ed.scale = 3.;
    for w in [900, 300, 150, 140, 120, 60, 10, 1, 0] {
        for h in [900, 300, 60, 1, 0] {
            for watch in [true, false] {
                a.size = [w, h];
                a.ed.watch = watch;
                a.ed.scale = 3.;
                println!("RS window {w} x {h}, watch {watch}");
                a.frame(vec![]);
                a.press(pos2(w as f32 / 2., h as f32 / 2.), false, true);
                a.press(pos2(w as f32 / 2., h as f32 / 2.), false, false);
            }
        }
    }
}
