use super::*;
use crate::edit::delete::{delete_samples, DeleteRequest};
use crate::edit::fill::{FillMethod, FillRequest, NumericalFill};
use crate::edit::label::{LabelEditor, LabelRequest, LabelScope, UnlabelRequest, VerifiedCreation};
use crate::edit::save::{read_creation_streams, FileVersion, SaveRequest, TakmSave};
use crate::edit::{EditDocument, EditPatch, EditSelection, PreparedInput};
use crate::tak::channels::{CHANNELS_HEADER, TRANSLATION};
use std::path::Path;

fn runs(data: &ViewData, uid: Uid) -> &SharedVec<(i64, i64)> {
    &data
        .markers
        .iter()
        .find(|marker| marker.uid == uid)
        .unwrap()
        .segments
}

fn apply(doc: &mut EditDocument, view: &mut ViewData, patch: &EditPatch, redo: bool) {
    doc.apply(patch, redo).unwrap();
    *view = view.rebuild_markers(&doc.snapshot()).unwrap();
}

#[test]
fn tracks_presence_follows_label_unlabel_fill_delete_undo_and_takm_roundtrip() {
    let temp = crate::test_support::TempDir::new("tracks_presence");
    let source = temp.join("tracks_source.takm");
    let output = temp.join("tracks_output.takm");
    crate::takm::write(
        &mut std::fs::File::create(&source).unwrap(),
        &crate::sample_tak::sample_tak_with_verified_marker_suffix(),
        "tracks.tak",
        "2026-11-18",
    )
    .unwrap();
    let source_version = FileVersion::capture(&source).unwrap();
    let (input, take) = PreparedInput::read_from_path(&source).unwrap();
    let mut doc = EditDocument::unloaded(source.clone());
    doc.install_prepared(doc.revision(), input).unwrap();
    let base = doc.snapshot();
    let mut view = ViewData::build(take);
    let l = base.tracks().find(|t| t.name == "LKNE").unwrap().uid;
    let r_track = base.tracks().find(|t| t.name == "RKNE").unwrap();
    let (r, label) = (r_track.uid, r_track.label.unwrap());
    let raw = base.tracks().find(|t| t.label.is_none()).unwrap().uid;
    let base_raw_runs = runs(&view, raw).clone();
    assert_eq!(runs(&view, l), &vec![(0, 299)]);
    assert_eq!(runs(&view, r), &vec![(0, 99), (140, 299)]);

    let (nodes, channels) = read_creation_streams(&source, &source_version).unwrap();
    let proof = VerifiedCreation::from_source_streams(&base, &nodes, &channels).unwrap();
    let sample = base.track(&l).unwrap().samples[120];
    let unlabel = LabelEditor::with_creation(&proof)
        .unlabel_with_outcome(
            &base,
            &UnlabelRequest {
                tracks: vec![l],
                current_frame: 120,
                scope: LabelScope::SelectedOrAll {
                    range: Some((120, 120)),
                },
                backward: true,
                forward: true,
                selection: EditSelection::default(),
            },
        )
        .unwrap()
        .patch
        .unwrap();
    let new = unlabel
        .changes
        .iter()
        .find(|change| change.before.is_none())
        .unwrap()
        .uid;
    apply(&mut doc, &mut view, &unlabel, true);
    assert_eq!(runs(&view, new), &vec![(120, 120)]);
    assert_eq!(runs(&view, l), &vec![(0, 119), (121, 299)]);
    assert_eq!(&*doc.snapshot().track(&new).unwrap().samples, &[sample]);

    let relabel = LabelEditor::new()
        .label_with_outcome(
            &doc.snapshot(),
            &LabelRequest {
                source: new,
                target: label,
                current_frame: 120,
                scope: LabelScope::default(),
                backward: true,
                forward: true,
                increment: false,
                visible_labels: vec![],
                selection: EditSelection::default(),
            },
        )
        .unwrap()
        .patch
        .unwrap();
    apply(&mut doc, &mut view, &relabel, true);
    assert_eq!(runs(&view, r), &vec![(0, 99), (120, 120), (140, 299)]);
    assert!(view.markers.iter().all(|marker| marker.uid != new));
    assert_eq!(doc.snapshot().track(&r).unwrap().samples[100], sample);
    apply(&mut doc, &mut view, &relabel, false);
    assert_eq!(runs(&view, new), &vec![(120, 120)]);
    apply(&mut doc, &mut view, &unlabel, false);
    assert_eq!(runs(&view, l), &vec![(0, 299)]);

    let selection = EditSelection {
        selected: [r].into(),
        order: vec![r],
        primary: Some(r),
        armed_label: None,
    };
    let fill = NumericalFill
        .fill_detailed(
            &doc.snapshot(),
            &FillRequest {
                method: FillMethod::Cubic,
                targets: vec![r],
                range: (0, 299),
                max_gap: 75,
                selection: selection.clone(),
            },
        )
        .unwrap()
        .patch
        .unwrap();
    let reused = view.rebuild_marker_patch(&fill).unwrap();
    let rebuilt = ViewData::rebuild_edited(view.take.clone(), &fill.after_snapshot()).unwrap();
    for (a, b) in reused.markers.iter().zip(&rebuilt.markers) {
        assert_eq!(a.uid, b.uid);
        assert_eq!(a.span, b.span);
        assert_eq!(a.segments, b.segments);
        assert_eq!(a.gaps, b.gaps);
        assert_eq!(a.bounds, b.bounds);
        assert!(a.dense.iter().zip(&b.dense).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        assert_eq!(a.dense.len(), b.dense.len());
    }
    let raw_dense = |data: &ViewData| data.markers.iter().find(|marker| marker.uid == raw).unwrap().dense.clone();
    assert!(raw_dense(&view).shares_storage(&raw_dense(&reused)));
    apply(&mut doc, &mut view, &fill, true);
    assert_eq!(runs(&view, r), &vec![(0, 299)]);
    let delete = delete_samples(
        &doc.snapshot(),
        &DeleteRequest {
            selection,
            range: None,
            current_frame: 121,
        },
    )
    .unwrap()
    .patch
    .unwrap();
    apply(&mut doc, &mut view, &delete, true);
    assert_eq!(runs(&view, r), &vec![(0, 120), (122, 299)]);
    apply(&mut doc, &mut view, &delete, false);
    assert_eq!(runs(&view, r), &vec![(0, 299)]);
    apply(&mut doc, &mut view, &fill, false);
    assert_eq!(runs(&view, r), &vec![(0, 99), (140, 299)]);
    apply(&mut doc, &mut view, &fill, true);
    apply(&mut doc, &mut view, &delete, true);
    assert!(runs(&view, raw).shares_storage(&base_raw_runs));

    let expected = doc.snapshot();
    TakmSave
        .save(SaveRequest {
            snapshot: expected.clone(),
            source: source.clone(),
            destination: output.clone(),
            expected_source: source_version.clone(),
            expected_destination: FileVersion::capture(&output).unwrap(),
        })
        .unwrap();
    let (input, take) = PreparedInput::read_from_path(&output).unwrap();
    let reopened = ViewData::build(take);
    assert_eq!(runs(&reopened, r), &vec![(0, 120), (122, 299)]);
    let mut reopened_doc = EditDocument::unloaded(output);
    reopened_doc
        .install_prepared(reopened_doc.revision(), input)
        .unwrap();
    for track in expected.tracks() {
        assert_eq!(
            reopened_doc.snapshot().track(&track.uid).unwrap().samples,
            track.samples
        );
    }
    assert_eq!(FileVersion::capture(&source).unwrap(), source_version);
}

fn recorded(frames: &[u32], hidden: &[u32]) -> Trajectory {
    let x = |f: &u32| if hidden.contains(f) { f32::NAN } else { *f as f32 };
    Trajectory {
        uid: [1; 16],
        name: "A".into(),
        parent_uid: None,
        slot_raw: None,
        slot: None,
        kind: MarkerKind::Unlabeled,
        asset_uid: None,
        frames: frames.to_vec().into(),
        xyz: frames.iter().map(|f| [x(f), 1.0, 2.0]).collect::<Vec<_>>().into(),
        raw16_sha256: String::new(),
        lenient_membership: false,
    }
}

#[test]
fn missing_runs_of_a_track_and_of_the_reports_agree_at_every_edge() {
    let end = i64::from(u32::MAX);
    for (frames, start, end, want) in [
        (&[0, 1, 5][..], -3, 12, vec![(-3, -1), (2, 4), (6, 12)]),
        (&[1, 6, 20], 5, 9, vec![(5, 5), (7, 9)]),
        (&[3, 4, 5, 6, 9, 10], 5, 9, vec![(7, 8)]),
        (&[], 4, 4, vec![(4, 4)]),
        (&[4], 4, 4, vec![]),
        (&[u32::MAX - 1], end - 2, end, vec![(end - 2, end - 2), (end, end)]),
        (&[u32::MAX], end - 1, end, vec![(end - 1, end - 1)]),
    ] {
        assert_eq!(gaps(frames, start, end), want, "{frames:?}");
        let made = track(&recorded(frames, &[]), start, end, 1.0, None, false);
        assert_eq!(made.gaps, want, "{frames:?}");
        assert_eq!(made.max_gap, want.iter().map(|(a, b)| b - a + 1).max().unwrap_or(0));
    }
    // Runs that came ready made may reach over both ends of the take.
    let runs = vec![(0, 2), (3, 6), (8, 20)].into();
    assert_eq!(track(&recorded(&[5, 6, 8, 9], &[]), 5, 9, 1.0, Some(&runs), false).gaps, [(7, 7)]);
}

#[test]
fn a_recorded_sample_without_x_is_no_gap_but_is_not_shown() {
    let made = track(&recorded(&[0, 1, 2, 4], &[1]), 0, 4, 1.0, None, false);
    assert_eq!((made.gaps, made.in_range), (vec![(3, 3)], 4));
    let shown: Vec<_> = made.dense.iter().map(display_sample_present).collect();
    assert_eq!(shown, [true, false, true, false, true]);
}

const STILL_FRAME: u32 = 4;
const STILL_END: u32 = 9;
const STILL_PARENT: Uid = [7; 16];

struct StillCase {
    name: &'static str,
    samples: Vec<Vec<(u32, [f32; 3])>>,
    frame_rate: Option<&'static str>,
    expect_warning: bool,
}

fn still_cases() -> Vec<StillCase> {
    let empty = vec![vec![]; 4];
    let one = (0..4).map(|i| {
        vec![(STILL_FRAME, [100.0 + i as f32 * 10.0, 1200.0 + i as f32, -50.0])]
    }).collect();
    let large = (0..300).map(|i| {
        vec![(STILL_FRAME, [100.0 + i as f32 * 0.1, 1000.0 + i as f32, -50.0])]
    }).collect();
    vec![
        StillCase { name: "empty", samples: empty, frame_rate: Some("100"), expect_warning: false },
        // Omitting FrameRate gives a non-empty warning list for the comparison.
        StillCase { name: "one-sample", samples: one, frame_rate: None, expect_warning: true },
        StillCase { name: "large", samples: large, frame_rate: Some("100"), expect_warning: false },
    ]
}

fn still_utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

fn still_meta(frame_rate: Option<&str>) -> Vec<u8> {
    let mut xml = format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>",
        STILL_END
    );
    if let Some(rate) = frame_rate {
        xml.push_str(&format!("<property><name>FrameRate</name><value>{rate}</value></property>"));
    }
    xml.push_str("</properties>");
    let mut meta = vec![0u8; 6];
    meta.extend(still_utf16(&xml));
    meta
}

fn still_uid(index: usize) -> Uid {
    let mut uid = [0u8; 16];
    uid[..8].copy_from_slice(&(index as u64 + 1).to_le_bytes());
    uid[15] = 0xa5;
    uid
}

fn still_marker_node(name: &str, uid: Uid, slot: u32) -> Vec<u8> {
    let mut node = crate::sample_tak::marker_node(name, 0);
    let uid_at = node.len() - 49;
    node[uid_at..uid_at + 16].copy_from_slice(&uid);
    let slot_at = node.len() - 4;
    node[slot_at - 16..slot_at].copy_from_slice(&STILL_PARENT);
    node[slot_at..].copy_from_slice(&slot.to_le_bytes());
    node
}

/// Raw Nodes/Channels/MetaData streams for a still: each marker has its given samples (empty =
/// absent). `frame_rate` None omits the property to produce a warning.
fn still_streams(samples: &[Vec<(u32, [f32; 3])>], frame_rate: Option<&str>) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut nodes = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((samples.len() as u32).to_le_bytes());
    for (index, marker_samples) in samples.iter().enumerate() {
        let uid = still_uid(index);
        nodes.extend(still_marker_node(&format!("M{index}"), uid, index as u32));
        channels.extend(TRANSLATION);
        channels.extend(uid);
        channels.extend([0u8; 12]);
        channels.extend((marker_samples.len() as u32).to_le_bytes());
        for &(frame, xyz) in marker_samples {
            channels.extend(frame.to_le_bytes());
            for value in xyz {
                channels.extend(value.to_le_bytes());
            }
        }
    }
    (nodes, channels, still_meta(frame_rate))
}

fn bounds_bits(bounds: Option<(Vec3, Vec3)>) -> Option<[u32; 6]> {
    bounds.map(|(lo, hi)| [
        lo.x.to_bits(), lo.y.to_bits(), lo.z.to_bits(),
        hi.x.to_bits(), hi.y.to_bits(), hi.z.to_bits(),
    ])
}

fn assert_same_view(a: &ViewData, b: &ViewData, label: &str) {
    assert_eq!(a.unit_scale.to_bits(), b.unit_scale.to_bits(), "{label}: unit_scale");
    assert_eq!(a.start_frame, b.start_frame, "{label}: start_frame");
    assert_eq!(a.end_frame, b.end_frame, "{label}: end_frame");
    assert_eq!(bounds_bits(a.bounds), bounds_bits(b.bounds), "{label}: bounds");
    assert_eq!(a.take.warnings, b.take.warnings, "{label}: warnings");
    assert_eq!(a.take.frame_rate.to_bits(), b.take.frame_rate.to_bits(), "{label}: frame_rate");
    assert_eq!(a.preview_initial_frame(), b.preview_initial_frame(), "{label}: preview frame");
    assert_eq!(a.is_first_pose(), b.is_first_pose(), "{label}: first pose");
    assert_eq!(a.is_preview(), b.is_preview(), "{label}: preview");
    for frame in [a.start_frame - 1, a.start_frame, i64::from(STILL_FRAME), a.end_frame, a.end_frame + 1] {
        assert_eq!(a.display_frame(frame), b.display_frame(frame), "{label}: display_frame({frame})");
    }
    assert_eq!(a.markers.len(), b.markers.len(), "{label}: markers");
    for (index, (x, y)) in a.markers.iter().zip(&b.markers).enumerate() {
        assert_eq!(x.traj, y.traj, "{label}: marker {index} traj");
        assert_eq!(x.uid, y.uid, "{label}: marker {index} uid");
        assert_eq!(x.name, y.name, "{label}: marker {index} name");
        assert_eq!(x.kind, y.kind, "{label}: marker {index} kind");
        assert_eq!(x.slot, y.slot, "{label}: marker {index} slot");
        assert_eq!(x.parent, y.parent, "{label}: marker {index} parent");
        assert_eq!(x.color, y.color, "{label}: marker {index} color");
        assert_eq!(x.group, y.group, "{label}: marker {index} group");
        assert_eq!(x.span, y.span, "{label}: marker {index} span");
        assert_eq!(bounds_bits(x.bounds), bounds_bits(y.bounds), "{label}: marker {index} bounds");
        assert_eq!(x.in_range, y.in_range, "{label}: marker {index} in_range");
        assert_eq!(x.preview_frames, y.preview_frames, "{label}: marker {index} preview_frames");
        assert_eq!(x.n_samples, y.n_samples, "{label}: marker {index} n_samples");
        assert_eq!(x.fill_pct.to_bits(), y.fill_pct.to_bits(), "{label}: marker {index} fill_pct");
        assert_eq!(x.gaps, y.gaps, "{label}: marker {index} gaps");
        assert_eq!(x.max_gap, y.max_gap, "{label}: marker {index} max_gap");
        assert_eq!(x.segments, y.segments, "{label}: marker {index} segments");
        assert_eq!(x.dense.len(), y.dense.len(), "{label}: marker {index} dense len");
        assert!(
            x.dense.iter().zip(&y.dense).all(|(p, q)| p.map(f32::to_bits) == q.map(f32::to_bits)),
            "{label}: marker {index} dense bits"
        );
    }
    assert_eq!(format!("{:?}", a.groups), format!("{:?}", b.groups), "{label}: groups");
    assert_eq!(format!("{:?}", a.sticks), format!("{:?}", b.sticks), "{label}: sticks");
    assert_eq!(format!("{:?}", a.plates), format!("{:?}", b.plates), "{label}: plates");
    assert_eq!(format!("{:?}", a.devices), format!("{:?}", b.devices), "{label}: devices");
    assert_eq!(a.occlusion.len(), b.occlusion.len(), "{label}: occlusion len");
    assert!(
        a.occlusion.iter().zip(&b.occlusion).all(|(x, y)| x.to_bits() == y.to_bits()),
        "{label}: occlusion bits"
    );
}

#[test]
fn still_decode_rows_match_for_serial_and_parallel_workers() {
    let threads = crate::par::threads();
    for case in still_cases() {
        let (nodes, channels, meta) = still_streams(&case.samples, case.frame_rate);
        let serial = crate::tak::decode_markers_at_width(Path::new("still.tak"), 0, &nodes, &channels, &meta, true, 1).unwrap();
        let parallel = crate::tak::decode_markers_at_width(Path::new("still.tak"), 0, &nodes, &channels, &meta, true, threads).unwrap();
        assert_eq!(serial.start_frame, 0, "{}", case.name);
        assert_eq!(serial.end_frame, i64::from(STILL_END), "{}", case.name);
        assert_eq!(serial.frame_rate.to_bits(), parallel.frame_rate.to_bits(), "{}", case.name);
        assert_eq!(serial.warnings, parallel.warnings, "{}", case.name);
        assert_eq!(serial.warnings.is_empty(), !case.expect_warning, "{}", case.name);
        assert_eq!(serial.label_groups_unread, parallel.label_groups_unread, "{}", case.name);
        assert_eq!(serial.trajectories.len(), case.samples.len(), "{}", case.name);
        assert_eq!(parallel.trajectories.len(), serial.trajectories.len(), "{}", case.name);
        for (index, (a, b)) in serial.trajectories.iter().zip(&parallel.trajectories).enumerate() {
            assert_eq!(a.name, format!("M{index}"), "{} marker {index} order", case.name);
            assert_eq!(a.uid, b.uid, "{} marker {index} uid", case.name);
            assert_eq!(a.name, b.name, "{} marker {index} name", case.name);
            assert_eq!(a.parent_uid, b.parent_uid, "{} marker {index} parent", case.name);
            assert_eq!(a.slot, b.slot, "{} marker {index} slot", case.name);
            assert_eq!(a.kind, b.kind, "{} marker {index} kind", case.name);
            assert_eq!(a.frames, b.frames, "{} marker {index} frames", case.name);
            assert_eq!(a.xyz.len(), b.xyz.len(), "{} marker {index} xyz len", case.name);
            assert!(
                a.xyz.iter().zip(&b.xyz).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)),
                "{} marker {index} xyz bits", case.name
            );
            assert_eq!(a.raw16_sha256, b.raw16_sha256, "{} marker {index} sha", case.name);
            assert_eq!(
                gaps(&a.frames, serial.start_frame, serial.end_frame),
                gaps(&b.frames, parallel.start_frame, parallel.end_frame),
                "{} marker {index} gaps", case.name
            );
        }
        assert!(serial.assets.is_empty() && parallel.assets.is_empty(), "{}", case.name);
        assert!(serial.label_groups.is_empty() && parallel.label_groups.is_empty(), "{}", case.name);
        assert!(serial.plates.is_empty() && parallel.plates.is_empty(), "{}", case.name);
    }
}

#[test]
fn still_view_data_matches_for_serial_and_parallel_workers() {
    let threads = crate::par::threads();
    let requested = i64::from(STILL_FRAME);
    for case in still_cases() {
        let (nodes, channels, meta) = still_streams(&case.samples, case.frame_rate);
        let take = crate::tak::decode_markers_at_width(Path::new("still.tak"), 0, &nodes, &channels, &meta, false, 1).unwrap();
        let runs: Vec<Vec<(i64, i64)>> = take.trajectories.iter().map(|t| segments(&t.frames)).collect();
        for (shape, with_preview) in [("local-still", true), ("ssh-first-pose", false)] {
            let preview = || with_preview.then(|| crate::remote::PreviewMotion { requested, runs: runs.clone() });
            let serial = ViewData::build_with_previous_markers_at_width(take.clone(), None, None, preview(), Some(requested), 1);
            let parallel = ViewData::build_with_previous_markers_at_width(take.clone(), None, None, preview(), Some(requested), threads);
            let label = format!("{} {shape}", case.name);
            assert_same_view(&serial, &parallel, &label);
            assert_eq!(serial.preview_initial_frame(), Some(requested), "{label}: preview frame");
            assert_eq!((serial.is_first_pose(), serial.is_preview()), (true, true), "{label}: still stage");
            assert_eq!(serial.display_frame(serial.end_frame + 5), requested, "{label}: display frame");
            let expected_scale = if case.name == "empty" { 1.0f32 } else { 0.001 };
            assert_eq!(serial.unit_scale.to_bits(), expected_scale.to_bits(), "{label}: unit_scale");
            assert_eq!(serial.take.warnings.is_empty(), !case.expect_warning, "{label}: warnings");
            assert_eq!(serial.markers.len(), case.samples.len(), "{label}: markers");
            for (marker, samples) in serial.markers.iter().zip(&case.samples) {
                assert_eq!(marker.n_samples, samples.len(), "{label}: n_samples");
                assert_eq!(marker.span, samples.first().map(|&(f, _)| (i64::from(f), i64::from(f))), "{label}: span");
            }
        }
    }
}

#[test]
fn still_build_width_uses_caller_only_for_small_stills() {
    let threads = crate::par::threads();
    assert_eq!(track_map_width(true, 0), 1);
    assert_eq!(track_map_width(true, 4), 1);
    assert_eq!(track_map_width(true, 256), 1);
    assert_eq!(track_map_width(true, 257), threads);
    // Exact motion and stride previews stay parallel even when little work is ready.
    assert_eq!(track_map_width(false, 0), threads);
    assert_eq!(track_map_width(false, 4), threads);
}
