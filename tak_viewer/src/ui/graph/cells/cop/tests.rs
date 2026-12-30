use super::super::{tests::{text_rects, texts, Bench}, *};
use crate::model::plates::tests::{step, ticks, walk};
use super::{Fit, PathKey, Shape};
use crate::platform::work_queue::TestWatchdog;

fn plates(size: egui::Vec2, cells: Vec<Cell>) -> Bench {
    let mut bench = Bench::new(size, Layout::stacked(cells));
    bench.data = Arc::new(walk("steps", &step()));
    bench.ticks = ticks(&["Left", "Right"]);
    bench
}
fn sum(lanes: LaneSet) -> Cell { Cell::PlateSum { lanes } }
fn cop(device: Option<&str>, view: CopView) -> Cell { Cell::Cop { device: device.map(|name| format!("Force plate: {name}")), view } }
fn floor() -> Cell { cop(None, CopView::Floor) }

fn ready(bench: &mut Bench) -> egui::FullOutput {
    let watchdog = TestWatchdog::new();
    bench.draw();
    while { bench.draw(); bench.st.preparing() } { watchdog.pause(|| "plate cells".into()); }
    bench.draw()
}
fn press(bench: &mut Bench, at: egui::Pos2) -> egui::FullOutput {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    bench.pointer = Some(at);
    bench.draw();
    for pressed in [true, false] { bench.events.push(button(pressed)); bench.draw(); }
    ready(bench)
}
fn mark(bench: &Bench, at: usize, name: &str) -> Option<Rect> {
    bench.st.marks.iter().find(|(cell, button, _)| *cell == at && *button == name).map(|(_, _, rect)| *rect)
}
fn meshes(out: &egui::FullOutput, color: Color32) -> Vec<Rect> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == color) => Some(mesh.calc_bounds()),
        _ => None,
    }).collect()
}
/// Floor numbers on the maps.
fn numbers(out: &egui::FullOutput) -> Vec<String> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.job.sections[0].format.color == theme::FLOOR_NUMBER => Some(t.galley.text().to_owned()),
        _ => None,
    }).collect()
}
fn dot(out: &egui::FullOutput) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|s| match &s.shape {
        Shape::Circle(c) if c.stroke.color == Color32::WHITE && c.radius > 2.5 => Some(c.center),
        _ => None,
    })
}

/// Rows of a grid: `f` has a floor map, `t` none. Heights from the rule in `docs/device-grid.md`.
#[test]
fn a_row_with_a_floor_map_is_twice_as_high_and_all_heights_fill_the_pane() {
    let area = Rect::from_min_size(egui::pos2(10.0, 20.0), vec2(500.0, 600.0));
    for (rows, cols) in [("f", 1), ("t", 1), ("ft", 1), ("tf", 1), ("ff", 1), ("ftt", 1), ("tft", 1), ("fft", 1), ("tttf", 1), ("ffff", 1), ("tttt", 1), ("tf", 2), ("ft", 2), ("ft", 4)] {
        let mut layout = Layout::stacked(vec![Cell::Tracks]);
        layout.reshape(rows.len(), cols);
        layout.cells = vec![None; rows.len() * cols];
        for (row, kind) in rows.chars().enumerate() {
            // The map stands in the last column: its neighbours, also empty ones, are as high.
            layout.cells[row * cols + cols - 1] = Some(if kind == 'f' { floor() } else { cop(None, CopView::Time) });
        }
        let grid = Grid::new(area, &layout, None);
        let units = rows.chars().map(|kind| if kind == 'f' { 2.0 } else { 1.0 }).collect::<Vec<f32>>();
        let count: f32 = units.iter().sum();
        let unit = (600.0 - 18.0 - 3.0 * (count - 1.0)) / count;
        let mut top = 20.0;
        for (row, own) in units.iter().enumerate() {
            for col in 0..cols {
                let rect = grid.rect(row * cols + col);
                assert!((rect.top() - top).abs() < 0.01, "{rows} row {row}: {rect:?}, from {top}");
                assert!((rect.height() - (own * unit + (own - 1.0) * 3.0)).abs() < 0.01, "{rows} row {row}: {rect:?}");
                assert!((rect.left() - (10.0 + col as f32 * (grid.column_width() + 4.0))).abs() < 0.01);
            }
            top += own * unit + (own - 1.0) * 3.0 + 3.0;
        }
        assert!((top - 3.0 - (620.0 - 18.0)).abs() < 0.01, "{rows}: the strip begins where the last row ends");
        // Without a map the heights are what they were before there were maps.
        if !rows.contains('f') {
            let before = (area.height() - graph::NAV_H - GAP.y * (rows.len() as f32 - 1.0)) / rows.len() as f32;
            assert!((grid.rect(0).height() - before).abs() < 0.01);
        }
        let alone = Grid::new(area, &layout, Some(0));
        assert_eq!(alone.rect(0), Rect::from_min_size(area.min, vec2(500.0, 582.0)), "enlarged: the whole pane");
    }
}

#[test]
fn the_switch_changes_view_and_height_and_not_the_curves_of_other_cells() {
    let mut bench = plates(vec2(480.0, 624.0), vec![sum(LaneSet::first(3)), cop(None, CopView::Time)]);
    let out = ready(&mut bench);
    for text in ["Combined 1+2", " · COP", "Time", "Floor"] { assert!(!text_rects(&out, text).is_empty(), "{text}: {:?}", texts(&out)); }
    let force = bench.plot(0);
    assert!((force.height() - bench.plot(1).height()).abs() < 0.1, "a line graph has one height");
    let switch = text_rects(&out, "Floor")[0];
    let out = press(&mut bench, switch.center());
    assert!(bench.st.layout.as_ref().unwrap().cells[1].as_ref().unwrap().is_floor());
    assert!(bench.plot(0).height() < force.height() - 60.0, "the map takes from the other cell");
    assert_eq!(numbers(&out), ["1", "2"]);
    for text in ["X mm", "Y mm"] { assert!(!text_rects(&out, text).is_empty(), "{text}: {:?}", texts(&out)); }
    assert!(!meshes(&out, theme::PLATE_SUM).is_empty(), "the path");
    // The pointer over the cell brings the other buttons: the switch stays where it is.
    assert_eq!(text_rects(&out, "Floor")[0].center().x, switch.center().x);
    let time = text_rects(&out, "Time")[0].center();
    press(&mut bench, time);
    assert!((bench.plot(0).height() - force.height()).abs() < 0.1);
}

#[test]
fn a_narrow_cop_cell_has_a_menu_for_its_switch() {
    let mut bench = plates(vec2(150.0, 500.0), vec![cop(None, CopView::Time), Cell::Tracks]);
    let out = ready(&mut bench);
    assert!(text_rects(&out, "1+2").len() == 1 && text_rects(&out, " COP").len() == 1 && text_rects(&out, "Time").is_empty(), "{:?}", texts(&out));
    let menu = mark(&bench, 0, "view").unwrap().center();
    let out = press(&mut bench, menu);
    let choice = text_rects(&out, "Floor")[0].center();
    press(&mut bench, choice);
    assert!(bench.st.layout.as_ref().unwrap().cells[0].as_ref().unwrap().is_floor());
    let menu = mark(&bench, 0, "view").unwrap().center();
    let out = press(&mut bench, menu);
    let enlarge = text_rects(&out, "Enlarge")[0].center();
    press(&mut bench, enlarge);
    assert_eq!(bench.st.enlarged, Some(0));
    // As narrow as beside an open list: the name goes first, the menu stays.
    const EDGE: f32 = 8.0; // The panel begins here.
    for width in [280.0, 300.0, 340.0] {
        let mut bench = plates(vec2(width, 300.0), vec![floor(), cop(Some("Left"), CopView::Time)]);
        bench.st.layout.as_mut().unwrap().reshape(1, 2);
        bench.st.list_open = true;
        let out = ready(&mut bench);
        let [left, right] = [0, 1].map(|at| mark(&bench, at, "view").unwrap_or_else(|| panic!("{width}: {:?}", texts(&out))));
        assert!(left.right() < right.left() && right.right() <= EDGE + width, "{width}: {left:?} {right:?}");
    }
}

#[test]
fn the_mouse_on_a_floor_map_changes_no_time_and_no_range() {
    let mut bench = plates(vec2(480.0, 624.0), vec![floor(), sum(LaneSet::first(3))]);
    bench.range = Some((2, 6));
    let out = ready(&mut bench);
    let extent = graph::action_log_extent(&bench.ctx, tracks::graph_id(1));
    let at = dot(&out).expect("a dot at frame 3");
    for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let event = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let to = at + vec2(70.0, 40.0);
        bench.pointer = Some(at);
        bench.events = vec![event(at, true)];
        bench.draw();
        bench.pointer = Some(to);
        bench.draw();
        bench.events = vec![event(to, false), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 60.0), modifiers: Default::default() }];
        bench.draw();
        bench.draw();
    }
    assert_eq!((bench.range, graph::action_log_extent(&bench.ctx, tracks::graph_id(1))), (Some((2, 6)), extent));
    assert_eq!(bench.st.drawn_value_lanes(0), 0, "no lane to scale");
}

#[test]
fn a_floor_map_keeps_its_place_in_every_frame_and_range() {
    let mut bench = plates(vec2(480.0, 400.0), vec![floor()]);
    let out = ready(&mut bench);
    let outlines = |out: &egui::FullOutput| out.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Path(p) if p.fill == theme::FLOOR_PLATE_FILL => Some(p.points.clone()), _ => None,
    }).collect::<Vec<_>>();
    let plates = outlines(&out);
    assert_eq!(plates.len(), 2);
    let builds = |bench: &Bench| { let Some(Body::Floor(map)) = bench.st.runtimes[0].as_ref().map(|r| &r.body) else { panic!("map") }; map.builds };
    let before = builds(&bench);
    // Left plate: 0.4 × 0.6 m around x = 0, as high as it is on the floor.
    let size = Rect::from_points(&plates[0]).size();
    assert!((size.x / size.y - 0.4 / 0.6).abs() < 1e-3, "one scale for both directions: {size:?}");
    let scale = f64::from(size.x) / 400.0;
    let left = Rect::from_points(&plates[0]).center();
    for frame in 0..9 {
        bench.frame = frame;
        let out = bench.draw();
        assert_eq!(outlines(&out), plates);
        let Some(Body::Floor(_)) = bench.st.runtimes[0].as_ref().map(|r| &r.body) else { panic!("map") };
        let cop = bench.st.plates.get(&bench.data, &[0, 1], None).unwrap().cop_at(frame).unwrap();
        let want = left + vec2((cop[0] * scale) as f32, (-cop[1] * scale) as f32);
        assert!(dot(&out).unwrap().distance(want) < 0.1, "{frame}");
    }
    let whole = meshes(&bench.draw(), theme::PLATE_SUM)[0];
    graph::restore_extent(&bench.ctx, tracks::graph_id(1), Some((-0.5, 3.5)));
    bench.frame = 2;
    let out = ready(&mut bench);
    let part = meshes(&out, theme::PLATE_SUM)[0];
    assert!(part.width() < whole.width() / 4.0, "only the frames in view: {part:?} of {whole:?}");
    assert_eq!(outlines(&out), plates);
    assert_eq!(builds(&bench), before, "nothing fixed is made again");
}

#[test]
fn a_floor_map_of_one_plate_shows_no_other_one() {
    let mut bench = plates(vec2(480.0, 400.0), vec![cop(Some("Right"), CopView::Floor)]);
    bench.ticks.clear();
    bench.frame = 5;
    let out = ready(&mut bench);
    assert_eq!(numbers(&out), ["2"]);
    assert!(!meshes(&out, theme::AXIS_Z).is_empty() && meshes(&out, theme::PLATE_SUM).is_empty());
    assert!(texts(&out).iter().any(|t| t == "X 500.0") && texts(&out).iter().any(|t| t == "Y 0.0"), "{:?}", texts(&out));
}

#[test]
fn no_load_and_a_missing_sample_say_different_things() {
    for cells in [vec![floor()], vec![cop(None, CopView::Time)], vec![sum(LaneSet::first(3))], vec![sum(LaneSet::only(2))]] {
        let mut bench = plates(vec2(480.0, 400.0), cells.clone());
        bench.frame = 9;
        let out = ready(&mut bench);
        assert_eq!(text_rects(&out, "No load").len(), 1, "{cells:?}: {:?}", texts(&out));
        assert!(texts(&out).iter().any(|t| t.ends_with('—')), "{cells:?}: {:?}", texts(&out));
        assert!(dot(&out).is_none());
        bench.frame = 5;
        assert!(text_rects(&ready(&mut bench), "No load").is_empty());
        bench.data = Arc::new(walk("holes", &[("Left", 1, Some(|f| (f != 5).then_some((300.0, [0.0; 2])))), step()[1]]));
        bench.st.reset();
        bench.st.layout = Some(Layout::stacked(cells.clone()));
        let out = ready(&mut bench);
        assert!(text_rects(&out, "No load").is_empty() && texts(&out).iter().any(|t| t.ends_with('—')), "{cells:?}: {:?}", texts(&out));
    }
}

#[test]
fn a_new_minimum_force_shows_at_once() {
    let mut bench = plates(vec2(480.0, 400.0), vec![floor()]);
    bench.frame = 8;
    assert!(dot(&ready(&mut bench)).is_some(), "100 N on one plate");
    bench.minimum_force = Some(100.5);
    let out = ready(&mut bench);
    assert!(dot(&out).is_none() && text_rects(&out, "No load").len() == 1);
    bench.minimum_force = Some(100.0);
    assert!(dot(&ready(&mut bench)).is_some());
}

#[test]
fn cells_follow_the_ticks_of_the_list() {
    let mut bench = plates(vec2(560.0, 624.0), vec![sum(LaneSet::first(3)), floor()]);
    bench.st.list_open = true;
    bench.ticks = ticks(&["Left"]);
    let out = ready(&mut bench);
    assert_eq!(text_rects(&out, plates::TICK_TWO).len(), 2, "{:?}", texts(&out));
    for text in ["Combine", "Choose one more plate"] { assert_eq!(text_rects(&out, text).len(), 1, "{text}"); }
    let row = text_rects(&out, "Right")[0].center();
    // The box at the right end of the row.
    let tick = |out: &egui::FullOutput, y: f32| out.shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect.size() == vec2(11.0, 11.0) && (r.rect.center().y - y).abs() < 4.0 => Some(r.rect.center()), _ => None,
    }).next().unwrap();
    let at = tick(&out, row.y);
    let out = press(&mut bench, at);
    assert_eq!(bench.ticks, ticks(&["Left", "Right"]));
    assert_eq!(text_rects(&out, "Combined 1+2").len(), 3, "the row and both cells");
    assert!(text_rects(&out, "Choose one more plate").is_empty());
    let out = press(&mut bench, at);
    assert_eq!(bench.ticks, ticks(&["Left"]));
    assert!(text_rects(&out, "Combined 1+2").is_empty() && dot(&out).is_none());
}

#[test]
fn the_list_offers_a_combination_only_with_two_plates() {
    let load = step()[0].2;
    for (plates, combines, groups) in [(vec![], false, 0), (vec![("Left", 1, load)], false, 1), (vec![("Left", 1, load), ("Unknown", 2, None)], false, 1), (step().to_vec(), true, 1)] {
        let mut bench = Bench::new(vec2(560.0, 624.0), Layout::channels());
        bench.data = Arc::new(walk("list", &plates));
        bench.ticks = ticks(&["Left", "Right", "Unknown"]);
        bench.st.list_open = true;
        let out = ready(&mut bench);
        assert_eq!(text_rects(&out, "Force plates").len(), groups);
        assert_eq!(text_rects(&out, "COP").len(), plates.len() + usize::from(combines));
        assert_eq!((text_rects(&out, "Combine").len(), text_rects(&out, "Combined 1+2").len()), (usize::from(combines), usize::from(combines)));
    }
}

#[test]
fn buttons_of_the_combined_row_open_light_and_close_their_cells() {
    let mut bench = plates(vec2(560.0, 624.0), vec![Cell::Tracks]);
    bench.st.list_open = true;
    let out = ready(&mut bench);
    let name = text_rects(&out, "Combined 1+2")[0].center();
    let button = |out: &egui::FullOutput, text: &str| text_rects(out, text).into_iter().find(|r| (r.center().y - name.y).abs() < 4.0).unwrap().center();
    let cells = |bench: &Bench| bench.st.layout.as_ref().unwrap().cells.iter().flatten().cloned().collect::<Vec<_>>();
    let out = press(&mut bench, name);
    assert_eq!(cells(&bench), [Cell::Tracks, sum(LaneSet::first(3))], "one cell with three lines");
    let at = button(&out, "Fz");
    let out = press(&mut bench, at);
    assert_eq!(cells(&bench)[2], sum(LaneSet::only(2)));
    let at = button(&out, "COP");
    press(&mut bench, at);
    assert_eq!(cells(&bench)[3], cop(None, CopView::Time), "it opens on Time");
    bench.st.apply(&bench.data.clone(), Edit::Cop(3, CopView::Floor));
    ready(&mut bench);
    press(&mut bench, at);
    assert_eq!(cells(&bench).len(), 3, "COP closes its cell in either view");
    press(&mut bench, name);
    assert_eq!(cells(&bench), [Cell::Tracks, sum(LaneSet::only(2))]);
}

#[test]
fn curves_of_added_plates_are_one_color_and_their_letters_keep_the_axes() {
    let mut bench = plates(vec2(480.0, 400.0), vec![sum(LaneSet::first(3))]);
    let out = ready(&mut bench);
    for (letter, color) in crate::ui::graph::float::PLATE_LANES.into_iter().take(3) {
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == letter && t.galley.job.sections[0].format.color == color)), "{letter}");
    }
    let (curves, drew) = bench.st.curves_drew(0).unwrap();
    assert_eq!((curves.lanes[2].letter, drew.solid), ("Fz", 3));
}

#[test]
fn a_filter_is_named_on_the_cells_it_changes() {
    let mut bench = plates(vec2(640.0, 500.0), vec![sum(LaneSet::first(3)), floor()]);
    for di in 0..2 {
        let mut all = bench.filters.lock().unwrap();
        let settings = &mut all.devices.entry(di).or_default().settings;
        settings.steps = device_filter::parse_chain("rect").unwrap();
        settings.enabled = true;
    }
    let watchdog = TestWatchdog::new();
    while mark(&bench, 1, "filter").is_none() { bench.draw(); watchdog.pause(|| "filter".into()); }
    assert_eq!(text_rects(&ready(&mut bench), "Rect").len(), 2);
    // The enlarge mark comes with the pointer.
    bench.pointer = mark(&bench, 1, "filter").map(|rect| rect.center());
    ready(&mut bench);
    let at = mark(&bench, 1, "filter").unwrap().center();
    press(&mut bench, at);
    assert_eq!(bench.st.filter.as_ref().map(|f| f.devices.clone()), Some(vec![0, 1]), "one box for both plates");
    bench.filters.lock().unwrap().devices.get_mut(&1).unwrap().settings.enabled = false;
    let watchdog = TestWatchdog::new();
    while text_rects(&bench.draw(), "Mixed").len() < 2 { watchdog.pause(|| "one filter off".into()); }
    // The same cutoff with another order reads the same on a badge.
    for (di, order) in [(0, 2), (1, 4)] {
        let mut all = bench.filters.lock().unwrap();
        let settings = &mut all.devices.get_mut(&di).unwrap().settings;
        (settings.enabled, settings.steps) = (true, vec![tak_core::signal::Step::LowPass { cutoff_hz: 6.0, order, zero_phase: true }]);
    }
    let done = |bench: &Bench| bench.filters.lock().unwrap().devices.values().all(|device| device.ready.as_ref().is_some_and(|output| output.badge == "LP 6"));
    let watchdog = TestWatchdog::new();
    while { bench.draw(); !done(&bench) } { watchdog.pause(|| "two orders".into()); }
    assert_eq!(text_rects(&ready(&mut bench), "Mixed").len(), 2);
}

/// A screenshot waits for `preparing`.
#[test]
fn nothing_waits_for_a_map_or_values_that_are_not_shown() {
    let mut bench = plates(vec2(560.0, 700.0), vec![floor(), cop(Some("Left"), CopView::Floor)]);
    let never = |bench: &mut Bench| {
        let Some(Body::Floor(map)) = bench.st.runtimes[0].as_mut().map(|r| &mut r.body) else { panic!("a floor map") };
        let (key, _) = map.path.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        map.job = Some((key, rx));
        tx
    };
    ready(&mut bench);
    let _tx = never(&mut bench);
    bench.draw();
    assert!(bench.st.preparing());
    bench.ticks = ticks(&["Left"]);
    let out = bench.draw();
    assert!(!bench.st.preparing() && text_rects(&out, plates::TICK_TWO).len() == 1, "a text needs no path");
    bench.ticks = ticks(&["Left", "Right"]);
    assert!(dot(&ready(&mut bench)).is_some());
    // Behind an enlarged cell.
    bench.minimum_force = Some(50.0);
    bench.draw();
    bench.st.enlarged = Some(1);
    ready(&mut bench);
    bench.st.enlarged = None;
    ready(&mut bench);
}

#[test]
fn a_long_path_is_thinned_to_what_the_eye_sees() {
    let loads = |walk: &ViewData| {
        let mut cache = plates::Cache::default();
        let (ctx, data) = (egui::Context::default(), Arc::new(walk.clone()));
        let watchdog = TestWatchdog::new();
        loop {
            if let Some(loads) = cache.get(&data, &[0, 1], Some((&ctx, &[Default::default(), Default::default()], None))) { return loads; }
            watchdog.pause(|| "plates".into());
        }
    };
    let loads = loads(&walk("steps", &step()));
    let fit = Fit { center: [0.0, 0.0], scale: 1.0, middle: egui::Pos2::ZERO };
    let key = |fit: Fit| PathKey { loads: loads.clone(), frames: (0, 9), fit, color: Color32::WHITE, wide: true, pixels_per_point: 1.0 };
    let lines = key(fit).lines();
    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [9], "frame 9 has no load");
    // So small that all points are one: the ends stay.
    let lines = key(Fit { scale: 1e-6, ..fit }).lines();
    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [2]);
}

#[test]
fn a_load_that_comes_and_goes_draws_no_more_than_a_steady_one() {
    use tak_core::view_data::PlateLoad;
    // Every other frame of 60,000, all over a square metre.
    let frames = (0..60_000).map(|f| if f % 2 == 0 {
        PlateLoad::On { force: [0.0, 0.0, 100.0], cop: [f64::from(f * 7919 % 100_003) / 100_003.0, 0.0, f64::from(f * 30_011 % 99_991) / 99_991.0] }
    } else { PlateLoad::Light }).collect();
    let loads = Arc::new(plates::Loads::new(0, frames));
    let key = PathKey { loads, frames: (0, 59_999), fit: Fit { center: [0.5, 0.5], scale: 0.5, middle: egui::pos2(250.0, 250.0) }, color: Color32::WHITE, wide: true, pixels_per_point: 1.0 };
    let lines = key.lines();
    let drawn: usize = lines.iter().map(Vec::len).sum();
    assert!((1000..=4000).contains(&drawn), "{drawn}");
    let bounds = Rect::from_points(&lines.concat());
    assert!(bounds.width() > 480.0 && bounds.height() > 480.0, "still all over the map: {bounds:?}");
}

#[test]
fn a_pressure_center_far_off_the_plates_does_not_shrink_them_away() {
    let plates = [(1, [[0.0, 0.0], [400.0, 0.0], [400.0, 600.0], [0.0, 600.0]])];
    let free = Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 300.0));
    let whole = |fit: Fit| Rect::from_two_pos(fit.at([0.0, 0.0]), fit.at([400.0, 600.0]));
    let near = Fit::new(free, &plates, Some([[100.0, 100.0], [300.0, 700.0]]));
    assert!((whole(near).height() - 300.0 * 600.0 / 700.0).abs() < 0.1, "a little outside is shown");
    assert!((near.at([200.0, 700.0]).y - 0.0).abs() < 0.1);
    let far = Fit::new(free, &plates, Some([[-90000.0, 100.0], [300.0, 90000.0]]));
    assert!(whole(far).height() > 100.0, "{:?}", whole(far));
    assert_eq!(Fit::new(free, &plates, None).at([200.0, 300.0]), free.center());
}
