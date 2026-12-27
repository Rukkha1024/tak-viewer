//! V_studio review on the real GL route.
use super::*;
use crate::anatomy::offscreen;
use crate::model::action_source::{By, Via};
use egui::{Event, PointerButton};

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// The same moment before and after the user goes back in time. Then the zoom frames one by one.
#[test]
#[ignore = "pass a TAKM and {out}/review"]
fn rs1_gl() {
    let args = || std::env::args_os().map(PathBuf::from);
    let out = args().find(|p| p.is_absolute() && p.ends_with("review")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let take = args().find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![take.clone()], None, None);
    let start = Instant::now();
    let step = |app: &mut TakViewerApp, w: f32, h: f32| {
        let _ = ctx.run(headless::frame_input(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h)), start, vec![]), |c| app.frame(c));
    };
    while app.view().data.is_none() || app.view().busy() { assert!(start.elapsed().as_secs() < 30); step(&mut app, 1200., 760.); }
    app.start_test_action_log(&ctx, out.join("log"));
    let click = |x: f32, y: f32| ActionSource::user(By::Mouse, Some(Via::Button)).widget(Rect::from_center_size(Pos2::new(x, y), Vec2::splat(20.)));
    step(&mut app, 1200., 760.);
    std::thread::sleep(Duration::from_millis(1500));
    app.log_action_from(click(1100., 60.), "test", "first", || Value::Null);
    step(&mut app, 1200., 760.);
    std::thread::sleep(Duration::from_millis(3500));
    for _ in 0..3 { step(&mut app, 1920., 1080.); }
    app.log_action_from(click(1700., 60.), "test", "second", || Value::Null);
    for _ in 0..3 { step(&mut app, 1920., 1080.); }
    std::thread::sleep(Duration::from_millis(1700));
    step(&mut app, 1920., 1080.);
    let log = app.finish_action_log().unwrap().unwrap();
    let mut window = offscreen::Context::new([1400, 910]).unwrap();
    let outer = egui::Context::default();
    theme::install_fonts(&outer);
    theme::apply(&outer);
    let mut pic = picture::Picture::new(&outer, window.gl.clone(), |t| window.painter.register_native_texture(t)).unwrap();
    let mut p = Player::new(&pic.ctx, Recording::load(&log, Some(take)).unwrap());
    p.playing = false;
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.));
    let mut draw = |p: &mut Player, events: Vec<Event>, name: &str| {
        let t = Instant::now();
        let output = outer.run(headless::frame_input(screen, start, events), |c| p.present(c, Some(&mut pic)));
        window.draw(&outer, output);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        if name.is_empty() { return (ms, None); }
        let image = window.image();
        save(&out.join(format!("{name}.png")), &image);
        (ms, Some(image))
    };
    let wait = Instant::now();
    while p.app.view().data.is_none() || p.strip.ids.len() < 16 { assert!(wait.elapsed().as_secs() < 60); draw(&mut p, vec![], ""); std::thread::sleep(Duration::from_millis(5)); }
    let still = |p: &mut Player, draw: &mut dyn FnMut(&mut Player, Vec<Event>, &str) -> (f64, Option<egui::ColorImage>), at: f64, name: &str| {
        p.at = at; for _ in 0..4 { draw(p, vec![Event::PointerGone], ""); std::thread::sleep(Duration::from_millis(100)); } draw(p, vec![Event::PointerGone], name).1.unwrap()
    };
    let differ = |a: &egui::ColorImage, b: &egui::ColorImage| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b).count();
    let a = still(&mut p, &mut draw, 300., "1_first_visit");
    still(&mut p, &mut draw, 4000., "2_later");
    let b = still(&mut p, &mut draw, 300., "3_control_same_moment");
    println!("RSGL same moment, reached without the user going back: {} pixels differ", differ(&a, &b));
    // The user clicks the ruler late, then early.
    let ruler = |x: f32| Pos2::new(x, 702.);
    for x in [1200., 180.] { draw(&mut p, vec![button(ruler(x), true)], ""); draw(&mut p, vec![button(ruler(x), false)], ""); println!("RSGL head at {:.0} ms", p.at); }
    let c = still(&mut p, &mut draw, 300., "4_after_going_back");
    println!("RSGL same moment after a click further back on the ruler: {} pixels differ", differ(&a, &c));
    let t = p.studio.actions().iter().filter(|a| a.target.is_some()).map(|a| a.start).collect::<Vec<_>>();
    p.studio.set_zoom_settings(false, crate::model::action_studio::Motion::Focused, 2.);
    still(&mut p, &mut draw, t[1] + 40., "5_resized_no_zoom");
    p.studio.set_zoom_settings(true, crate::model::action_studio::Motion::Focused, 2.);
    still(&mut p, &mut draw, t[1] + 40., "6_resized_zoom");
    // Zoom in, hold, zoom out at 60 draws a second.
    for level in [2., 2.5, 4.] {
        p.studio.set_zoom_settings(true, crate::model::action_studio::Motion::Focused, level);
        let mut rows = vec![]; let mut last = 0.;
        for i in 0..170 { p.at = t[0] - 700. + i as f64 * 1000. / 60.; let s = p.studio.zoom_at(p.at).scale; let ms = draw(&mut p, vec![], "").0; rows.push((ms, i, last, s)); last = s; }
        let of = |f: &dyn Fn(&(f64, i32, f64, f64)) -> bool| { let v: Vec<f64> = rows.iter().skip(5).filter(|r| f(r)).map(|r| r.0).collect(); (v.len(), v.iter().sum::<f64>() / v.len().max(1) as f64, v.into_iter().fold(0., f64::max)) };
        still(&mut p, &mut draw, t[0]+40., &format!("hold_{level}"));
        p.at = t[0]-290.;
        draw(&mut p, vec![], &format!("moving_{level}"));
        println!("RSGL zoom {level}: no zoom {:?}, moving {:?}, holding {:?} (frames, mean ms, worst ms)", of(&|r| r.3 == 1. && r.2 == 1.), of(&|r| r.3 != r.2), of(&|r| r.3 == r.2 && r.3 > 1.));
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        for r in &rows[..4] { println!("RSGL   {:.2} ms at draw {}, scale {:.3} -> {:.3}", r.0, r.1, r.2, r.3); }
    }
    pic.destroy();
}
