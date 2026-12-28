use super::{promotion_graph, selection::graph_selection_button, texts, Color32, Lane, ViewRange};

#[test]
fn four_graph_views_draw_without_sample_scans_or_whole_picture_copies() {
    use super::super::{samples_read, show, Drawn, Look};
    use eframe::egui;
    let lanes = [Lane { letter: "X".into(), color: Color32::RED, unit: "mm",
        runs: vec![(0..100_000).map(|i| [i as f64, (i as f64 / 50.).sin()]).collect()].into() }];
    let mut views = std::array::from_fn::<_, 4, _>(|_| {
        let mut drawn = Drawn::default();
        drawn.force_worker_mesh = true;
        drawn
    });
    let ctx = egui::Context::default();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let mut ready = [false; 4];
    samples_read::take();
    samples_read::take_copies();
    // Each worker provides two owned pictures. Keep the second for the common redraw.
    for frame in 1.. {
        let redraw = ready.iter().all(|done| *done);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 1000.))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            super::start_frame(frame);
            egui::CentralPanel::default().show(ctx, |ui| {
                for (i, view) in views.iter_mut().enumerate() {
                    let pos = egui::pos2(10., 10. + i as f32 * 240.);
                    let rect = egui::Rect::from_min_size(pos, egui::vec2(770., 230.));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(i), |ui| {
                        if ready[i] && !redraw { return; }
                        show(ui, egui::Id::new(i), &lanes, 0, 99_999, 100 + i64::from(redraw),
                            &[], 100., &Look::pane(), view, &[]);
                        ready[i] = view.complete_pass == Some(ctx.cumulative_pass_nr());
                    });
                }
            });
            super::end_frame();
        });
        assert_eq!((samples_read::take(), samples_read::take_copies()), (0, 0));
        if redraw { break; }
        watchdog.pause(|| format!("waiting for pictures {ready:?}"));
    }
    assert!(ready.iter().all(|done| *done));
    for view in views {
        let picture = view.shapes[0].as_ref().unwrap();
        assert!(picture.stream.is_some() && !picture.shapes.is_empty());
    }
}

// GRAPH pane rules: frame kept in view, playhead value, curves never at a wrong time.
// Driven through `show_select`, as the pane does.
struct PaneGraph {
    ctx: eframe::egui::Context,
    drawn: super::Drawn,
    lanes: Vec<Lane>,
    frame: i64,
    zoom: super::conveniences::ValueZoom,
    size: eframe::egui::Vec2,
}

impl PaneGraph {
    /// One marker, value = frame / 10 on X, frame on Y, −frame on Z, no samples in 500..=599.
    fn new() -> Self {
        let curve = |k: f64| {
            let run = |a: i64, b: i64| (a..=b).map(|f| [f as f64, f as f64 * k]).collect::<Vec<_>>();
            vec![run(0, 499), run(600, 3999)]
        };
        let lanes = [("X", 0.1), ("Y", 1.0), ("Z", -1.0)].into_iter()
            .map(|(letter, k)| Lane { letter: letter.into(), color: Color32::RED, runs: curve(k).into(), unit: "mm" })
            .collect();
        let mut drawn = super::Drawn::inline();
        drawn.set_names(vec!["LHEE".into()]);
        Self { ctx: Default::default(), drawn, lanes, frame: 2000, zoom: Default::default(), size: eframe::egui::vec2(800.0, 400.0) }
    }

    fn id() -> eframe::egui::Id { eframe::egui::Id::new("pane_graph") }

    fn pass(&mut self, events: Vec<eframe::egui::Event>) -> (Vec<eframe::egui::epaint::ClippedShape>, Option<i64>) {
        use eframe::egui;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)), events, ..Default::default() };
        let mut goto = None;
        let out = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                goto = super::show_select(ui, Self::id(), &self.lanes, 0, 3999, self.frame, &[(500, 599)], 100.0,
                    &super::Look::pane(), &mut self.drawn, &[], &mut None, Some(&mut self.zoom));
            });
        });
        (out.shapes, goto)
    }

    fn extent(&self) -> ViewRange { self.ctx.data(|d| d.get_temp(Self::id())).unwrap() }

    fn set_extent(&self, lo: f64, hi: f64) { self.ctx.data_mut(|d| d.insert_temp(Self::id(), ViewRange { lo, hi })); }

    fn at(&self, frame: f64) -> eframe::egui::Pos2 {
        let m = self.drawn.drew.maps[1].unwrap();
        eframe::egui::pos2(m.x(frame), m.bottom - 20.0)
    }

    fn wheel(&mut self, at: eframe::egui::Pos2, y: f32) {
        use eframe::egui::{Event, Modifiers, MouseWheelUnit};
        self.pass(vec![Event::PointerMoved(at)]);
        self.pass(vec![Event::MouseWheel { unit: MouseWheelUnit::Point, delta: eframe::egui::vec2(0.0, y), modifiers: Modifiers::NONE }]);
    }
}

#[test]
fn playhead_value_reads_the_source_sample() {
    let mut g = PaneGraph::new();
    // Whole take on 800 pt: most frames are thinned away. The value must not be.
    for frame in [1234, 1235, 2001] {
        g.frame = frame;
        let words = texts(&g.pass(vec![]).0);
        for want in [format!("{:.1} mm", frame as f64 * 0.1), format!("{frame}.0 mm"), format!("-{frame}.0 mm")] {
            assert!(words.contains(&want), "{want} is not in {words:?}");
        }
    }
}

#[test]
fn playhead_value_in_a_gap_is_a_dash() {
    let mut g = PaneGraph::new();
    g.frame = 550;
    assert_eq!(texts(&g.pass(vec![]).0).iter().filter(|t| *t == "—").count(), 3);
    g.frame = 499;
    assert_eq!(texts(&g.pass(vec![]).0).iter().filter(|t| *t == "—").count(), 0);
}

#[test]
fn playing_past_the_edge_pages_once_and_keeps_the_frame_visible() {
    let mut g = PaneGraph::new();
    g.frame = 1000;
    g.set_extent(999.5, 1099.5);
    g.pass(vec![]);
    let (mut pages, mut rebuilds, mut before) = (0, 0, g.extent());
    for frame in 1001..=1500 {
        g.frame = frame;
        g.pass(vec![]);
        let now = g.extent();
        assert!((now.lo..=now.hi).contains(&(frame as f64)), "frame {frame} left {now:?}");
        assert!((now.hi - now.lo - 100.0).abs() < 1e-9, "a page keeps the time scale");
        if now.lo != before.lo {
            pages += 1;
            assert!((frame as f64 - now.lo - 10.0).abs() < 1e-9, "10 % inside, on the side it came from");
        }
        assert!(matches!(g.drawn.drew.remade, 0 | 3));
        rebuilds += g.drawn.drew.remade / 3;
        before = now;
    }
    assert_eq!((pages, rebuilds), (5, 5), "1100, 1191, 1282, 1373, 1464");
    // Backwards: it comes in from the right.
    g.frame = before.lo as i64 - 1;
    g.pass(vec![]);
    assert!((g.extent().hi - g.frame as f64 - 10.0).abs() < 1e-9);
    // Both ends of the take stop the page.
    for (frame, edge) in [(3999, (3899.5, 3999.5)), (0, (-0.5, 99.5))] {
        g.frame = frame;
        g.pass(vec![]);
        let now = g.extent();
        assert_eq!((now.lo, now.hi), edge);
    }
}

#[test]
fn zoom_never_pushes_a_visible_frame_out() {
    use eframe::egui::{vec2, Event, Modifiers, PointerButton};
    let mut g = PaneGraph::new();
    g.frame = 300;
    g.pass(vec![]);
    for _ in 0..20 {
        g.wheel(g.at(g.extent().hi - 1.0), 200.0);
        let now = g.extent();
        assert!(now.lo <= 300.0 && now.hi >= 300.0, "wheel: {now:?}");
    }
    assert!(g.extent().hi - g.extent().lo < 20.0, "it still zooms in all the way");

    let mut g = PaneGraph::new();
    g.frame = 300;
    g.pass(vec![]);
    let from = g.at(3000.0);
    let press = |pressed| Event::PointerButton { pos: from, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    g.pass(vec![Event::PointerMoved(from), press(true)]);
    for step in 1..=10 {
        g.pass(vec![Event::PointerMoved(from + vec2(step as f32 * 15.0, 0.0))]);
        let now = g.extent();
        assert!(now.lo <= 300.0 && now.hi >= 300.0, "right drag: {now:?}");
    }
    assert!(g.extent().hi - g.extent().lo < 2000.0);
}

#[test]
fn pan_may_leave_the_frame_until_it_changes() {
    use eframe::egui::{vec2, Event, Modifiers, PointerButton};
    let mut g = PaneGraph::new();
    g.set_extent(1499.5, 2499.5);
    g.pass(vec![]);
    let from = g.at(2400.0);
    let press = |pressed| Event::PointerButton { pos: from, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
    g.pass(vec![Event::PointerMoved(from), press(true)]);
    g.pass(vec![Event::PointerMoved(from - vec2(600.0, 0.0))]);
    g.pass(vec![press(false)]);
    let panned = g.extent();
    assert!(panned.lo > 2000.0, "{panned:?}");
    for _ in 0..3 { g.pass(vec![]); }
    assert_eq!(g.extent().lo, panned.lo, "the same frame does not pull the view back");
    g.wheel(g.at(panned.lo + 10.0), 50.0);
    assert!(g.extent().lo > 2000.0, "zoom leaves a hidden frame hidden");
    g.frame = 2001;
    g.pass(vec![]);
    let now = g.extent();
    assert!((now.lo..=now.hi).contains(&2001.0), "{now:?}");
}

#[test]
fn two_plots_sharing_one_extent_paint_the_same_frame_x_in_one_pass() {
    use super::{conveniences::ValueZoom, input, follow, paint, Picture, Place};
    use eframe::egui::{self, pos2, vec2, Event, Id, Rect};
    let g = PaneGraph::new();
    let ctx = egui::Context::default();
    let extent = Id::new("shared");
    let cells = [0, 1].map(|at| Rect::from_min_size(pos2(10.0, 10.0 + 160.0 * at as f32), vec2(600.0, 150.0)));
    let look = super::Look::pane();
    let mut drawn = [super::Drawn::inline(), super::Drawn::inline()];
    let mut zoom = [ValueZoom::default(), ValueZoom::default()];
    let mut pass = |frame: i64, events: Vec<Event>| {
        let input_events = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 400.0))), events, ..Default::default() };
        let _ = ctx.run(input_events, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let places = cells.map(|rect| Place::new(rect, 1, 132.0, 64.0, 0.0));
                let done = [0, 1].map(|at| input(ui, extent, extent.with(("cell", at)), &places[at], Rect::NOTHING,
                    (0, 3999), Some(frame), None, Some(&mut zoom[at])));
                follow(ui.ctx(), extent, (0, 3999), frame);
                for at in [0, 1] {
                    paint(ui, &places[at], &done[at], &mut drawn[at], &Picture {
                        value_outside: false, flow: None,
                        extent, take: (0, 3999), frame, lanes: &g.lanes[at..=at], gaps: &[], turns: &[], look: &look, spans: &[],
                        range: Some(None), zoom: Some(&zoom[at]),
                    });
                }
            });
        });
        let [a, b] = drawn.each_ref().map(|d| d.drew.maps[0].unwrap());
        assert_eq!((a.lo, a.hi, a.x(1500.0)), (b.lo, b.hi, b.x(1500.0)));
        a
    };
    let before = pass(1000, vec![Event::PointerMoved(cells[1].center())]);
    // The pointer is in the lower plot: the upper one, painted first, must follow in that pass.
    let zoomed = pass(1000, vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 400.0), modifiers: egui::Modifiers::NONE }]);
    assert!(zoomed.hi - zoomed.lo < 0.6 * (before.hi - before.lo));
    let paged = pass(3500, vec![]);
    assert!(paged.lo > zoomed.lo && paged.hi > 3500.0);
}

#[test]
fn several_markers_show_the_picked_ones_value_and_combined_shows_three() {
    let mut g = PaneGraph::new();
    let other: Vec<Lane> = g.lanes.iter().map(|lane| Lane { runs: vec![vec![[2000.0, 7.25], [2001.0, 8.0]]].into(), ..lane.clone() }).collect();
    g.drawn.set_more(vec![other]);
    g.drawn.set_names(vec!["LHEE".into(), "RHEE".into()]);
    g.drawn.set_value_marker(1, false);
    g.pass(vec![]);
    assert_eq!(g.drawn.drew.values, vec![vec!["RHEE".to_string(), "7.2 mm".into()]; 3]);

    let axes = std::mem::take(&mut g.lanes);
    let mut sets = super::conveniences::combine([axes]);
    g.lanes = sets.next().unwrap();
    g.drawn = super::Drawn::inline();
    g.drawn.set_more(sets.collect());
    g.drawn.set_names(vec!["LHEE".into(); 3]);
    g.drawn.set_value_marker(0, true);
    g.pass(vec![]);
    assert_eq!(g.drawn.drew.values, [["X 200.0", "Y 2000.0", "Z -2000.0", "mm"]]);
}

#[test]
fn bundle_marker_cursor_matches_capture_at_half_steps() {
    use eframe::egui::{pos2, Event};
    for (raw, scale) in [(1.191625_f32, 1.0_f32), (-1.191625, 1.0), (1191.625, 0.001)] {
        let expected = tak_core::view_data::capture_xyz_mm([raw * scale; 3])[0];
        let sample = f64::from(raw) * (f64::from(scale) * 1000.0);
        for span in [0.2, 20.0] {
            let mut g = PaneGraph::new();
            g.set_extent(1990.0, 2010.0);
            g.lanes[1].runs = vec![vec![[1999.0, sample - span], [2000.0, sample], [2001.0, sample + span]]].into();
            g.pass(vec![]);
            let m = g.drawn.drew.maps[1].unwrap();
            for _ in 0..2 { g.pass(vec![Event::PointerMoved(pos2(m.x(2000.0), m.y(sample)))]); }
            assert_eq!(g.drawn.drew.hover_value, format!("  {expected:.2} mm · 2000"));
            if span < 1.0 { assert_eq!(g.drawn.drew.values[1], [format!("{expected:.2} mm")]); }
            assert_eq!(g.lanes[1].runs[0][1][1], sample);
        }
    }
}

#[test]
fn hover_tells_value_and_frame_of_the_spike_under_the_pointer() {
    use eframe::egui::{pos2, Event};
    let mut g = PaneGraph::new();
    let spike = 1700;
    for lane in &mut g.lanes {
        lane.runs = vec![(0..4000).map(|f| [f as f64, if f == spike { 40.0 } else { 0.0 }]).collect()].into();
    }
    g.pass(vec![]);
    let m = g.drawn.drew.maps[1].unwrap();
    for _ in 0..2 { g.pass(vec![Event::PointerMoved(pos2(m.x(spike as f64), m.y(38.0)))]); }
    assert_eq!(g.drawn.drew.hover_value, "  40.00 mm · 1700");
    // Zoomed in, between two samples: the nearer frame.
    g.set_extent(1689.5, 1709.5);
    g.pass(vec![]);
    let m = g.drawn.drew.maps[1].unwrap();
    for _ in 0..2 { g.pass(vec![Event::PointerMoved(pos2(m.x(1694.3), m.y(0.0)))]); }
    assert_eq!(g.drawn.drew.hover_value, "  0.00 mm · 1694");
}

#[test]
fn scrubbing_past_the_edge_stops_there_and_does_not_run_through_the_take() {
    use eframe::egui::{vec2, Event};
    let mut g = PaneGraph::new();
    g.set_extent(1499.5, 2499.5);
    g.pass(vec![]);
    let m = g.drawn.drew.maps[2].unwrap();
    let from = eframe::egui::pos2(m.x(2300.0), m.bottom + super::NAV_H / 2.0);
    let to = from + vec2(400.0, 0.0);
    g.pass(vec![Event::PointerMoved(from)]);
    g.pass(vec![graph_selection_button(from, true)]);
    g.pass(vec![Event::PointerMoved(to)]);
    for _ in 0..5 {
        g.frame = g.pass(vec![]).1.unwrap_or(g.frame);
        assert_eq!((g.frame, g.extent().lo), (2499, 1499.5));
    }
}

#[test]
fn a_narrow_pane_gives_its_whole_width_to_the_curves() {
    for (width, gutter) in [(240.0, 0.0), (480.0, super::GUTTER_W)] {
        let mut g = PaneGraph::new();
        g.size.x = width;
        let words = texts(&g.pass(vec![]).0);
        let m = g.drawn.drew.maps[0].unwrap();
        let margin = (width - m.width - gutter) / 2.0;
        assert!((m.left - margin - gutter).abs() < 0.01, "{width}: {m:?}");
        assert_eq!(words.contains(&"399.9 mm".to_string()), gutter > 0.0, "{words:?}");
    }
}

#[test]
fn stale_curve_moves_with_the_time_axis() {
    use super::{ShapesKey, LaneShapes};
    let peak = 2500.0;
    let mut g = promotion_graph(true);
    g.drawn = super::Drawn::inline();
    g.drawn.set_names(vec!["M".into()]);
    g.drawn.force_worker_mesh = true;
    for lane in &mut g.lanes {
        lane.runs = vec![(0..4000).map(|f| [f as f64, (100.0 - (f as f64 - peak).abs()).max(0.0)]).collect()].into();
    }
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while { g.render(vec![]); g.drawn.complete_pass != Some(g.ctx.cumulative_pass_nr() - 1) } {
        watchdog.pause(|| g.drawn.background_state());
    }
    let id = eframe::egui::Id::new("decoration_graph");
    let old = ViewRange::full(0, 3999);
    for (lo, hi) in [(2000.0, 3000.0), (1200.0, 2700.0), (-0.5, 3999.5)] {
        // A worker that never answers: the last exact picture has to follow the axis.
        let kept: Vec<ShapesKey> = g.drawn.shapes.iter().map(|s| s.as_ref().unwrap().key.clone()).collect();
        assert!(kept.iter().all(|key| key.x == (old.lo, old.hi)));
        let mut held = Vec::new();
        g.drawn.mesh_rx = kept.iter().map(|key| {
            let (tx, rx) = std::sync::mpsc::channel::<LaneShapes>();
            held.push(tx);
            Some((ShapesKey { x: (lo, hi), ..key.clone() }, rx))
        }).collect();
        g.ctx.data_mut(|d| d.insert_temp(id, ViewRange { lo, hi }));
        let (meshes, _) = g.render(vec![]);
        for li in 0..3 {
            let map = g.drawn.drew.maps[li].unwrap();
            let lane = g.drawn.shapes[li].as_ref().unwrap().key.lane;
            let top = meshes.iter().flat_map(|(_, mesh)| &mesh.vertices)
                .filter(|v| v.color == g.lanes[li].color && lane.contains(v.pos))
                .min_by(|a, b| a.pos.y.total_cmp(&b.pos.y)).expect("the curve is still painted").pos;
            assert!((top.x - map.x(peak)).abs() < 1.0, "lane {li}, {lo}–{hi}: peak at {}, axis says {}", top.x, map.x(peak));
        }
        drop(held);
    }
}

/// The view moves into a gap while a picture is being made: nothing polls it there.
#[test]
fn a_lane_without_values_in_view_waits_for_nothing() {
    let mut g = promotion_graph(true);
    g.drawn = super::Drawn::inline();
    g.drawn.set_names(vec!["M".into()]);
    g.drawn.force_worker_mesh = true;
    for lane in &mut g.lanes { lane.runs = vec![(0..2000).map(|f| [f as f64, f as f64]).collect()].into(); }
    let id = eframe::egui::Id::new("decoration_graph");
    g.ctx.data_mut(|d| d.insert_temp(id, ViewRange { lo: 0.0, hi: 100.0 }));
    g.render(vec![]);
    assert!(g.drawn.mesh_rx.iter().any(Option::is_some), "a picture is on its way");
    g.ctx.data_mut(|d| d.insert_temp(id, ViewRange { lo: 3000.0, hi: 3100.0 }));
    g.render(vec![]);
    assert!(g.drawn.mesh_rx.iter().all(Option::is_none) && g.drawn.mesh_ready.iter().all(Option::is_none));
}

#[test]
fn a_flag_hides_the_frame_numbers_it_would_cut() {
    use eframe::egui;
    let mut g = PaneGraph::new();
    let mut words = |range| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, g.size)), ..Default::default() };
        let mut range = range;
        texts(&g.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::show_select(ui, PaneGraph::id(), &g.lanes, 0, 3999, 100, &[], 100.0, &super::Look::pane(), &mut g.drawn, &[], &mut range, None);
            });
        }).shapes)
    };
    let has = |words: &[String], text: &str| words.iter().any(|w| w == text);
    assert!(has(&words(None), "1000"));
    let flagged = words(Some((1010, 3020)));
    assert!(!has(&flagged, "1000") && has(&flagged, "1010") && has(&flagged, "2000"), "{flagged:?}");
}

struct Flowing {
    ctx: eframe::egui::Context,
    drawn: super::Drawn,
    lanes: Vec<Lane>,
    frame: i64,
    last: i64,
    flow: super::Flow,
    zoom: super::conveniences::ValueZoom,
}
impl Flowing {
    fn new(lanes: Vec<Lane>, last: i64) -> Self {
        let mut drawn = super::Drawn { force_worker_mesh: true, ..Default::default() };
        drawn.set_names(vec!["M".into()]);
        Self { ctx: Default::default(), drawn, lanes, frame: 0, last, flow: super::Flow { rate: 100.0, speed: 0.0 }, zoom: Default::default() }
    }
    fn id() -> eframe::egui::Id { eframe::egui::Id::new("flowing") }
    fn set(&self, lo: f64, hi: f64) { self.ctx.data_mut(|d| d.insert_temp(Self::id(), ViewRange { lo, hi })); }
    fn extent(&self) -> ViewRange { self.ctx.data(|d| d.get_temp(Self::id())).unwrap_or(ViewRange::full(0, self.last)) }
    fn draw(&mut self) -> Vec<eframe::egui::epaint::ClippedShape> {
        use eframe::egui;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 330.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let place = super::Place::cell(ui.max_rect(), 0.0, self.lanes.len());
                let take = (0, self.last);
                let input = super::input(ui, Self::id(), Self::id(), &place, egui::Rect::NOTHING, take, Some(self.frame), None, Some(&mut self.zoom));
                super::follow(ui.ctx(), Self::id(), take, self.frame);
                super::paint(ui, &place, &input, &mut self.drawn, &super::Picture {
                    extent: Self::id(), take, frame: self.frame, lanes: &self.lanes, gaps: &[], turns: &[], look: &super::Look::pane(), spans: &[],
                    range: None, zoom: Some(&self.zoom), value_outside: true, flow: Some(self.flow),
                });
            });
        }).shapes
    }
    fn settle(&mut self) {
        let dog = crate::platform::work_queue::TestWatchdog::new();
        while { self.draw(); self.drawn.complete_pass != Some(self.ctx.cumulative_pass_nr() - 1) } { dog.pause(|| self.drawn.background_state()); }
    }
    /// Waits for what the workers make for this graph and leaves it for the next frame. So a test counts
    /// frames, not how busy the machine is.
    fn workers_done(&mut self) {
        fn wait<T>(rx: &mut std::sync::mpsc::Receiver<T>) {
            let made = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("a worker of the graph");
            let (tx, ready) = std::sync::mpsc::channel();
            tx.send(made).unwrap();
            *rx = ready;
        }
        if let Some((_, _, rx)) = &mut self.drawn.background_rx { wait(rx); }
        for (_, rx) in self.drawn.mesh_rx.iter_mut().flatten() { wait(rx); }
    }
    /// Curve vertices of that color, as frame and value on the axes shown now, inside the view.
    fn points(&self, shapes: &[eframe::egui::epaint::ClippedShape], li: usize, color: Color32) -> Vec<(f64, f64)> {
        let Some(map) = self.drawn.drew.maps.get(li).copied().flatten() else { return vec![] };
        let vr = self.extent();
        shapes.iter().filter_map(|s| if let eframe::egui::Shape::Mesh(m) = &s.shape { Some(m) } else { None }).flat_map(|m| &m.vertices)
            .filter(|v| v.color == color)
            .map(|v| (vr.lo + ((v.pos.x - map.left) / map.width) as f64 * (vr.hi - vr.lo),
                map.ylo + ((map.bottom - 3.0 - v.pos.y) / map.span) as f64 * (map.yhi - map.ylo)))
            .filter(|(f, _)| *f >= vr.lo && *f <= vr.hi).collect()
    }
}
fn lane_of(color: Color32, last: i64, f: impl Fn(i64) -> f64) -> Lane {
    Lane { letter: "E".into(), color, runs: vec![(0..=last).map(|i| [i as f64, f(i)]).collect()].into(), unit: "" }
}

/// A new filter while playing, raw curve shown: the raw curve sets the value range, so both pictures
/// have the same axes. `retarget_background` is what a cell calls (`State::prepare`).
#[test]
fn a_new_filter_result_shows_while_playing() {
    let mut bad = vec![];
    for (name, view, from) in [("whole take", None, 0), ("200 frames", Some((-0.5, 199.5)), 0), ("1000 frames", Some((-0.5, 999.5)), 0), ("200 frames, near the end of the take", Some((2099.5, 2299.5)), 2100)] {
        let last = 2999;
        let raw = lane_of(Color32::DARK_GRAY, last, |i| if i % 2 == 0 { 100.0 } else { -100.0 });
        let mut g = Flowing::new(vec![raw.clone()], last);
        g.drawn.push_more(vec![lane_of(Color32::YELLOW, last, |_| 50.0)]);
        if let Some((lo, hi)) = view { g.set(lo, hi); }
        g.frame = from;
        g.settle();
        let mean = |g: &Flowing, shapes: &[eframe::egui::epaint::ClippedShape]| {
            let p = g.points(shapes, 0, Color32::YELLOW);
            p.iter().map(|p| p.1).sum::<f64>() / p.len().max(1) as f64
        };
        let shapes = g.draw();
        assert!((mean(&g, &shapes) - 50.0).abs() < 3.0, "{name}: filter A at 50, painted {}", mean(&g, &shapes));
        g.flow.speed = 100.0;
        // Playing for 2.6 s already: past a page turn of the 200-frame view.
        for i in 0..156 { g.frame = from + i * 100 / 60; g.draw(); g.workers_done(); }
        let mut next = super::Drawn::default();
        next.push_more(vec![lane_of(Color32::YELLOW, last, |_| -50.0)]);
        g.drawn.retarget_background(next);
        // Playback at 60 Hz. Each frame gets what the workers made for the one before it.
        let mut wrong = 0;
        let mut fixed = None;
        for i in 0..240 {
            g.frame = from + 260 + (i * 100 / 60) as i64;
            let shapes = g.draw();
            if (mean(&g, &shapes) + 50.0).abs() < 3.0 { fixed.get_or_insert(i); } else { wrong += 1; }
            g.workers_done();
        }
        println!("{name}: old filter curve on screen in {wrong} of 240 playing frames, first right at {fixed:?}, view now {:?}", (g.extent().lo, g.extent().hi));
        g.flow.speed = 0.0;
        g.settle();
        let shapes = g.draw();
        println!("{name}: paused → {}", mean(&g, &shapes));
        if wrong >= 30 { bad.push(format!("{name}: the old filter's curve stayed for {wrong} of 240 frames")); }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Random play, seek, page, zoom, value zoom, speed, direction over straight lines with a gap:
/// every painted vertex has to lie on its line, on the axes shown.
#[test]
fn curves_lie_on_their_line_through_random_moves() {
    let last = 5999;
    let mut worst: f64 = 0.0;
    let mut seen = 0usize;
    for seed in 1..=60u64 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut n = move |k: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 16) % k };
        let line = |k: f64, c| Lane { letter: "Y".into(), color: c, unit: "mm",
            runs: vec![(0..2000).map(|f| [f as f64, f as f64 * k]).collect::<Vec<_>>(), (2300..=last).map(|f| [f as f64, f as f64 * k]).collect()].into() };
        let slopes = [1.0f64, -0.5];
        let colors = [Color32::RED, Color32::GREEN];
        let mut g = Flowing::new(vec![line(1.0, colors[0]), line(-0.5, colors[1])], last);
        g.frame = n(last as u64) as i64;
        let (mut speed, mut playing) = (1.0f64, false);
        for step in 0..250 {
            match n(24) {
                0 => { let w = 10.0 + n(400) as f64; let lo = (g.frame as f64 - w * 0.4).clamp(-0.5, last as f64 + 0.5 - w); g.set(lo, lo + w); }
                1 => g.set(-0.5, last as f64 + 0.5),
                2 => { let v = g.extent(); let w = ((v.hi - v.lo) * 0.7).max(10.0); g.set(v.lo, v.lo + w); }
                3 => g.frame = n(last as u64 + 1) as i64,
                4 => g.frame = [0, last, 1999, 2299, 2150][n(5) as usize],
                5 => playing = !playing,
                6 => speed = [0.1, 0.5, 1.0, 2.0, 8.0, -1.0, -8.0][n(7) as usize],
                7 => g.zoom.drag(n(2) as usize, [30.0, -30.0][n(2) as usize]),
                8 => g.zoom = Default::default(),
                _ => {}
            }
            if playing { g.frame = (g.frame + (speed * 1.7) as i64).rem_euclid(last + 1); }
            g.flow = super::Flow { rate: 100.0 * f64::max(speed.abs(), 1.0), speed: if playing { 100.0 * speed } else { 0.0 } };
            let shapes = g.draw();
            for li in 0..2 {
                let Some(map) = g.drawn.drew.maps.get(li).copied().flatten() else { continue };
                let key = g.drawn.shapes[li].as_ref().map(|s| (s.key.x, s.key.y));
                let Some(((klo, khi), (ylo, yhi, _))) = key else { continue };
                let v = g.extent();
                let stretch = ((khi - klo) / (v.hi - v.lo)).max((yhi - ylo) / (map.yhi - map.ylo)).max(1.0);
                let per_pt = (map.yhi - map.ylo) / map.span as f64;
                let per_x = (v.hi - v.lo) / map.width as f64 * slopes[li].abs();
                for (f, val) in g.points(&shapes, li, colors[li]) {
                    let off = (val - f * slopes[li]).abs() / (per_pt + per_x) / stretch;
                    seen += 1;
                    if off > worst { worst = off; }
                    assert!(off < 6.0, "seed {seed} step {step} lane {li}: frame {f:.2} drawn at {val:.2}, {off:.1} pt off (view {}..{}, picture of {klo}..{khi})", v.lo, v.hi);
                }
            }
            if n(3) == 0 { std::thread::sleep(std::time::Duration::from_millis(1)); }
        }
        // At rest: equal to a graph that was never anywhere else.
        g.flow.speed = 0.0;
        g.settle();
        let v = g.extent();
        let mut fresh = Flowing::new(g.lanes.clone(), last);
        fresh.frame = g.frame; fresh.flow = g.flow; fresh.zoom = g.zoom.clone();
        fresh.set(v.lo, v.hi);
        fresh.settle();
        assert_eq!(g.drawn.drew.ranges, fresh.drawn.drew.ranges, "seed {seed}: value scale at rest");
    }
    println!("checked {seen} vertices, worst {worst:.2} pt");
}

/// Value scale: prepared beyond the view against the exact extremes of the view.
#[test]
fn value_range_of_wide_curves_is_that_of_the_view() {
    let last = 9999;
    let f = |i: i64| ((i * 7919) % 1009) as f64 + if i % 700 == 0 { 5000.0 } else { 0.0 };
    let mut g = Flowing::new(vec![lane_of(Color32::RED, last, f)], last);
    let mut off = vec![];
    for (lo, hi) in [(99.5, 109.5), (690.3, 712.8), (500.0, 1500.0), (1400.5, 1410.5), (-0.5, 9999.5), (9989.5, 9999.5), (699.6, 709.6), (1000.2, 5000.7)] {
        g.set(lo, hi);
        g.frame = ((lo + hi) / 2.0) as i64;
        g.settle();
        let want = (0..=last).filter(|&i| i as f64 >= lo && i as f64 <= hi).map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        if g.drawn.drew.ranges[0] != want { off.push((lo, hi, g.drawn.drew.ranges[0], want)); }
    }
    assert!(off.is_empty(), "{off:?}");
}

/// Bytes held per lane: a long take, the closest zoom, 8 times speed.
#[test]
fn prepared_curves_are_bounded() {
    for last in [20_000, 400_000] {
        for (window, speed) in [(10.0, 0.0), (10.0, 100.0), (10.0, 800.0), (100.0, 800.0), (last as f64, 100.0)] {
            for dashed in [false, true] {
                let mut g = Flowing::new(vec![lane_of(Color32::RED, last, |i| (i as f64 * 0.7).sin())], last);
                if dashed { g.drawn.set_pair(Some(super::Pair { lanes: vec![lane_of(Color32::GREEN, last, |i| (i as f64 * 0.7).cos())], shown: [true, true] })); }
                let mid = last as f64 / 2.0;
                let lo = (mid - window / 2.0).max(-0.5);
                g.set(lo, lo + window);
                g.frame = mid as i64;
                g.flow = super::Flow { rate: f64::max(100.0, speed), speed };
                let dog = crate::platform::work_queue::TestWatchdog::new();
                while { g.draw(); g.drawn.shapes[0].is_none() || g.drawn.mesh_rx.iter().any(Option::is_some) } { dog.pause(|| "mesh".into()); }
                let s = g.drawn.shapes[0].as_ref().unwrap();
                let bytes: usize = s.shapes.iter().map(|s| if let eframe::egui::Shape::Mesh(m) = s { m.vertices.len() * 20 + m.indices.len() * 4 } else { 200 }).sum();
                
                let share = super::PICTURE_MEMORY / 2;
                assert!(bytes < share, "take {last}, window {window}, {speed} frames/s, dashed {dashed}: {bytes} bytes");
            }
        }
    }
}

/// Every page has another value scale, so no lane is ever finished: all still get their turn.
#[test]
fn lanes_that_always_want_a_new_picture_share_the_turns() {
    let last = 200_000;
    let lanes = (0..12).map(|k| lane_of(Color32::RED, last, move |i| (i as f64 * 0.37 + k as f64).sin() * (1.0 + (i / 9) as f64 * 0.01))).collect();
    let mut g = Flowing::new(lanes, last);
    g.set(-0.5, 9.5);
    g.settle();
    g.flow = super::Flow { rate: 100.0, speed: 800.0 };
    let mut turns = [0; 12];
    let mut had = vec![None; 12];
    for step in 0..400i64 {
        g.frame = step * 13;
        super::start_frame((1000.0 + step as f64 / 60.0).to_bits());
        g.draw();
        super::end_frame();
        let mut new = 0;
        for li in 0..12 {
            let now = g.drawn.shapes[li].as_ref().map(|m| m.key.x);
            if now != had[li] { had[li] = now; turns[li] += 1; new += usize::from(step > 0); }
        }
        assert!(new <= 1, "one lane per frame");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let (least, most) = (turns.iter().min().unwrap(), turns.iter().max().unwrap());
    assert!(*least > 5 && least * 3 >= *most, "{turns:?}");
}

/// Two panes of 24 lanes at 8 times speed with a dashed second file: bytes and the longest wait of a lane.
#[test]
fn budget_and_turns_of_48_lanes_in_two_views() {
    for dashed in [false, true] {
        let last = 100_000;
        let wave = move |k: usize, c| lane_of(c, last, move |i| (i as f64 * 0.7 + k as f64).sin() * (1.0 + (i / 11) as f64 * 0.01));
        let mut panes: Vec<Flowing> = (0..2).map(|p| {
            let mut g = Flowing::new((0..24).map(|k| wave(k + 24 * p, Color32::RED)).collect(), last);
            if dashed { g.drawn.set_pair(Some(super::Pair { lanes: (0..24).map(|k| wave(k, Color32::GREEN)).collect(), shown: [true, true] })); }
            g.set(-0.5, 9.5);
            g.flow = super::Flow { rate: 800.0, speed: 800.0 };
            g
        }).collect();
        let (mut most, mut cut, mut blank, mut slow) = (0usize, 0usize, 0usize, 0.0f64);
        let mut since = vec![0i64; 48];
        let mut had = vec![None; 48];
        let mut wait = 0i64;
        for step in 0..500i64 {
            let begin = std::time::Instant::now();
            super::start_frame((1000.0 + step as f64 / 60.0).to_bits());
            for (p, g) in panes.iter_mut().enumerate() {
                g.frame = step * 13;
                g.draw();
                let v = g.extent();
                for li in 0..24 {
                    let s = g.drawn.shapes.get(li).and_then(Option::as_ref);
                    let now = s.map(|m| m.key.x);
                    let at = p * 24 + li;
                    if now != had[at] { had[at] = now; since[at] = step; }
                    wait = wait.max(step - since[at]);
                    if let Some(s) = s {
                        // Made for a view: at least that view is in it.
                        if s.reach.0 > s.key.x.0.max(0.0) || s.reach.1 < s.key.x.1.min(last as f64) { cut += 1; }
                        if step > 100 && super::covered(s.reach, &v, (0, last)) < 0.01 { blank += 1; }
                    }
                }
            }
            super::end_frame();
            most = most.max(panes.iter().map(|g| g.drawn.held()).sum());
            let took = begin.elapsed();
            slow = slow.max(took.as_secs_f64() * 1000.0);
            std::thread::sleep(std::time::Duration::from_micros(16_600).saturating_sub(took));
        }
        assert!(most <= super::PICTURE_MEMORY, "dashed {dashed}: {} MB", most / 1_000_000);
        assert!(wait <= 60 && blank == 0, "dashed {dashed}: longest wait {wait} frames, {blank} blank, slowest draw {slow:.1} ms");
        assert!(cut == 0);
    }
}

/// Cells enlarged one after the other: the hidden ones count too.
#[test]
fn budget_of_cells_shown_alone_in_turn() {
    let last = 100_000;
    let mut kept: Vec<Flowing> = vec![];
    for n in 0..8 {
        let mut g = Flowing::new((0..3).map(|k| lane_of(Color32::RED, last, move |i| (i as f64 * 0.7 + k as f64).sin())).collect(), last);
        g.drawn.set_pair(Some(super::Pair { lanes: (0..3).map(|k| lane_of(Color32::GREEN, last, move |i| (i as f64 * 0.7 + k as f64).cos())).collect(), shown: [true, true] }));
        g.set(5000.0, 5010.0); g.frame = 5005;
        g.flow = super::Flow { rate: 800.0, speed: 800.0 };
        for step in 0..150 {
            super::start_frame((2000.0 + n as f64 * 10.0 + step as f64 / 60.0).to_bits());
            g.draw();
            for hidden in &mut kept { hidden.drawn.rest(); }
            super::end_frame();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        kept.push(g);
        let held = kept.iter().map(|g| g.drawn.held()).sum::<usize>();
        assert!(held <= super::PICTURE_MEMORY, "{} cells visited: {} MB held", n + 1, held / 1_000_000);
    }
}
