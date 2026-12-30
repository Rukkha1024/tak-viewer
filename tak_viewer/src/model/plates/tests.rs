use super::*;
use crate::model::graph_cells::CopView;
use crate::ui::graph::float::LaneSet;
use tak_core::tak::{AnalogChannel, AnalogDevice, DeviceSampling, ForcePlate};

/// Force up and the place it acts on (metres from the middle of the plate) in every frame, or no sample.
type Load = fn(u32) -> Option<(f32, [f32; 2])>;

/// Ten frames of plates of 0.4 × 0.6 m, half a metre apart. `None` as load: its place is unknown.
pub(crate) fn walk(path: &str, plates: &[(&str, u32, Option<Load>)]) -> ViewData {
    let mut take = crate::model::views::sample_data(path, &["a"]).take;
    for (at, &(name, number, load)) in plates.iter().enumerate() {
        let x = at as f32 * 0.5;
        take.plates.push(ForcePlate {
            name: name.into(), order: Some(number), device: Some(at), can_draw_arrow: load.is_some(),
            corners: [(-0.2, 0.3), (-0.2, -0.3), (0.2, -0.3), (0.2, 0.3)].map(|(dx, z)| [x + dx, 0.0, z]),
            ..Default::default()
        });
        let rows: Vec<_> = (0..10).filter_map(|frame| Some((frame, load.map_or(Some((0.0, [0.0; 2])), |load| load(frame))?))).collect();
        take.analog.push(AnalogDevice { channels: (0..6).map(|k| AnalogChannel {
            name: format!("AnalogChannel{k}"), kind: "Analog".into(), dim: 1,
            frames: rows.iter().map(|row| row.0).collect(),
            values: rows.iter().map(|&(frame, (up, [x, z]))| match k { 0 => frame as f32, 2 => up, 3 => -x * up, 4 => -z * up, _ => 0.0 }).collect(),
        }).collect() });
        take.device_sampling.push(Some(DeviceSampling { rate_hz: 100.0, samples_per_frame: 1 }));
    }
    ViewData::build(take)
}

/// A step from plate 1 to plate 2: on the first until frame 6, on the second from frame 4. Frame 9 has no load.
pub(crate) fn step() -> [(&'static str, u32, Option<Load>); 2] {
    [("Left", 1, Some(|f| Some((if f < 7 { 300.0 } else { 0.0 }, [0.0, 0.01 * f as f32])))),
     ("Right", 2, Some(|f| Some((if (4..9).contains(&f) { 100.0 } else { 0.0 }, [0.0, 0.0]))))]
}

pub(crate) fn ticks(names: &[&str]) -> Ticks {
    names.iter().map(|name| format!("Force plate: {name}")).collect()
}

fn sum() -> Cell { Cell::PlateSum { lanes: LaneSet::first(3) } }
fn cop(device: Option<&str>) -> Cell { Cell::Cop { device: device.map(|name| format!("Force plate: {name}")), view: CopView::Time } }

fn wait(cache: &mut Cache, data: &Arc<ViewData>, devices: &[usize], minimum: Option<f32>) -> Arc<Loads> {
    let watchdog = work_queue::TestWatchdog::new();
    let (ctx, displays) = (egui::Context::default(), vec![Display::default(); devices.len()]);
    loop {
        let loads = cache.get(data, devices, Some((&ctx, &displays, minimum)));
        if let (Some(loads), false) = (loads, cache.waiting(devices)) { return loads; }
        watchdog.pause(|| "force plates".into());
    }
}

#[test]
fn ticks_stay_for_the_next_file_and_count_only_plates_that_are_there() {
    let load: Option<Load> = Some(|_| Some((100.0, [0.0; 2])));
    let ticks = ticks(&["Left", "Right"]);
    let both = walk("one", &[("Right", 2, load), ("Left", 1, load), ("Third", 3, load)]);
    assert_eq!(ticked(&both, &ticks), [1, 0], "lowest floor number first");
    assert_eq!(numbers(&both, &ticked(&both, &ticks)), "1+2");
    assert_eq!(of_cell(&both, &ticks, &sum()), Ok(vec![1, 0]));
    assert_eq!(of_cell(&both, &ticks, &cop(Some("Third"))), Ok(vec![2]), "one plate needs no tick");
    let other = walk("two", &[("Left", 1, load), ("Third", 3, load)]);
    assert_eq!(ticked(&other, &ticks), [0]);
    assert_eq!(of_cell(&other, &ticks, &cop(None)), Err(TICK_TWO));
    assert_eq!(of_cell(&other, &ticks, &cop(Some("Right"))), Err("Not in this file"));
    // The same plates under other numbers of another file.
    let moved = walk("three", &[("Left", 4, load), ("Right", 3, load)]);
    assert_eq!(numbers(&moved, &ticked(&moved, &ticks)), "3+4");
    for alone in [walk("four", &[("Left", 1, load)]), walk("five", &[])] {
        assert_eq!(of_cell(&alone, &ticks, &sum()), Err("Not in this file"));
        assert!(!sum().fits(&alone) && !cop(None).fits(&alone));
    }
}

#[test]
fn a_plate_without_a_known_place_cannot_be_added() {
    let load: Option<Load> = Some(|_| Some((100.0, [0.0; 2])));
    let data = walk("one", &[("Left", 1, load), ("Unknown", 2, None), ("Right", 3, load)]);
    assert_eq!(usable(&data), [0, 2]);
    assert_eq!(ticked(&data, &ticks(&["Unknown", "Right"])), [2]);
    assert_eq!(of_cell(&data, &Ticks::new(), &cop(Some("Unknown"))), Err(NO_COP));
    assert_eq!(titles(&data, &[1, 3]), Ok(ticks(&["Left", "Right"])));
    assert_eq!(titles(&data, &[]), Ok(Ticks::new()));
    assert!(titles(&data, &[1, 2]).unwrap_err().contains("1, 3"));
    assert_eq!(refusal(&data, 1), Some(NOT_USABLE));
}

#[test]
fn a_name_or_a_number_of_two_plates_picks_none_of_them() {
    let load: Option<Load> = Some(|_| Some((100.0, [0.0; 2])));
    let names = walk("one", &[("Same", 1, load), ("Same", 2, load), ("Left", 3, load), ("Right", 4, load)]);
    assert_eq!((usable(&names), refusal(&names, 0)), (vec![2, 3], Some(SAME_NAME)));
    assert_eq!(ticked(&names, &ticks(&["Same", "Left"])), [2]);
    let numbers = walk("two", &[("Left", 1, load), ("Right", 1, load), ("Third", 2, load)]);
    assert!(titles(&numbers, &[1, 2]).is_err());
    assert_eq!(ticked(&numbers, &ticks(&["Left", "Right"])), [0, 1], "their names tell them apart in the list");
}

#[test]
fn a_worker_adds_the_plates_and_marks_gaps_and_no_load() {
    let data = Arc::new(walk("one", &step()));
    let mut cache = Cache::default();
    assert!(cache.get(&data, &[0, 1], None).is_none() && !cache.waiting(&[0, 1]), "nothing started without a drawn pane");
    let loads = wait(&mut cache, &data, &[0, 1], None);
    // One plate, both, one, none.
    let near = |frame, [x, y]: [f64; 2]| {
        let got = loads.cop_at(frame).unwrap();
        assert!((got[0] - x).abs() < 0.01 && (got[1] - y).abs() < 0.01, "{frame}: {got:?}");
    };
    near(2, [0.0, -20.0]);
    near(5, [125.0, -37.5]);
    near(8, [500.0, 0.0]);
    assert!(loads.cop_at(9).is_none() && loads.no_load(9) && !loads.no_load(8));
    let up: Vec<_> = loads.force.lanes[2].runs.iter().map(|run| (run[0], run[run.len() - 1])).collect();
    assert_eq!(up, [([0.0, 300.0], [8.0, 100.0])], "a gap where no plate has a load");
    assert_eq!((loads.cop.lanes[0].letter, loads.cop.unit, loads.cop.lanes[2].runs.len()), ("X", "mm", 0));
    let [low, high] = loads.reach.unwrap();
    assert!((low[1] + 45.0).abs() < 0.01 && (high[0] - 500.0).abs() < 0.01, "{low:?} {high:?}");
    // No sample is no load either, but it is not called so.
    let holes = Arc::new(walk("two", &[("Left", 1, Some(|f| (f != 3).then_some((50.0, [0.0; 2])))), step()[1]]));
    let loads = wait(&mut cache, &holes, &[0, 1], None);
    assert!(loads.cop_at(3).is_none() && !loads.no_load(3));
    assert!(!loads.no_load(-1) && !loads.no_load(10));
}

#[test]
fn a_new_minimum_keeps_the_old_values_until_the_new_ones_are_there() {
    let data = Arc::new(walk("one", &step()));
    let mut cache = Cache::default();
    let first = wait(&mut cache, &data, &[0, 1], None);
    let (ctx, displays) = (egui::Context::default(), vec![Display::default(); 2]);
    // Exactly the minimum counts.
    let held = cache.get(&data, &[0, 1], Some((&ctx, &displays, Some(100.0)))).unwrap();
    assert!(Arc::ptr_eq(&held, &first) || held.cop_at(8).is_some());
    assert!(wait(&mut cache, &data, &[0, 1], Some(100.0)).cop_at(8).is_some());
    assert!(wait(&mut cache, &data, &[0, 1], Some(100.5)).no_load(8));
    // Other plates: nothing old may show under their name.
    assert!(cache.get(&data, &[1], None).is_none());
    // Two cells of the same plates share one result, and other plates are forgotten.
    wait(&mut cache, &data, &[1], None);
    assert_eq!(cache.0.len(), 2);
    cache.keep(|devices| devices == [1]);
    assert_eq!(cache.0.len(), 1);
}

#[test]
fn values_follow_the_filter_of_the_plates() {
    let data = Arc::new(walk("one", &step()));
    let twice = |di: usize| {
        let channels = data.devices[di].channels.iter().map(|c| {
            let values: Vec<_> = c.per_frame.iter().map(|v| 2.0 * v).collect();
            Arc::new(SignalView::prepare(&values, 0, 9))
        }).collect();
        Display { output: Some(Arc::new(Output { channels, bands: vec![], badge: "Twice".into(), steps: vec![], skipped_runs: 0 })), show_raw: false }
    };
    let ctx = egui::Context::default();
    let mut cache = Cache::default();
    let plain = wait(&mut cache, &data, &[0, 1], None);
    let displays = [twice(0), twice(1)];
    assert!(cache.get(&data, &[0, 1], Some((&ctx, &displays, None))).is_none_or(|new| !Arc::ptr_eq(&new, &plain)), "unfiltered values never stand under the filter's name");
    let watchdog = work_queue::TestWatchdog::new();
    while cache.waiting(&[0, 1]) { cache.get(&data, &[0, 1], Some((&ctx, &displays, None))); watchdog.pause(|| "filtered plates".into()); }
    let loads = cache.get(&data, &[0, 1], Some((&ctx, &displays, None))).unwrap();
    assert_eq!(loads.force.lanes[2].runs[0][5][1], 800.0);
    assert_eq!(loads.cop_at(5).map(|cop| cop.map(f64::round)), plain.cop_at(5).map(|cop| cop.map(f64::round)));
}

/// Typing a minimum force asks for many values in a row.
#[test]
fn only_one_worker_runs_and_the_last_wish_wins() {
    let data = Arc::new(walk("one", &step()));
    let (ctx, displays) = (egui::Context::default(), vec![Display::default(); 2]);
    let mut cache = Cache::default();
    let first = wait(&mut cache, &data, &[0, 1], None);
    // An answer that comes after the wish was taken back changes nothing.
    let (late, job) = mpsc::channel();
    let ask = |cache: &mut Cache, minimum| cache.get(&data, &[0, 1], Some((&ctx, &displays, minimum)));
    let (made, _) = cache.0[0].ready.clone().unwrap();
    cache.0[0].job = Some((Key { minimum: Some(100.5), ..made.clone() }, job));
    for minimum in [Some(7.0), Some(8.0), None] {
        assert!(Arc::ptr_eq(&ask(&mut cache, minimum).unwrap(), &first));
        assert_eq!(cache.0[0].job.as_ref().unwrap().0.minimum, Some(100.5), "nothing else was started");
    }
    late.send(Loads::new(0, Vec::new())).unwrap();
    assert!(Arc::ptr_eq(&ask(&mut cache, None).unwrap(), &first) && !cache.waiting(&[0, 1]));
    // The answer to an older wish shows until the newest one is there.
    let (late, job) = mpsc::channel();
    cache.0[0].job = Some((Key { minimum: Some(100.0), ..made }, job));
    assert!(Arc::ptr_eq(&ask(&mut cache, Some(100.5)).unwrap(), &first));
    late.send(Loads::new(0, Vec::new())).unwrap();
    assert!(ask(&mut cache, Some(100.5)).unwrap().cop_at(8).is_none() && cache.waiting(&[0, 1]));
    assert!(wait(&mut cache, &data, &[0, 1], Some(100.5)).no_load(8));
}
