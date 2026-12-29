//! V_studio review on the real GL route.
use super::*;
use crate::anatomy::offscreen;
use crate::model::action_source::{By, Via};
use egui::{Event, PointerButton};

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// The same moment before and after the user goes back in time.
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
    while p.app.view().data.is_none() { assert!(wait.elapsed().as_secs() < 60); draw(&mut p, vec![], ""); std::thread::sleep(Duration::from_millis(5)); }
    let still = |p: &mut Player, draw: &mut dyn FnMut(&mut Player, Vec<Event>, &str) -> (f64, Option<egui::ColorImage>), at: f64, name: &str| {
        p.at = at; for _ in 0..4 { draw(p, vec![Event::PointerGone], ""); std::thread::sleep(Duration::from_millis(100)); } draw(p, vec![Event::PointerGone], name).1.unwrap()
    };
    let differ = |a: &egui::ColorImage, b: &egui::ColorImage| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b).count();
    let a = still(&mut p, &mut draw, 300., "1_first_visit");
    still(&mut p, &mut draw, 4000., "2_later");
    let b = still(&mut p, &mut draw, 300., "3_control_same_moment");
    println!("RSGL same moment, reached without the user going back: {} pixels differ", differ(&a, &b));
    // The user clicks the ruler late, then early.
    let ruler = |x: f32| Pos2::new(x, 764.);
    for x in [1200., 260.] { draw(&mut p, vec![button(ruler(x), true)], ""); draw(&mut p, vec![button(ruler(x), false)], ""); println!("RSGL head at {:.0} ms", p.at); }
    let c = still(&mut p, &mut draw, 300., "4_after_going_back");
    println!("RSGL same moment after a click further back on the ruler: {} pixels differ", differ(&a, &c));
    let t = p.studio.actions().iter().filter(|a| a.target.is_some()).map(|a| a.start).collect::<Vec<_>>();
    still(&mut p, &mut draw, t[1] + 40., "5_resized");
    pic.destroy();
}
