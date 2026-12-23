use super::*;

/// The pane alone, at any size.
struct Bench {
    ctx: egui::Context,
    data: Arc<ViewData>,
    st: State,
    tracks: tracks::State,
    size: egui::Vec2,
    range: Option<(i64, i64)>,
    filters: SharedFilters,
    pointer: Option<egui::Pos2>,
    enabled: bool,
    flow: graph::Flow,
}

impl Bench {
    fn new(size: egui::Vec2, layout: Layout) -> Self {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let st = State { layout: Some(layout), ..Default::default() };
        Self { ctx, data: Arc::new(model::tests::gait()), st, tracks: Default::default(), size, range: None, filters: Default::default(), pointer: None, enabled: true, flow: Default::default() }
    }
    fn draw(&mut self) -> egui::FullOutput {
        let Self { ctx, data, st, tracks, size, range, filters, pointer, enabled, flow } = self;
        let events = pointer.map(egui::Event::PointerMoved).into_iter().collect();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let room = Rect::from_min_size(ui.max_rect().min, *size);
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(room));
                show(&mut ui, st, Pane {
                    slot: 0, file_id: 1, data, frame: 3, flow: *flow, selected: &BTreeSet::from([0]), primary: Some(0),
                    graphed: (vec![0], 1), offered: vec![0], locked: false, overlays: [None; 2], shown: [true; 3],
                    comments: &Comments::default(), picked: None, range, tracks, chosen_plate: None, emg_failure: None,
                    filters, names: &Default::default(), recording: false, enabled: *enabled,
                    start: &Layout::channels, presets: &Vec::new,
                });
            });
        })
    }
    fn plot(&self, at: usize) -> Rect {
        self.ctx.read_response(cell_id(tracks::graph_id(1), at).with("plot")).unwrap().rect
    }
}

fn texts(out: &egui::FullOutput) -> Vec<String> {
    out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect()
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
    let watchdog = crate::work_queue::TestWatchdog::new();
    while count(&mut bench) < 3 { watchdog.pause(|| "filter".into()); }
    assert_eq!(count(&mut bench), 3, "both cells and the group, no other");
    filters.lock().unwrap().devices.get_mut(&1).unwrap().settings.enabled = false;
    let watchdog = crate::work_queue::TestWatchdog::new();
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
    let watchdog = crate::work_queue::TestWatchdog::new();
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
    let watchdog = crate::work_queue::TestWatchdog::new();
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
    let watchdog = crate::work_queue::TestWatchdog::new();
    while !texts(&bench.draw()).iter().any(|t| t == "Rect") { watchdog.pause(|| "filter".into()); }
    for _ in 0..200 { bench.draw(); std::thread::sleep(std::time::Duration::from_millis(1)); }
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
        let dog = crate::work_queue::TestWatchdog::new();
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
    let dog = crate::work_queue::TestWatchdog::new();
    while badge(&strong).is_none() { strong.draw(); dog.pause(|| "filter".into()); }
    let want_badge = badge(&strong).unwrap();
    let want = settle(&mut strong, &want_badge);
    // Playing with 20 Hz, then changed to 1 Hz.
    let mut b = start("lp:20:4");
    let dog = crate::work_queue::TestWatchdog::new();
    while badge(&b).is_none() { b.draw(); dog.pause(|| "filter".into()); }
    let first = badge(&b).unwrap();
    let before = settle(&mut b, &first);
    b.flow = graph::Flow { rate: 100.0, speed: 100.0 };
    chain(&b, "lp:1:4");
    let dog = crate::work_queue::TestWatchdog::new();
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
        graph::start_frame(time.to_bits(), Some(graph::FRAME_WORK));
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
        graph::start_frame(time.to_bits(), Some(graph::FRAME_WORK));
        b.draw();
        graph::end_frame();
        std::thread::sleep(std::time::Duration::from_millis(4));
    };
    let pictures = |b: &mut Bench| b.st.runtimes.iter_mut().flatten().map(|r| match &mut r.body { Body::Markers(c) => c.probe().probe_pictures(), _ => 0 }).collect::<Vec<_>>();
    let watchdog = crate::work_queue::TestWatchdog::new();
    while pictures(&mut b) != [3; 4] { frame(&mut b); watchdog.pause(|| "curves".into()); }
    b.st.enlarged = Some(2);
    for _ in 0..30 { frame(&mut b); }
    assert_eq!(pictures(&mut b), [3; 4], "small ones stay");
    b.st.enlarged = None;
    frame(&mut b);
    assert_eq!(pictures(&mut b), [3; 4], "no blank on the way back");
}
