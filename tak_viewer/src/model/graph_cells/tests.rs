use super::*;
fn cell(i: usize) -> Cell {
    Cell::Channel {
        device: "D".into(),
        channel: i.to_string(),
    }
}
fn analog(count: usize) -> ViewData {
    let mut take = crate::model::views::sample_data("a", &["M"]).take;
    take.analog.push(tak_core::tak::AnalogDevice {
        channels: (0..count)
            .map(|i| tak_core::tak::AnalogChannel {
                name: format!("AnalogChannel{i}"),
                kind: "Analog".into(),
                dim: 1,
                frames: vec![].into(),
                values: vec![].into(),
            })
            .collect(),
    });
    ViewData::build(take)
}
#[test]
fn native_device_name_keeps_layout_and_names_when_device_order_changes() {
    let mut first = analog(16).take;
    first.device_names = vec![Some("NIDAQ USB-6351".into())];
    let a = ViewData::build(first.clone());
    let cell = channel(&a, 0, 0).unwrap();
    let mut names = ChannelNames::default();
    names
        .entry("NIDAQ USB-6351".into())
        .or_default()
        .insert(0, "L TA".into());
    first.analog.insert(0, first.analog[0].clone());
    first.device_names.insert(0, Some("Other device".into()));
    let b = ViewData::build(first);
    assert_eq!(cell.resolve(&b), Some((1, vec![0])));
    assert_eq!(display_name(&names, &b, 1, 0), "L TA");
    let mut legacy = Layout::default();
    legacy.cells[0] = Some(Cell::Channel {
        device: "아날로그 장치 2".into(),
        channel: "AnalogChannel0".into(),
    });
    legacy.canonicalize(&b);
    assert_eq!(legacy.cells[0], Some(cell));
}
#[test]
fn fill_smallest_square_caps_channels_and_preserves_order() {
    for (count, size) in [(16, 4), (8, 3), (20, 4)] {
        let data = analog(count);
        let mut layout = Layout::default();
        layout.fill_device(&data, 0);
        assert_eq!((layout.rows, layout.cols), (size, size));
        assert_eq!(layout.cells.iter().flatten().count(), count.min(16));
        for (ci, cell) in layout.cells.iter().flatten().enumerate() {
            assert_eq!(cell.resolve(&data), Some((0, vec![ci])));
        }
    }
}
#[test]
fn swap_move_replace_preview_agree_and_invalid_source_is_noop() {
    let mut layout = Layout::default();
    layout.cells = vec![Some(cell(0)), Some(cell(1)), None, None];
    layout.move_or_swap(0, 1);
    assert_eq!(layout.cells[..2], [Some(cell(1)), Some(cell(0))]);
    layout.move_or_swap(1, 2);
    assert_eq!(layout.cells[1], None);
    assert_eq!(layout.cells[2], Some(cell(0)));
    let before = layout.clone();
    layout.move_or_swap(1, 3);
    layout.move_or_swap(99, 3);
    assert_eq!(layout, before);
    assert_eq!(layout.destinations(0, 3), vec![0, 1, 3]);
    layout.place(0, &[cell(8), cell(9), cell(10)]);
    assert_eq!(
        layout.cells,
        vec![Some(cell(8)), Some(cell(9)), Some(cell(0)), Some(cell(10))]
    );
}
#[test]
fn names_fallback_and_index_layout_survives_file_and_user_rename() {
    let mut data = analog(2);
    let mut legacy = Layout::default();
    legacy.cells[0] = Some(Cell::Channel {
        device: data.devices[0].title.clone(),
        channel: "AnalogChannel1".into(),
    });
    legacy.canonicalize(&data);
    assert!(matches!(
        legacy.cells[0],
        Some(Cell::ChannelIndex { index: 1, .. })
    ));
    let mut names = ChannelNames::default();
    let cell = channel(&data, 0, 1).unwrap();
    assert_eq!(display_name(&names, &data, 0, 1), "AnalogChannel1");
    names
        .entry(data.devices[0].title.clone())
        .or_default()
        .insert(1, " L TA ".into());
    data.devices[0].channels[1].name = "Changed file name".into();
    assert_eq!(display_name(&names, &data, 0, 1), "L TA");
    let copy: Cell = ron::from_str(&ron::to_string(&cell).unwrap()).unwrap();
    assert_eq!(copy.resolve(&data), Some((0, vec![1])));
    names
        .get_mut(&data.devices[0].title)
        .unwrap()
        .insert(1, "  ".into());
    assert_eq!(display_name(&names, &data, 0, 1), "Changed file name");
}
#[test]
fn resize_retains_reading_order_and_drops_tail() {
    let mut l = Layout::default();
    l.resize(4);
    l.cells = (0..16).map(|i| Some(cell(i))).collect();
    l.resize(2);
    assert_eq!(l.cells, (0..4).map(|i| Some(cell(i))).collect::<Vec<_>>());
    l.resize(3);
    assert_eq!(l.cells[3], Some(cell(3)));
    assert!(l.cells[4..].iter().all(Option::is_none));
    l.resize(99);
    assert_eq!((l.rows, l.cols, l.cells.len()), (4, 4, 16));
}
#[test]
fn drop_replaces_target_then_only_following_empty_cells() {
    let mut l = Layout::default();
    l.cells[1] = Some(cell(9));
    l.place(0, &[cell(0), cell(1), cell(2), cell(3)]);
    assert_eq!(
        l.cells,
        vec![Some(cell(0)), Some(cell(9)), Some(cell(1)), Some(cell(2))]
    );
    l.place(99, &[cell(4)]);
    l.place(0, &[]);
    assert_eq!(l.cells[0], Some(cell(0)));
}
#[test]
fn saved_roundtrip_preserves_missing_cells_and_clamps_untrusted_size() {
    let mut l = Layout::default();
    l.name = "Gait".into();
    l.cells[1] = Some(cell(42));
    let text = ron::to_string(&l).unwrap();
    let copy: Layout = ron::from_str(&text).unwrap();
    assert_eq!(l, copy);
    let data = crate::model::views::sample_data("a", &["M"]);
    assert!(copy.cells[1].as_ref().unwrap().resolve(&data).is_none());
    let mut empty = Layout::default();
    empty.name = "Empty workspace".into();
    empty.resize(4);
    assert_eq!(
        Layout::first(&empty, &data),
        Some(Layout { name: String::new(), ..empty }),
        "an explicitly saved empty grid is applicable too"
    );
    let mut bad = copy;
    bad.rows = usize::MAX;
    bad.cols = 0;
    bad.normalize();
    assert_eq!(bad.cells.len(), 4);
}
#[test]
fn defaults_and_drop_items_use_structural_plate_then_analog_channels() {
    let mut data = crate::model::views::sample_data("a", &["M"]);
    let mut take = data.take;
    for _ in 0..2 {
        take.analog.push(tak_core::tak::AnalogDevice {
            channels: (0..6)
                .map(|i| tak_core::tak::AnalogChannel {
                    name: format!("C{i}"),
                    kind: "Analog".into(),
                    dim: 1,
                    frames: vec![].into(),
                    values: vec![].into(),
                })
                .collect(),
        });
    }
    data = ViewData::build(take);
    data.devices[1].plate = Some(0);
    let l = Layout::default_for(&data);
    assert_eq!(l.rows, 3);
    assert!(matches!(&l.cells[0],Some(Cell::Plate{lanes,..}) if *lanes==LaneSet::default()));
    assert_eq!(l.cells[1], Some(channel(&data, 0, 0).unwrap()));
    assert_eq!(items(&data, 0).len(), 6);
    assert_eq!(items(&data, 1).len(), 1);
    let single = channel(&data, 1, 4).unwrap();
    assert_eq!(single.resolve(&data), Some((1, vec![4])));
    assert_eq!(Layout::first(&l, &data), Some(l.clone()));
    assert_eq!(
        Layout::default_for(&crate::model::views::sample_data("empty", &["M"])).rows,
        2
    );
}

const SEL: usize = usize::MAX;
/// Two plates (devices 0 and 1), one 16-channel EMG device (2), four markers of a set and
/// one unlabeled marker.
pub(crate) fn gait() -> ViewData {
    let mut take = crate::model::views::sample_with_plates("walk", &["LHEE", "RHEE", "LTOE", "RANK", "Unlabeled 1"]).take;
    take.analog.extend(analog(16).take.analog);
    in_group(&mut take, [90; 16], "Set", 0..4);
    let mut data = ViewData::build(take);
    for di in 0..3 {
        data.devices[di].plate = (di < 2).then_some(di);
    }
    data
}
fn in_group(take: &mut tak_core::tak::Take, uid: Uid, name: &str, markers: std::ops::Range<usize>) {
    take.label_groups.push(tak_core::tak::LabelGroup { uid, name: name.into(), labels: vec![], member_rgb: vec![] });
    for t in &mut take.trajectories[markers] {
        t.parent_uid = Some(uid);
        t.kind = MarkerKind::OtherParent;
    }
}
fn index(data: &ViewData, name: &str) -> usize {
    data.markers.iter().position(|m| m.name == name).unwrap()
}
/// List control of a marker (or the `Selected` row): its name, or one letter.
fn mark(data: &ViewData, marker: usize, line: Option<usize>) -> Cell {
    let axes = line.map_or(Axes::default(), Axes::only);
    if marker == SEL { Cell::Selected { axes } } else { marker_cell(data, marker, axes).unwrap() }
}
fn emg(data: &ViewData, ci: usize) -> Cell {
    channel(data, 2, ci).unwrap()
}
fn shape(l: &Layout) -> (usize, usize, bool) {
    (l.rows, l.cols, l.chosen)
}
fn filled(l: &Layout) -> Vec<Cell> {
    l.cells.iter().flatten().cloned().collect()
}
#[test]
fn click_adds_one_cell_and_keeps_selected() {
    let data = gait();
    let mut l = Layout::channels();
    assert_eq!(shape(&l), (1, 1, false));
    let heel = mark(&data, 0, None);
    assert_eq!(l.click(&heel), Ok(Clicked::Added(1)));
    assert_eq!(l.click(&emg(&data, 0)), Ok(Clicked::Added(2)));
    assert_eq!(filled(&l), [mark(&data, SEL, None), heel.clone(), emg(&data, 0)]);
    assert_eq!(l.click(&heel), Ok(Clicked::Closed(1)), "a lit name closes its cell");
    assert_eq!(filled(&l), [mark(&data, SEL, None), emg(&data, 0)]);
    // The same source twice comes from dragging: the first in reading order goes.
    l.drop_on(0, &[emg(&data, 0)]);
    assert_eq!(l.click(&emg(&data, 0)), Ok(Clicked::Closed(0)));
    assert_eq!(filled(&l), [emg(&data, 0)]);
    l.close(0);
    assert!(l.is_empty());
    assert_eq!(shape(&l), (1, 1, false));
}
#[test]
fn selected_letters_switch_lines_and_the_last_one_removes_the_cell() {
    let data = gait();
    let lines = |l: &Layout| match &l.cells[0] {
        Some(Cell::Selected { axes }) => axes.iter().collect::<Vec<_>>(),
        _ => vec![],
    };
    let mut l = Layout::channels();
    assert!((0..3).all(|k| l.lit(&mark(&data, SEL, Some(k))) == Some(0)));
    assert_eq!(l.click(&mark(&data, SEL, Some(0))), Ok(Clicked::Lines(0)));
    assert_eq!(l.click(&mark(&data, SEL, Some(2))), Ok(Clicked::Lines(0)));
    assert_eq!(lines(&l), [1]);
    assert_eq!(l.lit(&mark(&data, SEL, Some(0))), None);
    assert_eq!(l.lit(&mark(&data, SEL, None)), Some(0), "the name stays lit with one line");
    assert_eq!(l.click(&mark(&data, SEL, Some(0))), Ok(Clicked::Lines(0)));
    assert_eq!(lines(&l), [0, 1]);
    l.click(&mark(&data, SEL, Some(0))).unwrap();
    assert_eq!(l.click(&mark(&data, SEL, Some(1))), Ok(Clicked::Closed(0)));
    assert!(l.is_empty());
    assert_eq!(l.click(&mark(&data, SEL, Some(1))), Ok(Clicked::Added(0)));
    assert_eq!(lines(&l), [1], "a letter adds the cell with that line");
    assert_eq!(l.click(&mark(&data, SEL, None)), Ok(Clicked::Closed(0)));
    l.click(&mark(&data, SEL, None)).unwrap();
    assert_eq!(lines(&l), [0, 1, 2]);
}
#[test]
fn whole_and_one_line_cells_light_different_controls() {
    let data = gait();
    let plate = items(&data, 0).remove(0);
    for (whole, line) in [
        (mark(&data, 0, None), mark(&data, 0, Some(1))),
        (plate.clone(), channel(&data, 0, 2).unwrap()),
    ] {
        let mut l = Layout::stacked(vec![whole.clone()]);
        assert_eq!((l.lit(&whole), l.lit(&line)), (Some(0), None));
        assert_eq!(l.click(&line), Ok(Clicked::Added(1)), "the letter adds, X and Z stay");
        assert_eq!((l.lit(&whole), l.lit(&line)), (Some(0), Some(1)));
        l.click(&whole).unwrap();
        assert_eq!((l.lit(&whole), l.lit(&line)), (None, Some(0)));
    }
    // `Lanes` changes a whole cell; its name still stands for it.
    let Cell::Plate { device, .. } = &plate else { panic!() };
    let l = Layout::stacked(vec![Cell::Plate { device: device.clone(), lanes: LaneSet::first(6) }]);
    assert_eq!(l.lit(&plate), Some(0));
    assert_eq!(l.lit(&items(&data, 1)[0]), None, "another plate");
    assert_eq!(Layout::channels().lit(&mark(&data, 0, None)), None);
}
#[test]
fn stack_grows_and_shrinks_with_its_cells() {
    let mut l = Layout::stacked(vec![]);
    for n in 1..=4 {
        assert_eq!(l.add(cell(n)), Ok(n - 1));
        assert_eq!(shape(&l), (n, 1, false));
    }
    l.close(1);
    assert_eq!((shape(&l), filled(&l)), ((3, 1, false), vec![cell(1), cell(3), cell(4)]));
    l.move_cell(0, 2);
    assert_eq!(filled(&l), [cell(4), cell(3), cell(1)]);
    l.close(99);
    assert_eq!(l.cells.len(), 3);
}
#[test]
fn fifth_cell_opens_a_second_column_and_moves_nothing() {
    let mut l = Layout::stacked((0..4).map(cell).collect());
    let place = |l: &Layout, i: usize| l.cells.iter().position(|c| *c == Some(cell(i))).map(|at| (at / l.cols, at % l.cols));
    for n in 4..16 {
        let before: Vec<_> = (0..n).map(|i| place(&l, i)).collect();
        let at = l.add(cell(n)).unwrap();
        assert_eq!(l.cells[at], Some(cell(n)));
        assert_eq!(shape(&l), (4, n / 4 + 1, false));
        assert_eq!((0..n).map(|i| place(&l, i)).collect::<Vec<_>>(), before);
        assert_eq!(place(&l, n), Some((n % 4, n / 4)));
    }
    for n in (4..16).rev() {
        l.close(l.cells.iter().position(|c| *c == Some(cell(n))).unwrap());
        assert_eq!(l.cols, n.div_ceil(4));
    }
    assert_eq!(l, Layout::stacked((0..4).map(cell).collect()));
    // In two columns a move to an empty place puts the cell last, without a hole.
    l.add(cell(4)).unwrap();
    l.move_cell(0, 7);
    assert_eq!(l, Layout::stacked([1, 2, 3, 4, 0].map(cell).to_vec()));
}
#[test]
fn chosen_shape_fills_from_top_left_and_stays_after_close() {
    let mut l = Layout::stacked(vec![]);
    l.reshape(3, 2);
    assert_eq!((shape(&l), l.is_empty()), ((3, 2, true), true));
    for n in 0..3 {
        assert_eq!(l.add(cell(n)), Ok(n));
    }
    l.close(1);
    assert_eq!((shape(&l), &l.cells[..3]), ((3, 2, true), &[Some(cell(0)), None, Some(cell(2))][..]));
    assert_eq!(l.add(cell(9)), Ok(1));
    l.move_cell(0, 5);
    assert_eq!((l.cells[0].clone(), l.cells[5].clone()), (None, Some(cell(0))));
    l.reshape(1, 2);
    assert_eq!((shape(&l), filled(&l)), ((1, 2, true), vec![cell(9), cell(2)]), "reading order, the rest dropped");
    l.reshape(9, 0);
    assert_eq!(shape(&l), (4, 1, true));
}
#[test]
fn full_chosen_shape_adds_a_row_then_a_column() {
    let mut l = Layout::stacked((0..4).map(cell).collect());
    l.reshape(2, 2);
    let place = |l: &Layout, i: usize| l.cells.iter().position(|c| *c == Some(cell(i))).map(|at| (at / l.cols, at % l.cols));
    assert_eq!(l.add(cell(4)), Ok(4));
    assert_eq!(shape(&l), (3, 2, true));
    for n in 5..8 {
        l.add(cell(n)).unwrap();
    }
    assert_eq!(shape(&l), (4, 2, true));
    let before: Vec<_> = (0..8).map(|i| place(&l, i)).collect();
    assert_eq!(l.add(cell(8)), Ok(2), "top of the new column");
    assert_eq!(shape(&l), (4, 3, true));
    assert_eq!((0..8).map(|i| place(&l, i)).collect::<Vec<_>>(), before);
    assert_eq!(l.cells.len(), 12);
}
#[test]
fn seventeenth_cell_is_refused() {
    for chosen in [false, true] {
        let mut l = Layout { chosen, ..Layout::stacked((0..16).map(cell).collect()) };
        let before = l.clone();
        assert_eq!(l.click(&cell(16)), Err(FULL));
        assert_eq!(l, before);
    }
}
#[test]
fn dropped_names_replace_then_append_or_fill_and_tracks_stays_single() {
    let mut l = Layout::stacked((0..3).map(cell).collect());
    l.drop_on(1, &[cell(7), cell(8), cell(9)]);
    assert_eq!(l, Layout::stacked([0, 7, 2, 8, 9].map(cell).to_vec()));
    l.drop_on(7, &(20..40).map(cell).collect::<Vec<_>>());
    assert_eq!((shape(&l), l.cells.iter().flatten().count()), ((4, 4, false), 16));
    let mut l = Layout::stacked(vec![]);
    l.drop_on(0, &[cell(1), cell(2)]);
    assert_eq!(l, Layout::stacked(vec![cell(1), cell(2)]));
    l.reshape(2, 2);
    l.drop_on(0, &[cell(3), cell(4), cell(5), cell(6)]);
    assert_eq!(filled(&l), [cell(3), cell(2), cell(4), cell(5)], "as in the Devices grid");
    l.drop_on(0, &[Cell::Tracks]);
    l.drop_on(3, &[Cell::Tracks]);
    assert_eq!(l.cells, [None, Some(cell(2)), Some(cell(4)), Some(Cell::Tracks)]);
    assert_eq!(l.add(Cell::Tracks), Ok(3));
    l.cells[0] = Some(Cell::Tracks);
    l.normalize();
    assert_eq!(l.cells[3], None);
    assert_eq!(l.click(&Cell::Tracks), Ok(Clicked::Closed(0)));
}
/// Clicks of the Round 4 table of the approved board, with the counts it lists. Enlarging
/// changes no cell and belongs to the pane.
#[test]
fn board_examples_1_to_7() {
    let data = gait();
    let count = |l: &Layout| l.cells.iter().flatten().count();
    let fz = channel(&data, 0, 2).unwrap();
    let m = |name: &str, line| mark(&data, index(&data, name), line);
    let start = Layout::channels;
    let click = |l: &mut Layout, controls: &[Cell]| {
        for c in controls {
            assert!(matches!(l.click(c), Ok(Clicked::Added(_))));
        }
    };
    // Steps 1 to 4: open, click, shape, save and load again.
    let mut l = start();
    assert_eq!(count(&l), 1);
    click(&mut l, &[fz.clone()]);
    assert_eq!((count(&l), shape(&l)), (2, (2, 1, false)));
    l.reshape(2, 1);
    l.name = "Heel".into();
    assert_eq!(l.loaded(&data), l);
    assert_eq!(count(&l), 2);
    // 1 spike
    let mut l = start();
    click(&mut l, &[fz.clone(), emg(&data, 0), emg(&data, 1)]);
    assert_eq!(l, Layout::stacked(vec![mark(&data, SEL, None), fz.clone(), emg(&data, 0), emg(&data, 1)]));
    assert_eq!(shape(&l), (4, 1, false));
    // 2 fill
    let mut l = start();
    click(&mut l, &[m("RHEE", Some(1)), m("RANK", Some(1))]);
    assert_eq!(count(&l), 3);
    l.close(0);
    assert_eq!((shape(&l), filled(&l)), ((2, 1, false), vec![m("RHEE", Some(1)), m("RANK", Some(1))]));
    // 3 heel strike
    let mut l = start();
    click(&mut l, &[m("LHEE", Some(1)), m("LTOE", Some(1)), fz.clone()]);
    assert_eq!(count(&l), 4);
    l.close(0);
    assert_eq!((shape(&l), filled(&l)), ((3, 1, false), vec![m("LHEE", Some(1)), m("LTOE", Some(1)), fz.clone()]));
    // 4 left and right
    let mut l = start();
    l.close(0);
    assert_eq!(count(&l), 0);
    l.reshape(3, 2);
    assert_eq!((count(&l), l.cells.len()), (0, 6));
    let six = [m("LHEE", Some(1)), m("RHEE", Some(1)), fz.clone(), channel(&data, 1, 2).unwrap(), emg(&data, 0), emg(&data, 8)];
    click(&mut l, &six);
    assert_eq!((shape(&l), filled(&l)), ((3, 2, true), six.to_vec()));
    // 5 EMG
    l.fill_grid(&data, 2);
    assert_eq!((shape(&l), filled(&l)), ((4, 4, true), (0..16).map(|ci| emg(&data, ci)).collect()));
    // 6 plates
    let mut l = start();
    l.close(0);
    l.reshape(1, 2);
    assert_eq!((count(&l), l.cells.len()), (0, 2));
    let plates = [items(&data, 0).remove(0), items(&data, 1).remove(0)];
    click(&mut l, &plates);
    assert_eq!((shape(&l), filled(&l)), ((1, 2, true), plates.to_vec()));
    assert_eq!(filled(&Layout::plates(&data)), plates, "the menu item gives the same cells");
    // 7 window
    let mut l = start();
    for k in [0, 2] {
        assert_eq!(l.click(&mark(&data, SEL, Some(k))), Ok(Clicked::Lines(0)));
    }
    assert_eq!(count(&l), 1);
    click(&mut l, &[fz.clone(), emg(&data, 0), emg(&data, 1)]);
    assert_eq!((shape(&l), filled(&l)), ((4, 1, false), vec![mark(&data, SEL, Some(1)), fz, emg(&data, 0), emg(&data, 1)]));
}
#[test]
fn a_moved_cell_is_found_again_and_a_new_one_is_not() {
    let data = gait();
    let line = |k| mark(&data, 0, Some(k));
    let all = Cell::Selected { axes: Axes::default() };
    let some = |cells: &[&Cell]| cells.iter().map(|&c| Some(c.clone())).collect::<Vec<_>>();
    let (y, z, emg0, emg1) = (line(1), line(2), emg(&data, 0), emg(&data, 1));
    // The upper of two cells of one marker closes: the lower one is itself, not the closed one.
    assert_eq!(moved(&some(&[&y, &z]), &some(&[&z])), [Some(1)]);
    assert_eq!(moved(&some(&[&all, &emg0, &emg1]), &some(&[&all, &emg1])), [Some(0), Some(2)]);
    // One stack column becomes two.
    let four = Layout::stacked(vec![all.clone(), y.clone(), z.clone(), emg0.clone()]);
    let mut five = four.clone();
    five.add(emg1).unwrap();
    assert_eq!(moved(&four.cells, &five.cells),
        [Some(0), None, Some(1), None, Some(2), None, Some(3), None]);
    // Lines switched in place, and another marker dropped there.
    let xz = Cell::Selected { axes: Axes::default().toggled(1).unwrap() };
    assert_eq!(moved(&some(&[&all]), &some(&[&xz])), [Some(0)]);
    assert_eq!((all.lines(), xz.lines()), (vec![0, 1, 2], vec![0, 2]));
    assert_eq!(moved(&some(&[&y]), &some(&[&mark(&data, 1, None)])), [None]);
    // The same cell twice: each once.
    assert_eq!(moved(&some(&[&y, &y]), &some(&[&y, &emg0, &y])), [Some(0), None, Some(1)]);
}
#[test]
fn fixed_marker_follows_its_uid_after_an_edit() {
    let data = std::sync::Arc::new(gait());
    let heel = mark(&data, index(&data, "LHEE"), Some(1));
    let mut lookup = MarkerLookup::default();
    for _ in 0..3 {
        assert_eq!(lookup.find(&data, 1, &heel), Some(index(&data, "LHEE")));
    }
    assert_eq!(lookup.scans, 1, "no scan per frame");
    // Renamed, and the names LHEE and RHEE changed places.
    let mut take = data.take.clone();
    take.trajectories[0].name = "RHEE".into();
    take.trajectories[1].name = "LHEE".into();
    take.trajectories.swap(0, 3);
    let edited = std::sync::Arc::new(ViewData::build(take));
    let at = lookup.find(&edited, 1, &heel).unwrap();
    assert_eq!((edited.markers[at].uid, edited.markers[at].name.as_str()), ([1; 16], "RHEE"));
    edited.prepare_marker_order();
    assert_eq!(heel.marker(&edited), Some(at), "same with the prepared index");
    let mut l = Layout::stacked(vec![heel.clone()]);
    l.canonicalize(&edited);
    assert_eq!(l.cells[0].as_ref().unwrap().saved_name(), "RHEE");
    // Saved text keeps a file-scoped binding. The live UID is discarded.
    let saved: Cell = ron::from_str(&ron::to_string(&heel).unwrap()).unwrap();
    assert!(matches!(&saved, Cell::Marker { uid: None, .. }));
    assert_eq!(saved.marker(&edited), Some(at));
}
#[test]
fn v2c_12_graph_pins_and_overlay_never_choose_the_first_tie() {
    let mut take = crate::model::views::sample_take("same.takm", &["Heel", "Heel"]);
    in_group(&mut take, [90; 16], "Set", 0..2);
    let data = ViewData::build(take.clone());
    let pin = Layout::stacked(vec![mark(&data, 1, None), mark(&data, 0, None)]).remembered(&data, None);
    let text = ron::to_string(&pin).unwrap();
    assert!(!text.contains("same.takm"));
    let pin: Layout = ron::from_str(&text).unwrap();
    let mut lookup = MarkerLookup::default();
    let shared = std::sync::Arc::new(data);
    for (i, cell) in pin.cells.iter().flatten().enumerate() {
        assert_eq!(lookup.find(&shared, 1, cell), Some(1 - i));
    }
    let old: Cell = ron::from_str(r#"Marker(name:"Heel",group:"Set",axes:7)"#).unwrap();
    assert_eq!(old.marker(&shared), None);
    assert_eq!(tak_core::view_data::same_name(&shared, 1, &shared), Some(1));
    take.trajectories[1].uid = [77; 16];
    let changed = ViewData::build(take);
    assert_eq!(pin.loaded(&changed).cells[0].as_ref().unwrap().marker(&changed), None);
    assert_eq!(tak_core::view_data::same_name(&shared, 1, &changed), None);
}

#[test]
fn ambiguous_name_stays_unresolved() {
    let mut take = crate::model::views::sample_take("a", &["LHEE", "LHEE", "LHEE", "RHEE", "RHEE", "Loose"]);
    in_group(&mut take, [90; 16], "A", 0..1);
    in_group(&mut take, [91; 16], "B", 1..5);
    let data = std::sync::Arc::new(ViewData::build(take));
    let title = |i: usize| group_title(&data, i).to_owned();
    let find = |name: &str, group: &str| {
        Cell::Marker { name: name.into(), group: group.into(), uid: None, binding: None, axes: Axes::default() }.marker(&data)
    };
    assert_eq!(find("LHEE", &title(0)), Some(0), "group and name");
    assert_eq!(find("LHEE", "Other"), None);
    assert_eq!(find("LHEE", &title(1)), None, "twice in one group");
    assert_eq!(find("RHEE", "Other"), None);
    assert_eq!(find("Loose", ""), None, "an unlabeled marker is never found by name");
    assert_eq!(marker_cell(&data, 5, Axes::default()).unwrap().marker(&data), Some(5));
    let mut lookup = MarkerLookup::default();
    let missing = Cell::Marker { name: "RHEE".into(), group: String::new(), uid: None, binding: None, axes: Axes::default() };
    assert_eq!((lookup.find(&data, 1, &missing), lookup.find(&data, 1, &missing)), (None, None));
    assert_eq!(lookup.scans, 1);
}
#[test]
fn first_arrangement_waits_for_devices_then_falls_back_to_selected() {
    let data = gait();
    let mut start = Layout::stacked(vec![mark(&data, 0, None), emg(&data, 3)]);
    start.name = "Saved".into();
    let first = Layout::first(&start, &data).unwrap();
    assert_eq!((first.name.as_str(), &first.cells), ("", &start.cells));
    let mut loading = crate::model::views::sample_data("b", &["LHEE"]);
    loading.analog_pending = true;
    assert_eq!(Layout::first(&start, &loading), None, "decide when the devices are known");
    assert_eq!(Layout::first(&Layout::channels(), &loading), Some(Layout::channels()));
    assert_eq!(Layout::first(&Layout::stacked(vec![mark(&data, 3, None)]), &loading), Some(Layout::channels()));
    loading.analog_pending = false;
    assert_eq!(Layout::first(&start, &loading), Some(Layout::channels()));
    assert_eq!(Layout::first(&Layout::stacked(vec![Cell::Tracks]), &loading), Some(Layout::stacked(vec![Cell::Tracks])));
}
#[test]
fn com_letters_stand_for_file_axes_and_keep_their_direction_in_another_file() {
    let com = |axis: usize, front| Cell::com(Axes::only(axis), front);
    let (x, z) = (Some(Horizontal::X), Some(Horizontal::Z));
    // The same letter before and after the names are known.
    let mut l = Layout::channels();
    assert_eq!(l.click(&com(0, None)), Ok(Clicked::Added(1)));
    assert_eq!((l.lit(&com(0, x)), l.lit(&com(2, x)), l.lit(&com(1, None))), (Some(1), None, None));
    assert_eq!(l.lit(&Cell::com(Axes::default(), None)), None, "one line does not light the name");
    assert_eq!(l.click(&com(0, x)), Ok(Clicked::Closed(1)));
    // AP of a perturbation take (file X) is AP of a gait take (file Z); up-down stays.
    let ap = com(0, x);
    let l = Layout::stacked(vec![ap.clone()]);
    assert_eq!((l.lit(&com(2, z)), l.lit(&com(0, z)), l.lit(&com(0, x))), (Some(0), None, Some(0)));
    assert_eq!((ap.com_axes(z), ap.com_axes(x), ap.com_axes(None)), (Axes::only(2), Axes::only(0), Axes::only(0)));
    assert_eq!(com(1, x), com(1, z));
    assert_eq!(Cell::com(Axes::default(), x), Cell::com(Axes::default(), None));
    // Saved: with the axis that named it.
    let data = gait();
    let early = Layout::stacked(vec![com(0, None), Cell::com(Axes::default(), None)]);
    assert_eq!(filled(&early.remembered(&data, x)), [com(0, x), Cell::com(Axes::default(), None)]);
    assert_eq!(filled(&early.remembered(&data, None)), filled(&early));
    let text = ron::to_string(&early.remembered(&data, x)).unwrap();
    assert_eq!(filled(&ron::from_str::<Layout>(&text).unwrap()), [com(0, x), Cell::com(Axes::default(), None)]);
    assert_eq!(ap.saved_name(), "Center of Mass");
    assert!(!ap.fits(&data), "no Skeleton: the next file opens with `Selected` instead");
}
#[test]
fn a_joint_name_works_both_sides_and_fill_grid_makes_two_rows_of_three() {
    let [left, right] = Joint::Knee.sides();
    let mut l = Layout::stacked(vec![]);
    assert_eq!(l.click(&right), Ok(Clicked::Added(0)));
    assert_eq!(l.click_joint(Joint::Knee), Ok(Clicked::Added(1)), "only the missing side");
    assert_eq!(filled(&l), [right.clone(), left.clone()]);
    assert!(matches!(l.click_joint(Joint::Knee), Ok(Clicked::Closed(_))));
    assert!(l.is_empty());
    assert_eq!(l.click_joint(Joint::Hip), Ok(Clicked::Added(1)));
    l.fill_joints();
    assert_eq!(shape(&l), (2, 3, true));
    assert_eq!(filled(&l).iter().map(Cell::saved_name).collect::<Vec<_>>(), ["L Hip", "L Knee", "L Ankle", "R Hip", "R Knee", "R Ankle"]);
    let mut full = Layout::stacked((0..15).map(cell).collect());
    let before = full.clone();
    assert_eq!((full.click_joint(Joint::Hip), full.clone()), (Err(FULL), before));
    for (joint, side, about) in [
        (Joint::Knee, Side::L, "Left shank relative to left thigh · order X-Y-Z · deg"),
        (Joint::Hip, Side::R, "Right thigh relative to pelvis · order X-Y-Z · deg"),
        (Joint::Ankle, Side::R, "Right foot relative to right shank · order X-Y-Z · deg"),
    ] {
        assert_eq!(joint_about(joint, side), about);
    }
}
#[test]
fn graph_probe_words_make_a_chosen_arrangement() {
    let data = gait();
    let parse = |text: &str| {
        let mut args: Vec<String> = text.split(' ').map(str::to_owned).collect();
        take_graph_probe(&mut args).map(|p| (p, args.join(" ")))
    };
    let (probe, rest) = parse("exe a.takm --graph-cells 4x2:sel:y,plate:0:2,ch:2:0,empty,marker:LHEE:xz,tracks --graph-list open --graph-enlarge 1 --screenshot x.png").unwrap();
    assert_eq!(rest, "exe a.takm --screenshot x.png");
    let probe = probe.unwrap();
    assert_eq!((probe.list_open, probe.enlarge), (true, Some(1)));
    let l = probe.layout(&data).unwrap();
    assert_eq!(shape(&l), (4, 2, true));
    let heel = marker_cell(&data, index(&data, "LHEE"), Axes(0b101)).unwrap();
    assert_eq!(l.cells[..6], [
        Some(mark(&data, SEL, Some(1))), channel(&data, 0, 2), Some(emg(&data, 0)), None, Some(heel), Some(Cell::Tracks),
    ]);
    assert_eq!(parse("exe --bench a.takm").unwrap(), (None, "exe --bench a.takm".into()));
    assert_eq!(marker_word("marker:A:B"), Some(("A:B", Axes::default())));
    let (probe, _) = parse("exe --graph-cells 1x2:com,com:y --bench a").unwrap();
    assert_eq!(filled(&probe.unwrap().layout(&data).unwrap()), [Cell::com(Axes::default(), None), Cell::com(Axes::only(1), None)]);
    let (probe, rest) = parse("exe --combine 2,1 --graph-cells 4x2:plates,plates:2,cop,cop:floor,cop:1,cop:0:floor,cop:9 --bench a").unwrap();
    assert_eq!(rest, "exe --bench a");
    let plate = |di: usize| Some(data.devices[di].title.clone());
    let cop = |device, view| Cell::Cop { device, view };
    let cells = filled(&probe.as_ref().unwrap().layout(&data).unwrap());
    assert_eq!(cells, [
        Cell::PlateSum { lanes: LaneSet::first(3) }, Cell::PlateSum { lanes: LaneSet::only(2) }, cop(None, CopView::Time), cop(None, CopView::Floor),
        cop(plate(1), CopView::Time), cop(plate(0), CopView::Floor), cop(Some("Missing device".into()), CopView::Time),
    ]);
    assert!(!cells[6].fits(&data) && cells[5].fits(&data));
    // The plates of this file have no known place.
    assert!(probe.unwrap().ticks(&data).unwrap().unwrap_err().contains("없음"));
    let steps = crate::model::plates::tests::walk("steps", &crate::model::plates::tests::step());
    assert_eq!(parse("exe --combine 2,1 --bench a").unwrap().0.unwrap().ticks(&steps), Some(Ok(crate::model::plates::tests::ticks(&["Left", "Right"]))));
    let (probe, _) = parse("exe --graph-cells 1x2:marker:NONE,missing --bench a").unwrap();
    assert!(probe.unwrap().layout(&data).unwrap().cells.iter().flatten().all(|c| !c.fits(&data)));
    for bad in [
        "exe --graph-cells 1x1:sel", "exe --screenshot --graph-cells", "exe --screenshot --graph-cells 5x1:sel",
        "exe --screenshot --graph-cells 1x1:sel,sel", "exe --screenshot --graph-cells 1x1:sel:w",
        "exe --screenshot --graph-cells 1x1:sel:xx", "exe --screenshot --graph-cells 1x1:plate:a",
        "exe --screenshot --graph-cells 1x1:marker:", "exe --screenshot --graph-list shut",
        "exe --screenshot --graph-cells 1x1:plates:3", "exe --screenshot --graph-cells 1x1:cop:map", "exe --screenshot --graph-cells 1x1:cop:0:side",
        "exe --screenshot --combine", "exe --screenshot --combine 1,1", "exe --screenshot --combine a", "exe --combine 1,2",
        "exe --screenshot --graph-enlarge 0", "exe --screenshot --graph-cells 1x1:sel --graph-enlarge 1",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}
#[test]
fn plate_cells_follow_the_rules_of_the_list() {
    let cop = |device: Option<&str>, view| Cell::Cop { device: device.map(str::to_owned), view };
    let sum = |lanes| Cell::PlateSum { lanes };
    let mut l = Layout::stacked(vec![]);
    assert_eq!(l.click(&sum(LaneSet::first(3))), Ok(Clicked::Added(0)));
    assert_eq!(l.click(&sum(LaneSet::only(2))), Ok(Clicked::Added(1)));
    assert_eq!(l.click(&cop(None, CopView::Time)), Ok(Clicked::Added(2)));
    assert_eq!(l.click(&cop(Some("A"), CopView::Time)), Ok(Clicked::Added(3)));
    l.cells[2] = Some(cop(None, CopView::Floor));
    assert_eq!(l.lit(&cop(None, CopView::Time)), Some(2), "`COP` is lit in either view");
    assert_eq!(l.lit(&cop(Some("B"), CopView::Time)), None);
    assert_eq!((l.lit(&sum(LaneSet::only(2))), l.lit(&sum(LaneSet::only(0)))), (Some(1), None));
    assert!(matches!(l.click(&cop(None, CopView::Time)), Ok(Clicked::Closed(_))));
    assert_eq!(filled(&l), [sum(LaneSet::first(3)), sum(LaneSet::only(2)), cop(Some("A"), CopView::Time)]);
    // A cell stays the same one when only its view changes.
    let (before, after) = ([Some(cop(None, CopView::Time)), Some(Cell::Tracks)], [Some(cop(None, CopView::Floor)), Some(Cell::Tracks)]);
    assert_eq!(moved(&before, &after), [Some(0), Some(1)]);
}
#[test]
fn a_file_opens_with_plate_cells_only_where_it_has_the_plates() {
    use crate::model::plates::tests::{step, walk};
    let (two, one) = (walk("two", &step()), walk("one", &step()[..1]));
    let start = Layout::stacked(vec![Cell::PlateSum { lanes: LaneSet::first(3) }, Cell::Cop { device: None, view: CopView::Floor }]);
    assert_eq!(Layout::first(&start, &two).map(|l| filled(&l).len()), Some(2));
    assert_eq!(Layout::first(&start, &one).map(|l| filled(&l)), Some(vec![Cell::Selected { axes: Axes::default() }]), "nothing to add up here");
    let own = Layout::stacked(vec![Cell::Cop { device: Some(two.devices[1].title.clone()), view: CopView::Time }]);
    assert_eq!(Layout::first(&own, &two).map(|l| filled(&l)), Some(filled(&own)));
    assert_eq!(Layout::first(&own, &one).map(|l| filled(&l)), Some(vec![Cell::Selected { axes: Axes::default() }]));
    let mut waiting = one.clone();
    waiting.analog_pending = true;
    assert!(Layout::first(&start, &waiting).is_none(), "decided once the plates are there");
}

#[test]
fn a_saved_plate_sum_shows_force_lines_only() {
    for (saved, lanes) in [(8, 7), (0, 7), (12, 4), (2, 2), (255, 7)] {
        let cell: Cell = serde_json::from_value(serde_json::json!({"PlateSum": {"lanes": saved}})).unwrap();
        assert_eq!(cell, Cell::PlateSum { lanes: LaneSet(lanes) }, "{saved}");
    }
}
