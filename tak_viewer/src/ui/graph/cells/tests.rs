use super::*;

/// The pane alone, at any size.
pub(super) struct Bench {
    pub(super) ctx: egui::Context,
    pub(super) data: Arc<ViewData>,
    pub(super) st: State,
    pub(super) tracks: tracks::State,
    pub(super) size: egui::Vec2,
    pub(super) range: Option<(i64, i64)>,
    pub(super) filters: SharedFilters,
    pub(super) pointer: Option<egui::Pos2>,
    pub(super) enabled: bool,
    pub(super) flow: graph::Flow,
    /// `None` = still being computed.
    pub(super) com: Option<Arc<Curves>>,
    pub(super) angles: Option<Arc<Curves>>,
    missing: Option<[[MissingMarkers; 3]; 2]>,
    pub(super) no_static: Option<&'static str>,
    /// Mouse buttons of the next frame.
    pub(super) events: Vec<egui::Event>,
    /// `Pick Static…` was clicked.
    pub(super) asked: bool,
    /// `auto dir`, kept as the app keeps it.
    pub(super) auto_dir: bool,
    /// Force plates of the `Combine` column, kept as the app keeps them.
    pub(super) ticks: Ticks,
    pub(super) minimum_force: Option<f32>,
    pub(super) frame: i64,
}

impl Bench {
    pub(super) fn new(size: egui::Vec2, layout: Layout) -> Self {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let st = State { layout: Some(layout), ..Default::default() };
        Self { ctx, data: Arc::new(model::tests::gait()), st, tracks: Default::default(), size, range: None, filters: Default::default(), pointer: None, enabled: true, flow: Default::default(), com: None, angles: None, missing: None, no_static: None, events: vec![], asked: false, auto_dir: false, ticks: Ticks::new(), minimum_force: None, frame: 3 }
    }
    pub(super) fn draw(&mut self) -> egui::FullOutput {
        let Self { ctx, data, st, tracks, size, range, filters, pointer, enabled, flow, com, angles, missing, no_static, events, asked, auto_dir, ticks, minimum_force, frame } = self;
        let events = pointer.map(egui::Event::PointerMoved).into_iter().chain(std::mem::take(events)).collect();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let room = Rect::from_min_size(ui.max_rect().min, *size);
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(room));
                let out = show(&mut ui, st, Pane {
                    slot: 0, file_id: 1, data, frame: *frame, flow: *flow, selected: &BTreeSet::from([0]), primary: Some(0),
                    graphed: (vec![0], 1), offered: vec![0], locked: false, overlays: [None; 2], shown: [true; 3],
                    comments: &Comments::default(), picked: None, range, tracks, chosen_plate: None, emg_failure: None,
                    com: com.as_ref().map_or(Source::Waiting, Source::Ready), auto_dir: *auto_dir,
                    joints: [[no_static.map_or(angles.as_ref().map_or(Source::Waiting, Source::Ready), Source::NoStatic); 3]; 2],
                    missing: missing.as_ref(), focus_joints: false,
                    filters, ticks, minimum_force: *minimum_force, names: &Default::default(), recording: false, enabled: *enabled,
                    start: &Layout::channels, presets: &Vec::new,
                });
                *asked |= out.pick_static;
                *auto_dir = out.auto_dir.unwrap_or(*auto_dir);
                if let Some((device, on)) = out.combine { if on { ticks.insert(device); } else { ticks.remove(&device); } }
                if let Some(edit) = out.edit { st.apply(data, edit); }
            });
        })
    }
    pub(super) fn plot(&self, at: usize) -> Rect {
        self.ctx.read_response(cell_id(tracks::graph_id(1), at).with("plot")).unwrap().rect
    }
}

pub(super) fn text_rects(out: &egui::FullOutput, text: &str) -> Vec<Rect> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
        _ => None,
    }).collect()
}

pub(super) fn texts(out: &egui::FullOutput) -> Vec<String> {
    out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect()
}

#[test]
fn shown_11_red_band_tracks_the_drawn_plate_channels() {
    use crate::ui::graph::float::LaneSet;
    let data = Arc::new(crate::model::views::sample_with_plates("plate.takm", &["M"]));
    let bands = |di: usize, lanes: LaneSet| {
        let plate = Cell::Plate { device: data.devices[di].title.clone(), lanes };
        let mut bench = Bench::new(vec2(640., 360.), Layout::stacked(vec![plate]));
        bench.data = data.clone();
        bench.draw();
        let out = bench.draw();
        let plot = bench.plot(0);
        let mut ranges: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == theme::NAV_GAP => {
                let frame = |x: f32| (x - plot.left()) / plot.width() * 10. - 0.5;
                Some(((frame(r.rect.left()) + 0.5).round() as i64, (frame(r.rect.right()) - 0.5).round() as i64))
            }
            _ => None,
        }).collect();
        ranges.sort_unstable();
        ranges
    };
    assert_eq!(bands(0, LaneSet::first(3)), [(4, 5)]);
    assert_eq!(bands(0, LaneSet::first(4)), [(4, 5), (8, 8)]);
    assert!(bands(0, LaneSet::first(2)).is_empty());
    assert!(bands(1, LaneSet::first(3)).is_empty(), "zero is a record");
}

#[test]
fn shown_11_empty_plate_channel_marks_the_full_span_in_both_graphs() {
    use crate::ui::graph::{float::LaneSet, lanes::PlateCache};
    let mut take = crate::model::views::sample_with_plates("empty.takm", &["M"]).take;
    // Plate 2 records zeros on Fx and Fy, but has no Fz records at all.
    let fz = &mut take.analog[1].channels[2];
    fz.frames = Default::default();
    fz.values = Default::default();
    let data = ViewData::build(take);
    let mut floating = PlateCache::default();
    assert!(floating.get(&data, 1, 1, LaneSet::first(2)).1.is_empty());
    assert_eq!(floating.get(&data, 1, 1, LaneSet::first(3)).1, &[(0, 9)]);
    assert!(data.devices[1].channels[2].per_frame.is_empty());
    let plate = Cell::Plate { device: data.devices[1].title.clone(), lanes: LaneSet::first(3) };
    let mut bench = Bench::new(vec2(640., 360.), Layout::stacked(vec![plate]));
    bench.data = Arc::new(data);
    bench.draw();
    let out = bench.draw();
    let plot = bench.plot(0);
    assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
        if r.fill == theme::NAV_GAP && r.rect.x_range() == plot.x_range())));
}

#[test]
fn ordinary_marker_frame_counts_lanes_once_per_pass() {
    let layout = Layout::stacked(vec![Cell::Selected { axes: Axes::default() }]);
    let mut bench = Bench::new(vec2(480.0, 624.0), layout);
    bench.draw();
    let before = bench.ctx.cumulative_pass_nr();
    content::LANE_COUNTS.with(|n| n.set(0));
    bench.draw();
    let passes = bench.ctx.cumulative_pass_nr() - before;
    assert!(passes > 0);
    assert_eq!(content::LANE_COUNTS.with(|n| n.get()), passes);
    assert_eq!(bench.st.drawn_value_lanes(0), 3);
}

#[test]
fn lanes_fill_a_tall_pane() {
    for (layout, height) in [(Layout::channels(), 624.0), (Layout::stacked(vec![Cell::Combined]), 624.0), (Layout::channels(), 180.0)] {
        let mut bench = Bench::new(vec2(480.0, height), layout);
        for _ in 0..3 { bench.draw(); }
        let bottom = 8.0 + height - graph::NAV_H;
        let plot = bench.plot(0);
        assert!((plot.bottom() - bottom).abs() < 2.0, "{height} pt: plot {plot:?}, strip from {bottom}");
        assert!(plot.top() < 8.0 + 24.0 + CHIP_H + 4.0, "toolbar and one name row above it: {plot:?}");
    }
}

#[test]
fn columns_line_up_and_a_column_with_tracks_uses_its_name_width() {
    let mut layout = Layout::stacked(vec![Cell::Selected { axes: Axes::default() }, Cell::Tracks]);
    let mut bench = Bench::new(vec2(480.0, 700.0), layout.clone());
    for _ in 0..3 { bench.draw(); }
    let plot = bench.plot(0);
    let body = bench.ctx.read_response(tracks::graph_id(1).with("tracks_body")).unwrap().rect;
    assert!((plot.left() - body.left() - tracks::name_width(480.0)).abs() < 0.6, "{plot:?} {body:?}");
    assert!((plot.right() - body.right()).abs() < 0.6, "the same frame is at the same x: {plot:?} {body:?}");
    // Four columns in 480 pt: no gutter, no letter over the curve.
    let channels = (0..16).map(|ci| model::channel(&bench.data, 2, ci).unwrap()).collect();
    layout = Layout::stacked(channels);
    let mut bench = Bench::new(vec2(480.0, 700.0), layout);
    bench.range = Some((2, 6));
    for _ in 0..3 { bench.draw(); }
    let out = bench.draw();
    assert!((bench.plot(1).width() - (480.0 - 3.0 * GAP.x) / 4.0).abs() < 0.1);
    let texts = texts(&out);
    assert_eq!(texts.iter().filter(|t| t.starts_with("AnalogChannel")).count(), 16, "in the chips only");
}

#[test]
fn a_narrow_cell_keeps_the_number_of_its_channel() {
    let data = model::tests::gait();
    let mut bench = Bench::new(vec2(280.0, 500.0), Layout::stacked((0..16).map(|ci| model::channel(&data, 2, ci).unwrap()).collect()));
    for _ in 0..2 { bench.draw(); }
    let texts = texts(&bench.draw());
    for number in 10..16 { assert!(texts.iter().any(|t| *t == number.to_string()), "{number}: {texts:?}"); }
}

#[test]
fn a_wide_grid_numbers_its_flags_and_a_narrow_one_does_not() {
    for (width, numbers) in [(480.0, 1), (270.0, 0)] {
        let mut bench = Bench::new(vec2(width, 400.0), Layout::channels());
        bench.range = Some((2, 6));
        bench.draw();
        let out = bench.draw();
        let flags = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "6"
            && t.galley.job.sections[0].format.color == Color32::BLACK)).count();
        assert_eq!(flags, numbers, "{width} pt");
    }
}

fn channel_grid(side: usize) -> Layout {
    let data = model::tests::gait();
    let cells = (0..side * side).map(|ci| model::channel(&data, 2, ci)).collect();
    Layout { rows: side, cols: side, cells, chosen: true, ..Default::default() }
}

#[test]
fn one_strip_spans_the_first_and_last_plots() {
    for (side, width) in [(2, 800.0), (4, 480.0)] {
        let mut bench = Bench::new(vec2(width, 700.0), channel_grid(side));
        bench.draw();
        let out = bench.draw();
        let (first, last) = (bench.plot(0), bench.plot(side * side - 1));
        // The gutter has a separate background to the left of the first plot.
        let strips: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == theme::NAV_BG && r.rect.left() >= first.left()
                && (r.rect.height() - graph::NAV_H).abs() < 0.01 => Some(r.rect),
            _ => None,
        }).collect();
        assert_eq!(strips.len(), 1, "{side}×{side}: {strips:?}");
        assert_eq!(strips[0].x_range(), egui::Rangef::new(first.left(), last.right()));
        assert!((strips[0].top() - last.bottom()).abs() < 0.1);
        let cursors: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if stroke.color == egui::epaint::ColorMode::Solid(theme::GRAPH_CURSOR)
                && a.y == strips[0].top() && b.y == strips[0].bottom() => Some(a.x),
            _ => None,
        }).collect();
        assert_eq!(cursors.len(), 1);
        assert!((cursors[0] - (first.left() + 0.35 * strips[0].width())).abs() < 0.1);
    }
}

#[test]
fn one_strip_keeps_the_first_tick_inside_without_a_gutter() {
    let mut bench = Bench::new(vec2(480.0, 700.0), channel_grid(2));
    let mut take = model::tests::gait().take;
    take.end_frame = 1965;
    bench.data = Arc::new(ViewData::build(take));
    bench.draw();
    let out = bench.draw();
    let bottom = bench.plot(3).bottom();
    let zero: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.pos.y >= bottom && t.galley.text() == "0" => Some(t.pos.x),
        _ => None,
    }).collect();
    assert_eq!(zero.len(), 1);
    assert!(zero[0] >= bench.plot(0).left(), "first label starts at {}", zero[0]);
}

#[test]
fn one_strip_draws_both_flag_numbers_at_grid_positions() {
    let mut bench = Bench::new(vec2(480.0, 700.0), channel_grid(4));
    bench.range = Some((2, 6));
    bench.draw();
    let out = bench.draw();
    let (left, right) = (bench.plot(0).left(), bench.plot(3).right());
    for frame in [2, 6] {
        let xs: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == frame.to_string()
                && t.galley.job.sections[0].format.color == Color32::BLACK => Some(t.pos.x + t.galley.size().x / 2.0),
            _ => None,
        }).collect();
        assert_eq!(xs.len(), 1);
        let expected = left + (frame as f32 + 0.5) / 10.0 * (right - left);
        assert!((xs[0] - expected).abs() < 1.0, "{frame}: {xs:?}, expected {expected}");
    }
}

#[test]
fn bottom_tracks_band_changes_sides_only_with_more_columns() {
    for cols in [1, 2] {
        let mut layout = channel_grid(2);
        layout.cols = cols;
        layout.cells.truncate(2 * cols);
        layout.cells[2 * cols - 1] = Some(Cell::Tracks);
        let mut bench = Bench::new(vec2(800.0, 700.0), layout);
        for _ in 0..3 { bench.draw(); }
        let id = tracks::graph_id(1);
        let rows = bench.ctx.read_response(id.with("tracks_body")).unwrap().rect;
        let band = bench.ctx.read_response(id.with("tracks_range")).unwrap().rect;
        let strip = bench.ctx.read_response(id.with("strip").with("plot")).unwrap().rect;
        let (upper, lower) = if cols == 1 { (strip, band) } else { (band, strip) };
        assert!((rows.bottom() - upper.top()).abs() < 0.6, "{cols}: {rows:?} {upper:?}");
        assert!((upper.bottom() - lower.top()).abs() < 0.6);
        assert!((lower.bottom() - (8.0 + bench.size.y)).abs() < 0.6);
        assert!((strip.left() - bench.plot(0).left()).abs() < 0.6);
        assert!((strip.right() - band.right()).abs() < 0.6);
    }
}

#[test]
fn a_finished_chain_is_named_on_its_cell_and_group_and_bypass_hides_it() {
    let data = model::tests::gait();
    let mut bench = Bench::new(vec2(560.0, 500.0), Layout::stacked(vec![model::items(&data, 0)[0].clone(), model::items(&data, 1)[0].clone()]));
    bench.st.list_open = true;
    let filters = SharedFilters::default();
    for di in 0..2 {
        let mut all = filters.lock().unwrap();
        let settings = &mut all.devices.entry(di).or_default().settings;
        settings.steps = device_filter::parse_chain("rect").unwrap();
        settings.enabled = true;
    }
    bench.filters = filters.clone();
    let count = |bench: &mut Bench| texts(&bench.draw()).iter().filter(|t| *t == "Rect").count();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while count(&mut bench) < 3 { watchdog.pause(|| "filter".into()); }
    assert_eq!(count(&mut bench), 3, "both cells and the group, no other");
    filters.lock().unwrap().devices.get_mut(&1).unwrap().settings.enabled = false;
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while count(&mut bench) != 1 { watchdog.pause(|| "bypass".into()); }
    assert!(texts(&bench.draw()).iter().any(|t| t == "Mixed"), "the group's chains differ");
}

/// 16 long channel names in 480 pt: both buttons fit beside a shorter name.
#[test]
fn a_small_cell_keeps_enlarge_and_a_mark_for_its_filter() {
    let data = model::tests::gait();
    let mut bench = Bench::new(vec2(480.0, 700.0), Layout::stacked((0..16).map(|ci| model::channel(&data, 2, ci).unwrap()).collect()));
    {
        let mut all = bench.filters.lock().unwrap();
        let settings = &mut all.devices.entry(2).or_default().settings;
        settings.steps = device_filter::parse_chain("rect").unwrap();
        settings.enabled = true;
    }
    let mark = |bench: &Bench, at: usize, name: &str| {
        // Ids are made in the pane's own Ui: look for them by place.
        bench.st.marks.iter().find(|(cell, button, _)| *cell == at && *button == name).map(|(_, _, rect)| *rect)
    };
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while mark(&bench, 15, "filter").is_none() { bench.draw(); watchdog.pause(|| "filter".into()); }
    // Beside the open list too: the number, the mark, no more.
    bench.st.list_open = true;
    for _ in 0..3 { bench.draw(); }
    assert!((0..16).all(|at| mark(&bench, at, "filter").is_some()));
    bench.st.list_open = false;
    for _ in 0..3 { bench.draw(); }
    for at in 0..16 {
        let filter = mark(&bench, at, "filter").unwrap_or_else(|| panic!("cell {at}"));
        assert!(filter.width() >= MARK_W);
        assert!(mark(&bench, at, "enlarge").is_none(), "the pointer is elsewhere");
    }
    bench.pointer = Some(bench.plot(5).center());
    for _ in 0..2 { bench.draw(); }
    let (enlarge, filter) = (mark(&bench, 5, "enlarge").unwrap(), mark(&bench, 5, "filter").unwrap());
    assert!(!enlarge.intersects(filter));
    assert!(filter.right() <= bench.plot(5).right() + 0.5, "{filter:?}");
}

#[test]
fn values_without_room_leave_a_sign() {
    let (mut wide, mut narrow) = (Bench::new(vec2(480.0, 300.0), Layout::stacked(vec![Cell::Combined])), Bench::new(vec2(110.0, 300.0), Layout::stacked(vec![Cell::Combined])));
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while !texts(&narrow.draw()).iter().any(|t| t == "···") { watchdog.pause(|| "sign".into()); }
    for _ in 0..3 { wide.draw(); }
    assert!(!texts(&wide.draw()).iter().any(|t| t == "···"));
}

#[test]
fn merge_buttons_of_a_narrow_tracks_cell_go_into_a_menu() {
    let (mut wide, mut narrow) = (Bench::new(vec2(480.0, 300.0), Layout::stacked(vec![Cell::Tracks])), Bench::new(vec2(180.0, 300.0), Layout::stacked(vec![Cell::Tracks])));
    let has = |bench: &mut Bench, text: &str| { bench.draw(); texts(&bench.draw()).iter().any(|t| t == text) };
    assert!(has(&mut wide, "Merge Up") && !has(&mut wide, "Merge"));
    assert!(has(&mut narrow, "Merge") && !has(&mut narrow, "Merge Up"));
}

#[test]
fn a_plate_cell_with_one_line_keeps_the_way_back_to_the_others() {
    let data = model::tests::gait();
    let Cell::Plate { device, .. } = model::items(&data, 0)[0].clone() else { panic!("plate") };
    let mut bench = Bench::new(vec2(480.0, 300.0), Layout::stacked(vec![Cell::Plate { device, lanes: LaneSet::first(1) }]));
    bench.pointer = Some(egui::pos2(200.0, 200.0));
    bench.draw();
    assert!(texts(&bench.draw()).iter().any(|t| t == "Lanes"));
}

/// `Show raw` puts a faint curve under the signal; the letter beside the plot is the signal's.
#[test]
fn the_letter_has_the_color_of_the_signal_not_of_the_raw_curve() {
    let data = model::tests::gait();
    let mut bench = Bench::new(vec2(480.0, 400.0), Layout::stacked(vec![model::items(&data, 0)[0].clone()]));
    {
        let mut all = bench.filters.lock().unwrap();
        let filter = all.devices.entry(0).or_default();
        filter.settings.steps = device_filter::parse_chain("rect").unwrap();
        filter.settings.enabled = true;
        filter.settings.show_raw = true;
    }
    let letter = |bench: &mut Bench| bench.draw().shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == "Z" || t.galley.text() == "Fz" => Some(t.galley.job.sections[0].format.color),
        _ => None,
    });
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while !texts(&bench.draw()).iter().any(|t| t == "Rect") { watchdog.pause(|| "filter".into()); }
    // The name comes first. A worker still makes the curve, and the letter comes with it.
    while { bench.draw(); bench.st.preparing() } { watchdog.pause(|| "curve of the filter".into()); }
    assert_eq!(letter(&mut bench).map(|c| c.a()), Some(255));
}

#[test]
fn the_strip_under_tracks_rests_with_the_rows() {
    for enabled in [true, false] {
        let mut grid = channel_grid(2);
        grid.cells[3] = Some(Cell::Tracks);
        for layout in [Layout::stacked(vec![Cell::Tracks]), grid] {
            let mut bench = Bench::new(vec2(480.0, 300.0), layout);
            bench.enabled = enabled;
            for _ in 0..3 { bench.draw(); }
            let strip = bench.ctx.read_response(tracks::graph_id(1).with("strip").with("plot")).map(|r| r.enabled);
            assert_eq!(strip, Some(enabled));
        }
    }
}

#[test]
fn changing_a_low_pass_while_playing_changes_the_curve() {
    // EMG-like: slow wave and strong noise, 3000 frames.
    let mut take = model::tests::gait().take;
    take.end_frame = 2999;
    let frames: Vec<u32> = (0..3000).collect();
    for t in &mut take.trajectories {
        t.frames = frames.clone().into();
        t.xyz = frames.iter().map(|&f| [f as f32, 1.0, 0.0]).collect::<Vec<_>>().into();
    }
    let ch = &mut take.analog[2].channels[0];
    ch.frames = frames.clone().into();
    ch.values = frames.iter().map(|&f| (f as f32 * 0.2).sin() * 100.0 + ((f * 7919) % 211) as f32 - 105.0).collect::<Vec<_>>().into();
    let data = Arc::new({ let mut d = ViewData::build(take); d.devices[2].plate = None; d });
    let cell = model::channel(&data, 2, 0).unwrap();
    let chain = |bench: &Bench, text: &str| {
        let mut all = bench.filters.lock().unwrap();
        let s = &mut all.devices.entry(2).or_default().settings;
        s.steps = device_filter::parse_chain(text).unwrap();
        s.enabled = true;
        assert!(s.show_raw, "the default");
    };
    let signal = |bench: &Bench, out: &egui::FullOutput| {
        let plot = bench.plot(0);
        let ys: Vec<f32> = out.shapes.iter().filter_map(|s| if let egui::Shape::Mesh(m) = &s.shape { Some(m) } else { None })
            .flat_map(|m| &m.vertices).filter(|v| v.color == Color32::from_rgb(200, 200, 200) && plot.contains(v.pos)).map(|v| v.pos.y).collect();
        ys.iter().copied().fold(f32::NEG_INFINITY, f32::max) - ys.iter().copied().fold(f32::INFINITY, f32::min)
    };
    let start = |text: &str| {
        let mut b = Bench::new(vec2(480.0, 400.0), Layout::stacked(vec![cell.clone()]));
        b.data = data.clone();
        chain(&b, text);
        b
    };
    let settle = |b: &mut Bench, badge: &str| {
        let dog = crate::platform::work_queue::TestWatchdog::new();
        loop {
            for r in b.st.runtimes.iter_mut().flatten() { if let Body::Device(Some(g)) = &mut r.body { g.drawn.probe_worker(); } }
            let out = b.draw();
            let named = texts(&out).iter().any(|t| t == badge);
            if named && !b.st.preparing() && signal(b, &out).is_finite() { return signal(b, &out); }
            dog.pause(|| format!("{badge}: {:?}", texts(&out)));
        }
    };
    let badge = |b: &Bench| b.filters.lock().unwrap().devices[&2].ready.as_ref().map(|o| o.badge.clone());
    // What each filter looks like at rest.
    let mut strong = start("lp:1:4");
    let dog = crate::platform::work_queue::TestWatchdog::new();
    while badge(&strong).is_none() { strong.draw(); dog.pause(|| "filter".into()); }
    let want_badge = badge(&strong).unwrap();
    let want = settle(&mut strong, &want_badge);
    // Playing with 20 Hz, then changed to 1 Hz.
    let mut b = start("lp:20:4");
    let dog = crate::platform::work_queue::TestWatchdog::new();
    while badge(&b).is_none() { b.draw(); dog.pause(|| "filter".into()); }
    let first = badge(&b).unwrap();
    let before = settle(&mut b, &first);
    b.flow = graph::Flow { rate: 100.0, speed: 100.0 };
    chain(&b, "lp:1:4");
    let dog = crate::platform::work_queue::TestWatchdog::new();
    while badge(&b).as_ref() != Some(&want_badge) { b.draw(); dog.pause(|| "filter".into()); }
    let mut now = 0.0;
    for _ in 0..400 {
        let out = b.draw();
        now = signal(&b, &out);
        // Nothing for a moment is fine, the old curve is not.
        assert!(!now.is_finite() || (now - want).abs() < 3.0, "{now:.1} pt under the new badge, not {want:.1}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let shown_badge = texts(&b.draw()).iter().any(|t| *t == want_badge);
    b.flow = Default::default();
    let paused = settle(&mut b, &want_badge);
    assert!(shown_badge && (paused - want).abs() < 3.0 && (before - want).abs() > 50.0);
    assert!((now - want).abs() < 3.0, "the curve on screen is still the 20 Hz one");
}

/// The narrow `Merge` menu is one of GRAPH's popups: known to the app, so it closes with the others.
#[test]
fn the_merge_menu_is_a_popup_like_the_others() {
    let mut bench = Bench::new(vec2(180.0, 300.0), Layout::stacked(vec![Cell::Tracks]));
    bench.draw();
    bench.ctx.memory_mut(|m| m.open_popup(Id::new(("graph_merge_menu", 0usize))));
    bench.draw();
    assert!(texts(&bench.draw()).iter().any(|t| t == "Merge Up"));
}

/// Marker 0 is edited. Cells show marker 1 to 4 and a plate: how long are they without their curve?
#[test]
fn an_edit_of_one_marker_and_the_cells_of_others() {
    let data = model::tests::gait();
    let mut cells: Vec<Cell> = (0..15).map(|i| model::marker_cell(&data, 1 + i % 4, model::Axes::default()).unwrap()).collect();
    cells.push(model::items(&data, 0)[0].clone());
    let mut b = Bench::new(vec2(1200.0, 900.0), Layout::stacked(cells));
    let mut time = 100.0f64;
    let mut frame = |b: &mut Bench| {
        for r in b.st.runtimes.iter_mut().flatten() { match &mut r.body { Body::Markers(c) => c.probe().probe_worker(), Body::Device(Some(g)) => g.drawn.probe_worker(), _ => {} } }
        time += 1.0 / 60.0;
        graph::start_frame(time.to_bits());
        b.draw();
        graph::end_frame();
        std::thread::sleep(std::time::Duration::from_millis(16));
    };
    let shown = |b: &mut Bench| b.st.runtimes.iter_mut().flatten().map(|r| match &mut r.body { Body::Markers(c) => c.probe().probe_pictures(), Body::Device(Some(g)) => g.drawn.probe_pictures(), _ => 0 }).collect::<Vec<_>>();
    for _ in 0..120 { frame(&mut b); }
    let before = shown(&mut b);
    let mut next = ViewData::build(b.data.take.clone());
    for di in 0..3 { next.devices[di].plate = (di < 2).then_some(di); }
    next.edit_revision = Some(tak_core::edit::EditDocument::unloaded("another.takm".into()).revision());
    b.data = Arc::new(next);
    let mut empty = vec![0; before.len()];
    for _ in 0..120 { frame(&mut b); for (at, n) in shown(&mut b).into_iter().enumerate() { if n < before[at] { empty[at] += 1; } } }
    assert!(before.iter().sum::<usize>() >= 45, "{before:?}");
    assert_eq!(empty, vec![0; empty.len()], "marker 0 was not on screen and is not in these cells");
    // Marker 1 itself: its cells start again, the others stay.
    let mut take = b.data.take.clone();
    let old = take.trajectories[1].xyz[0];
    take.trajectories[1].xyz[0] = [old[0] + 1.0, old[1], old[2]];
    let mut next = ViewData::build(take);
    for di in 0..3 { next.devices[di].plate = (di < 2).then_some(di); }
    next.edit_revision = Some(tak_core::edit::EditDocument::unloaded("third.takm".into()).revision());
    b.data = Arc::new(next);
    frame(&mut b);
    let now = shown(&mut b);
    let own = &b.data.markers[1].name;
    for (at, runtime) in b.st.runtimes.iter().flatten().enumerate() {
        assert_eq!(now[at] == 0, runtime.cell.saved_name() == own, "cell {at}: {now:?}");
    }
}

/// The narrow Merge menu is open and its column gets wide.
#[test]
fn merge_menu_open_while_the_cell_gets_wide() {
    let mut b = Bench::new(vec2(180.0, 300.0), Layout::stacked(vec![Cell::Tracks]));
    b.draw();
    b.ctx.memory_mut(|m| m.open_popup(Id::new(("graph_merge_menu", 0usize))));
    b.draw();
    b.size = vec2(480.0, 300.0);
    for _ in 0..5 { b.draw(); }
    assert!(!b.ctx.memory(|m| m.any_popup_open()));
    // The same when its cell is replaced.
    b.size = vec2(180.0, 300.0);
    b.draw();
    b.ctx.memory_mut(|m| m.open_popup(Id::new(("graph_merge_menu", 0usize))));
    b.draw();
    b.st.layout = Some(Layout::stacked(vec![Cell::Combined]));
    b.draw();
    assert!(!b.ctx.memory(|m| m.any_popup_open()));
}

/// One cell alone: the others make nothing, count in the budget and are back at once.
#[test]
fn hidden_cells_keep_only_their_share_of_the_pictures() {
    let data = model::tests::gait();
    let mut b = Bench::new(vec2(900.0, 700.0), Layout::stacked((0..4).map(|m| model::marker_cell(&data, m, Axes::default()).unwrap()).collect()));
    let mut time = 500.0f64;
    let mut frame = |b: &mut Bench| {
        for r in b.st.runtimes.iter_mut().flatten() { if let Body::Markers(c) = &mut r.body { c.probe().probe_worker(); } }
        time += 1.0 / 60.0;
        graph::start_frame(time.to_bits());
        b.draw();
        graph::end_frame();
        std::thread::sleep(std::time::Duration::from_millis(4));
    };
    let pictures = |b: &mut Bench| b.st.runtimes.iter_mut().flatten().map(|r| match &mut r.body { Body::Markers(c) => c.probe().probe_pictures(), _ => 0 }).collect::<Vec<_>>();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while pictures(&mut b) != [3; 4] { frame(&mut b); watchdog.pause(|| "curves".into()); }
    b.st.enlarged = Some(2);
    for _ in 0..30 { frame(&mut b); }
    assert_eq!(pictures(&mut b), [3; 4], "small ones stay");
    b.st.enlarged = None;
    frame(&mut b);
    assert_eq!(pictures(&mut b), [3; 4], "no blank on the way back");
}

/// Lanes of a COM or angle result: a slope with a hole at frame 6, one step apart.
fn body_result(letters: [&'static str; 3], axes: [usize; 3], about: [&'static str; 3], unit: &'static str) -> Arc<Curves> {
    let mut at = 0;
    Arc::new(Curves {
        lanes: letters.map(|letter| {
            let (axis, about, base) = (axes[at], about[at], at as f64 * 100.0);
            at += 1;
            let run = |frames: std::ops::Range<usize>| frames.map(|f| [f as f64, base + f as f64]).collect::<Vec<_>>();
            crate::model::body::curves::Curve { letter, axis, about, runs: Arc::new(vec![run(0..6), run(7..10)]) }
        }),
        unit,
        front: (letters[0] == "AP").then_some(Horizontal::X),
        turns: vec![],
        turned: false,
    })
}

fn com_result() -> Arc<Curves> {
    body_result(["AP", "ML", "UD"], [0, 2, 1], ["AP · C3D X", "ML · C3D Y (−file Z)", "UD · C3D Z (file Y)"], "mm")
}

/// Draw until the curves of these cells are on screen.
fn drawn_curves(bench: &mut Bench, cells: &[usize]) -> egui::FullOutput {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let out = bench.draw();
        if !bench.st.preparing() && cells.iter().all(|&at| bench.st.curves_drew(at).is_some_and(|(_, drew)| drew.solid > 0)) { return out; }
        watchdog.pause(|| "body curves".into());
    }
}

#[test]
fn the_body_group_lists_the_center_of_mass_and_the_six_joints() {
    let count = |bench: &mut Bench, text: &str| { bench.draw(); texts(&bench.draw()).iter().filter(|t| *t == text).count() };
    let mut bench = Bench::new(vec2(560.0, 700.0), Layout::channels());
    bench.st.list_open = true;
    for (text, times) in [("Body", 1), ("Center of Mass", 1), ("Hip", 1), ("Knee", 1), ("Ankle", 1), ("L", 3), ("R", 3), ("Fill grid", 2)] {
        assert_eq!(count(&mut bench, text), times, "{text}");
    }
    assert!(!bench.st.com_shown && !bench.st.angles_shown, "an open list needs nothing");
    bench.st.closed_groups[3] = true;
    assert_eq!((count(&mut bench, "Body"), count(&mut bench, "Center of Mass"), count(&mut bench, "Knee")), (1, 0, 0));
}

/// The filled boxes behind this text, top to bottom.
fn boxes(out: &egui::FullOutput, text: &str) -> Vec<(Rect, Color32)> {
    let mut found: Vec<_> = text_rects(out, text).iter().filter_map(|t| out.shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.fill.a() == 255 && r.rect.contains(t.center()) => Some((r.rect, r.fill)),
        _ => None,
    })).collect();
    found.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
    found
}

/// The `L` and `R` buttons of the list: place, fill, letter color and whether the edge is amber.
fn side_buttons(out: &egui::FullOutput) -> Vec<(&'static str, Rect, Color32, Color32, bool)> {
    let mut found: Vec<_> = ["L", "R"].into_iter().flat_map(|letter| boxes(out, letter).into_iter().map(move |(inner, fill)| {
        let ink = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == letter && inner.contains(t.visual_bounding_rect().center()) => Some(t.fallback_color),
            _ => None,
        }).unwrap();
        // The amber box lies under the fill and is the whole button.
        let edge = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == theme::WARN && r.rect.contains_rect(inner) => Some(r.rect),
            _ => None,
        });
        (letter, edge.unwrap_or(inner), fill, ink, edge.is_some())
    })).collect();
    found.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()).then(a.1.left().total_cmp(&b.1.left())));
    found
}

#[test]
fn a_joint_button_is_amber_only_while_its_markers_are_missing() {
    let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let mut missing: [[MissingMarkers; 3]; 2] = Default::default();
    missing[0][2].stretches = vec![(3, names(&["LHEE", "LTOE"])), (5, vec![])];
    missing[1][1].stretches = vec![(4, names(&["RKNE"])), (5, vec![])];
    let knee = Cell::Joint { joint: Joint::Knee, side: Side::R };
    let mut bench = Bench::new(vec2(560.0, 700.0), Layout::stacked(vec![knee]));
    bench.st.list_open = true;
    for _ in 0..3 { bench.draw(); }
    // Rows from the top: hip, knee, ankle, each left then right. The right knee has a cell.
    let plain = side_buttons(&bench.draw());
    assert_eq!(plain.len(), 6);
    assert!(plain.iter().all(|button| !button.4), "nothing calculated: as without the feature");
    let (ankle, lit) = (4, 3);
    assert_eq!((plain[lit].2, plain[lit].3), (theme::SIDE_COLORS[1], Color32::BLACK));

    bench.missing = Some(missing);
    for (frame, amber) in [(2, &[][..]), (3, &[ankle]), (4, &[lit, ankle]), (5, &[])] {
        bench.frame = frame;
        let now = side_buttons(&bench.draw());
        assert_eq!(now.len(), plain.len());
        for (at, (now, plain)) in now.iter().zip(&plain).enumerate() {
            let warned = amber.contains(&at);
            assert_eq!((now.0, now.1, now.2, now.4), (plain.0, plain.1, plain.2, warned), "same place, size and fill: {at}, frame {frame}");
            // The letter of a lit button stays black on its side color.
            assert_eq!(now.3, if warned && at != lit { theme::WARN } else { plain.3 }, "{at}, frame {frame}");
        }
    }
    // Another reason than markers: the joints say it in their cells, the buttons stay.
    bench.missing = None;
    bench.no_static = Some("no static");
    bench.frame = 4;
    assert_eq!(side_buttons(&bench.draw()), plain);
}

#[test]
fn pointing_at_an_amber_joint_button_names_the_frame_and_the_markers_first() {
    let mut missing: [[MissingMarkers; 3]; 2] = Default::default();
    missing[0][2].stretches = vec![(3, vec!["LHEE".into(), "LTOE".into()]), (4, vec!["LTOE".into()]), (5, vec![])];
    let mut bench = Bench::new(vec2(560.0, 700.0), Layout::channels());
    bench.st.list_open = true;
    bench.missing = Some(missing);
    bench.ctx.style_mut(|s| { s.interaction.tooltip_delay = 0.0; s.interaction.show_tooltips_only_when_still = false; });
    for _ in 0..3 { bench.draw(); }
    let ankle = side_buttons(&bench.draw())[4].1;
    bench.pointer = Some(ankle.center());
    let today = "Left foot relative to left shank · order X-Y-Z · deg\nAdd this cell";
    for (frame, first) in [(3, "L Ankle · Frame 3 · Missing LHEE, LTOE\n"), (4, "L Ankle · Frame 4 · Missing LTOE\n"), (5, "")] {
        bench.frame = frame;
        for _ in 0..3 { bench.draw(); }
        let shown = texts(&bench.draw());
        assert!(shown.contains(&format!("{first}{today}")), "{frame}: {shown:?}");
    }
}

#[test]
fn auto_dir_is_a_button_at_the_right_end_of_the_body_title() {
    let mut bench = Bench::new(vec2(560.0, 700.0), Layout::channels());
    bench.st.list_open = true;
    for _ in 0..2 { bench.draw(); }
    let out = bench.draw();
    let [(button, color)] = boxes(&out, "auto dir")[..] else { panic!("one button, also without a COM cell") };
    let (fill_grid, gray) = boxes(&out, "Fill grid")[0];
    let (below, _) = boxes(&out, "R")[0];
    assert_eq!((button.right(), color), (below.right(), gray), "in line with the buttons below, gray while off");
    assert_eq!((button.center().y, button.height()), (fill_grid.center().y, fill_grid.height()));
    assert!(fill_grid.right() < button.left());
    let size = |text: &str| out.shapes.iter().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.job.sections[0].format.font_id.clone()), _ => None });
    assert_eq!(size("auto dir"), size("Fill grid"));
    assert!(!texts(&out).iter().any(|t| t.contains("walking")), "no row of its own");

    let click = |bench: &mut Bench| {
        bench.pointer = Some(button.center());
        bench.draw();
        for pressed in [true, false] {
            bench.events = vec![egui::Event::PointerButton { pos: button.center(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            bench.draw();
        }
        bench.draw()
    };
    bench.ctx.style_mut(|s| { s.interaction.tooltip_delay = 0.0; s.interaction.show_tooltips_only_when_still = false; });
    bench.pointer = Some(button.center());
    for _ in 0..3 { bench.draw(); }
    assert!(texts(&bench.draw()).iter().any(|t| t.contains("AP plus = forward") && t.contains("nothing is turned")));
    let out = click(&mut bench);
    assert_eq!((bench.auto_dir, boxes(&out, "auto dir")[0]), (true, (button, BADGE_BG)));
    click(&mut bench);
    assert!(!bench.auto_dir);
    bench.st.closed_groups[3] = true;
    assert_eq!(boxes(&bench.draw(), "auto dir").len(), 1, "with the title, so also over a closed group");
}

#[test]
fn a_narrow_list_keeps_auto_dir_whole() {
    for list in (100..=190).step_by(5) {
        let mut bench = Bench::new(vec2(list as f32 + 80.0, 700.0), Layout::channels());
        bench.st.list_open = true;
        for _ in 0..2 { bench.draw(); }
        let out = bench.draw();
        let (button, _) = boxes(&out, "auto dir")[0];
        assert_eq!(button.right(), boxes(&out, "R")[0].0.right(), "{list}");
        assert!(button.contains_rect(text_rects(&out, "auto dir")[0]) && text_rects(&out, "Body")[0].right() < button.left(), "{list}");
        // `Fill grid` gives way: its first word, then nothing.
        let same_row = |text: &str| boxes(&out, text).into_iter().find(|(r, _)| r.center().y == button.center().y);
        let beside = same_row("Fill grid").or(same_row("Fill"));
        assert!(beside.is_none_or(|(r, _)| r.right() < button.left()), "{list}");
        assert_eq!((same_row("Fill grid").is_some(), beside.is_some()), (list >= 145, list >= 120), "{list}");
    }
}

#[test]
fn a_turned_com_cell_carries_the_tag_auto_dir() {
    let mut turned = Arc::into_inner(com_result()).unwrap();
    turned.turned = true;
    let turned = Arc::new(turned);
    for (width, words) in [(480.0, 1), (70.0, 0)] {
        let mut bench = Bench::new(vec2(width, 500.0), Layout::stacked(vec![Cell::com(Axes::default(), None)]));
        bench.com = Some(turned.clone());
        let out = drawn_curves(&mut bench, &[0]);
        assert_eq!(boxes(&out, "auto dir").iter().filter(|(_, color)| *color == BADGE_BG).count(), words, "{width}");
        assert!(bench.st.marks.iter().any(|&(at, name, _)| (at, name) == (0, "auto dir")), "{width}: words or an arrow");
        bench.com = Some(com_result());
        drawn_curves(&mut bench, &[0]);
        bench.draw();
        assert!(!bench.st.marks.iter().any(|&(_, name, _)| name == "auto dir"));
    }
}

#[test]
fn a_com_cell_waits_names_its_lanes_and_reads_their_values() {
    let mut bench = Bench::new(vec2(480.0, 500.0), Layout::stacked(vec![Cell::com(Axes::default(), None), Cell::com(Axes::only(1), None)]));
    let out = bench.draw();
    assert_eq!(texts(&out).iter().filter(|t| *t == "Calculating Center of Mass…").count(), 2);
    assert!(bench.st.com_shown && bench.st.preparing(), "a screenshot waits for the result");
    bench.com = Some(com_result());
    let out = drawn_curves(&mut bench, &[0, 1]);
    let y = |text: &str| out.shapes.iter().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos.y), _ => None });
    let (ap, ml, ud) = (y("AP").unwrap(), y("ML").unwrap(), y("UD").unwrap());
    assert!(ap < ml && ml < ud, "AP, ML, UD from top to bottom");
    // Frame 3. The colors are those of the file axes.
    let (_, drew) = bench.st.curves_drew(0).unwrap();
    assert_eq!(drew.values, [["3.0 mm"], ["103.0 mm"], ["203.0 mm"]]);
    assert_eq!(drew.colors, [[theme::AXIS_X], [theme::AXIS_Z], [theme::AXIS_Y]]);
    assert_eq!(drew.solid, 6, "a missing frame is a gap in each line");
    // The one-line cell was picked as file Y, which is UD.
    let (_, drew) = bench.st.curves_drew(1).unwrap();
    assert_eq!((&drew.values, &drew.colors), (&vec![vec!["203.0 mm".to_owned()]], &vec![vec![theme::AXIS_Y]]));
    assert!(texts(&out).iter().any(|t| t.replace(' ', "") == "·UD"), "{:?}", texts(&out));
}

#[test]
fn pointing_at_a_lane_letter_says_its_axis_and_fallback_letters_say_nothing() {
    let hover = |bench: &mut Bench, at: egui::Pos2| {
        bench.ctx.style_mut(|s| { s.interaction.tooltip_delay = 0.0; s.interaction.show_tooltips_only_when_still = false; });
        bench.pointer = Some(at);
        for _ in 0..3 { bench.draw(); }
        texts(&bench.draw())
    };
    let mut bench = Bench::new(vec2(480.0, 500.0), Layout::stacked(vec![Cell::com(Axes::default(), None)]));
    bench.com = Some(com_result());
    drawn_curves(&mut bench, &[0]);
    let plot = bench.plot(0);
    for (lane, about) in ["AP · C3D X", "ML · C3D Y (−file Z)", "UD · C3D Z (file Y)"].into_iter().enumerate() {
        let shown = hover(&mut bench, plot.left_top() + vec2(-30.0, plot.height() * (lane as f32 + 0.5) / 3.0));
        assert!(shown.iter().any(|t| t == about), "{about}: {shown:?}");
    }
    let name = hover(&mut bench, egui::pos2(plot.left() - 30.0, plot.top() - CHIP_H / 2.0));
    assert!(name.iter().any(|t| t == "Center of Mass\nAP · C3D X\nML · C3D Y (−file Z)\nUD · C3D Z (file Y)"), "{name:?}");
    // The rule could not decide: X, Y, Z as in a marker cell.
    bench.com = Some(body_result(["X", "Y", "Z"], [0, 1, 2], [""; 3], "mm"));
    drawn_curves(&mut bench, &[0]);
    let shown = hover(&mut bench, plot.left_top() + vec2(-30.0, 40.0));
    assert!(shown.iter().any(|t| t == "X") && !shown.iter().any(|t| t.contains("C3D")), "{shown:?}");
}

#[test]
fn angle_cells_show_degrees_and_what_they_are_without_direction_words() {
    let mut layout = Layout::stacked(vec![]);
    layout.fill_joints();
    let mut bench = Bench::new(vec2(1200.0, 700.0), layout.clone());
    assert_eq!(texts(&bench.draw()).iter().filter(|t| *t == "Calculating joint angles…").count(), 6);
    assert!(bench.st.angles_shown && !bench.st.com_shown && bench.st.preparing());
    bench.angles = Some(body_result(["X", "Y", "Z"], [0, 1, 2], [""; 3], "°"));
    let out = drawn_curves(&mut bench, &[0, 1, 2, 3, 4, 5]);
    for name in ["L Hip", "L Knee", "L Ankle", "R Hip", "R Knee", "R Ankle"] {
        assert_eq!(texts(&out).iter().filter(|t| *t == name).count(), 1, "{name}");
    }
    assert_eq!(bench.st.curves_drew(1).unwrap().1.values, [["3.0°"], ["103.0°"], ["203.0°"]]);
    // The list lights both letters and the name, and its clicks are one gesture each.
    let data = bench.data.clone();
    bench.st.apply(&data, Edit::Joint(Joint::Knee));
    assert_eq!(bench.st.layout.as_ref().unwrap().cells.iter().flatten().count(), 4);
    bench.st.apply(&data, Edit::FillJoints);
    assert_eq!(bench.st.layout, Some(layout));
}

#[test]
fn a_reason_stands_where_the_curve_would_be_and_the_old_curve_goes() {
    let mut bench = Bench::new(vec2(480.0, 300.0), Layout::stacked(vec![Cell::com(Axes::default(), None)]));
    bench.com = Some(com_result());
    drawn_curves(&mut bench, &[0]);
    let first = bench.st.curves_drew(0).unwrap().0.clone();
    bench.draw();
    assert!(Arc::ptr_eq(&first, bench.st.curves_drew(0).unwrap().0));
    bench.com = None;
    bench.draw();
    assert!(bench.st.curves_drew(0).is_none());
    bench.st.off_screen();
    assert!(!bench.st.preparing() && !bench.st.com_shown);
}

#[test]
fn a_cell_without_a_static_says_why_and_offers_to_pick_one() {
    const WHY: &str = "같은 날 static 파일이 없어 각도를 계산할 수 없어요.";
    let mut layout = Layout::stacked(vec![Cell::Joint { joint: Joint::Knee, side: Side::L }]);
    layout.reshape(1, 1);
    let mut bench = Bench::new(vec2(700.0, 300.0), layout);
    bench.no_static = Some(WHY);
    let out = bench.draw();
    assert!(texts(&out).iter().any(|t| t == WHY), "{:?}", texts(&out));
    assert!(!bench.st.preparing(), "a screenshot does not wait for a static");
    let link = text_rects(&out, "Pick Static…");
    let why = text_rects(&out, WHY);
    assert!(link.len() == 1 && link[0].top() > why[0].bottom(), "below the reason: {link:?} {why:?}");
    assert!((link[0].center().x - why[0].center().x).abs() < 1.0);
    let asks = |bench: &mut Bench, at: egui::Pos2| {
        bench.asked = false;
        bench.pointer = Some(at);
        bench.draw();
        for pressed in [true, false] {
            bench.events = vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            bench.draw();
        }
        bench.asked
    };
    assert!(!asks(&mut bench, why[0].center()), "only the link asks");
    assert!(asks(&mut bench, link[0].center()));
    bench.enabled = false;
    assert!(!asks(&mut bench, link[0].center()), "not while a Comment is being made");
    bench.enabled = true;
    // No room for both: the link stays.
    bench.size = vec2(260.0, 120.0);
    bench.draw();
    let out = bench.draw();
    assert_eq!(text_rects(&out, "Pick Static…").len(), 1);
}

#[test]
fn list_arrows_and_cut_names_keep_their_shape() {
    let at = egui::pos2(20.25, 10.0);
    let arrow = |points: [egui::Pos2; 3]| egui::Shape::convex_polygon(points.to_vec(), theme::TEXT, Stroke::NONE);
    assert_eq!(theme::drawn(|ui| theme::triangle(ui.painter(), at, theme::Arrow::Down, theme::TEXT)),
        [arrow([pos2(16.25, 7.5), pos2(24.25, 7.5), pos2(20.25, 13.0)])], "open: down");
    assert_eq!(theme::drawn(|ui| theme::triangle(ui.painter(), at, theme::Arrow::Right, theme::TEXT)),
        [arrow([pos2(17.75, 6.0), pos2(23.25, 10.0), pos2(17.75, 14.0)])], "closed: right");
    theme::drawn(|ui| {
        let parts = [("LKNE and more".to_owned(), theme::TEXT), (" Z".to_owned(), theme::TEXT_DIM)];
        for (width, limit) in [(30.0, 30.0), (0.0, 1.0), (f32::INFINITY, f32::INFINITY)] {
            let name = elided(ui.painter(), &parts, 10.5, width);
            assert_eq!((name.job.wrap.max_width, name.job.wrap.max_rows, name.job.wrap.break_anywhere), (limit, 1, true));
            assert_eq!((name.rows.len(), name.elided), (1, width.is_finite()));
            assert_eq!(name.job.sections.iter().map(|s| s.format.color).collect::<Vec<_>>(), [theme::TEXT, theme::TEXT_DIM]);
        }
    });
}
