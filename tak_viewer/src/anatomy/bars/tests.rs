use super::*;

#[test]
fn v1_zoom_to_upper_body() {
    let draft: Draft = serde_json::from_str(include_str!("draft.json")).unwrap();
    let track = track(0, draft.fps, (0..451).map(|i| Some(walker(i))));
    let case = &draft.cases[0];
    let (mut view, rect) = camera(case);
    view.center.y += rect.height();
    let support = track.support(case.index).unwrap();
    let bars = places(&support, &view, case.metre, rect, &LARGE);
    let coords: Vec<_> = bars.into_iter().flatten().map(|p| (p.joint, p.at)).collect();
    println!("viewport {rect:?}, joint to bar {coords:?}");
    assert!(coords.iter().all(|(j,b)| rect.contains(*j) || !rect.contains(*b)));
}

/// Reference camera, joint, bar and fill of every gauge.
#[derive(serde::Deserialize)]
struct Draft { fps: f64, cases: Vec<Case>, #[serde(default)] edge: Vec<Case>, #[serde(default)] points: Vec<[Option<[f32; 3]>; 9]> }
#[derive(serde::Deserialize)]
struct Case {
    index: i64, width: f32, height: f32, large: bool, fov: f32, metre: f32,
    eye: [f32; 3], right: [f32; 3], up: [f32; 3], back: [f32; 3], bars: [Option<Bar>; 6],
}
#[derive(serde::Deserialize)]
struct Bar { line: [f32; 4], at: [f32; 2], dash: String, fill: [f32; 2], none: bool, word: String, speed: Option<f32> }

fn track(first: i64, rate: f64, bodies: impl Iterator<Item = Option<Body>>) -> Track {
    let slots = bodies.map(|b| b.map_or_else(OnceLock::new, OnceLock::from)).collect();
    Track::with(State::Ready(Some(Arc::new(Points { first, rate, rest: [(0, MISSING); 9], slots }))))
}

fn camera(case: &Case) -> (View, Rect) {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(case.width, case.height));
    let [eye, right, up, back] = [case.eye, case.right, case.up, case.back].map(Vec3::from_arr);
    (View { eye, forward: back * -1., right, up, center: rect.center(), ortho_distance: None,
        focal_px: case.height / 2. / (case.fov.to_radians() / 2.).tan() }, rect)
}

/// Largest distance in points between the draft and here: joint, line end, bar, white part.
fn compare(draft: &Draft, track: &Track, own_scale: bool) -> [f32; 4] {
    let mut worst = [0_f32; 4];
    for case in &draft.cases {
        let (view, rect) = camera(case);
        let support = track.support(case.index).unwrap();
        let size = if case.large { &LARGE } else { &SMALL };
        let metre = if own_scale { scale(&view, &support) } else { case.metre };
        for (i, (bar, place)) in case.bars.iter().zip(places(&support, &view, metre, rect, size)).enumerate() {
            // The draft keeps the bar of a joint outside the picture. The others stand where it has them.
            let seen = bar.as_ref().is_some_and(|bar| rect.contains(pos2(bar.line[0], bar.line[1])));
            assert_eq!(seen, place.is_some(), "frame {} gauge {i}", case.index);
            let (Some(bar), Some(place)) = (bar, place) else { continue };
            let [x, y, ex, ey] = bar.line;
            let middle = pos2(bar.at[0], bar.at[1]) + vec2(size.long, size.thick) / 2.;
            let speed = bar.speed.unwrap_or(f32::NAN);
            assert_eq!(bar.none, speed.is_nan());
            if bar.none { assert!(word(i, speed, size, 800.).is_empty()); }
            let mut off = [place.joint.distance(pos2(x, y)), place.end.distance(pos2(ex, ey)), place.at.distance(middle), 0.];
            if speed.is_finite() {
                let (start, long) = filled(place.side, speed, size, 800.);
                off[3] = (start - bar.fill[0]).abs().max((long - bar.fill[1]).abs());
                let number = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '+').find(|t| !t.is_empty()).map(str::to_owned);
                assert_eq!(number(&word(i, speed, size, 800.)), number(&bar.word));
            }
            for (w, o) in worst.iter_mut().zip(off) { *w = w.max(o); }
            let gap = bar.dash.split(' ').nth(1).map_or(0., |gap| gap.parse().unwrap());
            assert!((3.5 * place.hidden - gap).abs() < 0.01, "dashes {gap} {}", place.hidden);
        }
    }
    worst
}

/// A made-up person who walks a curve, turns round and lifts the left leg at 2.2 s.
fn walker(i: usize) -> Body {
    let t = i as f64 / 100.;
    let (az, ax) = (1.1 * (0.9 * t).sin()).sin_cos();
    let az = -az;
    let (x, z, bob) = (0.9 * t, 0.3 * (1.3 * t).sin(), 0.02 * (11. * t).sin());
    let mut body = [[x, 0.95 + bob, z]; 9];
    for (k, side) in [(1, 1.), (5, -1.)] {
        let phase = if k == 1 { 0. } else { std::f64::consts::PI };
        let lift = if k == 1 { 1.3 * (-((t - 2.2) / 0.25).powi(2)).exp() } else { 0. };
        let swing = 0.45 * (5.5 * t + phase).sin() + lift;
        let shin = swing - (0.5 + 0.45 * (5.5 * t + phase + 1.2).sin());
        body[k] = [x + side * 0.09 * ax, 0.92 + bob, z + side * 0.09 * az];
        for (j, (angle, long)) in [(swing, 0.42), (shin, 0.41), (shin + 1.4, 0.2)].into_iter().enumerate() {
            let [px, py, pz] = body[k + j];
            body[k + j + 1] = [px - az * angle.sin() * long, py - angle.cos() * long, pz + ax * angle.sin() * long];
        }
    }
    body.map(|p| Vec3::from_arr(p.map(|v| v as f32)))
}

#[test]
fn bars_match_reference_positions_for_synthetic_walk() {
    let mut draft: Draft = serde_json::from_str(include_str!("draft.json")).unwrap();
    let track = track(0, draft.fps, (0..451).map(|i| Some(walker(i))));
    let own = compare(&draft, &track, true);
    assert!(own.iter().all(|&d| d < 1.), "scale at the body: {own:?}");
    // Also with parts of the legs below, above and beside the picture.
    let edge = std::mem::take(&mut draft.edge);
    draft.cases.extend(edge);
    let worst = compare(&draft, &track, false);
    // The draft writes places to 0.1 and lengths to 0.01.
    assert!(worst[..3].iter().all(|&d| d < 0.15) && worst[3] < 0.05, "{worst:?}");
}

#[test]
fn poses_still_missing_move_the_bars_by_a_hair() {
    let draft: Draft = serde_json::from_str(include_str!("draft.json")).unwrap();
    let exact = track(0, 100., (0..451).map(|i| Some(walker(i))));
    for case in &draft.cases {
        let (view, rect) = camera(case);
        let off = |has: &dyn Fn(i64) -> bool| {
            let sparse = track(0, 100., (0..451).map(|i| (has(i as i64) || i as i64 == case.index).then(|| walker(i))));
            let [a, b] = [&exact, &sparse].map(|t| places(&t.support(case.index).unwrap(), &view, case.metre, rect, &LARGE));
            a.into_iter().zip(b).map(|(a, b)| a.unwrap().at.distance(b.unwrap().at)).fold(0., f32::max)
        };
        // One pose each 0.1 s right after a jump, then also the six moments made first.
        let rough = off(&|i| i % 10 == 0);
        let near = off(&|i| i % 10 == 0 || [7, 14, 22].contains(&i.abs_diff(case.index)));
        assert!(rough < 12. && near < 1., "frame {}: {rough} {near}", case.index);
    }
}

#[test]
fn missing_poses_are_asked_for_nearest_first() {
    let bars = track(1000, 100., (0..500).map(|i| (i == 200).then(|| walker(i))));
    let free = |_| false;
    assert_eq!(bars.next(true, free), None, "nothing is asked for before the bars are on screen");
    assert!(!bars.settled(1200));
    // First the moments that carry the place, only then every frame of the second around it.
    let mut first = Vec::new();
    while let Some(i) = bars.next(false, |i| first.contains(&i)) { first.push(i); }
    assert_eq!(first, [1178, 1186, 1193, 1207, 1214, 1222]);
    assert_eq!(bars.next(true, free), Some(1199));
    assert_eq!(bars.next(true, |i| i == 1199), Some(1201));
    // A file waits for all of them at once.
    assert!(!bars.ready_for_file(1200));
    let mut made = 0;
    while let Some(i) = bars.next(false, free) {
        assert!((1103..=1297).contains(&i));
        bars.points().unwrap().slots[(i - 1000) as usize].set(walker(made)).unwrap();
        made += 1;
    }
    assert_eq!(made, 194);
    assert!(bars.ready_for_file(1200) && bars.settled(1200));
    assert_eq!(bars.next(true, free), None);
    // At the ends of the take there is nothing more to wait for.
    assert!(!bars.settled(1000) && bars.next(true, free) == Some(1000));
    assert!(Track::default().ready_for_file(5) && Track::default().support(5).is_none());
}

#[test]
fn a_missing_leg_leaves_only_its_bars_out() {
    let (view, rect) = camera(&serde_json::from_str::<Draft>(include_str!("draft.json")).unwrap().cases[0]);
    let gone = track(0, 100., (0..300).map(|i| { let mut b = walker(i); b[8] = MISSING; Some(b) }));
    let support = gone.support(150).unwrap();
    let bars = places(&support, &view, scale(&view, &support), rect, &LARGE);
    assert!(bars[..3].iter().all(Option::is_some) && bars[3..].iter().all(Option::is_none));
    assert!(gone.support(-1).is_none() && gone.support(300).is_none());
}

/// Every bar of a camera that moves in small steps, as seen: opacity and middle.
fn sweep(draft: &Draft, track: &Track, steps: i32, mut check: impl FnMut(&str, i32, Rect, &[Option<Place>; 6], &[Option<Place>; 6])) {
    for case in &draft.cases {
        let support = track.support(case.index).unwrap();
        let (start, rect) = camera(case);
        let size = if case.large { &LARGE } else { &SMALL };
        for way in ["down", "up", "left", "right", "zoom", "near", "turn", "turn near"] {
            for step in 0..steps {
                let mut view = start;
                let t = step as f32 / steps as f32;
                match way {
                    "down" => view.center.y += rect.height() * t,
                    "up" => view.center.y -= rect.height() * t,
                    "left" => view.center.x -= rect.width() * t,
                    "right" => view.center.x += rect.width() * t,
                    "zoom" => view.focal_px *= 1. + 5. * t,
                    "near" => view.eye = start.eye + (support.middle - start.eye) * (0.9 * t),
                    _ => {
                        if way == "turn" { view.focal_px *= 2.5; }
                        let (sin, cos) = (t * std::f32::consts::TAU).sin_cos();
                        let turn = |v: Vec3| v3(cos * v.x + sin * v.z, v.y, cos * v.z - sin * v.x);
                        let body = support.middle;
                        let far = (start.eye - body) * if way == "turn" { 1. } else { 0.6 / (start.eye - body).length() };
                        view.eye = body + turn(far);
                        (view.right, view.up, view.forward) = (turn(start.right), turn(start.up), turn(start.forward));
                    }
                }
                let wide = rect.expand(1e5);
                let [seen, free] = [rect, wide].map(|rect| places(&support, &view, case.metre, rect, size));
                check(&format!("{way} from frame {}", case.index), step, rect, &seen, &free);
            }
        }
    }
}

#[test]
fn a_joint_outside_the_picture_has_no_bar_and_the_others_keep_their_places() {
    let draft: Draft = serde_json::from_str(include_str!("draft.json")).unwrap();
    let track = track(0, draft.fps, (0..451).map(|i| Some(walker(i))));
    let (mut gone, mut kept) = (0, 0);
    sweep(&draft, &track, 200, |what, step, rect, seen, free| for i in 0..6 {
        // The joint can also lie behind the camera.
        let Some(free) = free[i].filter(|free| rect.contains(free.joint)) else {
            assert!(seen[i].is_none(), "{what} {step}: gauge {i} without its joint");
            gone += 1;
            continue;
        };
        if !rect.shrink(1.).contains(free.joint) { continue; }
        let seen = seen[i].unwrap_or_else(|| panic!("{what} {step}: gauge {i} is missing"));
        // Far from the edges nothing holds a bar back, whatever has left the picture.
        if rect.shrink2(vec2(70., 160.)).contains(free.at) {
            kept += 1;
            assert!(seen.at.distance(free.at) < 0.01, "{what} {step}: gauge {i} moved");
        }
    });
    assert!(gone > 1000 && kept > 1000, "{gone} {kept}");
}

#[test]
fn bars_neither_jump_nor_blink_at_the_edge() {
    let draft: Draft = serde_json::from_str(include_str!("draft.json")).unwrap();
    let track = track(0, draft.fps, (0..451).map(|i| Some(walker(i))));
    // Steps ten times as fine must be about ten times as small. A blink or a jump would stay.
    let worst = [400, 4000].map(|steps| {
        let mut worst = [0_f32; 2];
        let mut last: ([Option<Place>; 6], String) = Default::default();
        sweep(&draft, &track, steps, |what, _, _, seen, _| {
            if last.1 == what {
                for (a, b) in last.0.iter().zip(seen) {
                    let shown = [a, b].map(|p| p.map_or(0., |p| p.shown));
                    worst[0] = worst[0].max((shown[0] - shown[1]).abs());
                    if let (Some(a), Some(b)) = (a, b) { worst[1] = worst[1].max(a.at.distance(b.at)); }
                }
            }
            last = (*seen, what.to_owned());
        });
        worst
    });
    println!("largest change of opacity and place per step: {worst:?}");
    assert!(worst[1][0] < 0.15 * worst[0][0].max(0.1) && worst[1][1] < 0.15 * worst[0][1], "{worst:?}");
}

#[test]
fn nothing_is_kept_or_made_before_the_bars_are_on_and_after() {
    let model = Model::bundled().unwrap();
    let pose = Pose::rest(&model);
    let bars = Track::off();
    let make = |has: &dyn Fn(i64) -> bool| bars.make(&model, 1000, 500, 100., |i| has(i).then_some(&pose));
    let made = |i: i64| bars.points().is_some_and(|points| points.slots[(i - 1000) as usize].get().is_some());
    bars.put(1200, &pose);
    assert!(!make(&|_| true) && bars.points().is_none() && bars.next(true, |_| false).is_none(), "off");
    // On during playback: the poses that are there already are enough.
    assert!(!bars.settled(1200) && bars.support(1200).is_none());
    let asked = std::cell::RefCell::new(Vec::new());
    assert!(make(&|i| { asked.borrow_mut().push(i); i != 1201 && i != 1400 }));
    assert_eq!(asked.borrow()[..5], [1200, 1199, 1201, 1198, 1202], "those around the picture first");
    assert!(made(1200) && made(1000) && made(1499) && !made(1201) && !made(1400));
    assert!(!make(&|_| true), "only once");
    assert!(!bars.settled(1200) && bars.next(true, |_| false) == Some(1201));
    bars.put(1201, &pose);
    assert!(bars.settled(1200) && bars.support(1200).unwrap().here[1].is_finite());
    bars.release();
    bars.put(1300, &pose);
    assert!(bars.points().is_none() && bars.next(true, |_| false).is_none() && !make(&|_| true), "off again");
    // Off while a thread makes them: the finished points are thrown away.
    assert!(!bars.ready_for_file(1200));
    assert!(make(&|_| { bars.release(); true }) && bars.points().is_none());
}

#[test]
fn texts_say_the_joint_and_a_round_speed() {
    let large = |i, v| word(i, v, &LARGE, 800.);
    assert_eq!(large(3, 31.), "R Hip 30°/s");
    assert_eq!(large(1, 694.9), "L Knee 690°/s");
    assert_eq!(large(5, 0.), "R Ankle 0°/s");
    assert_eq!(large(2, 812.), "L Ankle +810°/s");
    assert_eq!(large(0, f32::NAN), "", "a missing speed is not zero");
    assert_eq!(large(6, 0.), "Trunk 0°/s");
    assert_eq!(large(7, 811.), "Neck +810°/s");
    assert_eq!(word(6, 800., &SMALL, 800.), "");
    assert_eq!(word(7, 811., &SMALL, 800.), "+810°/s");
    assert_eq!(filled(1., 800., &LARGE, 800.), (0., LARGE.long));
    assert_eq!(filled(-1., 900., &SMALL, 800.), (0., SMALL.long));
    assert_eq!([31., 812., f32::NAN].map(|v| word(3, v, &SMALL, 800.)), ["", "+810°/s", ""]);
    let size = |x, y| Size::of(Rect::from_min_size(pos2(9., 9.), vec2(x, y))).named;
    assert!(size(906., 799.) && size(1300., 500.));
    assert!(!size(453., 799.) && !size(610., 420.));
}

#[test]
fn scale_changes_fill_and_overflow_but_keeps_the_speed() {
    for full in [100., 200., 400., 800., 1600.] {
        for size in [&LARGE, &SMALL] {
            let half = size.long * 0.5;
            assert_eq!(filled(-1., full * 0.5, size, full), (half, half));
            assert_eq!(filled(1., full * 0.5, size, full), (0., half));
            assert_eq!(filled(-1., full + 1., size, full), (0., size.long));
            assert_eq!(word(7, full + 1., size, full), format!("{}+{full}°/s", if size.named { "Neck " } else { "" }));
            assert!(!word(7, full, size, full).contains('+'));
        }
        assert_eq!(word(1, 181.1, &LARGE, full), if full < 181.1 { "L Knee +180°/s" } else { "L Knee 180°/s" });
    }
}

#[test]
fn neck_and_trunk_keep_their_column_clear_of_hips_and_markers() {
    for (size, width, height) in [(&LARGE, 900., 680.), (&SMALL, 360., 320.)] {
        let rect = Rect::from_min_size(pos2(40., 24.), vec2(width, height));
        let c = rect.center();
        let joints = [Some(c), Some(c - vec2(5., size.apart))];
        let nominal = upper(joints, &[None; 6], rect, 200., size, std::iter::empty(), None);
        let hip = nominal[0].unwrap();
        let mut legs = [None; 6];
        legs[3] = Some(hip);
        let marker = hip.end + vec2(8., -size.apart);
        let pair = upper(joints, &legs, rect, 200., size, [(marker, 5.)].into_iter(), None);
        let [trunk, neck] = pair.map(Option::unwrap);
        assert_eq!(trunk.at.x, neck.at.x);
        assert!(trunk.at.y <= hip.at.y - size.apart && neck.at.y <= trunk.at.y - size.apart);
        assert!(trunk.end.x > marker.x + 5.);
        // Another pane has only room to the left. Once chosen, keep that side
        // through a turn and a zoom, even with room on the right again.
        let right = [Some(pos2(rect.right() - 5., c.y)), None];
        let single = upper(right, &legs, rect, 200., size, std::iter::empty(), None);
        assert!(single[1].is_none());
        let side = single[0].unwrap().side;
        assert_eq!(side, -1.);
        for i in 0..100 {
            let angle = 2. * PI * i as f32 / 100.;
            let rotated = joints.map(|p| p.map(|p| p + vec2(angle.sin() * 20., 0.)));
            let pair = upper(rotated, &legs, rect, 200. + i as f32, size, std::iter::empty(), Some(side));
            assert!(pair.into_iter().all(|p| p.unwrap().side == side));
        }
    }
}

#[test]
fn clearing_one_marker_can_meet_a_second_marker_and_a_leg() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1100., 620.));
    let joints = [Some(pos2(230., 280.)), Some(pos2(230., 140.))];
    let base = upper(joints, &[None; 6], rect, 200., &LARGE, std::iter::empty(), None)[0].unwrap();
    let markers = [90., 175.].map(|x| (base.end + vec2(x, 0.), 4.));
    let middle = base.joint.lerp(base.end, 0.5);
    let lifted = upper(joints, &[None; 6], rect, 200., &LARGE, [(middle, 4.)].into_iter(), None)[0].unwrap();
    assert!(lifted.joint.lerp(lifted.end, 0.5).y <= middle.y - 6.);
    let mut legs = [None; 6];
    legs[0] = Some(Place { at: base.at + vec2(255., 0.), ..base });
    let pair = upper(joints, &legs, rect, 200., &LARGE, markers.into_iter().rev(), None);
    let trunk = pair[0].unwrap();
    assert!(trunk.end.x > markers[1].0.x + 4.);
    assert!(trunk.at.y <= base.at.y - LARGE.apart);
}

#[test]
fn bars_follow_the_older_picture_that_is_on_screen() {
    use crate::anatomy::cpu::Front;
    let mut old = SceneFrame::sample(1, 0);
    old.activity.speeds = [1.; 8];
    let mut new = SceneFrame { renderer: old.renderer.clone(), frame_index: 1, frame: old.frame.clone(),
        original: old.frame.clone(), ..SceneFrame::sample(1, 1) };
    new.activity.speeds = [2.; 8];
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(64., 64.));
    let view = crate::model::camera::Camera::default().view(rect);
    let _ = egui::Context::default().run(Default::default(), |ctx| {
        let speeds = |scene: &SceneFrame| { let (frame, activity) = scene.drawn(ctx); (frame, activity.speeds) };
        assert_eq!(speeds(&new), (1, [2.; 8]));
        let painter = ctx.layer_painter(egui::LayerId::background());
        let mut front = Front::new(old.renderer.model.clone());
        let start = std::time::Instant::now();
        while !front.status.shown && start.elapsed().as_secs() < 5 {
            front.draw(&old, &painter, &view, rect, 0, 100., None, true, false);
            std::thread::yield_now();
        }
        front.draw(&new, &painter, &view, rect, 1, 100., None, true, false);
        let status = front.status;
        *old.renderer.front.lock().unwrap() = Some(front);
        // The worker may already have finished the new one.
        let expected = if status.age_frames == 1 { (0, [1.; 8]) } else { (1, [2.; 8]) };
        assert!(status.shown);
        assert_eq!(speeds(&new), expected);
    });
    // Without a picture in this pass, for example with every layer hidden, the scene itself counts.
    let _ = egui::Context::default().run(Default::default(), |_| {});
    let ctx = egui::Context::default();
    for _ in 0..3 { let _ = ctx.run(Default::default(), |_| {}); }
    assert_eq!(new.drawn(&ctx).0, 1);
}

/// Every text of the 3D view with the mouse at `mouse`, and what that click did.
fn scene_texts(scene: &SceneFrame, bars: bool, camera: crate::model::camera::Camera, mouse: Pos2) -> (Vec<String>, crate::ui::scene::SceneOutput) {
    scene_click(scene, bars.then_some(800), camera, mouse, Default::default())
}

fn scene_click(scene: &SceneFrame, scale: Option<u16>, camera: crate::model::camera::Camera, mouse: Pos2, modifiers: egui::Modifiers) -> (Vec<String>, crate::ui::scene::SceneOutput) {
    use crate::ui::scene::{self, Layers, SceneOptions};
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(900., 700.));
    let data = crate::model::views::sample_data("scene.tak", &["M", "N"]);
    let mut options = SceneOptions::default();
    options.anatomy_display.joint_bars = scale.is_some();
    if let Some(step) = scale { options.anatomy_display.joint_scale = step; }
    let ctx = egui::Context::default();
    crate::anatomy::use_cpu(&ctx);
    let mut camera = camera;
    let (mut texts, mut last) = (Vec::new(), None);
    for events in [vec![egui::Event::PointerMoved(mouse)], vec![button(mouse, true)], vec![button(mouse, false)]] {
        let out = ctx.run(egui::RawInput { screen_rect: Some(rect), events, modifiers, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
                last = Some(scene::show(ui, rect, Rect::NOTHING, vec2(0., 0.), &[], Some(&data), scene.frame_index, &mut camera,
                    &options, &Default::default(), None, None, None, None, false, None,
                    Layers { anatomy: Some(scene), export: true, own: true, ..Default::default() }, None));
            });
        });
        texts = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
    }
    (texts, last.unwrap())
}

fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

/// A plain click takes the part alone, Ctrl adds or removes it, and Shift is not for the body. Beside the body
/// Ctrl does what it did.
#[test]
fn ctrl_on_the_body_adds() {
    let mut scene = SceneFrame::sample(1, 0);
    scene.decoration = Some(Default::default());
    let camera = crate::model::camera::Camera { pivot: crate::anatomy::v3(0., 0., 0.), distance: 3., yaw: 0., pitch: 0.,
        preset: crate::model::camera::Preset::Front, ..Default::default() };
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(900., 700.));
    let on = rect.center() + vec2(-60., 60.);
    let id = scene.renderer.pick(&scene.frame, &camera.view(rect), rect, on).unwrap().to_owned();
    let at = |point, modifiers| { let out = scene_click(&scene, None, camera, point, modifiers).1; (out.anatomy_pick, out.clicked) };
    use egui::Modifiers;
    assert_eq!(at(on, Modifiers::NONE), (Some((id.clone(), false)), None));
    for ctrl in [Modifiers::CTRL, Modifiers::COMMAND] { assert_eq!(at(on, ctrl), (Some((id.clone(), true)), None)); }
    assert_eq!(at(on, Modifiers::SHIFT), (None, Some(None)));
    assert_eq!(at(rect.left_top() + vec2(20., 20.), Modifiers::CTRL), (None, Some(None)));
}

#[test]
fn bars_show_only_when_on_and_leave_the_click_to_the_scene() {
    let mut scene = SceneFrame::sample(1, 150);
    scene.legs = track(0, 100., (0..300).map(|i| Some(walker(i))));
    scene.activity.speeds = [31., 0., f32::NAN, 812., 694.9, 5., 0., 49.];
    scene.decoration = Some(Default::default());
    let mut camera = crate::model::camera::Camera::default();
    camera.pivot = walker(150)[0];
    camera.distance = 3.;
    let p = camera.pivot;
    scene.activity.anchors = [[p.x, p.y + 0.25, p.z], [p.x, p.y + 0.45, p.z]];
    let support = scene.legs.support(150).unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(900., 700.));
    let on_bar = |camera: crate::model::camera::Camera| {
        let view = camera.view(rect);
        places(&support, &view, scale(&view, &support), rect, &LARGE)[3].unwrap().at
    };
    let bar = |texts: &[String]| texts.iter().filter(|t| t.contains("°/s") || t.contains("Ankle") || t.as_str() == "—")
        .cloned().collect::<std::collections::BTreeSet<_>>();
    let all = ["L Hip 30°/s", "L Knee 0°/s", "R Ankle 10°/s", "R Hip +810°/s", "R Knee 690°/s",
        "Trunk 0°/s", "Neck 50°/s"].map(str::to_owned).into();
    for turn in [0., 200., 400.] {
        camera.orbit(turn, 0.);
        let at = on_bar(camera);
        let (off, click_off) = scene_texts(&scene, false, camera, at);
        let (on, click_on) = scene_texts(&scene, true, camera, at);
        assert_eq!((bar(&off), bar(&on)), (Default::default(), std::collections::BTreeSet::clone(&all)));
        // A click on a bar is a click on what lies there in the scene: nothing, a marker or the body.
        assert!(click_on.clicked.is_some() || click_on.anatomy_pick.is_some());
        assert_eq!((click_on.clicked, click_on.anatomy_pick), (click_off.clicked, click_off.anatomy_pick));
    }
    scene.activity.speeds[2] = 0.;
    let scaled = |choice| bar(&scene_click(&scene, Some(choice), camera, Pos2::ZERO, Default::default()).0);
    assert!(scaled(0).is_empty(), "no bars until the first automatic step arrives");
    let at_400 = scaled(400);
    assert!(at_400.contains("R Knee +690°/s"));
    assert!(scaled(1600).contains("R Hip 810°/s"));
    scene.legs.set_auto_step(Some(400));
    assert_eq!(bar(&scene_click(&scene, Some(0), camera, Pos2::ZERO, Default::default()).0), at_400);
    for (trunk, neck, count) in [(0., 0., 8), (0., f32::NAN, 7), (f32::NAN, f32::NAN, 6), (0., 0., 8)] {
        scene.activity.speeds[6..].copy_from_slice(&[trunk, neck]);
        assert_eq!(bar(&scene_texts(&scene, true, camera, Pos2::ZERO).0).len(), count);
    }
    scene.activity.anchors[1] = [f32::NAN; 3];
    assert_eq!(bar(&scene_texts(&scene, true, camera, Pos2::ZERO).0).len(), 7);
    // Two chosen bones stand alone, and a body without a static has no legs to follow.
    scene.decoration.as_mut().unwrap().2 = Some(crate::anatomy::panel::JointFocus { reference: "pelvis".into(), moving: "thigh_l".into() });
    assert!(bar(&scene_texts(&scene, true, camera, Pos2::ZERO).0).is_empty());
    scene.decoration = Some(Default::default());
    scene.legs = Track::default();
    assert!(bar(&scene_texts(&scene, true, camera, Pos2::ZERO).0).is_empty());
}
