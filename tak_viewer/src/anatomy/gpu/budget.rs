//! When a graphics card is lastingly too slow for the moving body. Only its own clock counts.
#[cfg(all(test, windows))]
use super::*;

/// The longest card time of the body. The rest of the app needs 2 to 4 ms, so a frame stays within 16 ms.
const BODY_MS: f64 = 8.;
/// So many timed pictures in a row, all too long.
const ROW: u8 = 60;

/// After the last step down, before a rest gives the card its first samples back.
#[cfg(windows)]
pub(super) const AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// The too long pictures in a row of one motion. A resting card runs slowly at first, so a rest starts anew.
#[derive(Default)]
pub(super) struct Pace(u8);

impl Pace {
    /// One quick picture proves that the card can do it. The middle time does not: the card's clock also runs
    /// while a busy processor is late with the next commands.
    pub fn too_slow(&mut self, ms: f64) -> bool {
        self.0 = if ms > BODY_MS { self.0 + 1 } else { 0 };
        let slow = self.0 == ROW;
        if slow { self.0 = 0; }
        slow
    }
}

#[test]
fn only_a_lastingly_slow_card_steps_down() {
    let steps = |times: &mut dyn Iterator<Item = f64>| {
        let mut pace = Pace::default();
        times.filter(|&ms| pace.too_slow(ms)).count()
    };
    let row = usize::from(ROW);
    // The first pictures after a rest, then the card is awake.
    assert_eq!(steps(&mut std::iter::repeat_n(50., row - 1).chain(std::iter::repeat_n(1., row))), 0);
    // A busy processor: most answers are late, some show what the card can do.
    assert_eq!(steps(&mut (0..20 * row).map(|i| if i % 10 == 0 { 0.4 } else { 40. })), 0);
    assert_eq!(steps(&mut std::iter::repeat_n(8., 20 * row)), 0);
    // A slow card. One step a row, however slow.
    assert_eq!(steps(&mut std::iter::repeat_n(8.1, 3 * row)), 3);
    assert_eq!(steps(&mut std::iter::repeat_n(500., 3 * row)), 3);
}

/// A window with a body in it, painted as the app does.
#[cfg(all(test, windows))]
struct Window {
    gl: offscreen::Context,
    ctx: egui::Context,
    scene: SceneFrame,
    pane: egui::Vec2,
    pass: usize,
}

#[cfg(all(test, windows))]
impl Window {
    fn new(size: usize, mode: Mode) -> Self {
        let mut scene = SceneFrame::sample(1, 0);
        scene.frame.mode = mode;
        let ctx = egui::Context::default();
        use_card(&ctx);
        Self { gl: offscreen::Context::new([size; 2]).unwrap(), ctx, scene, pane: egui::Vec2::splat(size as f32), pass: 0 }
    }

    /// One pass. The camera turns a little when the body moves. `painted`: also give it to the card.
    fn pass(&mut self, moving: bool, four_views: bool, painted: bool) -> Status {
        let output = self.run(moving, four_views);
        if painted { self.gl.draw(&self.ctx, output); }
        std::thread::sleep(Duration::from_millis(1));
        self.scene.status()
    }

    fn run(&mut self, moving: bool, four_views: bool) -> egui::FullOutput {
        self.pass += usize::from(moving);
        let rect = Rect::from_min_size(Pos2::ZERO, self.pane);
        let mut camera = crate::model::camera::Camera::default();
        camera.orbit((self.pass % 20) as f32, 0.);
        let view = camera.view(rect);
        let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        let scene = &self.scene;
        self.ctx.run(input, |ctx| {
            scene.join_card(ctx, view, rect, four_views);
            scene.paint_live(&ctx.layer_painter(egui::LayerId::background()), &view, rect, 0, 100., None, moving, false);
            retire_gpu(ctx);
        })
    }

    /// The mesh of the first picture from the other painter, in a window of four views.
    fn painter_detail(&mut self, painted: bool) -> String {
        let start = Instant::now();
        loop {
            assert!(start.elapsed().as_secs() < 8, "no picture");
            let status = self.pass(true, true, painted);
            assert!(!status.direct);
            if status.shown { return serde_json::to_value(status).unwrap()["detail"].as_str().unwrap().into(); }
        }
    }

    fn join(&mut self) {
        let start = Instant::now();
        while !self.pass(true, false, true).direct {
            assert!(start.elapsed().as_secs() < 60, "the direct picture was kept out");
        }
    }

    /// The card's picture stays until the other painter has one. How soon depends on the test machine.
    fn leave(&mut self, moving: bool) {
        let start = Instant::now();
        while self.pass(moving, false, true).direct {
            assert!(start.elapsed().as_secs() < 60, "the other painter never took over");
        }
    }

    fn gpu(&self, f: impl FnOnce(&mut Gpu)) { f(lock(&self.scene.renderer.gpu).as_mut().unwrap()); }
}

#[cfg(all(test, windows))]
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window's context is current.
        if let Some(gpu) = lock(&self.scene.renderer.gpu).take() { unsafe { gpu.destroy(&self.gl.gl); } }
    }
}

#[cfg(windows)]
#[test]
fn a_slow_start_never_keeps_the_direct_picture_out_but_a_slow_card_steps_down() {
    // The processor draws in tests, slowly in a pane of this size.
    let mut window = Window::new(2400, Mode::Solid);
    window.join();
    let mut given = 0;
    window.gpu(|g| given = g.motion_samples);
    assert!(given >= 4);
    // The clock answers. A quick answer empties the row, a slow one fills it. Which one depends on the test machine.
    window.gpu(|g| g.pace = Pace(ROW - 1));
    let (start, mut waiting) = (Instant::now(), true);
    while waiting {
        assert!(start.elapsed().as_secs() < 60, "no answer from the clock");
        window.pass(true, false, true);
        window.gpu(|g| waiting = g.pace.0 == ROW - 1);
    }
    // A rest starts the row again, also with the filter, where the other painter shows the rest.
    for n in [2, given] {
        window.gpu(|g| (g.motion_samples, g.pace) = (n, Pace(ROW - 1)));
        window.pass(false, false, true);
        window.gpu(|g| assert_eq!((g.pace.0, g.motion_samples), (0, n)));
    }
    // Lastingly slow: fewer samples, then the filter, then the other painter alone.
    for next in [4, 2, 0].into_iter().filter(|&n| n < given) {
        window.gpu(|g| {
            (0..ROW).for_each(|_| g.answered(9.));
            assert_eq!(g.motion_samples, next);
        });
        if next > 0 {
            let status = window.pass(true, false, true);
            assert!(status.direct && status.samples == next, "{status:?}");
        }
    }
    window.leave(true);
    window.leave(false);
    // Another program may have kept the card busy. A rest gives the first samples back, a minute after the last step.
    let stepped = |window: &Window, ago| window.gpu(|g| {
        assert!(g.stepped.is_some());
        g.stepped = Instant::now().checked_sub(ago);
    });
    let now = |window: &Window| { let mut n = 0; window.gpu(|g| n = g.motion_samples); n };
    window.pass(false, false, true);
    window.leave(true);
    stepped(&window, AGAIN);
    assert!(!window.pass(true, false, true).direct, "not within a motion");
    window.pass(false, false, true);
    assert_eq!(now(&window), given, "a rest after the minute");
    let status = window.pass(true, false, true);
    assert!(status.direct && status.samples == given, "{status:?}");
    // The window did not paint when the minute ended. The next motion starts with the first samples too.
    window.gpu(|g| (g.motion_samples, g.stepped) = (0, Some(Instant::now())));
    window.pass(false, false, true);
    assert_eq!(now(&window), 0, "a rest within the minute");
    stepped(&window, AGAIN);
    let status = window.pass(true, false, true);
    assert!(status.direct && status.samples == given, "{status:?}");
}

#[cfg(windows)]
#[test]
fn a_refusal_gives_the_body_to_the_other_painter_only_for_a_while() {
    let mut window = Window::new(160, Mode::Solid);
    let now = Instant::now();
    *lock(&window.scene.renderer.join) = Join::Refused(now);
    assert_eq!(window.painter_detail(true), "Light");
    *lock(&window.scene.renderer.join) = Join::Refused(now.checked_sub(Duration::from_secs(20)).unwrap());
    window.join();
}

#[cfg(windows)]
#[test]
fn a_lost_target_is_made_again() {
    let mut window = Window::new(160, Mode::Solid);
    window.join();
    let mut given = 0;
    window.gpu(|g| { g.targets.clear(); given = g.motion_samples; });
    let status = window.pass(true, false, true);
    assert!(status.direct && status.shown && status.samples == given, "{status:?}");
}

#[cfg(windows)]
#[test]
fn a_card_that_gives_no_picture_hands_over_and_comes_back() {
    let mut window = Window::new(160, Mode::Solid);
    window.join();
    let mut given = 0;
    // SAFETY: the window's context is current.
    let empty = unsafe { Target::new(&window.gl.gl) }.unwrap();
    window.gpu(|g| { given = g.motion_samples; g.targets = vec![([0; 2], empty)]; });
    // No driver has a picture that wide.
    let usual = std::mem::replace(&mut window.pane, egui::vec2(70_000., 8.));
    let output = window.run(true, false);
    let shapes = window.ctx.tessellate(output.shapes, 1.);
    window.gl.painter.paint_and_update_textures([70_000, 8], 1., &shapes, &output.textures_delta);
    assert!(!window.scene.status().shown);
    window.pane = usual;
    window.scene.file_id += 1; // What the painter made until now is of no use.
    assert!(lock(&window.scene.renderer.gpu).is_none(), "the body would stay away for good");
    assert_eq!(window.painter_detail(true), "Light");
    *lock(&window.scene.renderer.join) = Join::Refused(Instant::now().checked_sub(WAIT).unwrap());
    window.join();
    assert_eq!(window.pass(true, false, true).samples, given);
}

#[cfg(windows)]
#[test]
fn full_pictures_end_when_no_card_comes() {
    let long_ago = Instant::now().checked_sub(WAIT);
    // The worker never answers.
    let mut window = Window::new(160, Mode::Solid);
    *lock(&window.scene.renderer.asked) = long_ago;
    let never = window.painter_detail(false);
    // It still may, and then the card paints.
    window.join();
    drop(window);
    // The driver refused, and the next try runs.
    let mut window = Window::new(160, Mode::Solid);
    *lock(&window.scene.renderer.join) = Join::Refused(long_ago.unwrap());
    let again = window.painter_detail(false);
    assert!(matches!(*lock(&window.scene.renderer.join), Join::Open));
    assert_eq!((never.as_str(), again.as_str()), ("Light", "Light"));
}

#[cfg(windows)]
#[test]
fn the_body_never_vanishes_when_the_card_hands_over() {
    // At a rest of a card with the filter alone, and in motion after the last step down.
    let blank = [(2, false), (0, true)].map(|(samples, moving)| {
        let mut window = Window::new(400, Mode::Solid);
        window.join();
        window.scene.file_id += 1; // What the painter made until now is of no use.
        window.gpu(|g| (g.motion_samples, g.given) = (2, 2));
        assert!(window.pass(true, false, true).direct);
        window.gpu(|g| g.motion_samples = samples);
        let (start, mut blank) = (Instant::now(), 0);
        loop {
            assert!(start.elapsed().as_secs() < 30, "the other painter never took over");
            let status = window.pass(moving, false, true);
            blank += usize::from(!status.shown);
            if status.shown && !status.direct { return blank; }
        }
    });
    assert_eq!(blank, [0, 0]);
}

#[cfg(windows)]
#[test]
fn a_lost_turn_wakes_an_idle_window() {
    let mut window = Window::new(160, Mode::Solid);
    let start = Instant::now();
    // Nothing is left to do for the other painter.
    while !window.pass(false, false, false).exact { assert!(start.elapsed().as_secs() < 30); }
    let awake = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = awake.clone();
    window.ctx.set_request_repaint_callback(move |_| seen.store(true, Ordering::Relaxed));
    let mut woken = |lost: bool| {
        let (link, share) = offscreen::current(window.ctx.clone()).unwrap();
        let share = (!lost).then_some(share);
        *lock(&window.scene.renderer.join) = Join::Linking(link);
        awake.store(false, Ordering::Relaxed);
        window.pass(false, false, true);
        assert_eq!(matches!(*lock(&window.scene.renderer.join), Join::Open), lost);
        drop(share);
        awake.load(Ordering::Relaxed)
    };
    assert_eq!([woken(false), woken(true)], [false, true]);
}

#[cfg(windows)]
#[test]
fn before_the_direct_picture_a_card_shows_no_light_body() {
    for four_views in [false, true] {
        let mut window = Window::new(320, Mode::Solid);
        let (start, mut seen) = (Instant::now(), 0);
        while seen < 20 {
            assert!(start.elapsed().as_secs() < 30);
            // The passes are not painted, so the direct picture never comes.
            let status = window.pass(true, four_views, false);
            if !status.shown { continue; }
            let row = serde_json::to_value(status).unwrap();
            assert_eq!((row["detail"].as_str(), row["samples"].as_u64()), (Some("Full"), Some(2)), "four views {four_views}");
            seen += 1;
        }
    }
}
