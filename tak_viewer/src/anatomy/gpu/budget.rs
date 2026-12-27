//! One set of paired body measurements, evaluated against complete plain frames.
use super::*;

#[derive(Clone, Debug, Default)]
pub(in crate::anatomy) struct Budget {
    pub worst: [f64; 4],
    pub extra: [f64; 4],
}

pub(super) const METHODS: [u8; 4] = [1, 2, 4, 8];
pub(in crate::anatomy) const FRAMES: usize = 96;

// Trim one tenth at each tail. For differences, trim *after* pairing.
pub(super) fn robust(mut values: Vec<f64>) -> f64 {
    if values.is_empty() || values.iter().any(|x| !x.is_finite()) { return f64::INFINITY; }
    values.sort_by(f64::total_cmp);
    let cut = values.len() / 10;
    let inner = &values[cut..values.len()-cut];
    inner.iter().sum::<f64>() / inner.len() as f64
}

impl Budget {
    pub fn include(&mut self, blocks: &[[f64; 4]]) -> ([f64; 4], [f64; 4]) {
        let means = std::array::from_fn(|j| robust(blocks.iter().map(|x| x[j]).collect()));
        let extra = std::array::from_fn(|j| robust(blocks.iter().map(|x| x[j]-x[0]).collect()));
        for i in 0..METHODS.len() {
            self.worst[i] = self.worst[i].max(means[i]);
            self.extra[i] = self.extra[i].max(extra[i]);
        }
        (means, extra)
    }

    pub fn choose(&self, complete: f64) -> u8 {
        if !(self.worst[0] > 0. && self.worst[0] <= SAME_FRAME_MS) { return 0; }
        for i in (0..METHODS.len()).rev() {
            if self.worst[i] > 0. && self.worst[i] <= SAME_FRAME_MS && (i == 0 ||
                (complete.is_finite() && self.extra[i] * 10. < complete)) {
                return METHODS[i];
            }
        }
        0
    }
}

pub(super) fn cost(budgets: &[Budget; 2], plan: [u8; 2]) -> f64 {
    budgets.iter().zip(plan).map(|(b, n)| {
        METHODS.iter().position(|&m| m == n).map_or(f64::INFINITY, |i| b.worst[i])
    }).fold(0., f64::max)
}

#[cfg(test)]
pub(in crate::anatomy) fn same_frame(times: [f64;3]) -> u8 {
    let mut b=Budget::default();
    b.include(&[[times[0], times[1], times[2], f64::INFINITY]]);
    b.choose(times[0])
}

#[test]
fn paired_limit_uses_whole_frame_and_slowest_case() {
    let mut b = Budget::default();
    let mut v = vec![[1.,1.375,1.375, f64::INFINITY]; 36];
    v[4][2] += 100.;
    v[7][0] += 80.;
    b.include(&v);
    assert_eq!(b.choose(4.),4);
    assert_eq!(b.choose(3.75),1);
    assert_eq!(b.choose(3.7),1);
    b.include(&[[1.,1.2,1.5,9.];24]);
    assert_eq!(b.choose(4.),2);
    assert_eq!(cost(&[b.clone(), b.clone()], [1, 2]), 1.375);
    b.include(&[[2.,2.5,2.6,9.];24]);
    assert_eq!(b.choose(4.),1);
    b.include(&[[7.9,8.1,8.2,9.];24]);
    assert_eq!(b.choose(12.),1);
    b.include(&[[8.1,8.2,8.3,9.];24]);
    assert_eq!(b.choose(12.),0);
}

#[test]
fn prefer_real_samples_within_both_limits() {
    let mut b = Budget::default();
    b.include(&[[1., 1.01, 1.25, 1.375]]);
    assert_eq!(b.choose(4.), 8);
    assert_eq!(b.choose(3.75), 4);
    assert_eq!(b.choose(2.5), 2);
    assert_eq!(b.choose(f64::NAN), 1);
    b.include(&[[7.9, 7.91, 8., 8.01]]);
    assert_eq!(b.choose(5.), 4);
}

#[cfg(any(windows, test))]
impl Gpu {
    // Only this short trial stands between the first pose and direct painting.
    // SAFETY: the caller owns the private, current preparation context.
    pub(super) unsafe fn startup_cost(&mut self, gl: &glow::Context, model: &Model,
        frame: &mut Frame, views: [Projection; 2], size: [usize; 2], cancelled: impl Fn() -> bool) -> Option<f64> {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        let mut times = Vec::new();
        frame.layer_visible = [true; 4];
        for (i, mode) in [Mode::Solid, Mode::Xray].into_iter().enumerate() {
            frame.mode = mode;
            for view in views {
                let mut group = Vec::new();
                for pass in 0..4 {
                    if cancelled() { return None; }
                    frame.pose = Arc::new((*frame.pose).clone());
                    if let Some((_, t)) = self.targets.first_mut() {
                        t.picture = None;
                        t.motion = Motion::default();
                    }
                    let info = PaintCallbackInfo { viewport: rect, clip_rect: rect,
                        pixels_per_point: 1., screen_size_px: size.map(|n| n as u32) };
                    let start = Instant::now();
                    self.paint(gl, model, frame, view, info, false, None);
                    gl.finish();
                    if pass > 0 { group.push(ms_since(start)); }
                    if gl.get_error() != glow::NO_ERROR || self.presented != Some(self.motion_samples[i]) {
                        return None;
                    }
                }
                times.push(group);
            }
        }
        frame_cost(&times)
    }

    pub(in crate::anatomy) fn interaction(&mut self, moving: bool) {
        if let Some(a) = &mut self.admission { a.interaction(moving); }
    }
}

#[cfg(any(windows, test))]
type Reply = Arc<std::sync::OnceLock<Option<[Budget; 2]>>>;

#[cfg(any(windows, test))]
pub(super) struct Admission {
    pub choice: Arc<std::sync::OnceLock<[u8; 2]>>,
    pub budget: [Budget; 2],
    pub frames: Vec<f64>,
    pub fresh: bool,
    pub query: Option<(glow::Query, f64)>,
    pub started: Instant,
    pub attempts: usize,
    input: Option<(Frame, [Projection; 2], [usize; 2])>,
    moving: bool,
    running: Option<Reply>,
    trials: u8,
}

#[cfg(any(windows, test))]
impl Admission {
    pub(super) fn new(choice: Arc<std::sync::OnceLock<[u8; 2]>>, cost: f64, frame: Frame,
                      views: [Projection; 2], size: [usize; 2]) -> Self {
        let fallback = Budget { worst: [cost; 4], extra: [0.; 4] };
        Self { choice, budget: [fallback.clone(), fallback], frames: Vec::with_capacity(FRAMES),
            fresh: false, query: None, started: Instant::now(), attempts: 0,
            input: Some((frame, views, size)), moving: false, running: None, trials: 0 }
    }

    pub(super) fn recording(&self) -> bool {
        !self.moving && self.frames.len() < FRAMES && self.choice.get().is_none()
    }

    fn interaction(&mut self, moving: bool) {
        if moving != self.moving {
            self.moving = moving;
            self.fresh = false;
            self.running = None; // The worker checks ownership before each draw.
            if !moving { self.started = Instant::now(); }
        }
    }

    fn finish_at_rest(&mut self, renderer: &Arc<Renderer>, ctx: &egui::Context) {
        if let Some(reply) = &self.running {
            if let Some(result) = reply.get() {
                if let Some(costs) = result {
                    let full = self.frames.iter().sum::<f64>() / self.frames.len() as f64;
                    let plan = costs.each_ref().map(|b| b.choose(full));
                    if !plan.contains(&0) {
                        self.budget = costs.clone();
                        let _ = self.choice.set(plan);
                    }
                }
                let _ = self.choice.set([1; 2]);
            } else if self.started.elapsed() >= Duration::from_secs(2) {
                self.running = None;
                let _ = self.choice.set([1; 2]);
            }
            return;
        }
        if self.trials >= 2 {
            let _ = self.choice.set([1; 2]);
            return;
        }
        let Some((frame, views, size)) = self.input.clone() else { return };
        self.trials += 1;
        let start = Instant::now();
        self.started = start;
        let reply: Reply = Arc::default();
        self.running = Some(reply.clone());
        let model = renderer.model.clone();
        let wake = ctx.clone();
        let job = Box::new(move || {
            let cancelled = || Arc::strong_count(&reply) == 1 || start.elapsed() >= Duration::from_secs(2);
            let measure = || {
                if cancelled() { return None; }
                let device = offscreen::Context::new(size).ok()?;
                let gl = &device.gl;
                // SAFETY: separate programs, targets and private current context on the device thread.
                unsafe {
                    let mut trial = Gpu::new(gl, &model, Stage::Complete).ok()?;
                    let result = trial.calibrate(gl, &model, frame, views, size, None, || {
                        std::thread::yield_now();
                        cancelled()
                    });
                    trial.destroy(gl);
                    result.map(|v| v.0)
                }
            };
            let _ = reply.set(measure());
            wake.request_repaint();
        });
        if !DEVICE.get().is_some_and(|thread| thread.offer(job)) {
            let _ = self.choice.set([1; 2]);
        }
        ctx.request_repaint_after(Duration::from_secs(2));
    }

    fn attempt(&mut self, now: Instant) -> bool {
        if now.duration_since(self.started) >= Duration::from_secs(2) || self.attempts >= 2 * FRAMES {
            let _ = self.choice.set([1; 2]);
        }
        self.attempts += 1;
        self.choice.get().is_none()
    }

    pub(super) fn settled(&self, at_rest: bool) -> Option<[u8; 2]> {
        if at_rest { self.choice.get().copied() } else { None }
    }
}

#[test]
fn startup_measures_plain_before_asking_for_smoothing() {
    let (renderer, mut frame) = super::super::tests::crossing();
    let ctx = offscreen::Context::new([64,64]).unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64.,64.));
    let view = Projection::new(&crate::model::camera::Camera::default().view(rect), rect);
    let count = std::cell::Cell::new(0);
    // SAFETY: a single private context owns the test objects through destruction.
    unsafe {
        let mut gpu = Gpu::new(&ctx.gl, &renderer.model, Stage::Complete).unwrap();
        gpu.motion_samples = [1; 2];
        let _ = gpu.startup_cost(&ctx.gl, &renderer.model, &mut frame, [view;2], [64;2], || {
            count.set(count.get()+1);
            false
        });
        assert_eq!(count.get(), 16);
        assert_eq!(gpu.presented, Some(1));
        assert!(gpu.targets[0].1.multi.is_none());
        gpu.destroy(&ctx.gl);
    }
}

#[test]
fn bounded_even_without_a_fresh_paint_or_query_result() {
    let start = Instant::now();
    let trial = || Admission {
        choice: Arc::default(), budget: Default::default(), frames: vec![],
        query: None, fresh: false, started: start, attempts: 0,
        input: None, moving: false, running: None, trials: 0,
    };
    let mut unavailable = trial();
    for _ in 0..2 * FRAMES { assert!(unavailable.attempt(start)); }
    assert!(!unavailable.attempt(start));
    assert_eq!(unavailable.settled(true), Some([1, 1]));
    let mut hidden = trial();
    assert!(!hidden.attempt(start + Duration::from_secs(2)));
    assert_eq!(hidden.settled(false), None);
    assert_eq!(hidden.settled(true), Some([1, 1]));
    let mut drag = trial();
    drag.running = Some(Arc::default());
    let worker = drag.running.as_ref().unwrap().clone();
    drag.interaction(true);
    assert!(!drag.recording());
    assert_eq!(Arc::strong_count(&worker), 1);
    drag.interaction(false);
    assert!(drag.recording());
    drag.choice.set([8, 4]).unwrap();
    assert!(!drag.attempt(start));
    assert_eq!(drag.settled(false), None);
    assert_eq!(drag.settled(true), Some([8, 4]));
}

// Callbacks surround the real window. Read a query only on a later paint.
// The CPU prefix ends just before issuing the first draw commands.
#[cfg(any(windows, test))]
pub(super) fn observe(renderer: &Arc<Renderer>, ctx: &egui::Context, rect: Rect, start: Instant) {
    let recording = Arc::new(AtomicBool::new(false));
    let began = recording.clone();
    let r = renderer.clone();
    let wake = ctx.clone();
    ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
        rect,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_, painter| {
            let Ok(mut slot) = r.gpu.try_lock() else { return };
            let Some(gpu) = slot.as_mut().filter(|g| g.belongs_to(painter.gl())) else { return };
            let Some(a) = gpu.admission.as_mut() else { return };
            if a.moving { return; }
            if a.frames.len() == FRAMES {
                a.finish_at_rest(&r, &wake);
                return;
            }
            let gl = painter.gl();
            // SAFETY: both callbacks run with the window's context current.
            unsafe {
                if !a.attempt(Instant::now()) {
                    if let Some((q, _)) = a.query.take() { gl.delete_query(q); }
                    return;
                }
                if let Some((query, prefix)) = a.query {
                    if gl.get_query_parameter_u32(query, glow::QUERY_RESULT_AVAILABLE) == 0 {
                        wake.request_repaint();
                        return;
                    }
                    let ns = gl.get_query_parameter_u32(query, glow::QUERY_RESULT);
                    gl.delete_query(query);
                    a.query = None;
                    if ns == 0 {
                        let _ = a.choice.set([1; 2]);
                        wake.request_repaint();
                        return;
                    }
                    if a.fresh { a.frames.push(prefix + f64::from(ns) / 1e6); }
                }
                if a.frames.len() == FRAMES {
                    a.finish_at_rest(&r, &wake);
                    return;
                }
                if let Ok(query) = gl.create_query() {
                    a.fresh = false;
                    a.query = Some((query, ms_since(start)));
                    gl.begin_query(glow::TIME_ELAPSED, query);
                    began.store(true, Ordering::Relaxed);
                } else {
                    let _ = a.choice.set([1; 2]);
                }
            }
            wake.request_repaint();
        })),
    });
    ctx.debug_painter().add(egui::PaintCallback {
        rect,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_, painter| {
            if recording.swap(false, Ordering::Relaxed) {
                // SAFETY: end the query begun on the same window above.
                unsafe { painter.gl().end_query(glow::TIME_ELAPSED); }
            }
        })),
    });
}
