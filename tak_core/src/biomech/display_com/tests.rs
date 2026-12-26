use super::*;

#[test]
fn follow_marker_caps_ties_and_polls_each_gap() {
    let edge = [-0.0, 0.0, 0.0];
    for count in 0..=4 {
        let mut columns = std::array::from_fn(|_| vec![MISSING; 6]);
        columns[0] = vec![MISSING, edge, MISSING, MISSING, edge, MISSING];
        for (i, column) in columns.iter_mut().enumerate().skip(1).take(count) {
            column.fill(edge);
            column[2..4].fill([i as f64, 0.0, 0.0]);
        }
        columns[5].fill(edge);
        columns[5][4][1] = f64::INFINITY;
        for limit in 1..=3 {
            let filled = follow_marker(&columns, 0, limit, &|| false).unwrap();
            let mut expected = columns[0].clone();
            if count > 0 && limit >= 2 {
                expected[2..4].fill([(count.min(3) + 1) as f64 / 2.0, 0.0, 0.0]);
            }
            for (actual, wanted) in filled.iter().zip(expected) {
                assert_eq!(actual.map(f64::to_bits), wanted.map(f64::to_bits));
            }
        }
        let polls = std::cell::Cell::new(0);
        let cancelled = follow_marker(&columns, 0, 2, &|| {
            polls.set(polls.get() + 1);
            polls.get() == 2
        });
        assert!(cancelled.is_none());
        assert_eq!(polls.get(), 2);
    }
}

fn motion(frames: usize) -> [Vec<Point>; TRACKING_COUNT] {
    std::array::from_fn(|marker| {
        (0..frames)
            .map(|frame| [marker as f64 * 0.017 + frame as f64 * 0.004, 1.0, 0.25])
            .collect()
    })
}

fn hide(
    points: &mut [Vec<Point>; TRACKING_COUNT],
    markers: &[usize],
    range: std::ops::Range<usize>,
) {
    for &marker in markers {
        points[marker][range.clone()].fill(MISSING);
    }
}

fn positions(points: &[Vec<Point>; TRACKING_COUNT], rate: f64) -> Vec<DisplayFrame> {
    calculate(points, rate, &|| false, None).unwrap()
}

fn same_motion(actual: &[DisplayFrame], reference: &[DisplayFrame], range: std::ops::Range<usize>) {
    for frame in range {
        let (DisplayFrame::Position(a), DisplayFrame::Position(b)) =
            (actual[frame], reference[frame])
        else {
            panic!("missing point in frame {frame}");
        };
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6),
            "frame {frame}"
        );
    }
}

#[test]
fn marker_limit_in_seconds_and_whole_pelvis_follow_visible_neighbours() {
    let original = motion(170);
    for (rate, limit) in [(100.0, 50), (60.0, 30)] {
        let reference = positions(&original, rate);
        for markers in [&[0][..], &[0, 1, 2, 3][..]] {
            let mut hidden = original.clone();
            hide(&mut hidden, markers, 50..50 + limit);
            same_motion(&positions(&hidden, rate), &reference, 50..50 + limit);
            hide(&mut hidden, markers, 50 + limit..51 + limit);
            assert_eq!(
                positions(&hidden, rate)[50],
                DisplayFrame::Missing(BodyPart::Pelvis)
            );
        }
    }
}

#[test]
fn blind_limit_in_seconds_and_no_extrapolation() {
    let original = motion(150);
    let all = (0..TRACKING_COUNT).collect::<Vec<_>>();
    for (rate, limit) in [(100.0, 25), (60.0, 15)] {
        let reference = positions(&original, rate);
        let mut hidden = original.clone();
        hide(&mut hidden, &all, 50..50 + limit);
        hide(&mut hidden, &all, 0..10);
        hide(&mut hidden, &all, 140..150);
        let result = positions(&hidden, rate);
        same_motion(&result, &reference, 50..50 + limit);
        for frame in [0, 9, 140, 149] {
            assert_eq!(result[frame], DisplayFrame::Missing(BodyPart::Trunk));
        }
        hide(&mut hidden, &all, 50 + limit..51 + limit);
        assert_eq!(
            positions(&hidden, rate)[50],
            DisplayFrame::Missing(BodyPart::Trunk)
        );
    }
}

#[test]
fn no_neighbour_leaves_a_long_gap_open_and_partial_support_is_allowed() {
    let original = motion(120);
    let mut hidden = original.clone();
    hide(
        &mut hidden,
        &(0..TRACKING_COUNT).collect::<Vec<_>>(),
        40..90,
    );
    assert_eq!(
        positions(&hidden, 100.0)[65],
        DisplayFrame::Missing(BodyPart::Trunk)
    );
    hidden[7].clone_from(&original[7]);
    same_motion(
        &positions(&hidden, 100.0),
        &positions(&original, 100.0),
        40..90,
    );
    assert!(calculate(&hidden, 100.0, &|| true, None).is_none());
}

fn read_synthetic(bytes: Vec<u8>) -> Take {
    let dir = crate::test_support::TempDir::new("display_com_take");
    let path = dir.join("synthetic.tak");
    std::fs::write(&path, bytes).unwrap();
    crate::tak::read_take(&path).unwrap()
}

#[test]
fn skeleton_slots_bind_after_renaming_and_the_viewer_scale_handles_millimetres() {
    let take = read_synthetic(super::super::model::tests::command_take(false));
    let reference = display_series(&take, None, 1.0, &|| false)
        .unwrap()
        .unwrap();
    let mut millimetres = take.clone();
    for track in &mut millimetres.trajectories {
        track.name = format!("track {:?}", track.uid);
        for point in &mut track.xyz {
            *point = point.map(|value| value * 1000.0);
        }
    }
    let result = display_series(&millimetres, None, 0.001, &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(result.first_frame, reference.first_frame);
    same_motion(&result.frames, &reference.frames, 0..reference.frames.len());
}

#[test]
fn rejects_absent_or_ambiguous_skeletons_and_identifies_lower_body() {
    use super::super::model::tests::{command_lower_body, command_skeleton_pick, SECOND_ASSET};
    let both = read_synthetic(command_skeleton_pick(false, "Primary", Some("Second")));
    assert!(matches!(
        display_series(&both, None, 1.0, &|| false),
        Some(Err(Unavailable::MultipleSkeletons))
    ));
    let first = display_series(&both, Some(both.assets[0].uid), 1.0, &|| false)
        .unwrap()
        .unwrap();
    let second = display_series(&both, Some(SECOND_ASSET), 1.0, &|| false)
        .unwrap()
        .unwrap();
    let (DisplayFrame::Position(a), DisplayFrame::Position(b)) =
        (first.frames[1], second.frames[1])
    else {
        panic!("both selected Skeletons have all eight markers in frame 1");
    };
    assert!((b[0] - a[0] - 1.0).abs() < 1e-6);
    let mut lower = read_synthetic(command_lower_body(false));
    assert!(matches!(
        display_series(&lower, None, 1.0, &|| false),
        Some(Err(Unavailable::NoTrunk))
    ));
    lower.assets.clear();
    assert!(matches!(
        display_series(&lower, None, 1.0, &|| false),
        Some(Err(Unavailable::NoSkeleton))
    ));
}

/// The normal open path takes the `.takm` test files of the COM display as they are.
#[test]
fn sample_people_open_without_the_full_read_fallback() {
    use crate::sample_tak::{sample_full_body_tak, sample_tak_for_label_walk, standing_marker};
    let dir = crate::test_support::TempDir::new("display_com_open");
    for (name, bytes, tracks, assets) in [
        ("person", sample_full_body_tak(60, |name, _| Some(standing_marker(name, 0.0))), 40, 1),
        ("no_skeleton", sample_tak_for_label_walk(), 7, 0),
    ] {
        let source = dir.join(format!("{name}.tak"));
        std::fs::write(&source, bytes).unwrap();
        let takm = crate::takm::convert(&source, None).unwrap().out;
        let read = crate::tak::fast_read::read_take_fast_with_fallback(&takm, false, |reason| {
            panic!("{name}: {reason}")
        })
        .unwrap();
        assert_eq!(
            (read.take.trajectories.len(), read.take.assets.len()),
            (tracks, assets)
        );
    }
}

#[test]
fn unlabel_rebuild_and_undo_change_only_the_overlaid_result() {
    use crate::edit::{
        label::{CreationStreams, LabelEditor, LabelOperations, LabelScope, UnlabelRequest},
        EditDocument, PreparedInput,
    };
    use crate::view_data::ViewData;
    let dir = crate::test_support::TempDir::new("display_com_relabel");
    let source = dir.join("synthetic.tak");
    // Valid for an edit too: a node header and a real UID on every marker.
    let person = crate::sample_tak::sample_full_body_tak(120, |name, _| {
        Some(crate::sample_tak::standing_marker(name, 0.0))
    });
    std::fs::write(&source, person).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let file_before = std::fs::read(&path).unwrap();
    let (prepared, take) = PreparedInput::read_from_path(&path).unwrap();
    let mut document = EditDocument::unloaded(path.clone());
    document
        .install_prepared(document.revision(), prepared)
        .unwrap();
    let com = |document: &EditDocument| {
        let view = ViewData::rebuild_edited(take.clone(), &document.snapshot()).unwrap();
        display_series(&view.take, None, view.unit_scale, &|| false)
            .unwrap()
            .unwrap()
            .frames
    };
    let before = com(&document);
    assert!(matches!(before[0], DisplayFrame::Position(_)));
    let tracks = take
        .trajectories
        .iter()
        .filter(|track| track.name == "LASI")
        .map(|track| track.uid)
        .collect::<Vec<_>>();
    assert_eq!(tracks.len(), 1);
    let streams = CreationStreams::read_from_path(&path).unwrap();
    let patch = LabelEditor::with_creation_streams(&streams)
        .unlabel(
            &document.snapshot(),
            &UnlabelRequest {
                tracks,
                current_frame: take.start_frame as u32,
                scope: LabelScope::default(),
                backward: true,
                forward: true,
                selection: Default::default(),
            },
        )
        .unwrap()
        .unwrap();
    document.apply(&patch, true).unwrap();
    assert!(com(&document)
        .iter()
        .all(|frame| *frame == DisplayFrame::Missing(BodyPart::Pelvis)));
    document.apply(&patch, false).unwrap();
    assert_eq!(com(&document), before);
    assert_eq!(std::fs::read(path).unwrap(), file_before);
}

#[test]
#[ignore = "requires the locally prepared plain-coordinate port fixtures"]
fn port_reference_bundle() {
    use std::{fs, time::Instant};

    let folder = std::env::var_os("TAK_COM_PORT_FIXTURES").expect("set TAK_COM_PORT_FIXTURES to the folder of the four bundles");
    let mut paths = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths.len(), 4, "{paths:?}");
    for path in paths {
        let bytes = fs::read(&path).unwrap();
        let rate = f64::from_le_bytes(bytes[..8].try_into().unwrap());
        let row_bytes = (TRACKING_COUNT + 1) * 3 * 4;
        assert_eq!((bytes.len() - 8) % row_bytes, 0);
        let count = (bytes.len() - 8) / row_bytes;
        let mut columns: [Vec<Point>; TRACKING_COUNT] =
            std::array::from_fn(|_| Vec::with_capacity(count));
        let mut expected = Vec::with_capacity(count);
        for row in bytes[8..].chunks_exact(row_bytes) {
            for (index, xyz) in row.chunks_exact(12).enumerate() {
                let point = std::array::from_fn(|i| {
                    f64::from(f32::from_le_bytes(
                        xyz[i * 4..i * 4 + 4].try_into().unwrap(),
                    ))
                });
                if index == TRACKING_COUNT {
                    expected.push(point);
                } else {
                    columns[index].push(point);
                }
            }
        }
        let start = Instant::now();
        let result = calculate(&columns, rate, &|| false, None).unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        let mut max_mm: f64 = 0.0;
        let mut valid = 0;
        for (i, (actual, expected)) in result.iter().zip(expected).enumerate() {
            match (actual, finite(expected)) {
                (DisplayFrame::Position(actual), true) => {
                    max_mm = max_mm.max(distance(actual.map(f64::from), expected) * 1000.0);
                    valid += 1;
                }
                (DisplayFrame::Missing(_), false) => {}
                _ => panic!(
                    "{}: missing mask differs at frame index {i}",
                    path.display()
                ),
            }
        }
        assert!(valid > 0);
        println!(
            "{} {count} frames, {valid} valid, max {max_mm:.6} mm, calculation {elapsed:.3} ms",
            path.file_name().unwrap().to_string_lossy()
        );
        assert!(max_mm <= 0.01, "{}: {max_mm} mm", path.display());
    }
}
