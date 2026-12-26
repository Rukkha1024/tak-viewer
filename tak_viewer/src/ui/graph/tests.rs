#[test]
fn overlay_review_fragmented_curves_have_a_pixel_bound_without_bridging_gaps() {
    use super::*;
    let cols = 150;
    let lane = Lane {
        letter: "X".into(),
        color: Color32::WHITE,
        unit: "mm",
        runs: (0..90_000).map(|i| vec![[2.0 * i as f64, (i % 103) as f64]]).collect::<Vec<_>>().into(),
    };
    let range = ViewRange::full(0, 180_000);
    let thinned = thin(&lane, &range, cols);
    assert_eq!((thinned.lo, thinned.hi), (0.0, 102.0));
    assert!(thinned.runs.iter().all(|run| run.len() == 1), "gaps must not become solid lines");
    assert!(thinned.runs.iter().map(Vec::len).sum::<usize>() <= 4 * (cols + 2));
    let gaps: Vec<_> = (1..180_000).step_by(2).map(|f| (f, f)).collect();
    let plot = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(150.0, 60.0));
    let mut marks = Vec::new();
    super::nav_gap_spans(&gaps, range, plot, |a, b| marks.push((a, b)));
    assert_eq!(marks, vec![(0.0, 150.0)]);
}
use super::{
    conveniences, covered, end_frame, follow, input, nice_step, paint, show_select, start_frame,
    theme, thin, Drawn, Flow, Lane, LaneShapes, Look, Pair, Picture, Place, ShapesKey, ViewRange,
    FRAME_WORK, GUTTER_W, NAV_H, PICTURE_MEMORY,
};
use eframe::egui::Color32;

mod selection;
mod pane;

struct DecorationGraph {
    ctx: eframe::egui::Context,
    drawn: super::Drawn,
    lanes: Vec<Lane>,
    textures: crate::pictures::soft_render::Textures,
    size: eframe::egui::Vec2,
    offset: eframe::egui::Vec2,
    clip: Option<eframe::egui::Rect>,
    look: super::Look,
    lane_h: f32,
    frame: i64,
    gaps: Vec<(i64, i64)>,
    spans: Vec<super::Span>,
    enabled: bool,
    opacity: f32,
    pass: u64,
    sizing: bool,
    invisible: bool,
    discard_first: bool,
    skipped_passes: usize,
    allocated: eframe::egui::Vec2,
    goto: Option<i64>,
}

impl DecorationGraph {
    fn new(uncached: bool) -> Self {
        let mut drawn = four_markers();
        drawn.set_names(vec!["M".into(), "N".into(), "P".into(), "Q".into()]);
        drawn.decorations.force_uncached = uncached;
        Self {
            ctx: Default::default(), drawn, lanes: flat(Color32::RED, 1.0), textures: Default::default(),
            size: eframe::egui::vec2(420.0, 260.0), offset: eframe::egui::Vec2::ZERO, clip: None,
            look: super::Look::pane(), lane_h: 60.0, frame: 100, gaps: vec![], spans: vec![],
            enabled: true, opacity: 1.0, pass: 0,
            sizing: false, invisible: false, discard_first: false, skipped_passes: 0,
            allocated: eframe::egui::Vec2::ZERO, goto: None,
        }
    }

    fn render(&mut self, events: Vec<eframe::egui::Event>) -> (Vec<(eframe::egui::Rect, eframe::egui::Mesh)>, eframe::egui::ColorImage) {
        use crate::app::input::key_focus::{self, Target};
        use eframe::egui;
        let ctx = self.ctx.clone();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.pass as f64), events, focused: true, ..Default::default()
        };
        super::start_frame(self.pass, None);
        self.pass += 1;
        let out = ctx.run(input, |ctx| {
            key_focus::begin_frame(ctx, false, Target::Markers(0));
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = egui::Rect::from_min_max(ui.max_rect().min + self.offset, ui.max_rect().max);
                let mut builder = egui::UiBuilder::new().max_rect(rect);
                if self.sizing { builder = builder.sizing_pass(); }
                if self.invisible || self.sizing { builder = builder.invisible(); }
                let mut child = ui.new_child(builder);
                child.set_clip_rect(ui.clip_rect().intersect(self.clip.unwrap_or(ui.clip_rect())));
                if !self.enabled { child.disable(); }
                child.set_opacity(self.opacity);
                key_focus::region(&child, rect, Target::Markers(0));
                if self.discard_first && ctx.output(|output| output.num_completed_passes) == 0 {
                    ctx.request_discard("graph test discarded measurement pass");
                    assert!(ctx.will_discard());
                }
                let skip = self.sizing || !child.is_visible() || ctx.will_discard();
                let cache_state = |drawn: &super::Drawn| (drawn.key, drawn.version, drawn.lanes.len(),
                    drawn.shapes.len(), drawn.hover_shapes.len(), drawn.decorations.builds);
                let before = cache_state(&self.drawn);
                let atlas = self.drawn.decorations.atlas.clone();
                self.goto = super::show(&mut child, egui::Id::new("decoration_graph"), &self.lanes, 0, 3999,
                    self.frame, &self.gaps, self.lane_h, &self.look, Some(&mut self.drawn), &self.spans);
                self.allocated = child.min_rect().size();
                if skip {
                    self.skipped_passes += 1;
                    assert_eq!(cache_state(&self.drawn), before, "a skipped pass must not build or replace curve/decor caches");
                    assert!(atlas.ptr_eq(&self.drawn.decorations.atlas));
                }
            });
            key_focus::finish_frame(ctx);
        });
        super::end_frame();
        self.textures.set(&out.textures_delta);
        let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
        let geometry = primitives.iter().map(|primitive| match &primitive.primitive {
            egui::epaint::Primitive::Mesh(mesh) => (primitive.clip_rect, mesh.clone()),
            _ => panic!("graph must not add a backend-specific callback"),
        }).collect();
        let size = [(self.size.x * out.pixels_per_point).round() as usize, (self.size.y * out.pixels_per_point).round() as usize];
        let image = crate::pictures::soft_render::paint(&primitives, &self.textures, size, out.pixels_per_point, Color32::BLACK);
        (geometry, image)
    }
}

fn promotion_graph(immediate: bool) -> DecorationGraph {
    let mut graph = DecorationGraph::new(false);
    graph.drawn = super::Drawn::default();
    graph.drawn.force_immediate_mesh = immediate;
    graph.drawn.set_names(vec!["M".into()]);
    graph.lanes = (0..3).map(|axis| {
        let value = |frame: i64| (frame as f64 * 0.013).sin() * (axis + 1) as f64;
        Lane {
            letter: ["X", "Y", "Z"][axis].into(),
            color: Color32::from_rgba_unmultiplied(210, 70 + axis as u8 * 50, 35, 173),
            runs: vec![
                (0..40).map(|f| [f as f64, value(f)]).collect(),
                vec![[66.0, value(66)]],
                (100..4000).map(|f| [f as f64, value(f)]).collect(),
            ].into(), unit: "mm",
        }
    }).collect();
    graph.drawn.set_pair(Some(super::Pair { lanes: flat(Color32::GREEN, -1.5), shown: [true, true] }));
    graph
}

#[test]
fn worker_geometry_and_owned_frame_copies_match_reference_pixels() {
    let mut reference = promotion_graph(true);
    let mut worker = promotion_graph(true);
    worker.drawn.force_worker_mesh = true;
    worker.pass = 1_000_000;
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let (a, b) = loop {
        let a = reference.render(vec![]);
        let b = worker.render(vec![]);
        if worker.drawn.complete_pass == Some(worker.ctx.cumulative_pass_nr() - 1) {
            break (a, b);
        }
        watchdog.pause(|| format!("worker must publish every lane. {}", worker.drawn.background_state()));
    };
    assert_eq!(a.0,b.0,"worker tessellation preserves every vertex and index");
    assert_eq!(a.1.pixels,b.1.pixels,"queued owned copies preserve exact pixels");
    let ready = worker.drawn.shapes.iter().filter(|s| s.is_some()).count() == 3
        && worker.drawn.mesh_rx.iter().all(Option::is_none);
    assert!(ready, "worker must publish every lane");
    for _ in 0..5 {
        let a=reference.render(vec![]);let b=worker.render(vec![]);
        assert_eq!(a.0,b.0);assert_eq!(a.1.pixels,b.1.pixels);
    }
}

#[test]
fn painter_clipping_matches_coarse_culling_for_graph_pixels() {
    let mut culled = promotion_graph(true);
    let mut clipped = promotion_graph(true);
    clipped.ctx.tessellation_options_mut(|o| o.coarse_tessellation_culling = false);
    let clip = eframe::egui::Rect::from_min_max(eframe::egui::pos2(30.0, 20.0), eframe::egui::pos2(250.0, 140.0));
    culled.clip = Some(clip);
    clipped.clip = Some(clip);
    for _ in 0..3 {
        let (_, a) = culled.render(vec![]);
        let (_, b) = clipped.render(vec![]);
        assert_eq!(a.pixels, b.pixels, "painter clip preserves graph pixels");
    }
}

#[test]
fn geometry_publication_obeys_wall_clock_budget_across_views() {
    let frame=0x123456;
    super::start_frame(frame,Some(100));
    super::WORK.with(|w| {let mut state=w.get();state.started=Some(std::time::Instant::now()-std::time::Duration::from_millis(5));w.set(state);});
    assert!(!super::claim_geometry_publication((0, 0), 0.0, false));
    super::start_frame(frame,Some(100));
    assert!(!super::claim_geometry_publication((0, 0), 0.0, false),"a second layout pass cannot reset the wall budget");
    super::start_frame(frame+1,Some(100));
    assert!(super::claim_geometry_publication((0, 0), 0.0, false));super::end_frame();
}

/// 48 lanes that always want a new picture, asked in drawing order as `paint` does.
#[test]
fn every_lane_gets_its_turn_and_one_without_a_curve_goes_first() {
    let mut since = vec![0.0; 48];
    let mut turns = vec![0; 48];
    for frame in 0..490u64 {
        let now = frame as f64;
        super::start_frame(now.to_bits(), Some(100));
        let mut published = 0;
        for li in 0..48 {
            if super::claim_geometry_publication((7, li), since[li], false) {
                super::mark_geometry_published();
                since[li] = now;
                turns[li] += 1;
                published += 1;
            }
        }
        assert!(published <= 1, "one per frame");
        super::end_frame();
    }
    assert!(turns.iter().all(|&n| n >= 9), "{turns:?}");
    // The newest wait, but nothing on screen: next.
    let ask = |frame: f64| {
        super::start_frame(frame.to_bits(), Some(100));
        let got: Vec<_> = (0..3).filter(|&li| {
            let ok = super::claim_geometry_publication((8, li), 600.0 + li as f64 * 0.1, li == 2);
            if ok { super::mark_geometry_published(); }
            ok
        }).collect();
        super::end_frame();
        got
    };
    ask(700.0);
    assert_eq!(ask(701.0), [2]);
}

/// Curves prepared beyond the view look the same in it and cost no more to paint.
#[test]
fn pieces_of_a_long_curve_keep_every_triangle_and_paint_only_the_ones_in_view() {
    use eframe::egui::{self, pos2, Shape, Stroke};
    let lane = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0));
    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: false, ..Default::default() };
    let mut tess = egui::epaint::Tessellator::new(1.0, options, [1, 1], vec![]);
    let mut mesh = egui::Mesh::default();
    tess.tessellate_shape(Shape::line((0..800).map(|x| pos2(x as f32 - 200.0, 25.0 + (x % 7) as f32)).collect(), Stroke::new(1.5_f32, Color32::RED)), &mut mesh);
    let key = super::ShapesKey { data: 0, version: 0, lane, x: (0.0, 10.0), y: (0.0, 1.0, 0.0), shown: [true; 3], clip: lane, pixels_per_point: 1.0, options, untinted: true };
    let triangles = |shapes: &[Shape]| {
        let mut all: Vec<_> = shapes.iter().flat_map(|s| match s { Shape::Mesh(m) => m.indices.chunks(3).map(|t| {
            t.iter().map(|&i| { let v = m.vertices[i as usize]; (v.pos.x.to_bits(), v.pos.y.to_bits(), v.color.to_array()) }).collect::<Vec<_>>()
        }).collect::<Vec<_>>(), _ => vec![] }).collect();
        all.sort();
        all
    };
    let whole = vec![Shape::mesh(mesh)];
    let mut cut = super::LaneShapes { key, reach: (-20.0, 60.0), spare: f64::INFINITY, held: Default::default(), shapes: std::sync::Arc::new(whole.clone()), ends: Default::default(), stream: None, promote_after: None, drew: Default::default() };
    cut.tile(8.0);
    assert!(cut.shapes.len() > 4, "{}", cut.shapes.len());
    assert_eq!(triangles(&cut.shapes), triangles(&whole));
    let ctx = egui::Context::default();
    let out = ctx.run(Default::default(), |ctx| cut.paint(&ctx.debug_painter(), None));
    assert!(out.shapes.len() <= 3, "{} of {} pieces", out.shapes.len(), cut.shapes.len());
}

#[test]
fn wide_curves_last_until_every_lane_had_a_turn() {
    let vr = super::ViewRange { lo: 999.5, hi: 1009.5 };
    let flow = super::Flow { rate: 100.0, speed: 100.0 };
    let wide = super::Wide::new(vr, 200, flow, (0, 5000));
    assert!((wide.range.hi - wide.range.lo) / wide.cols as f64 - 10.0 / 200.0 < 1e-12, "the same columns");
    // 1.5 s from new curves to the next ones.
    let mut now = 0.0;
    while { let at = super::ViewRange { lo: vr.lo + now, hi: vr.hi + now }; super::Wide::new(at, 200, flow, (0, 5000)).enough((wide.range.lo, wide.range.hi), f64::INFINITY) } { now += 1.0; }
    assert!((140.0..200.0).contains(&now), "{now}");
    // Backwards the other way; at the ends of the take nothing more is asked for.
    let back = super::Wide::new(vr, 200, super::Flow { rate: 100.0, speed: -100.0 }, (0, 5000));
    assert!(vr.lo - back.range.lo > back.range.hi - vr.hi);
    let end = super::Wide::new(super::ViewRange { lo: 4990.5, hi: 5000.5 }, 200, flow, (0, 5000));
    assert!(end.enough((4900.0, 5001.0), f64::INFINITY));
}

#[test]
fn worker_publication_is_shared_across_views_and_layout_passes() {
    let frame = 0x654321;
    super::start_frame(frame, Some(100));
    assert!(super::claim_geometry_publication((0, 0), 0.0, false));
    // A pending receiver does not consume the slot until a mesh actually arrives.
    assert!(super::claim_geometry_publication((0, 0), 0.0, false));
    super::mark_geometry_published();
    assert!(!super::claim_geometry_publication((0, 0), 0.0, false));
    super::end_frame();
    assert!(super::claim_geometry_publication((0, 0), 0.0, false), "standalone graph render is unlimited");
    super::start_frame(frame, Some(100));
    assert!(!super::claim_geometry_publication((0, 0), 0.0, false), "another sizing pass shares the slot");
    super::start_frame(frame + 1, Some(100));
    assert!(super::claim_geometry_publication((0, 0), 0.0, false), "next frame gets a new slot");
    super::end_frame();
}

#[test]
fn pending_mesh_keeps_screenshot_waiting_until_a_later_frame() {
    let frame = 0x765432;
    super::start_frame(frame, None);
    super::mark_geometry_pending();
    super::end_frame();
    assert!(super::start_frame(frame + 1, None));
    super::end_frame();
    assert!(!super::start_frame(frame + 2, None));
    super::end_frame();
}

fn pending_promotions(graph: &DecorationGraph) -> usize {
    graph.drawn.shapes.iter().filter(|lane| lane.as_ref().is_some_and(|lane| lane.promote_after.is_some())).count()
}

#[test]
fn first_full_paths_and_bounded_promotions_match_immediate_mesh_geometry_and_pixels() {
    let mut delayed = promotion_graph(false);
    let mut reference = promotion_graph(true);
    let mut version = None;
    let mut points = Vec::new();
    for frame in 0..5 {
        for graph in [&mut delayed, &mut reference] {
            graph.frame = 100 + frame;
            if frame == 1 { graph.drawn.set_hover_force(Some(0)); }
            if frame == 4 { graph.drawn.set_hover_force(None); }
        }
        let a = delayed.render(vec![]);
        let b = reference.render(vec![]);
        assert_eq!(a.0, b.0, "first/full/promoted triangles must remain exact at frame {frame}");
        assert_eq!(a.1.pixels, b.1.pixels, "first/full/promoted pixels must remain exact at frame {frame}");
        assert_eq!(delayed.drawn.drew.solid, 9, "every run and dot is present on the first frame too");
        assert_eq!(pending_promotions(&delayed), 3usize.saturating_sub(frame as usize));
        if frame == 0 {
            assert!(delayed.drawn.shapes.iter().all(|lane| lane.as_ref().unwrap().shapes.iter().any(|shape| matches!(shape, eframe::egui::Shape::Path(_)))));
            version = Some(delayed.drawn.version);
            points = delayed.drawn.lanes.iter().flat_map(|lane| lane.runs.iter()).map(|run| run.as_ptr()).collect();
        } else {
            assert_eq!(delayed.drawn.version, version.unwrap(), "promotion must not rebuild or rethin source lanes");
            assert_eq!(delayed.drawn.lanes.iter().flat_map(|lane| lane.runs.iter()).map(|run| run.as_ptr()).collect::<Vec<_>>(), points);
            assert_eq!(delayed.drawn.drew.remade, 0);
        }
        if matches!(frame, 2 | 3) { assert_eq!(delayed.drawn.drew.hover_made, 0, "promotion must retain hover caches"); }
    }
}

#[test]
fn multiple_marker_and_device_overlay_promotions_preserve_all_geometry_and_pixels() {
    for curves in [2, 8] {
        let mut delayed = promotion_graph(false);
        let mut reference = promotion_graph(false);
        for graph in [&mut delayed, &mut reference] {
            for k in 1..curves {
                let mut lanes = graph.lanes.clone();
                for lane in &mut lanes {
                    lane.color = lane.color.gamma_multiply(if k % 2 == 0 { 0.22 } else { 0.7 });
                }
                graph.drawn.push_more(lanes);
            }
        }
        for frame in 0..8 {
            for graph in [&mut delayed, &mut reference] {
                if frame == 5 {graph.enabled=false;}
                if frame == 6 {graph.enabled=true;graph.opacity=0.55;}
                if frame == 7 {graph.opacity=1.0;}
            }
            // Keep the comparison graph on its complete compact first-frame paths.
            reference.pass = 0;
            let b = reference.render(vec![]);
            delayed.frame = reference.frame;
            let a = delayed.render(vec![]);
            assert!(a.0 == b.0, "geometry: curves={curves}, frame={frame}");
            assert!(a.1.pixels == b.1.pixels, "pixels: curves={curves}, frame={frame}");
            if frame < 5 {assert_eq!(pending_promotions(&delayed), 3usize.saturating_sub(frame));}
        }
    }
}

#[test]
fn single_marker_tint_uses_prior_mesh_before_first_paint_and_on_tint_change() {
    use eframe::egui::{pos2, Rect};
    for (enabled, opacity) in [(false, 1.0), (true, 0.55), (false, 0.55)] {
        for tint_on_first_frame in [false, true] {
            let mut delayed = promotion_graph(false);
            let mut reference = promotion_graph(true);
            for graph in [&mut delayed, &mut reference] {
                graph.ctx.set_pixels_per_point(1.5);
                graph.clip = Some(Rect::from_min_max(pos2(24.25, 31.5), pos2(370.5, 220.25)));
            }
            if !tint_on_first_frame {
                let a = delayed.render(vec![]);
                let b = reference.render(vec![]);
                assert_eq!(a.0, b.0); assert_eq!(a.1.pixels, b.1.pixels);
                assert_eq!(pending_promotions(&delayed), 3);
            }
            for graph in [&mut delayed, &mut reference] { graph.enabled = enabled; graph.opacity = opacity; }
            let a = delayed.render(vec![]);
            let b = reference.render(vec![]);
            assert_eq!(a.0, b.0, "AA triangles/colours must preserve the previous tint order");
            assert_eq!(a.1.pixels, b.1.pixels, "AA pixels must preserve the previous tint order");
            assert_eq!(pending_promotions(&delayed), 0, "non-normal painters must use the prior mesh before painting");
        }
    }
}

#[test]
fn promotion_is_one_lane_globally_per_application_frame_including_repeated_passes() {
    let mut a = promotion_graph(false);
    let mut b = promotion_graph(false);
    for graph in [&mut a, &mut b] { graph.pass = 50_000; graph.render(vec![]); }
    assert_eq!(pending_promotions(&a) + pending_promotions(&b), 6);
    for graph in [&mut a, &mut b] { graph.pass = 50_000; graph.render(vec![]); }
    assert_eq!(pending_promotions(&a) + pending_promotions(&b), 6, "a second sizing/layout pass must not promote first-frame paths");
    for graph in [&mut a, &mut b] { graph.pass = 50_001; graph.render(vec![]); }
    assert_eq!(pending_promotions(&a) + pending_promotions(&b), 5);
    for graph in [&mut b, &mut a] { graph.pass = 50_001; graph.render(vec![]); }
    assert_eq!(pending_promotions(&a) + pending_promotions(&b), 5, "all views and passes share one promotion allowance");
    for graph in [&mut b, &mut a] { graph.pass = 50_002; graph.render(vec![]); }
    assert_eq!((pending_promotions(&a), pending_promotions(&b)), (2, 2));
}

#[test]
fn changed_curve_keys_cancel_old_promotion_eligibility() {
    use eframe::egui::{self, pos2, Rect};
    let mut graph = promotion_graph(false);
    graph.pass = 60_000; graph.render(vec![]);
    graph.pass = 60_001; graph.render(vec![]);
    assert_eq!(pending_promotions(&graph), 2);
    for change in 0..3 {
        // Invalidate within the current application frame: every new lane must remain
        // complete compact paths, even if its old incarnation was already promoted.
        graph.pass -= 1;
        match change {
            0 => graph.ctx.data_mut(|data| data.insert_temp(egui::Id::new("decoration_graph"), ViewRange { lo: 20.25, hi: 3000.75 })),
            1 => graph.clip = Some(Rect::from_min_max(pos2(24.25, 31.5), pos2(370.5, 220.25))),
            2 => graph.ctx.set_pixels_per_point(1.5),
            _ => unreachable!(),
        }
        graph.render(vec![]);
        assert_eq!(pending_promotions(&graph), 3, "new key must reset eligibility at change {change}");
        let keys: Vec<_> = graph.drawn.shapes.iter().map(|lane| lane.as_ref().unwrap().key.clone()).collect();
        graph.render(vec![]);
        let next_keys: Vec<_> = graph.drawn.shapes.iter().map(|lane| lane.as_ref().unwrap().key.clone()).collect();
        if keys != next_keys {
            // egui can apply DPI/viewport geometry over consecutive frames. Each actual
            // key change starts a fresh complete Path frame, rather than promoting stale points.
            assert_eq!(pending_promotions(&graph), 3, "a second geometry change must reset every lane: change {change}");
            graph.render(vec![]);
            assert!(graph.drawn.shapes.iter().zip(&next_keys).all(|(lane, key)| lane.as_ref().unwrap().key == *key),
                "the following frame must exercise stable keys: change {change}");
        }
        assert_eq!(pending_promotions(&graph), 2, "one stable later frame promotes exactly one lane: change {change}");
    }
}

#[test]
fn decoration_cache_matches_forced_uncached_geometry_pixels_and_all_key_changes() {
    use eframe::egui::{self, pos2, vec2, Rect};
    let mut cached = DecorationGraph::new(false);
    let mut uncached = DecorationGraph::new(true);
    let mut previous_pixels = Vec::new();
    for case in 0..19 {
        let before = cached.drawn.decorations.builds;
        for graph in [&mut cached, &mut uncached] {
            match case {
                0 | 1 => {},
                2 => graph.frame = 600,
                3 => {
                    graph.spans = vec![super::Span { start: 120, end: 800, picked: true }];
                    graph.look.selection = Some((400, 700)); graph.gaps = vec![(50, 100), (1500, 1800)];
                }
                4 => graph.look.watermark = Color32::from_white_alpha(55),
                5 => { graph.lane_h = 45.0; graph.look.tag_w = 73.5; },
                6 => { graph.size.x = 390.375; graph.offset = vec2(5.125, 9.375); },
                7 => graph.clip = Some(Rect::from_min_max(pos2(24.0, 31.0), pos2(370.0, 220.0))),
                8 => graph.ctx.data_mut(|data| data.insert_temp(egui::Id::new("decoration_graph"), ViewRange { lo: 25.0, hi: 3000.0 })),
                9 => { graph.lanes[0].letter = "changed".into(); graph.lanes[0].unit = "cm"; },
                10 => graph.drawn.set_more(vec![flat(Color32::BLUE, 130.25)]),
                11 => { graph.look.values = false; graph.look.nav_bg = Color32::from_rgb(4, 8, 12); },
                12 => graph.ctx.set_pixels_per_point(1.5),
                13 => graph.ctx.tessellation_options_mut(|options| options.feathering = false),
                14 => {
                    let mut fonts = egui::FontDefinitions::default();
                    fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().reverse();
                    graph.ctx.set_fonts(fonts);
                }
                15 => graph.ctx.set_fonts(egui::FontDefinitions::default()),
                16 => { graph.enabled = false; graph.opacity = 0.55; },
                17 => { graph.enabled = true; graph.opacity = 1.0; graph.drawn.set_hover_force(Some(1)); },
                18 => { graph.drawn.set_pair(None); graph.drawn.set_more_pairs(vec![]); },
                _ => unreachable!(),
            }
        }
        let a = cached.render(vec![]);
        let b = uncached.render(vec![]);
        assert_eq!(a.0, b.0, "cached and freshly generated ordered triangles differ at case {case}");
        assert_eq!(a.1.pixels, b.1.pixels, "cached and freshly generated pixels differ at case {case}");
        if matches!(case, 1 | 2 | 3 | 16 | 17) {
            assert_eq!(cached.drawn.decorations.builds, before, "dynamic layers/tint must not rebuild static decorations: case {case}");
        } else {
            assert!(cached.drawn.decorations.builds > before, "changed decoration input must invalidate its cache: case {case}");
        }
        if matches!(case, 2 | 3 | 16 | 17) {
            assert_ne!(a.1.pixels, previous_pixels, "dynamic layer must still change the picture: case {case}");
        }
        previous_pixels = a.1.pixels;
    }
}

#[test]
fn sizing_and_invisible_graph_passes_keep_layout_and_range_without_building_caches() {
    use eframe::egui;
    for sizing in [false, true] {
        let mut measured = DecorationGraph::new(false);
        let mut visible = DecorationGraph::new(false);
        for graph in [&mut measured, &mut visible] {
            graph.ctx.data_mut(|data| data.insert_temp(egui::Id::new("decoration_graph"), ViewRange { lo: 15.25, hi: 3200.75 }));
            graph.look.selection = Some((400, 700));
            graph.spans = vec![super::Span { start: 200, end: 800, picked: true }];
            graph.gaps = vec![(40, 60)];
        }
        measured.invisible = true;
        measured.sizing = sizing;
        measured.render(vec![]);
        assert_eq!(measured.skipped_passes, 1);
        assert!(measured.drawn.key.is_none() && measured.drawn.shapes.is_empty());
        assert_eq!(measured.drawn.decorations.builds, 0);
        assert!(measured.drawn.decorations.nav.is_none() && measured.drawn.decorations.lanes.is_empty());
        let range = measured.ctx.data(|data| data.get_temp::<ViewRange>(egui::Id::new("decoration_graph"))).unwrap();
        assert_eq!((range.lo, range.hi), (15.25, 3200.75));
        let allocated = measured.allocated;
        // The same guard must also avoid launching device-graph thinning workers.
        measured.drawn.background = true;
        measured.render(vec![]);
        assert!(measured.drawn.background_rx.is_none());
        measured.drawn.background = false;
        measured.invisible = false;
        measured.sizing = false;
        let a = measured.render(vec![]);
        let b = visible.render(vec![]);
        assert_eq!(measured.allocated, allocated, "measurement must allocate the retained graph's full size");
        assert_eq!(measured.allocated, visible.allocated);
        assert_eq!(a.0, b.0, "the first retained graph must match ordinary full rendering");
        assert_eq!(a.1.pixels, b.1.pixels);
    }
}

#[test]
fn known_discarded_graph_pass_builds_only_in_retained_pass_and_preserves_pixels() {
    let mut multipass = DecorationGraph::new(false);
    let mut ordinary = DecorationGraph::new(false);
    multipass.discard_first = true;
    let a = multipass.render(vec![]);
    let b = ordinary.render(vec![]);
    assert_eq!(multipass.skipped_passes, 1, "exercise an actual egui discarded pass");
    assert_eq!(multipass.drawn.decorations.builds, ordinary.drawn.decorations.builds,
        "first-visible work stays in the measured frame and must be built just once");
    assert_eq!(multipass.allocated, ordinary.allocated);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1.pixels, b.1.pixels);
}

#[test]
fn cached_decorations_keep_legend_focus_regions_and_hidden_legend_does_not_leak() {
    use crate::app::input::key_focus::{self, Target};
    use eframe::egui::{self, pos2};
    let mut graph = DecorationGraph::new(false);
    graph.render(vec![]); graph.render(vec![]);
    let builds = graph.drawn.decorations.builds;
    let lane = graph.drawn.decorations.lanes[0].as_ref().unwrap().key.geometry.rect;
    let click = |pos| vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
    ];
    let legend = pos2(lane.right() - 10.0, lane.top() + 5.0);
    graph.render(click(legend));
    assert_eq!(key_focus::target(&graph.ctx), Target::Blocked);
    assert_eq!(graph.drawn.decorations.builds, builds, "a cache hit must still register the legend's focus region");
    graph.invisible = true;
    graph.render(click(legend));
    assert_eq!(graph.skipped_passes, 1);
    assert_eq!(key_focus::target(&graph.ctx), Target::Blocked,
        "skipping invisible rendering must retain the legend's keyboard boundary");
    graph.render(click(lane.center()));
    assert_eq!(key_focus::target(&graph.ctx), Target::Markers(0));
    graph.drawn.set_pair(None); graph.drawn.set_more_pairs(vec![]);
    graph.render(vec![]);
    graph.render(click(legend));
    assert_eq!(key_focus::target(&graph.ctx), Target::Markers(0), "a removed legend must leave no stale blocked region");
    graph.invisible = false;
    graph.render(vec![]);
    graph.render(click(lane.center()));
    assert!(graph.goto.is_some(), "the retained visible graph still handles frame clicks");
    assert_eq!(key_focus::target(&graph.ctx), Target::Markers(0));
}

#[test]
fn hybrid_solid_cache_matches_frozen_meshes_in_geometry_and_pixels() {
    use super::{curve_shapes, DrawnLane, DOT_R, HOVER_DOT_R, HOVER_W, LINE_W};
    use eframe::egui::{self, pos2, Color32, Pos2, Rect, Shape, Stroke};

    let dashed = DrawnLane { lo: 0.0, hi: 1.0, runs: vec![vec![[3.0, 14.0], [31.0, 18.0], [58.0, 10.0]]].into() };
    let red = DrawnLane { lo: 0.0, hi: 1.0, runs: vec![
        vec![[2.0, 8.0], [18.0, 15.0], [39.0, 7.0], [60.0, 20.0]],
        vec![[28.0, 24.0]], // A circle must stay between the two red runs.
        vec![[5.0, 36.0], [54.0, 29.0]],
    ].into() };
    let blue = DrawnLane { lo: 0.0, hi: 1.0, runs: vec![vec![[8.0, 34.0], [45.0, 13.0], [62.0, 34.0]]].into() };
    let clip = Rect::from_min_max(pos2(8.0, 4.0), pos2(56.0, 44.0));
    let options = egui::epaint::TessellationOptions::default();
    let tess = || {
        let mut t = egui::epaint::Tessellator::new(1.5, options, [1, 1], vec![]);
        t.set_clip_rect(clip);
        t
    };
    let empty = || std::iter::empty::<(&DrawnLane, Color32)>();
    for count in [1, 2] {
    let solids = || [(&red, Color32::RED), (&blue, Color32::BLUE)].into_iter().take(count);
    let mut maker = tess();
    let (cached, drew) = curve_shapes(&mut maker, std::iter::once((&dashed, Color32::GREEN)), solids(), |x| x as f32, |y| y as f32, LINE_W, DOT_R, true);
    assert_eq!((drew.solid, drew.dashed), (if count == 1 { 3 } else { 4 }, 1));
    assert_eq!(cached.iter().filter(|shape| matches!(shape, Shape::Mesh(_))).count(), if count == 1 { 3 } else { 1 },
        "one marker retains the prior solid meshes; several retain only the dashed mesh");
    assert_eq!(cached.iter().filter(|shape| matches!(shape, Shape::Path(_))).count(), if count == 1 { 0 } else { 3 },
        "multiple markers retain compact points for the per-frame painter copy");

    // Frozen v0.32.10 representation: tessellate solid runs into owned meshes, flushing
    // around dots. Keep this reference independent of the compact solid path under test;
    // dashed mesh generation is unchanged in both forms.
    let mut maker = tess();
    let (mut previous, _) = curve_shapes(&mut maker, std::iter::once((&dashed, Color32::GREEN)), empty(), |x| x as f32, |y| y as f32, LINE_W, DOT_R, true);
    let mut solid_mesh = egui::Mesh::default();
    for (lane, color) in solids() {
        for run in lane.runs.iter() {
            let pts: Vec<Pos2> = run.iter().map(|p| pos2(p[0] as f32, p[1] as f32)).collect();
            if pts.len() == 1 {
                if !solid_mesh.is_empty() { previous.push(Shape::mesh(std::mem::take(&mut solid_mesh))); }
                previous.push(Shape::circle_filled(pts[0], DOT_R, color));
            } else {
                maker.tessellate_shape(Shape::line(pts, Stroke::new(LINE_W, color)), &mut solid_mesh);
            }
        }
    }
    if !solid_mesh.is_empty() { previous.push(Shape::mesh(solid_mesh)); }
    assert_eq!(previous.iter().filter(|shape| matches!(shape, Shape::Mesh(_))).count(), 3,
        "the frozen reference retains dashed and solid meshes on both sides of the dot");
    let flatten = |shapes: Vec<Shape>| {
        let mut t = tess();
        let mut mesh = egui::Mesh::default();
        for shape in shapes { t.tessellate_shape(shape, &mut mesh); }
        mesh
    };
    let old_mesh = flatten(previous);
    let new_mesh = flatten(cached);
    assert!(!new_mesh.indices.is_empty());
    assert_eq!(new_mesh, old_mesh, "egui triangle vertices, colors, and painter order must match exactly");

    // Exercise the same CPU painter used by headless screenshots, with egui's white
    // managed texture for untextured line and circle vertices.
    let mut textures = crate::pictures::soft_render::Textures::default();
    let mut delta = egui::epaint::textures::TexturesDelta::default();
    delta.set.push((egui::TextureId::Managed(0), egui::epaint::ImageDelta::full(
        egui::ColorImage::new([1, 1], Color32::WHITE), egui::TextureOptions::NEAREST,
    )));
    textures.set(&delta);
    let image = |mesh: &egui::Mesh| crate::pictures::soft_render::paint(
        &[egui::epaint::ClippedPrimitive { clip_rect: clip, primitive: egui::epaint::Primitive::Mesh(mesh.clone()) }],
        &textures, [96, 72], 1.5, Color32::BLACK,
    );
    let old_pixels = image(&old_mesh);
    assert!(old_pixels.pixels.iter().any(|pixel| *pixel != Color32::BLACK));
    assert_eq!(image(&new_mesh).pixels, old_pixels.pixels);

    let mut maker = tess();
    let (hover, _) = curve_shapes(&mut maker, empty(), std::iter::once((&red, Color32::RED)), |x| x as f32, |y| y as f32, HOVER_W, HOVER_DOT_R, false);
    assert!(hover.iter().all(|shape| !matches!(shape, Shape::Mesh(_))), "hover-width solid lines keep their old representation");
    }
}

#[test]
fn initial_marker_and_plate_thinning_share_budget_across_sizing_passes_and_finish() {
    use super::{Drawn, start_frame, end_frame};
    let lanes: Vec<Lane> = ["X", "Y", "Z"].into_iter().map(|letter| Lane {
        letter: letter.into(), color: Color32::RED,
        runs: vec![(0..1000).map(|f| [f as f64, f as f64 * 0.01]).collect()].into(), unit: "",
    }).collect();
    let vr = ViewRange { lo: -0.5, hi: 999.5 };
    let key = (vr.lo.to_bits(), vr.hi.to_bits(), 200);
    let mut graphs = [Drawn::default(), Drawn::default(), Drawn::default()];
    start_frame(20_001, Some(3000));
    for graph in &mut graphs { graph.prepare_primary(&lanes, vr, 200, key); }
    assert_eq!(graphs.iter().filter(|g| g.key == Some(key)).count(), 1);
    end_frame();
    // egui may size and then draw the same floating areas in one application frame.
    start_frame(20_001, Some(3000));
    for graph in &mut graphs { graph.prepare_primary(&lanes, vr, 200, key); }
    assert_eq!(graphs.iter().filter(|g| g.key == Some(key)).count(), 1, "second pass must not reset the budget");
    end_frame();
    assert!(start_frame(20_002, Some(3000)), "deferred primary work must request the following frame");
    for graph in &mut graphs { graph.prepare_primary(&lanes, vr, 200, key); }
    end_frame();
    start_frame(20_003, Some(3000));
    for graph in &mut graphs { graph.prepare_primary(&lanes, vr, 200, key); }
    end_frame();
    assert!(graphs.iter().all(|g| g.key == Some(key)));
    // Capture/screenshot mode is unlimited: exactly the original thin data in one pass.
    start_frame(20_004, None);
    let mut capture = Drawn::default();
    capture.prepare_primary(&lanes, vr, 200, key);
    end_frame();
    for graph in &graphs {
        for (actual, expected) in graph.lanes.iter().zip(&capture.lanes) {
            assert_eq!(actual.runs, expected.runs);
            assert_eq!((actual.lo.to_bits(), actual.hi.to_bits()), (expected.lo.to_bits(), expected.hi.to_bits()));
        }
    }
}

#[test]
fn thinned_lines_keep_spikes_gaps_and_both_ends_whatever_the_file_length() {
    // Two runs with a gap between them: frames 0..=9999 and 12000..=12999, value = frame,
    // one spike at frame 5000.
    let run = |a: i64, b: i64| (a..=b).map(|f| [f as f64, if f == 5000 { 1.0e6 } else { f as f64 }]).collect::<Vec<_>>();
    let lane = Lane { letter: "X".into(), color: Color32::RED, runs: (vec![run(0, 9999), run(12000, 12999)]).into(), unit: "mm" };
    let whole = thin(&lane, &ViewRange { lo: -0.5, hi: 12999.5 }, 100);
    assert_eq!((whole.lo, whole.hi), (0.0, 1.0e6));
    assert_eq!(whole.runs.len(), 2, "the gap stays a gap");
    let points: usize = whole.runs.iter().map(Vec::len).sum();
    assert!(points <= 4 * 100 + 8, "at most four points per column: {points}");
    assert_eq!((whole.runs[0][0], *whole.runs[0].last().unwrap()), ([0.0, 0.0], [9999.0, 9999.0]), "first and last point of a run are kept");
    assert!(whole.runs[0].contains(&[5000.0, 1.0e6]), "the spike is kept");
    assert!(whole.runs[0].windows(2).all(|w| w[0][0] < w[1][0]), "in time order");
    // Ten times as many samples: the same number of points.
    let long = Lane { letter: "X".into(), color: Color32::RED, runs: (vec![run(0, 99_999), run(120_000, 129_999)]).into(), unit: "mm" };
    let long_points: usize = thin(&long, &ViewRange { lo: -0.5, hi: 129_999.5 }, 100).runs.iter().map(Vec::len).sum();
    assert!(long_points <= points + 2, "{long_points} vs {points}");
    // Zoomed in: min / max are of the frames in view only; runs outside are left out.
    let part = thin(&lane, &ViewRange { lo: 100.0, hi: 200.0 }, 1000);
    assert_eq!((part.lo, part.hi), (100.0, 200.0));
    assert_eq!(part.runs.len(), 1);
    assert_eq!(part.runs[0].len(), 103, "every frame in view plus one on each side");
    let none = thin(&lane, &ViewRange { lo: 10500.0, hi: 11000.0 }, 1000);
    assert!(none.runs.is_empty() && !none.lo.is_finite());
}

#[test]
fn comment_bands_cover_their_frames_follow_zoom_and_stay_visible_for_one_frame() {
    use super::{span_x, Span, SPAN_MIN_W};
    let s = |start, end| Span { start, end, picked: false };
    // Frames 0–999 over 1000 pt: frame f covers f − 0.5 .. f + 0.5.
    let (lo, hi) = (-0.5, 999.5);
    assert_eq!(span_x(&s(100, 199), lo, hi, 0.0, 1000.0), Some((100.0, 200.0)));
    // One frame on a long file (0.1 pt a frame): still SPAN_MIN_W wide, around its frame.
    let (x0, x1) = span_x(&s(5000, 5000), -0.5, 9999.5, 0.0, 1000.0).unwrap();
    assert!((x1 - x0 - SPAN_MIN_W).abs() < 1e-4 && ((x0 + x1) / 2.0 - 500.05).abs() < 1e-3, "{x0} {x1}");
    // Zoomed in on 100–200 (wheel / middle drag): the band follows; outside: not drawn.
    assert_eq!(span_x(&s(150, 159), 99.5, 199.5, 0.0, 1000.0), Some((500.0, 600.0)));
    assert_eq!(span_x(&s(300, 400), 99.5, 199.5, 0.0, 1000.0), None);
    assert_eq!(span_x(&s(10, 20), 99.5, 199.5, 0.0, 1000.0), None);
}

#[test]
fn dashes_go_along_the_line_around_corners_and_cost_by_length_not_by_samples() {
    use super::dashes;
    use eframe::egui::pos2;
    // A straight line 100 long: dash 6, gap 4 -> 10 dashes, 6 long each.
    let d = dashes(&[pos2(0.0, 0.0), pos2(100.0, 0.0)], 6.0, 4.0);
    assert_eq!(d.len(), 10);
    assert!(d.iter().all(|p| (p[0].distance(*p.last().unwrap()) - 6.0).abs() < 1e-3));
    assert_eq!((d[1][0].x, d[9].last().unwrap().x), (10.0, 96.0));
    // A corner inside a dash: the dash goes on around it (three points), the length stays.
    let c = dashes(&[pos2(0.0, 0.0), pos2(3.0, 0.0), pos2(3.0, 10.0)], 6.0, 4.0);
    assert_eq!(c[0], vec![pos2(0.0, 0.0), pos2(3.0, 0.0), pos2(3.0, 3.0)]);
    // The same line in 800 tiny steps: the same dashes.
    let fine: Vec<_> = (0..=800).map(|k| pos2(k as f32 * 0.125, 0.0)).collect();
    assert_eq!(dashes(&fine, 6.0, 4.0).len(), 10);
    assert!(dashes(&[pos2(1.0, 1.0)], 6.0, 4.0).is_empty() && dashes(&[], 6.0, 4.0).is_empty());
}

/// Shapes `show` paints for lanes of 4000 frames, with `pair` set on its cache.
fn painted(pair: Option<super::Pair>) -> (Vec<eframe::egui::epaint::ClippedShape>, super::Drew) {
    painted_with(pair, vec![], vec![])
}

/// Three lanes, each a curve of `color` at `value` over 4000 frames (v0.27.0 tests).
fn flat(color: Color32, value: f64) -> Vec<Lane> {
    ["X", "Y", "Z"].iter().map(|l| Lane { letter: (*l).into(), color, runs: (vec![(0..4000).map(|f| [f as f64, value]).collect()]).into(), unit: "mm" }).collect()
}

/// `painted`, with the other markers of a graph of several (`Drawn::set_more`) and their
/// dashed lanes (`set_more_pairs`).
fn painted_with(pair: Option<super::Pair>, more: Vec<Vec<Lane>>, more_pairs: Vec<Vec<Lane>>) -> (Vec<eframe::egui::epaint::ClippedShape>, super::Drew) {
    use super::{show, Drawn, Look};
    use eframe::egui;
    let lane = |k: f64| Lane { letter: "X".into(), color: Color32::RED, runs: (vec![(0..4000).map(|f| [f as f64, (f as f64 * 0.01).sin() * k]).collect()]).into(), unit: "mm" };
    let lanes = [lane(1.0), lane(2.0), lane(3.0)];
    let mut drawn = Drawn::default();
    drawn.set_pair(pair);
    drawn.set_more(more);
    drawn.set_more_pairs(more_pairs);
    let ctx = egui::Context::default();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0))), ..Default::default() };
    let out = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            show(ui, egui::Id::new("g"), &lanes, 0, 3999, 100, &[], 100.0, &Look::pane(), Some(&mut drawn), &[]);
        });
    });
    (out.shapes, drawn.drew.clone())
}

#[test]
fn without_a_second_curve_the_graph_paints_exactly_as_before_and_with_one_adds_dashes_and_the_legend() {
    let (alone, drew) = painted(None);
    assert_eq!((drew.solid, drew.dashed, drew.legend), (3, 0, false));
    // A file laid over without a marker of that name: nothing extra, not one shape moved.
    let (missing, _) = painted(Some(super::Pair { lanes: vec![], shown: [true, true] }));
    assert_eq!(missing, alone);
    // With one: one range over both, the dashes, the legend; the first lane's curve keeps
    // the legend's strip free.
    let other = |k: f64| Lane { letter: "X".into(), color: Color32::RED, runs: (vec![(0..4000).map(|f| [f as f64, 5.0 + k]).collect()]).into(), unit: "mm" };
    let (both, drew) = painted(Some(super::Pair { lanes: vec![other(1.0), other(2.0), other(3.0)], shown: [true, true] }));
    assert_eq!((drew.solid, drew.dashed, drew.legend), (3, 3, true));
    assert!(drew.dashes > 3 && drew.dashes < 1000, "{}", drew.dashes);
    assert_eq!(drew.ranges[2].1, 8.0, "max of lane Z = the second curve's 5 + 3");
    assert!(both.len() > alone.len());
}

#[test]
fn several_markers_share_the_lanes_each_in_its_color_on_one_range_and_dash_with_a_second_file() {
    let (blue, gold) = (Color32::from_rgb(0, 0, 255), Color32::from_rgb(255, 200, 0));
    // One marker: exactly as before (no other marker given = not one shape more).
    let (alone, _) = painted(None);
    let (none_more, _) = painted_with(None, vec![], vec![]);
    assert_eq!(none_more, alone);
    // Three markers: every lane has three curves, one color per marker, the same in each
    // lane, and one range over all of them.
    let (three, drew) = painted_with(None, vec![flat(blue, 50.0), flat(gold, -40.0)], vec![]);
    assert_eq!(drew.colors, vec![vec![Color32::RED, blue, gold]; 3]);
    assert_eq!((drew.solid, drew.dashed, drew.legend), (9, 0, false));
    assert_eq!(drew.ranges[0], (-40.0, 50.0), "lane X covers the sine (±1) and both flat curves");
    assert_eq!(drew.ranges[2].1, 50.0);
    let vertex_count = |shapes: &[eframe::egui::epaint::ClippedShape]| {
        let mut tess = eframe::egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
        let mut mesh = eframe::egui::Mesh::default();
        for shape in shapes {
            tess.set_clip_rect(shape.clip_rect);
            tess.tessellate_shape(shape.shape.clone(), &mut mesh);
        }
        mesh.vertices.len()
    };
    let has_color = |shapes: &[eframe::egui::epaint::ClippedShape], color| shapes.iter().any(|shape| {
        match &shape.shape {
            eframe::egui::Shape::Path(path) => path.stroke.color == eframe::egui::epaint::ColorMode::Solid(color),
            eframe::egui::Shape::Mesh(mesh) => mesh.vertices.iter().any(|vertex| vertex.color == color),
            _ => false,
        }
    });
    assert!(vertex_count(&three) > vertex_count(&alone), "two extra markers add drawn line geometry");
    for color in [blue, gold] {
        assert!(has_color(&three, color), "{color:?} marker must reach the painter");
        assert!(!has_color(&alone, color));
    }
    // A second file laid over: the dashed curve of each marker that has one, in its color;
    // the legend `— 1  ┄ 2`; the range covers the dashed ones too.
    let pair = super::Pair { lanes: flat(Color32::RED, 0.5), shown: [true, true] };
    let (_, d) = painted_with(Some(pair), vec![flat(blue, 50.0), flat(gold, -40.0)], vec![flat(blue, 80.0), vec![]]);
    assert_eq!(d.dash_colors, vec![vec![Color32::RED, blue]; 3], "the third marker has none in the second file");
    assert_eq!((d.solid, d.dashed, d.legend), (9, 6, true));
    assert_eq!(d.ranges[1], (-40.0, 80.0));
    // Only the other markers have one: still the legend and the dashes.
    let pair = super::Pair { lanes: vec![], shown: [true, false] };
    let (_, d) = painted_with(Some(pair), vec![flat(blue, 50.0)], vec![flat(blue, 80.0)]);
    assert_eq!((d.dashed, d.legend, d.ranges[0].1), (0, true, 80.0), "hidden by key 2, the range stays");
}

#[test]
fn the_frames_graph_work_is_shared_by_its_passes_and_what_was_put_off_is_told_the_next_frame() {
    use super::{end_frame, spend, start_frame};
    assert!(!start_frame(1, Some(100)), "nothing put off before");
    assert!(spend(500, true), "the first marker of a graph: always, counted");
    assert!(spend(500, false), "the first work that may wait in a frame: always, even past the budget");
    assert!(!spend(1, false), "then nothing more in this frame");
    end_frame();
    assert!(spend(1_000_000, false), "outside the app's frame: no limit");
    // A frame of two passes (egui throws the first picture away): one budget for both.
    assert!(start_frame(2, Some(100)), "frame 1 put work off");
    assert!(spend(60, false) && spend(30, false));
    assert!(!spend(30, false), "past the budget");
    end_frame();
    assert!(start_frame(2, Some(100)), "the second pass: still about frame 1");
    assert!(spend(10, false), "what was left: 10");
    assert!(!spend(1, false));
    end_frame();
    assert!(start_frame(3, Some(100)), "frame 2 put work off");
    assert!(spend(100, false));
    end_frame();
    assert!(!start_frame(4, None), "frame 3 put nothing off");
    assert!(spend(usize::MAX, false) && spend(usize::MAX, false), "no budget: no limit");
    end_frame();
}

/// Draws the three sine lanes of `painted_with` with `drawn` in `n` frames of one context,
/// each frame with `budget` samples of graph work (None = no limit, `super::spend`): what each
/// frame painted and whether something was not drawn as it will be yet.
fn frames(drawn: &mut super::Drawn, n: usize, budget: Option<usize>) -> Vec<(Vec<eframe::egui::epaint::ClippedShape>, super::Drew, bool)> {
    use super::{end_frame, show, start_frame, Look};
    use eframe::egui;
    let lane = |k: f64| Lane { letter: "X".into(), color: Color32::RED, runs: (vec![(0..4000).map(|f| [f as f64, (f as f64 * 0.01).sin() * k]).collect()]).into(), unit: "mm" };
    let lanes = [lane(1.0), lane(2.0), lane(3.0)];
    let ctx = egui::Context::default();
    (0..n)
        .map(|k| {
            // These tests isolate thinning/painter reuse; promotion has pixel tests above.
            for lane in drawn.shapes.iter_mut().flatten() {lane.promote_after=None;}
            start_frame(k as u64, budget);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0))),
                time: Some(k as f64),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show(ui, egui::Id::new("g"), &lanes, 0, 3999, 100, &[], 100.0, &Look::pane(), Some(&mut *drawn), &[]);
                });
            });
            end_frame();
            (out.shapes, drawn.drew.clone(), drawn.pending())
        })
        .collect()
}

/// A graph of four markers (the sine lanes and three flat ones) with a second file laid over:
/// dashed lanes for the first marker and two of the others.
fn four_markers() -> super::Drawn {
    let (blue, gold, green) = (Color32::from_rgb(0, 0, 255), Color32::from_rgb(255, 200, 0), Color32::from_rgb(0, 200, 0));
    let mut drawn = super::Drawn::default();
    drawn.set_pair(Some(super::Pair { lanes: flat(Color32::RED, 0.5), shown: [true, true] }));
    drawn.set_more(vec![flat(blue, 50.0), flat(gold, -40.0), flat(green, 10.0)]);
    drawn.set_more_pairs(vec![flat(blue, 80.0), vec![], flat(green, 20.0)]);
    drawn
}

#[test]
fn markers_past_the_frames_work_are_thinned_in_the_next_frames_and_end_as_drawn_at_once() {
    // No budget (a picture run, tests): every curve in the first frame.
    let mut at_once = four_markers();
    let all = frames(&mut at_once, 6, None);
    assert_eq!((all[0].1.colors[0].len(), all[0].1.dash_colors[0].len(), all[0].2), (4, 3, false));
    // A budget of one marker's samples (4000) a frame: the first solid/dashed pair also
    // spends the shared allowance. Then one more solid or dashed curve can finish per
    // frame (an empty one costs nothing); the last frame matches unlimited capture.
    let mut spread = four_markers();
    let few = frames(&mut spread, 6, Some(4000));
    let solid: Vec<usize> = few.iter().map(|f| f.1.colors[0].len()).collect();
    let dashed: Vec<usize> = few.iter().map(|f| f.1.dash_colors[0].len()).collect();
    assert_eq!((solid, dashed), (vec![1, 2, 2, 3, 4, 4], vec![1, 1, 2, 2, 2, 3]));
    assert_eq!(few.iter().map(|f| f.2).collect::<Vec<_>>(), [true, true, true, true, true, false], "not complete until the last one");
    // Then the very same picture as at once (the texts' glyphs aside: other value texts
    // were laid out on the way, so they sit elsewhere in the font atlas).
    use eframe::egui::{epaint::ClippedShape, Shape};
    let shapes = |s: &[ClippedShape]| s.iter().filter(|c| !matches!(c.shape, Shape::Text(_))).cloned().collect::<Vec<_>>();
    let texts = |s: &[ClippedShape]| {
        s.iter().filter_map(|c| if let Shape::Text(t) = &c.shape { Some((t.pos, t.galley.job.text.clone())) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(shapes(&few[5].0), shapes(&all[5].0));
    assert_eq!(texts(&few[5].0), texts(&all[5].0));
    assert_eq!((few[5].1.remade, all[5].1.remade), (3, 0), "made again in the last frame, kept at once");
    assert_eq!(super::Drew { remade: 0, ..few[5].1.clone() }, all[5].1);
}

#[test]
fn curves_and_dashes_are_made_once_and_painted_again_while_nothing_changes() {
    let mut drawn = four_markers();
    let f = frames(&mut drawn, 3, None);
    assert_eq!(f.iter().map(|x| x.1.remade).collect::<Vec<_>>(), [3, 0, 0], "every lane made in the first frame only");
    assert_eq!(f[1].0, f[2].0, "and painted the same");
    assert!(f[2].1.dashes > 10 && f[2].1.dashes == f[0].1.dashes, "{}", f[2].1.dashes);
    // Hiding the second file (name tag 2): made again once, without the dashes.
    drawn.set_shown([true, false]);
    let g = frames(&mut drawn, 2, None);
    assert_eq!(g.iter().map(|x| (x.1.remade, x.1.dashes)).collect::<Vec<_>>(), [(3, 0), (0, 0)]);
    // Shown again: made again, as at first.
    drawn.set_shown([true, true]);
    let h = frames(&mut drawn, 1, None);
    assert_eq!((h[0].1.remade, &h[0].0), (3, &f[0].0));
}

#[test]
fn changing_playback_frame_reuses_compact_solids_and_dashed_meshes() {
    use super::{end_frame, show, start_frame, Look};
    use eframe::egui;
    let mut drawn = four_markers();
    let lanes = flat(Color32::RED, 1.0);
    let ctx = egui::Context::default();
    let mut original = None;
    for (iteration, frame) in [100, 101, 2000, 3999].into_iter().enumerate() {
        start_frame(0, None); // keep first-frame representation; promotion parity tested separately
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0))),
            time: Some(iteration as f64),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, egui::Id::new("playback_cache"), &lanes, 0, 3999, frame, &[], 100.0, &Look::pane(), Some(&mut drawn), &[]);
            });
        });
        end_frame();
        assert!(!drawn.pending());
        assert_eq!(drawn.drew.remade, if iteration == 0 { 3 } else { 0 },
            "the moving current-frame line must not rebuild any cached curve");
        let cached: Vec<_> = drawn.shapes.iter().map(|lane| lane.as_ref().unwrap().shapes.clone()).collect();
        if let Some(original) = &original { assert_eq!(&cached, original); }
        else { original = Some(cached); }
    }
}

#[test]
fn background_curves_include_raw_extrema_and_overlays_without_ui_sample_work() {
    use super::{Drawn, Look, Pair, WORK, end_frame, show, start_frame};
    use eframe::egui;
    let source = Lane { letter: "EMG".into(), color: Color32::LIGHT_BLUE, unit: "",
        runs: vec![(0..100_000).map(|i| [i as f64, (i as f64 * 0.05).sin()]).collect()].into() };
    let lanes = vec![source.clone()];
    let mut drawn = Drawn::background();
    drawn.set_pair(Some(Pair { lanes: lanes.clone(), shown: [true, true] }));
    drawn.push_more(lanes.clone()); // Raw minimum.
    drawn.push_more(lanes.clone()); // Raw maximum / processed overlay.
    drawn.push_more_pair(lanes.clone());
    let ctx = egui::Context::default();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    for iteration in 0.. {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 300.0))),
            time: Some(iteration as f64 / 100.0), ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            start_frame(iteration as u64, Some(1));
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, egui::Id::new("background_all_curves"), &lanes, 0, 99_999, 100,
                    &[], 110.0, &Look::pane(), Some(&mut drawn), &[]);
            });
            WORK.with(|work| {
                assert_eq!(work.get().left, Some(1), "background extras must not spend UI samples");
                assert!(!work.get().some_done, "no primary, pair, extrema or overlay may thin on UI");
            });
            end_frame();
        });
        if drawn.complete_pass == Some(ctx.cumulative_pass_nr() - 1) { break; }
        watchdog.pause(|| format!("background graph did not complete. {}", drawn.background_state()));
    }
    let complete = drawn.complete_pass == Some(ctx.cumulative_pass_nr() - 1);
    assert!(complete, "background graph did not complete");
    let key = drawn.key.unwrap();
    let vr = ViewRange { lo: f64::from_bits(key.0), hi: f64::from_bits(key.1) };
    let expected = thin(&source, &vr, key.2);
    let same = |actual: &super::DrawnLane| {
        assert_eq!((actual.lo, actual.hi), (expected.lo, expected.hi));
        assert_eq!(actual.runs, expected.runs, "worker and ordinary thinning must match exactly");
    };
    same(&drawn.lanes[0]); same(&drawn.pair_lanes[0]);
    assert_eq!(drawn.more_lanes.len(), 2);
    for extra in drawn.more_lanes.iter().chain(&drawn.more_pair_lanes) {
        assert_eq!(extra.key, Some(key)); same(&extra.lanes[0]);
    }
    assert!(!drawn.pending());
}

#[test]
fn background_source_changes_reject_old_jobs_and_zoom_keeps_previous_curves() {
    use super::{BackgroundPrepared, Drawn};
    let source = Lane { letter: "A".into(), color: Color32::RED, unit: "",
        runs: vec![(0..4000).map(|i| [i as f64, (i as f64 * 0.01).sin()]).collect()].into() };
    let lanes = vec![source.clone()];
    let ctx = eframe::egui::Context::default();
    let mut drawn = Drawn::background();
    let range = ViewRange { lo: 0.0, hi: 3999.0 };
    let key = (range.lo.to_bits(), range.hi.to_bits(), 200);
    let (tx, rx) = std::sync::mpsc::channel();
    drawn.background_rx = Some((key, drawn.background_generation, rx));
    drawn.push_more(lanes.clone()); // Invalidates an in-flight result of the same range.
    assert!(tx.send(BackgroundPrepared {
        lanes: Vec::new(), pair_lanes: Vec::new(),
        more_lanes: Vec::new(), more_pair_lanes: Vec::new(), third_lanes: Vec::new() }).is_ok());
    drawn.prepare_background(&lanes, key, super::Wide::exactly(range, 200), &ctx);
    assert!(drawn.key.is_none(), "a matching range must not accept an obsolete source generation");
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        drawn.prepare_background(&lanes, key, super::Wide::exactly(range, 200), &ctx);
        if drawn.key == Some(key) { break; }
        watchdog.pause(|| format!("thinning did not install {:?}. {}", key, drawn.background_state()));
    }
    assert_eq!(drawn.key, Some(key));
    assert_eq!(drawn.more_lanes.len(), 1);
    let previous = drawn.lanes[0].runs.clone();
    let zoom = ViewRange { lo: 1000.0, hi: 2000.0 };
    let zoom_key = (zoom.lo.to_bits(), zoom.hi.to_bits(), 300);
    drawn.prepare_background(&lanes, zoom_key, super::Wide::exactly(zoom, 300), &ctx);
    assert_eq!(drawn.lanes[0].runs, previous, "keep the previous curve until the zoom worker finishes");
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        drawn.prepare_background(&lanes, zoom_key, super::Wide::exactly(zoom, 300), &ctx);
        if drawn.key == Some(zoom_key) { break; }
        watchdog.pause(|| format!("thinning did not install {:?}. {}", zoom_key, drawn.background_state()));
    }
    assert_eq!(drawn.key, Some(zoom_key));
    let expected = thin(&source, &zoom, 300);
    assert_eq!(drawn.lanes[0].runs, expected.runs);
    assert_eq!(drawn.more_lanes[0].lanes[0].runs, expected.runs);
    assert_eq!(drawn.more_lanes[0].key, Some(zoom_key));
}

/// The old curves go in the same call: nothing of them is painted under the new filter's name.
#[test]
fn retargeted_curves_leave_nothing_of_the_old_ones() {
    use super::{Drawn, Look, show};
    use eframe::egui;
    let lane = |color, offset| Lane { letter: "A".into(), color, unit: "",
        runs: vec![(0..4000).map(|i| [i as f64, offset + (i as f64 * 0.01).sin()]).collect()].into() };
    let old = vec![lane(Color32::RED, 0.0)];
    let new = vec![lane(Color32::LIGHT_BLUE, 5.0)];
    let ctx = egui::Context::default();
    let draw = |drawn: &mut Drawn, lanes: &[Lane]| {
        ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 300.0))), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, egui::Id::new("retarget"), lanes, 0, 3999, 100, &[], 110.0, &Look::pane(), Some(&mut *drawn), &[]);
            });
        })
    };
    let settle = |drawn: &mut Drawn, lanes: &[Lane]| {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while { draw(drawn, lanes); drawn.key.is_none() || drawn.background_pending() } { watchdog.pause(|| drawn.background_state()); }
    };
    for worker in [false, true] {
        let mut drawn = Drawn::background();
        drawn.force_worker_mesh = worker;
        drawn.push_more(vec![lane(Color32::GREEN, 1.0)]);
        settle(&mut drawn, &old);
        draw(&mut drawn, &old);
        assert_eq!(drawn.drew.colors[0], [Color32::RED, Color32::GREEN]);
        let mut replacement = Drawn::background();
        replacement.push_more(vec![lane(Color32::WHITE, 6.0)]);
        drawn.retarget_background(replacement);
        let out = draw(&mut drawn, &new);
        let old_colors = [Color32::RED, Color32::GREEN];
        assert!(!out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Mesh(m) => m.vertices.iter().any(|v| old_colors.contains(&v.color)),
            egui::Shape::Path(p) => matches!(p.stroke.color, egui::epaint::ColorMode::Solid(c) if old_colors.contains(&c)),
            _ => false,
        }), "worker {worker}");
        settle(&mut drawn, &new);
        draw(&mut drawn, &new);
        assert_eq!(drawn.drew.colors[0], [Color32::LIGHT_BLUE, Color32::WHITE], "worker {worker}");
    }
}

/// One budget over all lanes: a picture that would not fit is made shorter ahead of the view.
#[test]
fn dashed_curves_at_high_speed_stay_in_the_picture_budget() {
    let last = 20_000;
    let points = |f: fn(f64) -> f64| vec![(9000..15_000).map(|i| [i as f64, f(i as f64 * 0.7)]).collect::<Vec<_>>()];
    let (red, green) = (super::DrawnLane { lo: -1.0, hi: 1.0, runs: points(f64::sin).into() }, super::DrawnLane { lo: -1.0, hi: 1.0, runs: points(f64::cos).into() });
    let map = super::Map { left: 0.0, width: 400.0, lo: 10_000.0, hi: 10_010.0, bottom: 300.0, span: 290.0, ylo: -1.0, yhi: 1.0 };
    let (view, reach) = ((10_000.0, 10_010.0), (9000.0, 14_000.0));
    assert!(reach.1 < last as f64);
    let share = 2_000_000.0;
    let curves = [(&red, false), (&green, true)];
    for speed in [0.0, 800.0, -800.0] {
        let fits = super::affordable(&curves, &map, view, reach, speed, share);
        assert!(fits.0 <= view.0 && fits.1 >= view.1 && fits != reach, "{fits:?}");
        let (back, fore) = (view.0 - fits.0, fits.1 - view.1);
        match speed { 0.0 => assert!((back - fore).abs() < 160.0), s if s > 0.0 => assert!(fore > back), _ => assert!(back > fore) }
        let (r, g) = (red.between(fits), green.between(fits));
        let mut tess = eframe::egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
        let (shapes, _) = super::curve_shapes(&mut tess, std::iter::once((&g, Color32::GREEN)), std::iter::once((&r, Color32::RED)), |f| map.x(f), |v| map.y(v), super::LINE_W, super::DOT_R, true);
        let bytes = super::shape_bytes(&shapes);
        assert!((bytes as f64) < share * 1.1 && bytes as f64 > share * 0.4, "{bytes} bytes for {share}");
    }
    assert_eq!(super::affordable(&curves, &map, view, reach, 800.0, 1e12), reach);
    // The view itself is never cut.
    let least = super::affordable(&curves, &map, view, reach, 800.0, 1.0);
    assert!(least.0 <= view.0 && least.1 >= view.1 && least.1 - least.0 < 100.0, "{least:?}");
}

#[test]
fn nice_steps() {
    assert_eq!(nice_step(1000.0, 10.0), 100.0);
    assert_eq!(nice_step(1000.0, 4.0), 500.0);
    assert_eq!(nice_step(37.0, 10.0), 5.0);
    assert_eq!(nice_step(5.0, 10.0), 1.0);
}

// ───────────── v0.29.0: the marker's name on curve hover ─────────────

/// A lane on screen for the pure hit test: frames −0.5 … 999.5 over x 0 … 1000, values 0 … 100
/// over y 97 … 3 (`Map`), the lane rectangle 0,0 – 1000,100.
fn test_map() -> super::Map {
    super::Map { left: 0.0, width: 1000.0, lo: -0.5, hi: 999.5, bottom: 100.0, span: 94.0, ylo: 0.0, yhi: 100.0 }
}

/// A thinned curve of `runs` (frame, value).
fn drawn_lane(runs: Vec<Vec<[f64; 2]>>) -> super::DrawnLane {
    super::DrawnLane { lo: 0.0, hi: 100.0, runs: runs.into() }
}

fn flat_run(a: i64, b: i64, v: f64) -> Vec<[f64; 2]> {
    (a..=b).map(|f| [f as f64, v]).collect()
}

#[test]
fn hover_hit_finds_the_nearest_curve_at_the_pointers_x_within_reach_and_ties_go_to_the_earlier_marker() {
    use super::{hit, Curve, HitLane, HOVER_REACH};
    use eframe::egui::{pos2, Rect};
    let m = test_map();
    let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 100.0));
    let own = |k| Curve { marker: k, file_slot: 0 };
    // Marker 0 at 50 (y 50), marker 1 at 60 (y 40.6), marker 2 at 50 too (a tie with 0),
    // marker 0's laid-over curve at 30 (y 68.8), marker 3 only up to frame 400 (a gap after).
    let (a, b, c) = (drawn_lane(vec![flat_run(0, 999, 50.0)]), drawn_lane(vec![flat_run(0, 999, 60.0)]), drawn_lane(vec![flat_run(0, 999, 50.0)]));
    let over = drawn_lane(vec![flat_run(0, 999, 30.0)]);
    let short = drawn_lane(vec![flat_run(0, 400, 80.0)]);
    let curves = vec![(own(0), &a), (Curve { marker: 0, file_slot: 1 }, &over), (own(1), &b), (own(2), &c), (own(3), &short)];
    let lanes = [HitLane { rect, map: m, curves: curves.clone() }];
    assert!((m.y(50.0) - 50.0).abs() < 1e-4 && (m.y(60.0) - 40.6).abs() < 1e-4);
    // On a curve; the tie of markers 0 and 2 goes to 0.
    assert_eq!(hit(&lanes, pos2(500.0, 50.0)), Some(own(0)));
    // Between two curves: the nearer one.
    assert_eq!(hit(&lanes, pos2(500.0, 44.0)), Some(own(1)), "3.4 from marker 1, 6 from marker 0");
    assert_eq!(hit(&lanes, pos2(500.0, 46.0)), Some(own(0)), "4 from marker 0, 5.4 from marker 1");
    // The laid-over (dashed) curve.
    assert_eq!(hit(&lanes, pos2(500.0, 70.0)), Some(Curve { marker: 0, file_slot: 1 }));
    // Farther than the reach: nothing.
    assert_eq!(hit(&lanes, pos2(500.0, 40.6 - HOVER_REACH - 0.5)), None);
    assert_eq!(hit(&lanes, pos2(500.0, 40.6 - HOVER_REACH + 0.5)), Some(own(1)));
    // Outside the lanes (below, left): nothing.
    assert_eq!(hit(&lanes, pos2(500.0, 150.0)), None);
    assert_eq!(hit(&lanes, pos2(-5.0, 50.0)), None);
    // A curve with a gap is not found in its gap (marker 3 ends at frame 400).
    assert_eq!(hit(&lanes, pos2(300.5, m.y(80.0))), Some(own(3)));
    assert_eq!(hit(&lanes, pos2(600.5, m.y(80.0))), None);
    // Ties go to the one first in the list (the earlier marker): the other order, marker 2.
    let mut swapped = curves.clone();
    swapped.swap(0, 3);
    assert_eq!(hit(&[HitLane { rect, map: m, curves: swapped }], pos2(500.0, 50.0)), Some(own(2)));
    // A spike drawn as a steep stroke in one column is found over its whole height.
    let spike = drawn_lane(vec![vec![[499.0, 0.0], [500.0, 0.0], [500.2, 100.0], [500.4, 0.0], [501.0, 0.0]]]);
    let only = [HitLane { rect, map: m, curves: vec![(own(5), &spike)] }];
    assert_eq!(hit(&only, pos2(500.5, 30.0)), Some(own(5)));
    assert_eq!(hit(&only, pos2(520.5, 30.0)), None, "away from the spike the curve is at 0 (y 97)");
    // Not a curve in the list (a marker not built yet): never found.
    assert_eq!(hit(&[HitLane { rect, map: m, curves: vec![] }], pos2(500.0, 50.0)), None);
}

#[test]
fn markers_not_built_or_thinned_yet_and_hidden_files_have_no_curve_to_hover() {
    use super::{curves_in, Curve, Drawn, Thinned};
    let mut d = Drawn::default();
    d.set_names(vec!["A".into(), "B".into(), "C".into()]);
    d.lanes = vec![drawn_lane(vec![flat_run(0, 9, 1.0)])];
    d.pair_lanes = vec![drawn_lane(vec![flat_run(0, 9, 2.0)])];
    // B thinned, C pushed but not thinned yet (put off to a later frame).
    d.more_lanes = vec![Thinned { key: Some((0, 0, 1)), lanes: vec![drawn_lane(vec![flat_run(0, 9, 3.0)])] }, Thinned::default()];
    let got = |shown| curves_in(&d, 0, shown).into_iter().map(|(c, _)| c).collect::<Vec<_>>();
    let c = |marker, laid_over| Curve { marker, file_slot: usize::from(laid_over) };
    assert_eq!(got([true, true, false]), vec![c(0, false), c(0, true), c(1, false)]);
    assert_eq!(got([false, true, false]), vec![c(0, true)], "the view's own file hidden (key 1)");
    assert_eq!(got([true, false, false]), vec![c(0, false), c(1, false)], "the laid-over file hidden (key 2)");
    // A graph without names (force plate, device): nothing to hover.
    let mut plate = Drawn::default();
    plate.lanes = d.lanes.drain(..).collect();
    assert!(curves_in(&plate, 0, [true, true, false]).is_empty());
}

#[test]
fn the_hovered_name_sits_right_below_the_pointer_or_flips_to_stay_inside_the_lanes() {
    use super::{hover_text_at, HOVER_TEXT_AT};
    use eframe::egui::{pos2, vec2, Rect};
    let inside = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
    let size = vec2(40.0, 13.0);
    assert_eq!(hover_text_at(pos2(100.0, 100.0), size, inside), pos2(100.0, 100.0) + HOVER_TEXT_AT);
    // Near the right edge: left of the pointer; near the bottom: above it; both in the corner.
    let r = hover_text_at(pos2(380.0, 100.0), size, inside);
    assert!(r.x + size.x < 380.0 && r.y == 116.0, "{r:?}");
    let b = hover_text_at(pos2(100.0, 290.0), size, inside);
    assert!(b.x == 114.0 && b.y + size.y < 290.0, "{b:?}");
    let c = hover_text_at(pos2(398.0, 298.0), size, inside);
    assert!(Rect::from_min_size(c, size).max.x <= 398.0 && Rect::from_min_size(c, size).max.y <= 298.0);
    // Never outside, even a name wider than the room.
    for p in [pos2(1.0, 1.0), pos2(399.0, 1.0), pos2(1.0, 299.0), pos2(200.0, 150.0)] {
        for s in [size, vec2(390.0, 13.0)] {
            let at = hover_text_at(p, s, inside);
            assert!(inside.contains(at) && at.x + s.x <= inside.right() && at.y + s.y <= inside.bottom(), "{p:?} {s:?} {at:?}");
        }
    }
}

/// Three lanes, each a flat curve at `value` in the lane colours X red, Y green, Z blue.
fn axis_flat(value: f64) -> Vec<Lane> {
    use super::theme;
    [("X", theme::AXIS_X), ("Y", theme::AXIS_Y), ("Z", theme::AXIS_Z)]
        .iter()
        .map(|(l, color)| Lane { letter: (*l).into(), color: *color, runs: (vec![(0..4000).map(|f| [f as f64, value]).collect()]).into(), unit: "mm" })
        .collect()
}

/// A marker graph for the hover tests (v0.29.0): LASI (sine lanes ±1, ±2, ±3 in the lane
/// colours), LKNE at 50 and RKNE at −40, drawn in one context frame by frame with the pointer
/// events given; frame 2000 is the current frame.
struct HoverGraph {
    ctx: eframe::egui::Context,
    drawn: super::Drawn,
    lanes: Vec<Lane>,
}

impl HoverGraph {
    fn new(names: bool, laid_over: bool) -> HoverGraph {
        use super::theme;
        let colors = [theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z];
        let lanes = (0..3)
            .map(|k| Lane { letter: ["X", "Y", "Z"][k].into(), color: colors[k], runs: (vec![(0..4000).map(|f| [f as f64, (f as f64 * 0.01).sin() * (k + 1) as f64]).collect()]).into(), unit: "mm" })
            .collect();
        let mut drawn = super::Drawn::default();
        if laid_over {
            drawn.set_pair(Some(super::Pair { lanes: axis_flat(-10.0), shown: [true, true] }));
        }
        drawn.set_more(vec![axis_flat(50.0), axis_flat(-40.0)]);
        if laid_over {
            drawn.set_more_pairs(vec![axis_flat(80.0), vec![]]);
        }
        if names {
            drawn.set_names(vec!["LASI".into(), "LKNE".into(), "RKNE".into()]);
        }
        HoverGraph { ctx: eframe::egui::Context::default(), drawn, lanes }
    }

    fn frame(&mut self, events: Vec<eframe::egui::Event>) -> (Vec<eframe::egui::epaint::ClippedShape>, super::Drew, Option<i64>) {
        use super::{show, Look};
        use eframe::egui;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0))), events, ..Default::default() };
        let (lanes, drawn) = (&self.lanes, &mut self.drawn);
        let mut goto = None;
        let out = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                goto = show(ui, egui::Id::new("g"), lanes, 0, 3999, 2000, &[], 100.0, &Look::pane(), Some(&mut *drawn), &[]);
            });
        });
        (out.shapes, self.drawn.drew.clone(), goto)
    }

    /// The pointer put at `p`, two frames (egui finds what is under the pointer from the
    /// frame before).
    fn hover(&mut self, p: eframe::egui::Pos2) -> (Vec<eframe::egui::epaint::ClippedShape>, super::Drew, Option<i64>) {
        self.frame(vec![eframe::egui::Event::PointerMoved(p)]);
        self.frame(vec![eframe::egui::Event::PointerMoved(p)])
    }

    /// Where marker value `v` is at frame `f` in lane `li`, as drawn.
    fn at(&self, li: usize, f: f64, v: f64) -> eframe::egui::Pos2 {
        let m = self.drawn.drew.maps[li].expect("drawn");
        eframe::egui::pos2(m.x(f), m.y(v))
    }
}

fn texts(s: &[eframe::egui::epaint::ClippedShape]) -> Vec<String> {
    use eframe::egui::Shape;
    s.iter().filter_map(|c| if let Shape::Text(t) = &c.shape { Some(t.galley.job.text.clone()) } else { None }).collect()
}

/// The paths drawn `HOVER_W` wide and their colours.
fn thick(s: &[eframe::egui::epaint::ClippedShape]) -> Vec<eframe::egui::Color32> {
    use eframe::egui::{epaint::ColorMode, Shape};
    s.iter()
        .filter_map(|c| match &c.shape {
            Shape::Path(p) if p.stroke.width == super::HOVER_W => match p.stroke.color {
                ColorMode::Solid(c) => Some(c),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_hovered_curve_is_thick_and_lighter_in_every_lane_and_its_name_plain_text_by_the_pointer() {
    use super::{theme, Curve, HOVER_LIGHTEN, HOVER_TEXT_AT};
    use eframe::egui::{Color32, Shape};
    let mut g = HoverGraph::new(true, false);
    let (base, before, _) = g.frame(vec![]);
    assert_eq!(before.hovered, None);
    assert_eq!(before.colors, vec![vec![theme::AXIS_X; 3], vec![theme::AXIS_Y; 3], vec![theme::AXIS_Z; 3]], "every marker in the lane's colour");
    // The pointer on LKNE's curve in the Y lane.
    let p = g.at(1, 2000.0, 50.0);
    let (shapes, d, goto) = g.hover(p);
    assert_eq!((d.hovered, d.hover_lanes, goto), (Some(Curve { marker: 1, file_slot: 0 }), 3, None), "hovering takes no click");
    // Its curve again in all three lanes, twice as wide, a little lighter; nothing else changed:
    // without those three lines and the name, the very same shapes.
    let light = |c: Color32| theme::lerp(c, Color32::WHITE, HOVER_LIGHTEN);
    assert_eq!(thick(&shapes), vec![light(theme::AXIS_X), light(theme::AXIS_Y), light(theme::AXIS_Z)]);
    assert!(thick(&base).is_empty());
    let rest: Vec<_> = shapes
        .iter()
        .filter(|c| !matches!(&c.shape, Shape::Path(p) if p.stroke.width == super::HOVER_W))
        .filter(|c| !matches!(&c.shape, Shape::Text(t) if t.galley.job.text == "LKNE  50.0 mm · 2000"))
        .cloned()
        .collect();
    assert_eq!(rest, base, "the other curves, the texts and the background as they were");
    assert_eq!(d.remade, 0, "the lanes' own shapes were not made again");
    // The name, the value and the frame: plain text (no rectangle behind it: nothing but the text was added) at the
    // pointer + (14, 16), 11 pt, light.
    assert_eq!(texts(&shapes).len(), texts(&base).len() + 1);
    let (text, r) = d.hover_text.clone().unwrap();
    assert_eq!(text, "LKNE");
    assert!((r.min - (p + HOVER_TEXT_AT)).length() < 1e-3, "{r:?} {p:?}");
    let galley = shapes.iter().find_map(|c| if let Shape::Text(t) = &c.shape { (t.galley.job.text == "LKNE  50.0 mm · 2000").then(|| t.clone()) } else { None }).unwrap();
    assert_eq!(galley.galley.job.sections[0].format.font_id.size, super::HOVER_FONT);
    assert_eq!(galley.galley.job.sections[0].format.color, theme::HUD_TEXT);
    // The mouse off every curve: back to the very same picture.
    let (off, d, _) = g.hover(g.at(1, 2000.0, 20.0));
    assert_eq!((d.hovered, d.hover_text, &off), (None, None, &base));
}

#[test]
fn hovering_in_and_out_makes_only_the_hovered_curve_and_keeps_it() {
    use super::Curve;
    let mut g = HoverGraph::new(true, false);
    g.frame(vec![]);
    let (lkne, rkne) = (g.at(1, 2000.0, 50.0), g.at(1, 2000.0, -40.0));
    let (_, d, _) = g.hover(lkne);
    assert_eq!((d.hovered, d.remade), (Some(Curve { marker: 1, file_slot: 0 }), 0));
    let (_, d, _) = g.frame(vec![eframe::egui::Event::PointerMoved(g.at(1, 2000.0, 20.0))]);
    assert_eq!((d.hovered, d.hover_made, d.remade), (None, 0, 0));
    // Back on LKNE: kept, nothing made; RKNE: its three lanes only.
    g.frame(vec![eframe::egui::Event::PointerMoved(lkne)]);
    assert_eq!((g.drawn.drew.hovered.map(|c| c.marker), g.drawn.drew.hover_made, g.drawn.drew.remade), (Some(1), 0, 0));
    g.frame(vec![eframe::egui::Event::PointerMoved(rkne)]);
    assert_eq!((g.drawn.drew.hovered.map(|c| c.marker), g.drawn.drew.hover_made, g.drawn.drew.remade), (Some(2), 3, 0));
}

#[test]
fn the_laid_over_curve_hovered_says_dot_2_and_its_dashes_thicken() {
    use super::Curve;
    let mut g = HoverGraph::new(true, true);
    let (base, _, _) = g.frame(vec![]);
    // LKNE of the laid-over file at 80.
    let (shapes, d, _) = g.hover(g.at(1, 2000.0, 80.0));
    assert_eq!((d.hovered, d.hover_lanes), (Some(Curve { marker: 1, file_slot: 1 }), 3));
    assert_eq!(d.hover_text.unwrap().0, "LKNE · 2");
    // Dashes are one mesh per lane: three meshes more.
    let meshes = |s: &[eframe::egui::epaint::ClippedShape]| s.iter().filter(|c| matches!(c.shape, eframe::egui::Shape::Mesh(_))).count();
    assert_eq!(meshes(&shapes), meshes(&base) + 3);
    // The view's own LKNE (50) is its own curve still.
    let (_, d, _) = g.hover(g.at(1, 2000.0, 50.0));
    assert_eq!((d.hovered, d.hover_text.unwrap().0), (Some(Curve { marker: 1, file_slot: 0 }), "LKNE".to_string()));
}

#[test]
fn the_name_stays_inside_the_graph_near_its_right_and_bottom_edges() {
    let mut g = HoverGraph::new(true, false);
    g.frame(vec![]);
    let m = g.drawn.drew.maps[2].unwrap();
    // RKNE (−40) is the lowest curve; near the right end of the Z lane (the bottom lane).
    let p = eframe::egui::pos2(m.left + m.width - 3.0, m.y(-40.0));
    let (_, d, _) = g.hover(p);
    assert_eq!(d.hovered.map(|c| c.marker), Some(2));
    let (text, r) = d.hover_text.unwrap();
    assert_eq!(text, "RKNE");
    assert!(r.max.x <= m.left + m.width && r.max.x < p.x, "left of the pointer: {r:?} {p:?}");
    assert!(r.max.y <= m.bottom && r.max.y < p.y, "above the pointer: {r:?} {p:?}");
}

#[test]
fn no_hover_while_a_button_is_down_or_dragging_and_clicks_still_go_to_the_frame() {
    use eframe::egui::{Event, Modifiers, PointerButton};
    let mut g = HoverGraph::new(true, false);
    g.frame(vec![]);
    let p = g.at(1, 2000.0, 50.0);
    assert!(g.hover(p).1.hovered.is_some());
    let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    // Pressed on the curve: no hover; dragged along: no hover, and the graph goes to the
    // frames under the pointer as before.
    let (_, d, goto) = g.frame(vec![press(p, true)]);
    assert_eq!((d.hovered, d.hover_text), (None, None));
    let _ = goto;
    let mut last = None;
    for dx in [10.0, 30.0, 60.0] {
        let (_, d, goto) = g.frame(vec![Event::PointerMoved(p + eframe::egui::vec2(dx, 0.0))]);
        assert_eq!((d.hovered, d.hover_lanes), (None, 0), "dragging: no hover");
        last = goto.or(last);
    }
    let m = g.drawn.drew.maps[1].unwrap();
    assert_eq!(last, Some(m.frame(p.x + 60.0).round() as i64), "dragging still scrubs");
    // Let go: the hover comes back where the pointer is (60 pt along LKNE, still on it).
    g.frame(vec![press(p + eframe::egui::vec2(60.0, 0.0), false)]);
    let (_, d, _) = g.hover(p + eframe::egui::vec2(60.0, 0.0));
    assert_eq!(d.hovered.map(|c| c.marker), Some(1));
    // A click on a curve goes to that frame as before (and is not taken by the hover).
    let (_, _, a) = g.frame(vec![press(p, true)]);
    let (_, _, b) = g.frame(vec![press(p, false)]);
    assert_eq!(a.or(b), Some(m.frame(p.x).round() as i64));
}

#[test]
fn one_marker_graphs_show_the_name_too_and_graphs_without_names_never_hover() {
    use super::{Curve, Drawn};
    // One marker (no others): the same hover.
    let mut g = HoverGraph::new(true, false);
    g.drawn = Drawn::default();
    g.drawn.set_names(vec!["LASI".into()]);
    g.frame(vec![]);
    let v = (2000.0_f64 * 0.01).sin() * 2.0;
    let (shapes, d, _) = g.hover(g.at(1, 2000.0, v));
    assert_eq!((d.hovered, d.hover_lanes, d.hover_text.map(|t| t.0)), (Some(Curve { marker: 0, file_slot: 0 }), 3, Some("LASI".to_string())));
    assert_eq!(thick(&shapes).len(), 3);
    // No names (a force plate or device graph): nothing, ever.
    let mut plate = HoverGraph::new(false, false);
    plate.frame(vec![]);
    let (shapes, d, _) = plate.hover(plate.at(1, 2000.0, 50.0));
    assert_eq!((d.hovered, d.hover_text, thick(&shapes).len()), (None, None, 0));
}

#[test]
fn a_forced_hover_puts_the_pointer_on_the_markers_y_curve_right_of_the_frame_line() {
    use super::{Curve, FORCED_HOVER_DX, HOVER_TEXT_AT};
    let mut g = HoverGraph::new(true, false);
    g.drawn.set_hover_force(Some(2));
    let (_, d, _) = g.frame(vec![]);
    assert_eq!((d.hovered, d.hover_lanes), (Some(Curve { marker: 2, file_slot: 0 }), 3));
    let m = d.maps[1].unwrap();
    let (text, r) = d.hover_text.unwrap();
    assert_eq!(text, "RKNE");
    let p = eframe::egui::pos2(m.x(2000.0) + FORCED_HOVER_DX, m.y(-40.0));
    assert!((r.min.x - (p + HOVER_TEXT_AT).x).abs() < 1e-3, "{r:?} {p:?}");
    g.drawn.set_hover_force(None);
    assert_eq!(g.frame(vec![]).1.hovered, None);
}
