use super::{names::Names, *};
use crate::edit::pattern::{fill_with_width, MISSING};
use crate::edit::{
    fill::{FillMethod, FillRequest, NumericalFill, PreparedPattern},
    DocumentInput, EditDocument, EditSelection, LabelKey, PreparedInput, RawSample, RawTrack,
    RecordBytes,
};
use std::{path::PathBuf, sync::Arc};

fn fixture() -> (Packet, Vec<Option<&'static str>>) {
    let frames = 400;
    let gaps = vec![
        Gap {
            track: 2,
            first: 70,
            stop: 220,
        },
        Gap {
            track: 23,
            first: 62,
            stop: 213,
        },
        Gap {
            track: 39,
            first: 62,
            stop: 213,
        },
        Gap {
            track: 40,
            first: 68,
            stop: 219,
        },
        Gap {
            track: 7,
            first: 58,
            stop: 209,
        },
    ];
    let mut points = Vec::new();
    for frame in 0..frames {
        let t = frame as f64 * 0.061;
        for track in 0..41 {
            let k = track as f64;
            let point = if gaps
                .iter()
                .any(|g| g.track == track && (g.first..g.stop).contains(&frame))
                || frame == 173
            {
                MISSING
            } else {
                [
                    0.05 * k + 0.045 * (t + 0.4 * k).sin(),
                    0.07 * (k % 7.0) + 0.042 * (2.0 * t + 0.09 * k).cos(),
                    0.11 * (k % 5.0) + 0.027 * (3.0 * t + 0.21 * k).sin(),
                ]
                .map(|x| f64::from(x as f32))
            };
            points.push(point);
        }
    }
    let mut kinds = vec![Kind::Set; 39];
    kinds.extend([Kind::Additional, Kind::Unlabeled]);
    let selected = gaps.iter().map(|g| g.track).collect();
    let packet = Packet {
        points: Arc::new(points),
        frames,
        kinds,
        fps: 10.0,
        gaps,
        selected,
    };
    let mut names: Vec<_> = MARKERS.iter().map(|m| Some(m.0)).collect();
    names.extend([Some("RELB"), Some("LASI")]);
    (packet, names)
}

fn bits(predictions: &[Prediction]) -> Vec<Vec<[u64; 3]>> {
    predictions
        .iter()
        .map(|p| p.xyz.iter().map(|p| p.map(f64::to_bits)).collect())
        .collect()
}

#[test]
fn mirrored_names_share_routes_and_conservative_guards() {
    let (packet, names) = fixture();
    let table = Names::new(&packet, Some(DECLARATION), &names).unwrap();
    for (l, r) in [
        ("LUPA", "RUPA"),
        ("LHEE", "RHEE"),
        ("LTHI", "RTHI"),
        ("LTIB", "RTIB"),
        ("LFIN", "RFIN"),
        ("LWRA", "RWRA"),
    ] {
        let (l, r) = (table.astra(table.column(l)), table.astra(table.column(r)));
        assert_ne!(l, r);
        for support in 0..=3 {
            for variant in [Variant::Best, Variant::Conservative] {
                assert_eq!(route(l, support, variant), route(r, support, variant));
            }
        }
    }
    assert_eq!(route("head", 3, Variant::Conservative), 0);
    assert_eq!(route("head", 3, Variant::Best), 10);
    assert_eq!(route("pelvis", 1, Variant::Best), 16);
}

#[test]
fn missing_unknown_and_lower_body_signatures_leave_incumbent() {
    let (mut packet, mut names) = fixture();
    let original = fill_with_width(&packet, 1);
    let mut got = original.clone();
    refine(&packet, None, &names, Variant::Best, &mut got, None);
    assert_eq!(bits(&got), bits(&original));
    names[0] = Some("unknown");
    refine(
        &packet,
        Some(DECLARATION),
        &names,
        Variant::Best,
        &mut got,
        None,
    );
    assert_eq!(bits(&got), bits(&original));
    names[0] = Some(MARKERS[0].0);
    for (i, (_, tag, _)) in MARKERS.iter().enumerate() {
        if !matches!(region(tag), "pelvis" | "foot" | "shank" | "thigh") {
            packet.kinds[i] = Kind::Additional;
        }
    }
    assert_eq!(packet.kinds.iter().filter(|&&k| k == Kind::Set).count(), 16);
    assert!(Names::new(&packet, Some(DECLARATION), &names).is_none());
    assert!(Names::new(&packet, Some("Conventional Lower Body (16)"), &names).is_none());
    let baseline = fill_with_width(&packet, 1);
    let mut lower = baseline.clone();
    refine(
        &packet,
        Some("Conventional Lower Body (16)"),
        &names,
        Variant::Best,
        &mut lower,
        None,
    );
    assert_eq!(bits(&baseline), bits(&lower));
}

#[test]
fn structural_names_are_normalized_before_matching_and_uniqueness() {
    let (packet, mut names) = fixture();
    for label in ["Body:t10 ", "Body/LABEL: t10", "Body |  t10", "Body:\u{1c}t10\u{1f}"] {
        let index = names.iter().position(|&name| name == Some("T10")).unwrap();
        names[index] = Some(label);
        let normalized = Names::new(&packet, Some(DECLARATION), &names).unwrap();
        assert_eq!(normalized.column("T10"), index);
        names[index] = Some("T10");
    }
    let index = names.iter().position(|&name| name == Some("T10")).unwrap();
    names[index] = Some("Body | c7");
    assert!(Names::new(&packet, Some(DECLARATION), &names).is_none());
}

#[test]
fn unsupported_nonfinite_observation_is_part_of_the_skipped_run() {
    let uid = [1; 16];
    let mut ready = PreparedInput::new(DocumentInput {
        streams: Arc::from([]),
        nodes_prefix: Arc::from([]),
        channels_prefix: Arc::from([]),
        tracks: vec![RawTrack {
            uid,
            name: "invalid observation".into(),
            label: None,
            records: RecordBytes {
                node: Arc::from([]),
                translation_header: Arc::from([]),
                serialization_verified: true,
            },
            samples: Arc::from([RawSample::new(200, [1.0, f32::INFINITY, 2.0])]),
        }],
        labels: vec![],
        first_frame: 0,
        last_frame: 400,
    }).unwrap();
    ready.set_pattern_source(10.0, vec![], vec![]);
    let mut doc = EditDocument::unloaded(PathBuf::from("synthetic"));
    doc.install_prepared(doc.revision(), ready).unwrap();
    let request = FillRequest {
        method: FillMethod::PatternBased,
        targets: vec![uid],
        range: (100, 300),
        max_gap: 401,
        selection: EditSelection::default(),
    };
    let result = NumericalFill.fill_detailed(&doc.snapshot(), &request).unwrap();
    assert!(result.patch.is_none());
    assert_eq!(result.skipped.len(), 1);
    assert_eq!((result.skipped[0].first, result.skipped[0].last), (100, 300));
}

#[test]
fn native_boundary_mixed_targets_and_reversed_order_remain_identical() {
    let (mut packet, names) = fixture();
    assert!(!is_long(&packet, packet.gaps[0]));
    assert!(is_long(&packet, packet.gaps[1]));
    assert!(!is_long(&packet, packet.gaps[2]));
    assert!(!is_long(&packet, packet.gaps[3]));
    let incumbent = fill_with_width(&packet, 1);
    let mut first = incumbent.clone();
    refine(
        &packet,
        Some(DECLARATION),
        &names,
        Variant::Best,
        &mut first,
        None,
    );
    let expected = bits(&first);
    let before = bits(&incumbent);
    for index in [0, 2, 3] {
        assert_eq!(expected[index], before[index]);
    }
    assert_ne!(expected[1], before[1]);
    packet.gaps.reverse();
    packet.selected.reverse();
    let mut reversed = fill_with_width(&packet, 3);
    refine(
        &packet,
        Some(DECLARATION),
        &names,
        Variant::Best,
        &mut reversed,
        None,
    );
    assert_eq!(
        expected,
        bits(&reversed).into_iter().rev().collect::<Vec<_>>()
    );
}

#[test]
fn document_uses_the_snapshot_without_hidden_coordinates_and_applies_one_patch() {
    let (packet, names) = fixture();
    let uid = |i: usize| [i as u8 + 1; 16];
    let parent = [254; 16];
    let tracks: Vec<_> = packet
        .kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| RawTrack {
            uid: uid(i),
            name: format!("Body:{}", names[i].unwrap()),
            label: match kind {
                Kind::Set => Some(LabelKey {
                    parent,
                    slot: i as i32 + 1,
                }),
                Kind::Additional => Some(LabelKey { parent, slot: -1 }),
                Kind::Unlabeled => None,
            },
            records: RecordBytes {
                node: Arc::from([]),
                translation_header: Arc::from([]),
                serialization_verified: true,
            },
            samples: (0..packet.frames)
                .filter_map(|f| {
                    let p = packet.at(f, i);
                    if finite(p) {
                        Some(RawSample::new(f as u32, p.map(|v| v as f32)))
                    } else {
                        // Include one invalid record inside the selected long gap.
                        (!packet.selected.contains(&i) || (i == 23 && f == 136))
                            .then(|| RawSample::new(f as u32, [22.0, f32::NAN, 44.0]))
                    }
                })
                .collect(),
        })
        .collect();
    let input = DocumentInput {
        streams: Arc::from([]),
        nodes_prefix: Arc::from([]),
        channels_prefix: Arc::from([]),
        tracks,
        labels: vec![],
        first_frame: 0,
        last_frame: packet.frames as u32 - 1,
    };
    let install = |input| {
        let mut doc = EditDocument::unloaded(PathBuf::from("synthetic"));
        let mut ready = PreparedInput::new(input).unwrap();
        ready.set_pattern_source(packet.fps, vec![parent], vec![parent]);
        doc.install_prepared(doc.revision(), ready).unwrap();
        doc
    };
    let mut clean = input.clone();
    for track in &mut clean.tracks {
        track.samples = track
            .samples
            .iter()
            .copied()
            .filter(|p| p.xyz().iter().all(|x| x.is_finite()))
            .collect();
    }
    let mut doc = install(input);
    let reference = install(clean.clone());
    let before = doc.snapshot();
    let targets = [23, 39, 40].map(uid);
    let mut request = FillRequest {
        method: FillMethod::PatternBased,
        targets: targets.to_vec(),
        range: (62, 212),
        max_gap: u32::MAX,
        selection: EditSelection::default(),
    };
    let result = NumericalFill.fill_detailed(&before, &request).unwrap();
    let patch = result
        .patch
        .expect("the same action fills all selected tracks");
    assert_eq!(patch.changes.len(), targets.len());
    let clean_fill = NumericalFill
        .fill_detailed(&reference.snapshot(), &request)
        .unwrap();
    assert_eq!(result.skipped.len(), clean_fill.skipped.len());
    assert_eq!(result.result.samples, clean_fill.result.samples);
    let reference = clean_fill.patch.unwrap();
    for (with_invalid, without) in patch.changes.iter().zip(reference.changes.iter()) {
        assert_eq!(with_invalid.after, without.after);
    }
    let name = names.iter().position(|&name| name == Some("T10")).unwrap();
    for spelling in ["Body:t10", "Body/T10", "Body|T10"] {
        let mut renamed = clean.clone();
        renamed.tracks[name].name = spelling.into();
        let document = install(renamed);
        let actual = NumericalFill.fill_detailed(&document.snapshot(), &request).unwrap();
        assert_eq!(actual.result.message, result.result.message);
        assert_eq!(actual.patch.unwrap().changes, reference.changes);
    }
    request.targets.reverse();
    let prepared = PreparedPattern::new(&before).unwrap().unwrap();
    let other = NumericalFill
        .fill_with_preparation(&before, &request, Some(&prepared), None, |_| {})
        .unwrap();
    assert_eq!(patch.changes, other.patch.unwrap().changes);
    doc.apply(&patch, true).unwrap();
    for target in targets {
        let snapshot = doc.snapshot();
        let samples = &snapshot.track(&target).unwrap().samples;
        assert!(samples.len() > before.track(&target).unwrap().samples.len());
        assert!(samples.windows(2).all(|pair| pair[0].frame() < pair[1].frame()));
    }
    doc.apply(&patch, false).unwrap();
    assert!(prepared.matches(&doc.snapshot()));

    // Cover a changed set column and an extra-only edit. The next action
    // mixes exactly 15 s and above 15 s in the same held-out range.
    for first_target in [23, 39] {
        let mut first = request.clone();
        first.targets = vec![uid(first_target)];
        let first = NumericalFill.fill_detailed(&before, &first).unwrap().patch.unwrap();
        let next = first.after_snapshot();
        let mut follow_up = request.clone();
        follow_up.targets = [2, 7].map(uid).to_vec();
        follow_up.range = (58, 219);
        let refreshed = PreparedPattern::new(&before).unwrap().unwrap().refresh(&next).unwrap().unwrap();
        let fresh = PreparedPattern::new(&next).unwrap().unwrap();
        let run = |input| NumericalFill
            .fill_with_preparation(&next, &follow_up, input, None, |_| {}).unwrap();
        let expected = run(Some(&fresh));
        let reused = run(Some(&refreshed));
        assert_eq!(expected.result, reused.result);
        assert_eq!(expected.skipped, reused.skipped);
        assert_eq!(expected.patch.unwrap().changes, reused.patch.unwrap().changes);
        doc.apply(&first, true).unwrap();
        doc.apply(&first, false).unwrap();
        assert!(refreshed.refresh(&doc.snapshot()).unwrap().unwrap().matches(&before));
    }
}
