use super::*;
use crate::edit::{DeclaredLabel, DocumentInput, EditDocument, StreamRef};
use std::path::PathBuf;

fn uid(n: u8) -> Uid {
    [n; 16]
}
fn key(n: u8) -> LabelKey {
    LabelKey {
        parent: uid(90),
        slot: n as i32,
    }
}
fn marker(id: u8, name: &str, label: Option<LabelKey>, frames: &[u32]) -> RawTrack {
    let name_json = serde_json::to_string(name).unwrap();
    let json = format!("{{\n  \"properties\": [{{\"name\":\"NodeName\",\"value\":{name_json}}},{{\"name\":\"NodeVisible\",\"value\":\"true\"}}]\n}}");
    let words: Vec<u16> = json.encode_utf16().collect();
    let mut node = b"\x06\x00Marker".to_vec();
    node.extend_from_slice(&(words.len() as u16).to_le_bytes());
    for w in words {
        node.extend_from_slice(&w.to_le_bytes());
    }
    let mut tail = [0u8; 68];
    tail[..19].copy_from_slice(&nodes::MARKER_PREFIX);
    tail[19..35].copy_from_slice(&uid(id));
    tail[35..48].copy_from_slice(&nodes::MARKER_MIDDLE);
    if let Some(k) = label {
        tail[48..64].copy_from_slice(&k.parent);
        tail[64..68].copy_from_slice(&k.slot.to_le_bytes());
    }
    node.extend_from_slice(&tail);
    let mut header = channels::TRANSLATION.to_vec();
    header.extend_from_slice(&uid(id));
    header.extend_from_slice(&[0; 12]);
    header.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    let samples = frames
        .iter()
        .map(|&f| RawSample::new(f, [f as f32, -0.0, (f as f32) / 7.0]))
        .collect::<Vec<_>>();
    RawTrack {
        uid: uid(id),
        name: name.into(),
        label,
        records: RecordBytes {
            node: node.into(),
            translation_header: header.into(),
            serialization_verified: true,
        },
        samples: samples.into(),
    }
}
fn fixture() -> (EditDocument, Vec<u8>, Vec<u8>) {
    build_fixture(
        vec![
            marker(1, "Unlabeled 1", None, &[1, 3, 5, 7, 9]),
            marker(2, "A", Some(key(1)), &[0, 2, 4, 6, 8, 10]),
            marker(3, "B", Some(key(2)), &[1, 3, 5, 7, 9]),
        ],
        vec![],
        vec![
            DeclaredLabel {
                key: key(1),
                name: "A".into(),
            },
            DeclaredLabel {
                key: key(2),
                name: "B".into(),
            },
        ],
    )
}
fn build_fixture(
    tracks: Vec<RawTrack>,
    extra_nodes: Vec<u8>,
    labels: Vec<DeclaredLabel>,
) -> (EditDocument, Vec<u8>, Vec<u8>) {
    let mut nodes_prefix = vec![2];
    nodes_prefix.extend_from_slice(
        &((tracks.len() + usize::from(!extra_nodes.is_empty())) as u32).to_le_bytes(),
    );
    nodes_prefix.extend_from_slice(&extra_nodes);
    let mut channel_prefix = channels::CHANNELS_HEADER.to_vec();
    channel_prefix.extend_from_slice(&(tracks.len() as u32).to_le_bytes());
    let mut nodes_bytes = nodes_prefix.clone();
    let mut channel_bytes = channel_prefix.clone();
    for t in &tracks {
        nodes_bytes.extend_from_slice(&t.records.node);
        channel_bytes.extend_from_slice(&t.records.translation_header);
        for s in t.samples.iter() {
            channel_bytes.extend_from_slice(&s.0);
        }
    }
    let input = DocumentInput {
        streams: vec![
            StreamRef {
                index: 0,
                name: "Nodes.dat".into(),
            },
            StreamRef {
                index: 1,
                name: "Channels.dat".into(),
            },
        ]
        .into(),
        nodes_prefix: nodes_prefix.into(),
        channels_prefix: channel_prefix.into(),
        tracks,
        labels,
        first_frame: 0,
        last_frame: 12,
    };
    let mut doc = EditDocument::unloaded("fixture.tak".into());
    doc.install_input(doc.revision(), input).unwrap();
    (doc, nodes_bytes, channel_bytes)
}
fn request() -> LabelRequest {
    let mut selection = EditSelection::default();
    selection.selected.insert(uid(1));
    selection.primary = Some(uid(1));
    selection.armed_label = Some(key(1));
    LabelRequest {
        source: uid(1),
        target: key(1),
        current_frame: 5,
        scope: LabelScope::SelectedOrAll {
            range: Some((3, 7)),
        },
        backward: true,
        forward: true,
        increment: true,
        visible_labels: vec![key(1), key(2)],
        selection,
    }
}

#[test]
fn labeling_a_preexisting_track_keeps_its_empty_node() {
    let tracks = vec![marker(1, "Unlabeled 1", None, &[5]), marker(2, "A", Some(key(1)), &[])];
    let (mut document, _, _) = build_fixture(tracks, vec![], vec![DeclaredLabel { key: key(1), name: "A".into() }]);
    let before = document.snapshot();
    let mut request = request();
    request.increment = false;
    let patch = LabelEditor::new().label(&before, &request).unwrap().unwrap();
    document.apply(&patch, true).unwrap();
    assert!(document.snapshot().track(&uid(1)).unwrap().samples.is_empty());
    document.apply(&patch, false).unwrap();
    assert_eq!(document.snapshot().track(&uid(1)).unwrap().samples, before.track(&uid(1)).unwrap().samples);
}
fn frames(track: &RawTrack) -> Vec<u32> {
    track.samples.iter().map(|s| s.frame()).collect()
}
fn text16(value: &str) -> Vec<u8> {
    let w: Vec<u16> = value.encode_utf16().collect();
    let mut r = (w.len() as u16).to_le_bytes().to_vec();
    for x in w {
        r.extend_from_slice(&x.to_le_bytes());
    }
    r
}
fn group(parent: Uid, name: &str, label: &str) -> Vec<u8> {
    let props = format!("{{\"properties\":[{{\"name\":\"NodeName\",\"value\":{}}},{{\"name\":\"NodeVisible\",\"value\":\"true\"}}]}}", serde_json::to_string(name).unwrap());
    let mut record = b"\x0a\x00LabelGroup".to_vec();
    record.extend_from_slice(&text16(&props));
    record.extend_from_slice(&[0; 16]);
    record.push(8);
    record.extend_from_slice(&parent);
    record.extend_from_slice(&[0; 4]);
    record.extend_from_slice(&text16(name));
    record.extend_from_slice(&1u32.to_le_bytes());
    record.extend_from_slice(&text16(label));
    record.extend_from_slice(&0u32.to_le_bytes());
    record.extend_from_slice(&[1, 0, 0, 0, 0]);
    record.extend_from_slice(&1u32.to_le_bytes());
    record.extend_from_slice(&parent);
    record.extend_from_slice(&0u32.to_le_bytes());
    for v in [1.0f32, 0.5, 0.0] {
        record.extend_from_slice(&v.to_le_bytes());
    }
    record
}
#[test]
fn label_moves_exact_raw_bytes_and_undo_restores_selection_in_one_patch() {
    let (mut d, _, _) = fixture();
    let before = d.snapshot();
    let req = request();
    let out = LabelEditor::new()
        .label_with_outcome(&before, &req)
        .unwrap();
    assert_eq!(out.increment, IncrementResult::Next(key(2)));
    let patch = out.patch.unwrap();
    assert_eq!(patch.changes.len(), 2);
    assert_eq!(patch.result.samples, 3);
    assert_eq!(patch.selection_before, req.selection);
    assert_eq!(patch.selection_after.primary, Some(uid(2)));
    assert_eq!(patch.selection_after.armed_label, Some(key(2)));
    d.apply(&patch, true).unwrap();
    let after = d.snapshot();
    assert_eq!(frames(after.track(&uid(1)).unwrap()), vec![1, 9]);
    assert_eq!(
        frames(after.track(&uid(2)).unwrap()),
        vec![0, 2, 3, 4, 5, 6, 7, 8, 10]
    );
    for f in [3, 5, 7] {
        let original = before
            .track(&uid(1))
            .unwrap()
            .samples
            .iter()
            .find(|s| s.frame() == f)
            .unwrap();
        let moved = after
            .track(&uid(2))
            .unwrap()
            .samples
            .iter()
            .find(|s| s.frame() == f)
            .unwrap();
        assert_eq!(original.0, moved.0);
    }
    assert_eq!(
        after.track(&uid(1)).unwrap().records,
        before.track(&uid(1)).unwrap().records
    );
    d.apply(&patch, false).unwrap();
    assert_eq!(
        d.snapshot().track(&uid(1)).unwrap(),
        before.track(&uid(1)).unwrap()
    );
    assert_eq!(
        d.snapshot().track(&uid(2)).unwrap(),
        before.track(&uid(2)).unwrap()
    );
    d.apply(&patch, true).unwrap();
    assert_eq!(d.snapshot().revision(), patch.after_revision());
}
#[test]
fn pane1214_fragment_probe01_gap_spike_and_direction() {
    // Probe 01 confirms defaults. Equality and distance across a gap are viewer rules.
    let (doc, _, _) = fixture();
    let snapshot = doc.snapshot();
    let mut source = marker(1, "A", None, &[]);
    source.samples = [(0, 0.), (2, 141.), (3, 211.), (5, 351.), (8, 352.)]
        .map(|(frame, x)| RawSample::new(frame, [x, 0., 0.])).to_vec().into();
    let scope = LabelScope::FragmentSpike { max_gap: 1, max_spike_mm: 70, display_mm_per_unit: 1. };
    let frames = |at, back, fwd| select_samples(&source, &snapshot, at, &scope, back, fwd)
        .unwrap().0.iter().map(|s| s.frame()).collect::<Vec<_>>();
    assert_eq!(frames(3, true, true), [2, 3, 5]);
    assert_eq!(frames(3, false, true), [3, 5]);
    assert_eq!(frames(3, true, false), [2, 3]);
    assert!(frames(4, true, true).is_empty());
}

#[test]
fn selected_range_direction_and_last_label_do_not_wrap() {
    let (d, _, _) = fixture();
    let s = d.snapshot();
    let mut r = request();
    r.increment = false;
    for (backward, forward, expected) in [
        (true, true, vec![3, 5, 7]),
        (true, false, vec![3, 5]),
        (false, true, vec![5, 7]),
    ] {
        r.backward = backward;
        r.forward = forward;
        let p = LabelEditor::new().label(&s, &r).unwrap().unwrap();
        let before = s.track(&uid(1)).unwrap();
        let after = p.after_snapshot();
        let removed: Vec<_> = before
            .samples
            .iter()
            .filter(|sample| !after.track(&uid(1)).unwrap().samples.contains(sample))
            .map(|sample| sample.frame())
            .collect();
        assert_eq!(removed, expected);
    }
    r.backward = false;
    r.forward = false;
    assert!(LabelEditor::new().label(&s, &r).is_err());
    r.backward = true;
    r.forward = true;
    r.scope = LabelScope::SelectedOrAll { range: None };
    assert_eq!(
        LabelEditor::new()
            .label(&s, &r)
            .unwrap()
            .unwrap()
            .result
            .samples,
        5
    );
    r.scope = LabelScope::SelectedOrAll {
        range: Some((10, 12)),
    };
    r.increment = true;
    assert!(LabelEditor::new().label(&s, &r).unwrap().is_none());
    r.scope = LabelScope::SelectedOrAll {
        range: Some((3, 7)),
    };
    r.visible_labels = vec![key(1)];
    let o = LabelEditor::new().label_with_outcome(&s, &r).unwrap();
    assert_eq!(o.increment, IncrementResult::NoNextLabel);
    let p = o.patch.unwrap();
    assert_eq!(p.selection_after.armed_label, Some(key(1)));
    assert!(p.result.message.ends_with("No next label"));
    assert_eq!(
        next_label_in_order(&[key(1), key(1)], key(1)),
        Err(EditError::AmbiguousLabel)
    );
    assert!(next_label_in_order(&[key(2)], key(1)).is_err());
}
#[test]
fn unverified_creation_unknown_records_and_invalid_requests_reject_atomically() {
    let (d, _, _) = fixture();
    let s = d.snapshot();
    let mut r = request();
    r.target = key(2);
    r.visible_labels = vec![key(1), key(2)];
    let rev = d.revision();
    assert!(LabelEditor::new().label(&s, &r).is_err());
    assert_eq!(d.revision(), rev);
    r.target = LabelKey {
        parent: uid(91),
        slot: 55,
    };
    assert!(matches!(
        LabelEditor::new().label(&s, &r),
        Err(EditError::MissingDeclaration)
    ));
    r.target = key(1);
    r.current_frame = 4;
    assert!(LabelEditor::new().label(&s, &r).is_err());
    r.current_frame = 5;
    r.scope = LabelScope::SelectedOrAll {
        range: Some((8, 3)),
    };
    assert!(matches!(
        LabelEditor::new().label(&s, &r),
        Err(EditError::InvalidRange)
    ));
    let mut invalid = marker(1, "Unlabeled 1", None, &[5]);
    let tail_at = invalid.records.node.len() - 33;
    Arc::make_mut(&mut invalid.records.node)[tail_at] = 5;
    let (d, _, _) = build_fixture(
        vec![invalid, marker(2, "A", Some(key(1)), &[])],
        vec![],
        vec![DeclaredLabel {
            key: key(1),
            name: "A".into(),
        }],
    );
    let mut r = request();
    r.increment = false;
    assert_eq!(LabelEditor::new().label(&d.snapshot(), &r).unwrap_err(), EditError::UnverifiedMarkers(1));
}
#[test]
fn motive_unlabel_keeps_source_selection_and_armed_label_through_undo_redo() {
    let (mut d, n, c) = fixture();
    let s = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&s, &n, &c).unwrap();
    let mut selection = EditSelection::default();
    selection.selected.extend([uid(2), uid(3)]);
    selection.primary = Some(uid(2));
    selection.armed_label = Some(key(1));
    let req = UnlabelRequest {
        tracks: vec![uid(2), uid(3), uid(1), uid(88)],
        current_frame: 5,
        scope: LabelScope::SelectedOrAll {
            range: Some((3, 7)),
        },
        backward: true,
        forward: true,
        selection: selection.clone(),
    };
    let out = LabelEditor::with_creation(&proof)
        .unlabel_with_outcome(&s, &req)
        .unwrap();
    assert_eq!(out.skipped.len(), 2);
    assert_eq!(out.skipped[0].reason, SkipReason::NotLabeled);
    assert_eq!(out.skipped[1].reason, SkipReason::MissingTrack);
    let p = out.patch.unwrap();
    assert_eq!(
        (
            p.result.tracks,
            p.result.samples,
            p.result.skipped,
            p.changes.len()
        ),
        (2, 5, 2, 4)
    );
    assert_eq!(p.selection_before, selection);
    assert_eq!(p.selection_after, selection);
    d.apply(&p, true).unwrap();
    let after = d.snapshot();
    let created: Vec<_> = p
        .changes
        .iter()
        .filter(|c| c.before.is_none())
        .map(|c| c.after.as_ref().unwrap())
        .collect();
    assert_eq!(created.len(), 2);
    assert_ne!(created[0].uid, created[1].uid);
    assert!(created.iter().all(|t| t.label.is_none()));
    for (source, dest) in [(uid(2), created[0]), (uid(3), created[1])] {
        for sample in dest.samples.iter() {
            assert!(s.track(&source).unwrap().samples.contains(sample));
            assert!(!after.track(&source).unwrap().samples.contains(sample));
        }
    }
    d.apply(&p, false).unwrap();
    assert_eq!(d.snapshot().revision(), s.revision());
    assert!(created.iter().all(|t| d.snapshot().track(&t.uid).is_none()));
    d.apply(&p, true).unwrap();
    assert_eq!(d.snapshot().revision(), p.after_revision());
}
#[test]
fn all_skipped_retains_reasons_without_creating_history() {
    let (d, n, c) = fixture();
    let s = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&s, &n, &c).unwrap();
    let req = UnlabelRequest {
        tracks: vec![uid(2), uid(1)],
        current_frame: 5,
        scope: LabelScope::SelectedOrAll {
            range: Some((5, 5)),
        },
        backward: true,
        forward: true,
        selection: EditSelection::default(),
    };
    let o = LabelEditor::with_creation(&proof)
        .unlabel_with_outcome(&s, &req)
        .unwrap();
    assert!(o.patch.is_none());
    assert_eq!(
        o.skipped
            .iter()
            .map(|v| v.reason.clone())
            .collect::<Vec<_>>(),
        vec![SkipReason::NoSamplesInScope, SkipReason::NotLabeled]
    );
    assert_eq!(d.revision(), s.revision());
}
#[test]
fn unlabel_does_not_require_a_sample_at_the_current_frame() {
    let (d, n, c) = fixture();
    let snapshot = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&snapshot, &n, &c).unwrap();
    let request = UnlabelRequest {
        tracks: vec![uid(2)],
        current_frame: 5,
        scope: LabelScope::SelectedOrAll {
            range: Some((3, 7)),
        },
        backward: true,
        forward: true,
        selection: EditSelection::default(),
    };
    let outcome = LabelEditor::with_creation(&proof)
        .unlabel_with_outcome(&snapshot, &request)
        .unwrap();
    assert!(outcome.skipped.is_empty());
    assert_eq!(outcome.patch.unwrap().result.samples, 2);
}
#[test]
fn missing_label_group_creation_requires_proof_and_preserves_unrelated_json_bytes() {
    let parent = uid(44);
    let missing = LabelKey { parent, slot: 0 };
    let group = group(parent, "Group", "새표식");
    let (mut d, n, c) = build_fixture(
        vec![marker(1, "Unlabeled 1", None, &[1, 3, 5])],
        group,
        vec![DeclaredLabel {
            key: missing,
            name: "새표식".into(),
        }],
    );
    let s = d.snapshot();
    let mut r = request();
    r.target = missing;
    r.increment = false;
    r.current_frame = 3;
    r.scope = LabelScope::SelectedOrAll {
        range: Some((3, 3)),
    };
    assert!(LabelEditor::new().label(&s, &r).is_err());
    let proof = VerifiedCreation::from_source_streams(&s, &n, &c).unwrap();
    let p = LabelEditor::with_creation(&proof)
        .label(&s, &r)
        .unwrap()
        .unwrap();
    let created = p
        .changes
        .iter()
        .find(|x| x.before.is_none())
        .unwrap()
        .after
        .as_ref()
        .unwrap();
    assert_eq!(created.label, Some(missing));
    assert_eq!(created.name, "새표식");
    assert_eq!(created.samples[0], s.track(&uid(1)).unwrap().samples[1]);
    let old = &s.track(&uid(1)).unwrap().records.node;
    let new = &created.records.node;
    let decode = |x: &[u8]| {
        String::from_utf16(
            &x[10..x.len() - 68]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    assert_eq!(decode(old).replace("Unlabeled 1", "새표식"), decode(new));
    d.apply(&p, true).unwrap();
    assert_eq!(d.snapshot().track_uids_for_label(&missing), &[created.uid]);
    d.apply(&p, false).unwrap();
    assert!(d.snapshot().track_uids_for_label(&missing).is_empty());
}
#[test]
fn unrelated_malformed_label_group_does_not_block_a_valid_declaration() {
    let parent = uid(44);
    let other_parent = uid(45);
    let missing = LabelKey { parent, slot: 0 };
    let mut declarations = group(parent, "Group", "Target");
    let mut other = group(other_parent, "Other", "Other marker");
    let end = other.len();
    other[end - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
    declarations.extend_from_slice(&other);
    assert!(nodes::label_groups(&declarations).is_err());
    assert_eq!(
        creation_groups(&declarations, parent, Some("Target"))
            .unwrap()
            .len(),
        1
    );
    assert!(creation_groups(&declarations, other_parent, Some("Other marker")).is_err());
    let mut duplicate = group(parent, "Group", "Target");
    let mut malformed_duplicate = group(other_parent, "Other", "Target");
    let end = malformed_duplicate.len();
    malformed_duplicate[end - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
    duplicate.extend_from_slice(&malformed_duplicate);
    assert!(matches!(
        creation_groups(&duplicate, parent, Some("Target")),
        Err(EditError::AmbiguousLabel)
    ));
    let (d, n, c) = build_fixture(
        vec![marker(1, "Unlabeled 1", None, &[1, 3, 5])],
        declarations,
        vec![DeclaredLabel {
            key: missing,
            name: "Target".into(),
        }],
    );
    let s = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&s, &n, &c).unwrap();
    let mut r = request();
    r.target = missing;
    r.increment = false;
    r.current_frame = 3;
    r.scope = LabelScope::SelectedOrAll {
        range: Some((3, 3)),
    };
    assert!(LabelEditor::with_creation(&proof)
        .label(&s, &r)
        .unwrap()
        .is_some());
}
#[test]
fn creation_rejects_unverified_or_mismatched_source_and_unlabel_uses_labeled_template() {
    let (d, mut n, c) = fixture();
    let s = d.snapshot();
    n.push(9);
    assert!(VerifiedCreation::from_source_streams(&s, &n, &c).is_err());
    let (d, n, c) = build_fixture(
        vec![marker(2, "A", Some(key(1)), &[1])],
        vec![],
        vec![DeclaredLabel {
            key: key(1),
            name: "A".into(),
        }],
    );
    let s = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&s, &n, &c).unwrap();
    let req = UnlabelRequest {
        tracks: vec![uid(2)],
        current_frame: 1,
        scope: LabelScope::default(),
        backward: true,
        forward: true,
        selection: EditSelection::default(),
    };
    // No unlabeled track: the labeled marker record is the template.
    let patch = LabelEditor::with_creation(&proof)
        .unlabel(&s, &req)
        .unwrap()
        .unwrap();
    let created = patch.changes.iter().find(|c| c.before.is_none()).unwrap();
    assert_eq!(created.after.as_ref().unwrap().label, None);
    assert_eq!(d.revision(), s.revision());
}
#[test]
fn creation_stream_reader_handles_tak_and_takm_without_touching_sources() {
    let _directory = crate::test_support::TempDir::new("tak_w2_2a_streams");
    let dir = _directory.to_path_buf();
    let tak = dir.join("fixture.tak");
    let bytes = crate::sample_tak::sample_tak();
    std::fs::write(&tak, &bytes).unwrap();
    let converted = crate::takm::convert(&tak, None).unwrap();
    let takm_before = std::fs::read(&converted.out).unwrap();
    let from_tak = CreationStreams::read_from_path(&tak).unwrap();
    let from_takm = CreationStreams::read_from_path(&converted.out).unwrap();
    assert_eq!(from_tak.nodes, from_takm.nodes);
    let marker_records = |channels: &[u8]| {
        crate::tak::channels::iter_channel_inventory(channels).unwrap().iter()
            .filter(|record| record.kind == "Vector3fChannel" && record.name == "Translation")
            .map(|record| channels[record.start..record.end].to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(marker_records(&from_tak.channels), marker_records(&from_takm.channels));
    assert_eq!(std::fs::read(&tak).unwrap(), bytes);
    assert_eq!(std::fs::read(&converted.out).unwrap(), takm_before);
}
#[test]
fn unlabel_then_relabel_restores_original_raw16_without_undo() {
    let (mut d, n, c) = fixture();
    let before = d.snapshot();
    let proof = VerifiedCreation::from_source_streams(&before, &n, &c).unwrap();
    let mut selection = EditSelection::default();
    selection.selected.insert(uid(2));
    selection.primary = Some(uid(2));
    let unlabel = UnlabelRequest {
        tracks: vec![uid(2)],
        current_frame: 4,
        scope: LabelScope::SelectedOrAll {
            range: Some((4, 6)),
        },
        backward: true,
        forward: true,
        selection,
    };
    let first = LabelEditor::with_creation(&proof)
        .unlabel(&before, &unlabel)
        .unwrap()
        .unwrap();
    let new_uid = first
        .changes
        .iter()
        .find(|c| c.before.is_none())
        .unwrap()
        .uid;
    d.apply(&first, true).unwrap();
    let middle = d.snapshot();
    let label = LabelRequest {
        source: new_uid,
        target: key(1),
        current_frame: 4,
        scope: LabelScope::SelectedOrAll {
            range: Some((4, 6)),
        },
        backward: true,
        forward: true,
        increment: false,
        visible_labels: vec![],
        selection: first.selection_after.clone(),
    };
    let second = LabelEditor::new().label(&middle, &label).unwrap().unwrap();
    d.apply(&second, true).unwrap();
    assert_eq!(
        d.snapshot().track(&uid(2)).unwrap().samples,
        before.track(&uid(2)).unwrap().samples
    );
    assert!(d.snapshot().track(&new_uid).is_none());
    d.apply(&second, false).unwrap();
    assert_eq!(d.snapshot().track(&new_uid).unwrap().samples, middle.track(&new_uid).unwrap().samples);
    d.apply(&second, true).unwrap();
    assert!(d.snapshot().track(&new_uid).is_none());
    d.apply(&second, false).unwrap();
    d.apply(&first, false).unwrap();
    assert_eq!(d.snapshot().revision(), before.revision());
}
#[test]
fn duplicate_target_identity_and_stale_patch_never_partially_apply() {
    let tracks = vec![
        marker(1, "Unlabeled 1", None, &[1, 3, 5]),
        marker(2, "A", Some(key(1)), &[]),
        marker(3, "A duplicate", Some(key(1)), &[]),
    ];
    let (d, _, _) = build_fixture(
        tracks,
        vec![],
        vec![DeclaredLabel {
            key: key(1),
            name: "A".into(),
        }],
    );
    let mut r = request();
    r.increment = false;
    r.current_frame = 3;
    assert!(matches!(
        LabelEditor::new().label(&d.snapshot(), &r),
        Err(EditError::AmbiguousLabel)
    ));
    let (mut d, _, _) = fixture();
    let s = d.snapshot();
    let mut r = request();
    r.increment = false;
    let p = LabelEditor::new().label(&s, &r).unwrap().unwrap();
    let competing = LabelEditor::new().label(&s, &r).unwrap().unwrap();
    d.apply(&p, true).unwrap();
    assert_eq!(d.apply(&competing, true), Err(EditError::StaleRevision));
    assert_eq!(d.revision(), p.after_revision());
}
