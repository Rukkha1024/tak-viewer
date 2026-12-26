use super::*;

#[test]
fn bar_is_wide_only_when_every_button_fits() {
    assert!(deck_is_wide(1000.0));
    assert!(deck_is_wide(WIDE_DECK_MIN));
    assert!(!deck_is_wide(WIDE_DECK_MIN - 1.0));
    assert!(!deck_is_wide(350.0), "a view of a 2×2 layout gets the narrow bar");
}

#[test]
fn frames_and_x_match_at_both_ends_of_the_timeline() {
    let (first, last, left, width) = (100, 1100, 50.0, 500.0);
    let x = |f| x_of_frame(f, first, last, left, width);
    let f = |x| frame_at_x(x, first, last, left, width);
    assert_eq!((x(100), x(1100)), (50.0, 550.0), "first frame at the left end, last at the right end");
    assert_eq!((f(50.0), f(550.0)), (100, 1100));
    assert_eq!((f(0.0), f(900.0)), (100, 1100), "outside the bar: first / last frame");
    for k in [100, 101, 600, 1099, 1100] {
        assert_eq!(f(x(k)), k, "frame {k} back from its x");
    }
    // A one-frame file never gives a frame outside it.
    assert_eq!(frame_at_x(999.0, 5, 5, left, width), 5);
    // Ranges: ascending, inside the file.
    assert_eq!(ordered_range(900, 300, 0, 1000), (300, 900));
    assert_eq!(ordered_range(-5, 2000, 0, 1000), (0, 1000));
    assert_eq!(ordered_range(7, 7, 0, 10), (7, 7));
    assert_eq!(ordered_range(20, 30, 0, 10), (10, 10));
    // The bar: 28 pt seek zone + 12 pt band strip in one row.
    assert_eq!((SEEK_H, BAND_H, TIMELINE_H), (28.0, 12.0, 40.0));
    assert_eq!(DECK_H, 109.0);
}

#[test]
fn red_marks_are_made_once_per_file_and_width() {
    let occlusion: Vec<f32> = (0..10_000).map(|i| if i % 997 == 0 { 0.5 } else { 0.0 }).collect();
    let mut cache = HeatCache::default();
    let first = cache.get(&occlusion, 7, 300).to_vec();
    assert_eq!(first, heat_columns(&occlusion, 300));
    assert_eq!(first.len(), 300);
    // Same file and width: the kept columns (a different slice would be made again).
    let other: Vec<f32> = vec![1.0; 10_000];
    assert_eq!(cache.get(&other, 7, 300), &first[..]);
    // New width or new file: made again.
    assert_eq!(cache.get(&other, 7, 200), &vec![1.0; 200][..]);
    assert_eq!(cache.get(&occlusion, 8, 200), &heat_columns(&occlusion, 200)[..]);
}

fn comment(kind: tak_core::comments::Kind, id: u64, markers: &[&str], start: i64, end: i64) -> tak_core::comments::Event {
    tak_core::comments::Event {
        time: String::new(),
        kind,
        id,
        markers: markers.iter().map(|m| m.to_string()).collect(),
        start,
        end,
        comment_type: String::new(),
        text: String::new(),
        shown_a: "1".into(),
        shown_b: String::new(),
        file_a: String::new(),
        file_b: String::new(), shown_c: String::new(), file_c: String::new(),
        operation: None,
        expected: None,
    }
}

#[test]
fn comment_blocks_span_their_frames_keep_a_minimum_width_and_are_laid_out_only_on_change() {
    use tak_core::comments::Kind::{Add, Delete};
    let mut list = Comments::from_events(&[comment(Add, 1, &["LKNE"], 100, 300), comment(Add, 2, &["RKNE", "LASI", "RASI"], 500, 500), comment(Add, 3, &[], 900, 1000)]);
    let mut cache = BlockCache::default();
    let b = cache.get(&list, 7, 0, 1000, 10.0, 1000.0).to_vec();
    assert_eq!(b.len(), 3);
    assert_eq!((b[0].x0, b[0].x1), (110.0, 310.0), "from the first frame's x to the last frame's x");
    assert_eq!(b[1].x1 - b[1].x0, BLOCK_MIN_W, "a one-frame comment is still 4 pt wide");
    assert_eq!((b[1].x0 + b[1].x1) / 2.0, 510.0, "around its frame");
    assert_eq!((b[0].label.as_str(), b[1].label.as_str(), b[2].label.as_str()), ("1 LKNE", "2 RKNE +2", "3"));
    assert_eq!(b[1].short, "2");
    assert_eq!(cache.builds, 1);
    // Same file, list, place and width: kept (no work that grows with the file).
    for _ in 0..5 {
        cache.get(&list, 7, 0, 1000, 10.0, 1000.0);
    }
    assert_eq!(cache.builds, 1);
    // Each change lays them out again: width, place, file, the list.
    cache.get(&list, 7, 0, 1000, 10.0, 500.0);
    cache.get(&list, 7, 0, 1000, 20.0, 500.0);
    cache.get(&list, 8, 0, 1000, 20.0, 500.0);
    assert_eq!(cache.builds, 4);
    list.apply(&comment(Delete, 2, &[], 0, 0));
    let b = cache.get(&list, 8, 0, 1000, 20.0, 500.0);
    assert_eq!(b.iter().map(|b| b.id).collect::<Vec<_>>(), vec![1, 3]);
    assert_eq!(cache.builds, 5);
}

/// (row, rows) of each block of comments (id, start, end) on frames 0–1000 over 1000 pt.
fn rows_of(list: &[(u64, i64, i64)]) -> Vec<(u64, u8, u8)> {
    use tak_core::comments::Kind::Add;
    let list = Comments::from_events(&list.iter().map(|&(id, s, e)| comment(Add, id, &["M"], s, e)).collect::<Vec<_>>());
    blocks(&list, 0, 1000, 0.0, 1000.0).iter().map(|b| (b.id, b.row, b.rows)).collect()
}

#[test]
fn blocks_that_overlap_nothing_keep_the_full_height_and_the_same_place() {
    use tak_core::comments::Kind::Add;
    // Apart, touching end to start (frames 300 / 301), and a one-frame comment far away.
    let list = Comments::from_events(&[comment(Add, 1, &["LKNE"], 100, 300), comment(Add, 2, &[], 301, 400), comment(Add, 3, &["N"], 700, 700)]);
    let b = blocks(&list, 0, 1000, 10.0, 1000.0);
    assert!(b.iter().all(|b| (b.row, b.rows) == (0, 1)), "{b:?}");
    // The same x spans and texts as before rows (step 6).
    let flat = blocks_flat(&list, 0, 1000, 10.0, 1000.0);
    assert_eq!(b, flat);
    // The same rect as before: 1 pt in from the band's top and bottom.
    let band = Rect::from_min_size(pos2(0.0, 50.0), vec2(1020.0, BAND_H));
    for b in &b {
        assert_eq!(block_row_rect(band, b.x0, b.x1, b.row, b.rows), Rect::from_min_max(pos2(b.x0, band.top() + 1.0), pos2(b.x1, band.bottom() - 1.0)));
    }
}

#[test]
fn overlapping_blocks_get_rows_by_start_frame_then_id() {
    // Two overlapping: two rows, the earlier start on top.
    assert_eq!(rows_of(&[(1, 300, 500), (2, 100, 400)]), vec![(1, 1, 2), (2, 0, 2)]);
    // Three overlapping at one place: three rows.
    assert_eq!(rows_of(&[(1, 100, 400), (2, 200, 500), (3, 300, 600)]), vec![(1, 0, 3), (2, 1, 3), (3, 2, 3)]);
    // One inside another: two rows, the outer one (earlier start) on top.
    assert_eq!(rows_of(&[(1, 200, 250), (2, 100, 600)]), vec![(1, 1, 2), (2, 0, 2)]);
    // The same start frame: by id (the list is in id order).
    assert_eq!(rows_of(&[(5, 100, 200), (4, 100, 300)]), vec![(4, 0, 2), (5, 1, 2)]);
    assert_eq!(rows_of(&[(4, 100, 200), (5, 100, 300)]), vec![(4, 0, 2), (5, 1, 2)]);
    // A chain: 1 overlaps 2, 2 overlaps 3, 1 and 3 do not: 3 goes back to row 0, two rows
    // for the whole chain, one height for each block's whole length.
    assert_eq!(rows_of(&[(1, 100, 300), (2, 250, 500), (3, 400, 600)]), vec![(1, 0, 2), (2, 1, 2), (3, 0, 2)]);
    // Four at one place: three rows, the fourth shares the last one.
    assert_eq!(rows_of(&[(1, 100, 400), (2, 110, 400), (3, 120, 400), (4, 130, 400)]), vec![(1, 0, 3), (2, 1, 3), (3, 2, 3), (4, 2, 3)]);
    // Two one-frame comments a frame apart: their 4 pt blocks overlap, so two rows.
    assert_eq!(rows_of(&[(1, 500, 500), (2, 501, 501)]), vec![(1, 0, 2), (2, 1, 2)]);
    // Rows split the band's 10 pt (1 pt in from each edge) without gaps or overlaps.
    let band = Rect::from_min_size(pos2(0.0, 50.0), vec2(1000.0, BAND_H));
    let r: Vec<Rect> = (0..3).map(|k| block_row_rect(band, 0.0, 10.0, k, 3)).collect();
    assert_eq!((r[0].top(), r[2].bottom()), (51.0, 61.0));
    assert!((r[0].bottom() - r[1].top()).abs() < 1e-4 && (r[1].bottom() - r[2].top()).abs() < 1e-4);
    assert!((r[1].height() - 10.0 / 3.0).abs() < 1e-4);
    let half = block_row_rect(band, 0.0, 10.0, 1, 2);
    assert_eq!((half.top(), half.bottom()), (56.0, 61.0));
}

#[test]
fn rows_stay_when_an_unrelated_comment_is_added_and_a_later_one_keeps_the_rows_above() {
    let before = rows_of(&[(1, 100, 400), (2, 200, 500), (3, 800, 900)]);
    // A new comment far from 1 and 2 (it overlaps only 3): 1 and 2 as they were.
    let after = rows_of(&[(1, 100, 400), (2, 200, 500), (3, 800, 900), (4, 850, 950)]);
    assert_eq!(&after[..2], &before[..2]);
    assert_eq!((after[2], after[3]), ((3, 0, 2), (4, 1, 2)));
    // A new one in the group that starts later: the rows above stay where they were (only the
    // height is shared by one more row).
    let more = rows_of(&[(1, 100, 400), (2, 200, 500), (3, 800, 900), (5, 300, 350)]);
    assert_eq!(more.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), vec![(1, 0), (2, 1), (3, 0), (5, 2)]);
}

#[test]
fn two_thousand_overlapping_comments_are_laid_out_once_and_quickly() {
    use tak_core::comments::Kind::Add;
    let ev: Vec<_> = (1..=2000u64).map(|id| comment(Add, id, &["M"], (id as i64 * 37) % 4000, (id as i64 * 37) % 4000 + 300)).collect();
    let list = Comments::from_events(&ev);
    let mut cache = BlockCache::default();
    let t = std::time::Instant::now();
    let b = cache.get(&list, 1, 0, 4767, 12.0, 1500.0).to_vec();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(b.len(), 2000);
    assert!(b.iter().all(|b| b.row < BAND_ROWS && b.rows <= BAND_ROWS && b.row < b.rows));
    assert!(ms < 200.0, "laying out 2000 comments took {ms:.1} ms");
    // Then kept: the next frames do no work.
    let t = std::time::Instant::now();
    for _ in 0..100 {
        cache.get(&list, 1, 0, 4767, 12.0, 1500.0);
    }
    assert_eq!(cache.builds, 1);
    assert!(t.elapsed().as_secs_f64() * 1000.0 < 5.0);
}

#[test]
fn graph_bands_are_the_comments_naming_that_marker_and_follow_the_list() {
    use tak_core::comments::Kind::{Add, Delete, Edit};
    let mut list = Comments::from_events(&[
        comment(Add, 1, &["LKNE", "RKNE"], 100, 300),
        comment(Add, 2, &[], 50, 60),
        comment(Add, 3, &["RKNE"], 500, 500),
        comment(Add, 4, &["LKNE"], 700, 720),
    ]);
    let mut cache = SpanCache::default();
    let span = |start, end, picked| graph::Span { start, end, picked };
    assert_eq!(cache.get(&list, 7, "LKNE", None), &[span(100, 300, false), span(700, 720, false)][..], "only those naming LKNE; none for the marker-less one");
    assert_eq!(cache.get(&list, 7, "RKNE", Some(3)), &[span(100, 300, false), span(500, 500, true)][..], "the selected one marked");
    assert!(cache.get(&list, 7, "LASI", Some(3)).is_empty(), "no Comment names it: no bands");
    assert_eq!(cache.builds, 3);
    // Same file, marker, list and selection: kept.
    for _ in 0..5 {
        cache.get(&list, 7, "LASI", Some(3));
    }
    assert_eq!(cache.builds, 3);
    // Add, edit, delete (and undo, which is another add / delete line): at once.
    list.apply(&comment(Add, 5, &["LKNE"], 900, 910));
    assert_eq!(cache.get(&list, 7, "LKNE", None).len(), 3);
    list.apply(&comment(Edit, 4, &["LKNE"], 710, 711));
    assert_eq!(cache.get(&list, 7, "LKNE", None)[1], span(710, 711, false));
    list.apply(&comment(Edit, 4, &["RKNE"], 710, 711));
    assert_eq!(cache.get(&list, 7, "LKNE", None).len(), 2, "its marker taken away: gone from LKNE's graph");
    list.apply(&comment(Delete, 1, &[], 0, 0));
    assert_eq!(cache.get(&list, 7, "LKNE", None), &[span(900, 910, false)][..]);
    list.apply(&comment(Add, 1, &["LKNE", "RKNE"], 100, 300));
    assert_eq!(cache.get(&list, 7, "LKNE", None).len(), 2, "back after an undo of the delete");
    // Another file with the same list revision: made again.
    let builds = cache.builds;
    cache.get(&list, 8, "LKNE", None);
    assert_eq!(cache.builds, builds + 1);
}

#[test]
fn red_mark_columns_keep_every_missing_frame() {
    // Each frame falls in some column, so no gap disappears however narrow the bar is.
    let mut occlusion = vec![0.0f32; 5000];
    for f in [0, 1234, 4999] {
        occlusion[f] = 1.0;
    }
    for cols in [37, 300, 4999, 8000] {
        let c = heat_columns(&occlusion, cols);
        assert_eq!(c.len(), cols);
        assert!(c.iter().filter(|&&v| v > 0.0).count() >= 3.min(cols), "{cols} columns");
        assert_eq!(c[0], 1.0);
        assert_eq!(c[cols - 1], 1.0);
    }
    assert!(heat_columns(&[], 10).iter().all(|&v| v == 0.0));
}

/// v0.27.0: a file with markers `names` (frames 0–9, marker k at x = k · 100 mm), LABELS
/// order reversed against the marker numbers (so the order is not just the numbers).
fn graph_data(names: &[&str]) -> ViewData {
    let mut d = ViewData::build(crate::model::views::sample_take("g.tak", names));
    for g in &mut d.groups {
        g.members.reverse();
    }
    d
}

#[test]
fn graphed_markers_are_the_selected_in_labels_order_at_most_eight_and_named_without_colors() {
    let names: Vec<String> = (0..12).map(|k| format!("M{k}")).collect();
    let d = graph_data(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let labels: Vec<usize> = d.groups.iter().flat_map(|g| g.members.iter().copied()).collect();
    let sel = |ms: &[usize]| ms.iter().copied().collect::<BTreeSet<usize>>();
    // One marker: itself.
    assert_eq!(graphed(&d, &sel(&[4]), 4), (vec![4], 1));
    assert!(graph_keys(&d, &[4], 0).is_empty(), "one marker: no legend, its tag as before");
    // Several: in LABELS order whatever was clicked last.
    let (two, n) = graphed(&d, &sel(&[3, 7]), 3);
    assert_eq!((two.clone(), n), (vec![7, 3], 2));
    assert_eq!(graphed(&d, &sel(&[3, 7]), 7).0, two, "the primary does not change the order");
    // Adding one later in the LABELS order keeps the order of those before; taking it
    // away gives the same as before. v0.29.0: the names only (no colour per marker), tracked
    // or not as the one marker's name.
    let (three, _) = graphed(&d, &sel(&[3, 7, 1]), 1);
    assert_eq!(three, vec![7, 3, 1]);
    let keys = graph_keys(&d, &three, 0);
    assert_eq!(keys.iter().map(|k| k.name).collect::<Vec<_>>().join(&format!(" {NAME_SEP} ")), "M7 · M3 · M1");
    assert!(keys.iter().all(|k| k.name_color == theme::LABEL_TRACKED || k.name_color == theme::LABEL_UNTRACKED));
    assert_eq!(graph_keys(&d, &two, 0)[..], keys[..2]);
    // The primary counts even when it is not in the set.
    assert_eq!(graphed(&d, &sel(&[3]), 7), (vec![7, 3], 2));
    // All twelve: the first eight in LABELS order, and the count of all.
    let all = sel(&(0..12).collect::<Vec<_>>());
    assert_eq!(graphed(&d, &all, 0), (labels[..GRAPH_MAX].to_vec(), 12));
    assert_eq!(left_out_text(8, 12), "Showing 8 of 12");
}

#[test]
fn lanes_of_several_markers_are_built_once_per_selection_in_the_lane_colors() {
    let d = graph_data(&["A", "B", "C"]);
    let mut cache = LaneCache::default();
    // One marker: X red, Y green, Z blue, its own gaps.
    let (lanes, gaps, _) = cache.get(&d, 1, &[0]);
    assert_eq!(lanes.iter().map(|l| l.color).collect::<Vec<_>>(), vec![theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z]);
    assert_eq!(gaps, &d.markers[0].gaps[..]);
    for _ in 0..5 {
        cache.get(&d, 1, &[0]);
    }
    assert_eq!(cache.builds, 1);
    let (lanes, _, _) = cache.get(&d, 1, &[2, 1, 0]);
    assert_eq!(lanes.len(), 3);
    assert_eq!(lanes.iter().map(|l| l.color).collect::<Vec<_>>(), vec![theme::AXIS_X, theme::AXIS_Y, theme::AXIS_Z]);
    assert_eq!(lanes.iter().map(|l| l.letter.as_str()).collect::<Vec<_>>(), ["X", "Y", "Z"], "the lane letters stay");
    for _ in 0..5 {
        cache.get(&d, 1, &[2, 1, 0]);
    }
    assert_eq!(cache.builds, 2, "made again only for other markers");
    cache.get(&d, 1, &[2, 1]);
    cache.get(&d, 2, &[2, 1]);
    assert_eq!(cache.builds, 4, "and for another file");
}

/// `names` as markers of one marker set (labeled: a file laid over has its markers of the
/// same names, `same_name`).
fn labeled_data(names: &[&str]) -> ViewData {
    use tak_core::tak::{MarkerKind, SkeletonAsset};
    let asset = [9u8; 16];
    let mut t = crate::model::views::sample_take("g.tak", names);
    t.assets = vec![SkeletonAsset { uid: asset, name: "S".into(), markerset_name: None, model: None, slot_comparison_model: None, sticks: vec![], marker_colors: vec![] }];
    for (k, tr) in t.trajectories.iter_mut().enumerate() {
        (tr.kind, tr.parent_uid, tr.asset_uid, tr.slot) = (MarkerKind::Template, Some(asset), Some(asset), Some(k as i32 + 1));
    }
    ViewData::build(t)
}

#[test]
fn async_marker_topology_matches_exact_sync_sources_and_rejects_stale_selection() {
    let data = std::sync::Arc::new(labeled_data(&["A", "B", "C"]));
    let other = std::sync::Arc::new(labeled_data(&["A", "B", "C"]));
    let path = Path::new("overlay.tak");
    let order = [2, 1, 0];
    let mut expected = LaneCache::default();
    expected.pair(&data, 7, &order, Some((path, &other)), [true, false]);
    let (expected_lanes, expected_gaps, _) = expected.get(&data, 7, &order);
    let expected_lanes = expected_lanes.to_vec();
    let expected_gaps = expected_gaps.to_vec();
    let expected_pair = expected.pair_now().unwrap().lanes.clone();
    let ctx = egui::Context::default();
    let mut actual = LaneCache::default();
    actual.prepare_arc(&data, 7, &order[..1], [Some((path, &other)), None], [true, true, true], &ctx, false);
    actual.prepare_arc(&data, 7, &order, [Some((path, &other)), None], [true, false, true], &ctx, false);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while actual.built() != (3, 3) {
        watchdog.pause(|| format!("marker worker must publish. {}", actual.marker_graph_state()));
        actual.prepare_arc(&data, 7, &order, [Some((path, &other)), None], [true, false, true], &ctx, false);
    }
    let (lanes, gaps, drawn) = actual.get(&data, 7, &order);
    assert_eq!(gaps, expected_gaps);
    for (a, b) in lanes.iter().zip(expected_lanes.iter()) {
        assert_eq!((a.letter.as_str(), a.color, a.runs.as_ref()), (b.letter.as_str(), b.color, b.runs.as_ref()));
    }
    assert_eq!(drawn.more_len(), order.len() - 1);
    let pair = actual.pair_now().unwrap();
    assert_eq!(pair.shown, [true, false]);
    for (a, b) in pair.lanes.iter().zip(expected_pair.iter()) {
        assert_eq!((a.letter.as_str(), a.color, a.runs.as_ref()), (b.letter.as_str(), b.color, b.runs.as_ref()));
    }
    assert!(actual.pending_arc(), "pixel-column thinning remains on its worker until the graph is drawn");
}

#[test]
fn the_worker_builds_only_the_axes_asked_for_and_combined_keeps_all() {
    let data = std::sync::Arc::new(labeled_data(&["A", "B"]));
    let ctx = egui::Context::default();
    let mut cache = LaneCache::default();
    let mut build = |axes, combined| {
        cache.set_axes(axes);
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        loop {
            cache.prepare_arc(&data, 7, &[0, 1], [Some((Path::new("b.tak"), &data)), None], [true; 3], &ctx, combined);
            if cache.built() == (2, 2) { break; }
            watchdog.pause(|| cache.marker_graph_state());
        }
        let pair = cache.pair_now().unwrap().lanes.len();
        let (lanes, _, drawn) = cache.get(&data, 7, &[0, 1]);
        (lanes.iter().map(|lane| lane.letter.as_str()).collect::<String>(), pair, drawn.more_len())
    };
    assert_eq!(build([false, true, false], false), ("Y".into(), 1, 1));
    assert_eq!(build([true, false, true], false), ("XZ".into(), 2, 1));
    assert_eq!(build([false; 3], false), ("XYZ".into(), 3, 1), "never an empty graph");
    assert_eq!(build([false, true, false], true).2, 5, "six curves in one lane");
}

#[test]
fn lanes_of_several_markers_come_a_few_per_frame_within_the_frames_work() {
    use crate::ui::graph;
    let names = ["A", "B", "C", "D", "E", "F", "G", "H"];
    let (d, other) = (labeled_data(&names), labeled_data(&names));
    assert!((0..8).all(|m| same_name(&d, m, &other) == Some(m)));
    let markers: Vec<usize> = (0..8).collect();
    let one = marker_cost(&d, 0);
    assert!(one > 0 && markers.iter().all(|&m| marker_cost(&d, m) == one));
    let over = Some((Path::new("b.tak"), &other));
    // A budget of two markers a frame: the first marker's lanes and dashed lanes at once,
    // then at most two more markers' (solid first, then dashed) in each frame.
    let mut cache = LaneCache::default();
    let mut seen = vec![(0, 0)];
    for frame in 1..=10u64 {
        graph::start_frame(frame, Some(2 * one));
        cache.pair(&d, 1, &markers, over, [true, true]);
        cache.get(&d, 1, &markers);
        graph::end_frame();
        seen.push(cache.built());
    }
    assert_eq!(&seen[..10], &[(0, 0), (2, 1), (4, 1), (6, 1), (8, 1), (8, 3), (8, 5), (8, 7), (8, 8), (8, 8)]);
    assert!(!cache.pending());
    assert_eq!((cache.builds, cache.pair_builds), (1, 1), "one selection, one file laid over");
    let (lanes, _, drawn) = cache.get(&d, 1, &markers);
    assert_eq!((lanes.len(), drawn.more_len()), (3, 7));
    // Without a budget (outside the app's frame): all at once, as before.
    let mut at_once = LaneCache::default();
    at_once.pair(&d, 1, &markers, over, [true, true]);
    assert_eq!((at_once.built(), at_once.pending()), ((8, 8), false));
    // Another selection starts again from its first marker.
    graph::start_frame(11, Some(2 * one));
    cache.pair(&d, 1, &markers[..5], over, [true, true]);
    graph::end_frame();
    assert_eq!((cache.built(), cache.pending()), ((2, 1), true));
}

#[test]
fn graph_bands_of_several_markers_are_each_comment_naming_any_of_them_once() {
    use tak_core::comments::Kind::Add;
    let list = Comments::from_events(&[
        comment(Add, 1, &["LKNE", "RKNE"], 100, 300),
        comment(Add, 2, &[], 50, 60),
        comment(Add, 3, &["RKNE"], 500, 500),
        comment(Add, 4, &["LASI"], 700, 720),
        comment(Add, 5, &["RASI"], 800, 820),
    ]);
    let mut cache = SpanCache::default();
    let span = |start, end, picked| graph::Span { start, end, picked };
    let got = cache.get_many(&list, 7, &["LKNE", "RKNE", "LASI"], Some(3)).to_vec();
    assert_eq!(got, vec![span(100, 300, false), span(500, 500, true), span(700, 720, false)], "Comment 1 names two of them: one band");
    for _ in 0..5 {
        cache.get_many(&list, 7, &["LKNE", "RKNE", "LASI"], Some(3));
    }
    assert_eq!(cache.builds, 1);
    assert_eq!(cache.get_many(&list, 7, &["LKNE", "RKNE"], Some(3)).len(), 2, "another selection: made again");
    assert_eq!(cache.get(&list, 7, "LKNE", None), &[span(100, 300, false)][..], "one marker as before");
    assert!(cache.get_many(&list, 7, &[], None).is_empty());
    assert_eq!(cache.builds, 4);
}
