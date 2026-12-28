use super::*;
use crate::edit::label::{CreationStreams, LabelEditor, LabelRequest, LabelScope};

fn setup(dir: &Path) -> (PathBuf, EditDocument, CreationStreams, LabelRequest) {
    let path = fixture(dir);
    let mut doc = open(&path);
    let delete = doc.snapshot().edit_definition(key(1), Delete, EditSelection::default()).unwrap();
    doc.apply(&delete, true).unwrap();
    save(&mut doc, &path, &path);
    let doc = open(&path);
    let streams = CreationStreams::read_from_path(&path).unwrap();
    let request = LabelRequest {
        source: [1; 16],
        target: key(2),
        current_frame: 6, // gap in the source track
        scope: LabelScope::default(),
        backward: false,
        forward: true,
        increment: true,
        visible_labels: vec![],
        selection: EditSelection::default(),
    };
    (path, doc, streams, request)
}

fn snapshot_streams(path: &Path) -> Vec<(String, usize, Vec<u8>)> {
    source_data(path).unwrap().streams.into_iter()
        .map(|stream| (stream.name, stream.index, stream.bytes))
        .collect()
}

fn assert_same_content(path: &Path, expected: &[(String, usize, Vec<u8>)]) {
    let actual = snapshot_streams(path);
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.0, expected.0);
        assert_eq!(actual.1, expected.1);
        assert_eq!(actual.2, expected.2, "{} differs", actual.0);
    }
}

// LabelGroup records are contiguous from the five-byte node prefix.
fn group_records(nodes: &[u8]) -> Vec<(tak::Uid, Vec<u8>)> {
    let ranges = tak::nodes::collect_groups(nodes, |group, range| (group.uid, range)).unwrap();
    let mut start = 5;
    ranges.into_iter().map(|(uid, range)| {
        let record = nodes[start..range.end].to_vec();
        start = range.end;
        (uid, record)
    }).collect()
}

#[test]
fn additional_gap_undo_redo_and_save() {
    let dir = TempDir::new("additional");
    let (path, mut doc, streams, request) = setup(&dir);
    let before = doc.snapshot();
    let original = source_data(&path).unwrap();
    let source = before.track(&request.source).unwrap();
    let editor = LabelEditor::with_creation_streams(&streams);
    let patch = editor.add_additional(&before, &request, "LMEL").unwrap();
    let uid = patch.selection_after.primary.unwrap();
    assert_eq!(patch.selection_after.order, [uid]);
    assert_eq!(patch.selection_after.armed_label, Some(request.target));
    doc.apply(&patch, true).unwrap();
    super::check_additional_outputs(&path, &doc.snapshot(), "LMEL");
    save(&mut doc, &path, &path);
    for loaded in [doc.snapshot(), open(&path).snapshot()] {
        let track = loaded.track(&uid).unwrap();
        assert_eq!(track.samples, source.samples);
        assert_eq!(track.label, Some(request.target));
        assert_eq!(loaded.label(&request.target).unwrap().name, "LMEL");
        assert!(loaded.track(&request.source).unwrap().samples.is_empty());
        let mut expected = group(&[("Empty", 1), ("B", 3), ("LMEL", 2)]);
        let n = expected.len();
        expected[n - 12..].copy_from_slice(&[101.0_f32, 212.0, 239.0].map(|v| (v / 255.0).to_le_bytes()).concat());
        let raw = loaded.input().unwrap();
        assert_eq!(&loaded.definition_prefix().unwrap_or(&raw.nodes_prefix)[5..], expected);
    }
    doc.apply(&patch, false).unwrap();
    assert!(doc.snapshot().label(&request.target).is_none());
    assert_eq!(doc.snapshot().track(&request.source), Some(source));
    save(&mut doc, &path, &path);
    let nodes = &original.streams.iter().find(|s| s.name == "Nodes.dat").unwrap().bytes;
    check(&original, &path, nodes, &["Empty", "B"]);
    doc.apply(&patch, true).unwrap();
    save(&mut doc, &path, &path);
    assert_eq!(open(&path).snapshot().track(&uid).unwrap().samples, source.samples);
}

#[test]
fn additional_refuses_invalid_and_respects_directions() {
    let dir = TempDir::new("additional_range");
    let (_, doc, streams, mut request) = setup(&dir);
    let before = doc.snapshot();
    let editor = LabelEditor::with_creation_streams(&streams);
    for name in ["B", "Empty", "", "   ", "a\nb", "\u{7f}"] {
        assert!(editor.add_additional(&before, &request, name).is_err());
    }
    for target in [key(0), key(3), LabelKey { parent: [3; 16], slot: 0 }] {
        let bad = LabelRequest { target, ..request.clone() };
        assert!(editor.add_additional(&before, &bad, "New").is_err());
    }
    request.scope = LabelScope::SelectedOrAll { range: Some((6, 6)) };
    assert!(editor.add_additional(&before, &request, "New").is_err());
    request.scope = LabelScope::SelectedOrAll { range: Some((2, 9)) };
    for (backward, forward, frames) in [
        (true, false, vec![2, 3, 4, 5]),
        (false, true, vec![7, 8, 9]),
        (true, true, vec![2, 3, 4, 5, 7, 8, 9]),
    ] {
        request.backward = backward;
        request.forward = forward;
        let patch = editor.add_additional(&before, &request, "새 점").unwrap();
        let after = patch.after_snapshot();
        let track = after.track(&patch.selection_after.primary.unwrap()).unwrap();
        assert_eq!(track.samples.iter().map(|s| s.frame()).collect::<Vec<_>>(), frames);
        assert_eq!(after.track(&request.source).unwrap().samples.len(), 12 - frames.len());
    }
}

#[test]
fn additional_damaged_staging_file_keeps_good_copy() {
    let dir = TempDir::new("additional_damage");
    let (path, mut doc, streams, request) = setup(&dir);
    let good = std::fs::read(&path).unwrap();
    let patch = LabelEditor::with_creation_streams(&streams)
        .add_additional(&doc.snapshot(), &request, "New").unwrap();
    doc.apply(&patch, true).unwrap();
    let version = FileVersion::capture(&path).unwrap();
    let mut damaged = false;
    let result = save_inner(SaveRequest {
        snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version,
    }, &Records::File(&[]), |step| {
        if step == "after_write" {
            let tmp = path.parent().unwrap().read_dir().unwrap().flatten()
                .find(|e| e.file_name().to_string_lossy().ends_with(".tmp.takm")).unwrap();
            File::create(tmp.path()).unwrap();
            damaged = true;
        }
        Ok(())
    });
    assert!(damaged && result.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), good);
}

#[test]
fn additional_requires_real_group_and_appends_only_to_chosen_parent() {
    let dir = TempDir::new("additional_place");
    let (path, _, _, mut request) = setup(&dir);
    let raw = source_data(&path).unwrap();
    let get = |name: &str| raw.streams.iter().find(|s| s.name == name).unwrap().bytes.clone();
    let mut nodes = get("Nodes.dat");
    let channels = get("Channels.dat");
    let metadata = get("MetaData.dat");
    // Two groups with identical titles, distinct UIDs and an initially empty second table.
    let mut second = group(&[]);
    let uid = memchr::memmem::find(&second, &GROUP).unwrap();
    second[uid..uid + 16].fill(91);
    let first = group(&[("Empty", 1), ("B", 3)]);
    nodes.splice(5 + first.len()..5 + first.len(), second);
    nodes[1] += 1;
    let remote = crate::remote::RemoteEditStreams {
        nodes: nodes.clone().into(), channels: channels.clone().into(), metadata: metadata.into(),
    };
    let (prepared, _) = remote.prepare(&path, 0).unwrap();
    let mut doc = EditDocument::unloaded(path.clone());
    doc.install_prepared(doc.revision(), prepared).unwrap();
    let streams = CreationStreams::from_streams(nodes, channels);
    let editor = LabelEditor::with_creation_streams(&streams);
    request.target = LabelKey { parent: [92; 16], slot: 0 };
    assert!(editor.add_additional(&doc.snapshot(), &request, "B").is_err());
    request.target.parent = [91; 16];
    let patch = editor.add_additional(&doc.snapshot(), &request, "B").unwrap();
    let (written, _) = remote.serialize(&patch.after_snapshot()).unwrap();
    assert_eq!(&written[5..5 + first.len()], first);
    let groups = tak::nodes::label_groups(&written).unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1].labels, [("B".to_owned(), 0)]);
}

#[test]
fn additional_create_set_save_undo_redo_from_zero_and_one() {
    for initial in [0, 1] {
        let dir = TempDir::new("create_set");
        let (path, mut doc, mut streams, mut request) = setup(&dir);
        if initial == 0 {
            takm::write(&mut File::create(&path).unwrap(), &crate::sample_tak::sample_tak_for_label_walk(),
                        "free.tak", "2026-12-14T00:00:00Z").unwrap();
            doc = open(&path);
            streams = CreationStreams::read_from_path(&path).unwrap();
            request.source = [7; 16];
        }
        let before = doc.snapshot();
        let original = source_data(&path).unwrap();
        let set_name = if initial == 0 { "Additional" } else { "팔꿈치 \"A\"" };
        let editor = LabelEditor::with_creation_streams(&streams);
        request.target = LabelKey { parent: request.source, slot: 0 };
        assert!(editor.add_additional_in(&before, &request, "LMEL", Some(set_name)).is_err());
        request.target.parent = [0;16];
        for bad in [" ", "", "X\rY", "a\tb"] {
            assert!(editor.add_additional_in(&before, &request, "LMEL", Some(bad)).is_err());
        }
        if initial == 1 {
            assert!(editor.add_additional_in(&before, &request, "LMEL", Some("Set")).is_err());
        }
        let patch = editor.add_additional_in(&before, &request, "LMEL", Some(set_name)).unwrap();
        let uid = patch.selection_after.primary.unwrap();
        doc.apply(&patch, true).unwrap();
        check_additional_outputs(&path, &doc.snapshot(), "LMEL");
        let input = before.input().unwrap();
        let count = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at+4].try_into().unwrap());
        for pass in 0..2 {
            save(&mut doc, &path, &path);
            let loaded = open(&path).snapshot();
            let groups = loaded.definition_groups().unwrap();
            assert_eq!(groups.len(), initial + 1);
            let g = &groups[initial];
            assert_eq!(g.name, set_name);
            assert_ne!(g.uid, [0;16]);
            assert_ne!(g.uid, GROUP);
            assert_eq!(g.labels, [("LMEL".into(), 0)]);
            let t = loaded.track(&uid).unwrap();
            assert_eq!(t.label, Some(LabelKey { parent: g.uid, slot: 0 }));
            assert_eq!(t.samples, before.track(&request.source).unwrap().samples);
            let data = loaded.input().unwrap();
            assert_eq!(count(&data.nodes_prefix, 1), count(&input.nodes_prefix, 1) + 2);
            assert_eq!(count(&data.channels_prefix, 6), count(&input.channels_prefix, 6) + 1);
            assert!(data.nodes_prefix[5..].starts_with(&input.nodes_prefix[5..]));
            if pass == 0 {
                doc.apply(&patch, false).unwrap();
                save(&mut doc, &path, &path);
                let restored = source_data(&path).unwrap();
                assert_eq!(restored.tail, original.tail);
                assert_eq!(restored.streams.len(), original.streams.len());
                for (a,b) in restored.streams.iter().zip(&original.streams) { assert_eq!(a.bytes, b.bytes); }
                doc.apply(&patch, true).unwrap();
            }
        }
    }
}

#[test]
fn additional_corrupt_set_fields_never_replace_original() {
    let dir = TempDir::new("damage_set");
    let (path, doc, streams, mut request) = setup(&dir);
    request.target = LabelKey { parent: [0;16], slot: 0 };
    let before = doc.snapshot();
    let snapshot = LabelEditor::with_creation_streams(&streams)
        .add_additional_in(&before, &request, "LMEL", Some("Arms")).unwrap().after_snapshot();
    let prefix = snapshot.definition_prefix().unwrap();
    let (uid, table) = tak::nodes::collect_groups(prefix, |g,r| (g.uid,r)).unwrap().pop().unwrap();
    let start = before.input().unwrap().nodes_prefix.len();
    let parent = start + memchr::memmem::find(&prefix[start..], &uid).unwrap();
    let first_name = start + memchr::memmem::find(&prefix[start..], b"A\0r\0m\0s\0").unwrap();
    let good = std::fs::read(&path).unwrap();
    let version = FileVersion::capture(&path).unwrap();
    for (stream, pos) in [
        ("Nodes.dat", 1), ("Nodes.dat", start), ("Nodes.dat", first_name),
        ("Nodes.dat", parent), ("Nodes.dat", table.start - 8),
        ("Nodes.dat", table.start), ("Nodes.dat", table.start + 6),
        ("Nodes.dat", table.start + 14), ("Nodes.dat", table.end - 36),
        ("Nodes.dat", table.end - 32), ("Nodes.dat", table.end - 16),
        ("Nodes.dat", table.end - 1), ("Channels.dat", 6),
        ("Nodes.dat", usize::MAX), ("Channels.dat", usize::MAX),
    ] {
        let mut injected = false;
        let result = save_inner(SaveRequest {
            snapshot: snapshot.clone(), source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version.clone(),
        }, &Records::File(&[]), |step| {
            if step == "after_write" {
                let tmp = path.parent().unwrap().read_dir().unwrap().flatten()
                    .find(|e| e.file_name().to_string_lossy().ends_with(".tmp.takm")).unwrap().path();
                let mut data = source_data(&tmp).unwrap();
                let bytes = &mut data.streams.iter_mut().find(|s| s.name == stream).unwrap().bytes;
                let offset = pos.min(bytes.len() - 1);
                bytes[offset] ^= 1;
                // Recompute the seal and test readback independently of the outer byte guard.
                write_takm(&mut File::create(&tmp).unwrap(), &mut data, &mut |_| Ok(())).unwrap();
                if let Ok((parsed, _)) = PreparedInput::read_from_path(&tmp) {
                    assert!(parsed.verify_saved_markers(&snapshot).is_err(), "{stream} at {offset}");
                }
                injected = true;
            }
            Ok(())
        });
        assert!(injected && result.is_err(), "{stream} at {pos}");
        assert_eq!(std::fs::read(&path).unwrap(), good);
    }
}

#[test]
fn additional_undo_cannot_remove_another_documents_set() {
    let dir = TempDir::new("foreign_set");
    let (path, doc, streams, mut request) = setup(&dir);
    request.target = LabelKey { parent: [0;16], slot: 0 };
    let before = doc.snapshot();
    let after = LabelEditor::with_creation_streams(&streams)
        .add_additional_in(&before, &request, "LMEL", Some("Arms")).unwrap().after_snapshot();
    let raw = source_data(&path).unwrap();
    let bytes = |name: &str| raw.streams.iter().find(|s| s.name == name).unwrap().bytes.as_slice();
    let (mut nodes, channels) = serialize_markers(&after, bytes("Nodes.dat"), bytes("Channels.dat")).unwrap();
    // Matching original file, valid appended group and corrected counts. Only the
    // document that created the set may drop it when undoing the edit.
    assert!(serialize_markers(&open(&path).snapshot(), &nodes, &channels).is_err());
    let (restored, _) = serialize_markers(&before, &nodes, &channels).unwrap();
    assert_eq!(restored, bytes("Nodes.dat"));
    nodes[1] ^= 1;
    assert!(serialize_markers(&before, &nodes, &channels).is_err());
}

#[test]
fn additional_three_additions_save_undo_restore_content() {
    let dir = TempDir::new("additional_three");
    let (path, mut doc, streams, mut request) = setup(&dir);
    let start = snapshot_streams(&path);
    let before = doc.snapshot();
    let original_source = before.track(&request.source).unwrap().clone();
    let original_other = before.track(&[2; 16]).unwrap().clone();
    let editor = LabelEditor::with_creation_streams(&streams);
    let mut patches = Vec::new();
    let mut added = Vec::new();
    for (index, (name, range)) in [
        ("First", (0u32, 3u32)),
        ("Second", (4, 8)),
        ("Third", (9, 12)),
    ].into_iter().enumerate() {
        request.target = key(2 + index as i32);
        request.scope = LabelScope::SelectedOrAll { range: Some(range) };
        request.current_frame = range.0;
        request.backward = true;
        request.forward = true;
        let patch = editor.add_additional(&doc.snapshot(), &request, name).unwrap();
        let uid = patch.selection_after.primary.unwrap();
        assert_eq!(patch.selection_after.armed_label, Some(request.target));
        doc.apply(&patch, true).unwrap();
        let expected: Vec<_> = original_source.samples.iter().copied()
            .filter(|sample| (range.0..=range.1).contains(&sample.frame())).collect();
        let snapshot = doc.snapshot();
        assert_eq!(&snapshot.track(&uid).unwrap().samples[..], expected.as_slice());
        patches.push(patch);
        added.push((uid, name, request.target, expected));
    }
    save(&mut doc, &path, &path);
    let loaded = open(&path).snapshot();
    let groups = loaded.definition_groups().unwrap();
    assert_eq!(groups.len(), 1);
    let set = &groups[0];
    assert_eq!(set.name, "Set");
    assert_eq!(set.labels.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(),
        vec!["Empty", "B", "First", "Second", "Third"]);
    assert_eq!(set.labels.iter().map(|row| row.1).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
    assert_eq!(set.member_rgb.iter().map(|row| row.0).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
    for (uid, name, target, expected) in &added {
        let track = loaded.track(uid).unwrap();
        assert_eq!(track.name.as_str(), *name);
        assert_eq!(track.label, Some(*target));
        assert_eq!(&track.samples[..], expected.as_slice());
    }
    assert!(loaded.track(&request.source).unwrap().samples.is_empty());
    assert_eq!(loaded.track(&[2; 16]).unwrap().samples, original_other.samples);
    for patch in patches.iter().rev() {
        doc.apply(patch, false).unwrap();
    }
    save(&mut doc, &path, &path);
    assert_same_content(&path, &start);
    let restored = open(&path).snapshot();
    assert_eq!(restored.track(&request.source).unwrap().samples, original_source.samples);
}

#[test]
fn additional_new_set_undo_then_other_set_saves_only_latest() {
    let dir = TempDir::new("additional_new_set_undo");
    let (path, mut doc, streams, mut request) = setup(&dir);
    let start = snapshot_streams(&path);
    let before = doc.snapshot();
    let source = before.track(&request.source).unwrap().clone();
    request.target = LabelKey { parent: [0; 16], slot: 0 };
    let editor = LabelEditor::with_creation_streams(&streams);
    let one = editor.add_additional_in(&before, &request, "LMEL", Some("One")).unwrap();
    let one_track = one.selection_after.primary.unwrap();
    let one_set = one.selection_after.armed_label.unwrap().parent;
    doc.apply(&one, true).unwrap();
    doc.apply(&one, false).unwrap();
    let two = editor.add_additional_in(&doc.snapshot(), &request, "LMEL", Some("Two")).unwrap();
    let uid = two.selection_after.primary.unwrap();
    let set_uid = two.selection_after.armed_label.unwrap().parent;
    doc.apply(&two, true).unwrap();
    save(&mut doc, &path, &path);
    let loaded = open(&path).snapshot();
    let sets = loaded.definition_groups().unwrap();
    assert_eq!(sets.iter().map(|set| set.name.as_str()).collect::<Vec<_>>(), vec!["Set", "Two"]);
    assert!(!sets.iter().any(|set| set.uid == one_set));
    assert!(loaded.track(&one_track).is_none());
    assert_eq!(sets[1].uid, set_uid);
    assert_eq!(sets[1].labels, vec![("LMEL".to_owned(), 0)]);
    let track = loaded.track(&uid).unwrap();
    assert_eq!(track.label, Some(LabelKey { parent: set_uid, slot: 0 }));
    assert_eq!(track.samples, source.samples);
    assert!(loaded.track(&request.source).unwrap().samples.is_empty());
    doc.apply(&two, false).unwrap();
    save(&mut doc, &path, &path);
    assert_same_content(&path, &start);
    let restored = open(&path).snapshot();
    assert_eq!(restored.definition_groups().unwrap().iter().map(|set| set.name.as_str()).collect::<Vec<_>>(), vec!["Set"]);
    assert_eq!(restored.track(&request.source).unwrap().samples, source.samples);
}

#[test]
fn additional_new_set_save_undo_redo_keeps_identity() {
    let dir = TempDir::new("additional_redo_identity");
    let (path, mut doc, streams, mut request) = setup(&dir);
    let before = doc.snapshot();
    let source = before.track(&request.source).unwrap().clone();
    request.target = LabelKey { parent: [0; 16], slot: 0 };
    let patch = LabelEditor::with_creation_streams(&streams)
        .add_additional_in(&before, &request, "LMEL", Some("Added")).unwrap();
    let uid = patch.selection_after.primary.unwrap();
    let set_uid = patch.selection_after.armed_label.unwrap().parent;
    doc.apply(&patch, true).unwrap();
    save(&mut doc, &path, &path);
    let first_streams = snapshot_streams(&path);
    let first = open(&path).snapshot();
    let first_sets = first.definition_groups().unwrap();
    assert_eq!(first_sets.len(), 2);
    assert_eq!(first_sets[1].name, "Added");
    assert_eq!(first_sets[1].uid, set_uid);
    assert_eq!(first_sets[1].labels, vec![("LMEL".to_owned(), 0)]);
    doc.apply(&patch, false).unwrap();
    save(&mut doc, &path, &path);
    let undone = open(&path).snapshot();
    let undone_sets = undone.definition_groups().unwrap();
    assert_eq!(undone_sets.len(), 1);
    assert_eq!(undone_sets[0].name, "Set");
    assert!(undone.track(&uid).is_none());
    assert_eq!(undone.track(&request.source).unwrap().samples, source.samples);
    doc.apply(&patch, true).unwrap();
    save(&mut doc, &path, &path);
    assert_same_content(&path, &first_streams);
    let redone = open(&path).snapshot();
    let redone_sets = redone.definition_groups().unwrap();
    assert_eq!(redone_sets.len(), 2);
    let added: Vec<_> = redone_sets.iter().filter(|set| set.name.as_str() == "Added").collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].uid, set_uid);
    assert_eq!(added[0].labels, vec![("LMEL".to_owned(), 0)]);
    let track = redone.track(&uid).unwrap();
    assert_eq!(track.label, Some(LabelKey { parent: set_uid, slot: 0 }));
    assert_eq!(track.samples, source.samples);
}

#[test]
fn additional_two_new_sets_undo_second_keeps_first() {
    let dir = TempDir::new("additional_two_sets");
    let (path, mut doc, streams, mut request) = setup(&dir);
    let before = doc.snapshot();
    request.target = LabelKey { parent: [0; 16], slot: 0 };
    request.backward = true;
    request.forward = true;
    let editor = LabelEditor::with_creation_streams(&streams);
    request.scope = LabelScope::SelectedOrAll { range: Some((0, 5)) };
    request.current_frame = 2;
    let one = editor.add_additional_in(&before, &request, "LMEL", Some("One")).unwrap();
    let one_track = one.selection_after.primary.unwrap();
    let one_uid = one.selection_after.armed_label.unwrap().parent;
    doc.apply(&one, true).unwrap();
    let after_one = doc.snapshot();
    let after_one_prefix = after_one.definition_prefix().unwrap().to_vec();
    let after_one_records = group_records(&after_one_prefix);
    let after_one_sets = after_one.definition_groups().unwrap();
    assert_eq!(after_one_sets.len(), 2);
    assert_eq!(after_one_sets[1].name, "One");
    assert_eq!(after_one_sets[1].uid, one_uid);
    assert_eq!(after_one_sets[1].labels, vec![("LMEL".to_owned(), 0)]);
    let after_one_track = after_one.track(&one_track).unwrap().clone();
    let after_one_source = after_one.track(&request.source).unwrap().clone();
    request.scope = LabelScope::SelectedOrAll { range: Some((7, 12)) };
    request.current_frame = 9;
    let two = editor.add_additional_in(&doc.snapshot(), &request, "LMEL", Some("Two")).unwrap();
    let two_track = two.selection_after.primary.unwrap();
    let two_set = two.selection_after.armed_label.unwrap().parent;
    doc.apply(&two, true).unwrap();
    doc.apply(&two, false).unwrap();
    save(&mut doc, &path, &path);
    let restored = open(&path).snapshot();
    let restored_sets = restored.definition_groups().unwrap();
    assert_eq!(restored_sets.iter().map(|set| set.name.as_str()).collect::<Vec<_>>(), vec!["Set", "One"]);
    assert_eq!(restored_sets[1].uid, after_one_sets[1].uid);
    assert_eq!(restored_sets[1].labels, after_one_sets[1].labels);
    assert!(!restored_sets.iter().any(|set| set.uid == two_set));
    assert!(restored.track(&two_track).is_none());
    let track = restored.track(&one_track).unwrap();
    assert_eq!(track.label, after_one_track.label);
    assert_eq!(track.samples, after_one_track.samples);
    assert_eq!(restored.track(&request.source).unwrap().samples, after_one_source.samples);
    let raw = source_data(&path).unwrap();
    let nodes = &raw.streams.iter().find(|stream| stream.name == "Nodes.dat").unwrap().bytes;
    let records = group_records(nodes);
    assert_eq!(records, after_one_records);
}

#[test]
fn additional_duplicate_set_names_edit_chosen_set_only() {
    let dir = TempDir::new("additional_duplicate_sets");
    let path = dir.join("duplicate_sets.takm");
    takm::write(
        &mut File::create(&path).unwrap(),
        &crate::sample_tak::sample_additional_sets(&["Arms", "Arms"]),
        "fixture.tak",
        "",
    ).unwrap();
    let mut doc = open(&path);
    let streams = CreationStreams::read_from_path(&path).unwrap();
    let before = doc.snapshot();
    let source = before.tracks().find(|track| track.name == "Unlabeled 5009").unwrap().clone();
    let sets = before.definition_groups().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].name, "Arms");
    assert_eq!(sets[1].name, "Arms");
    assert_ne!(sets[0].uid, sets[1].uid);
    let chosen = sets[1].uid;
    let raw_before = source_data(&path).unwrap();
    let nodes_before = raw_before.streams.iter().find(|stream| stream.name == "Nodes.dat").unwrap().bytes.clone();
    let records_before = group_records(&nodes_before);
    let request = LabelRequest {
        source: source.uid,
        target: LabelKey { parent: chosen, slot: sets[1].labels.len() as i32 },
        current_frame: 0,
        scope: LabelScope::default(),
        backward: false,
        forward: true,
        increment: false,
        visible_labels: vec![],
        selection: EditSelection::default(),
    };
    let patch = LabelEditor::with_creation_streams(&streams)
        .add_additional(&before, &request, "LMEL").unwrap();
    let uid = patch.selection_after.primary.unwrap();
    assert_eq!(patch.selection_after.armed_label, Some(request.target));
    doc.apply(&patch, true).unwrap();
    save(&mut doc, &path, &path);
    let loaded = open(&path).snapshot();
    let loaded_sets = loaded.definition_groups().unwrap();
    assert_eq!(loaded_sets.len(), 2);
    assert_eq!(loaded_sets[0].uid, sets[0].uid);
    assert_eq!(loaded_sets[0].labels, sets[0].labels);
    assert_eq!(loaded_sets[1].name, "Arms");
    assert_eq!(loaded_sets[1].uid, chosen);
    assert_eq!(loaded_sets[1].labels, vec![
        ("LWRM".to_owned(), 0), ("RWRM".to_owned(), 1), ("LMEL".to_owned(), 2),
    ]);
    let track = loaded.track(&uid).unwrap();
    assert_eq!(track.name, "LMEL");
    assert_eq!(track.label, Some(request.target));
    assert_eq!(track.samples, source.samples);
    assert!(loaded.track(&source.uid).unwrap().samples.is_empty());
    let raw_after = source_data(&path).unwrap();
    let nodes_after = &raw_after.streams.iter().find(|stream| stream.name == "Nodes.dat").unwrap().bytes;
    let records_after = group_records(nodes_after);
    assert_eq!(records_after.len(), 2);
    assert_eq!(records_after[0], records_before[0]);
    assert_ne!(records_after[1], records_before[1]);
}
