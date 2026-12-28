use super::*;
use crate::edit::{DefinitionEdit::*, EditDocument, EditSelection, LabelKey};
use crate::test_support::TempDir;

mod additional;
mod additional_cut;

#[cfg(all(test, feature = "private-tests"))]
mod private_tests;

const GROUP: [u8; 16] = [90; 16];
fn key(slot: i32) -> LabelKey {
    LabelKey {
        parent: GROUP,
        slot,
    }
}

use crate::sample_tak::definition_group as group;

fn check_additional_outputs(path: &Path, snapshot: &DocumentSnapshot, name: &str) {
    use crate::view_data::{ColorSource, ViewData};
    let view = ViewData::rebuild_edited(tak::read_take(path).unwrap(), snapshot).unwrap();
    let marker = view.markers.iter().find(|m| m.name == name).unwrap();
    let samples = &snapshot.track(&marker.uid).unwrap().samples;
    assert_eq!(marker.kind, tak::MarkerKind::OtherParent);
    assert_eq!(marker.color, ColorSource::File([101., 212., 239.].map(|v| v / 255.)));
    assert_eq!(marker.n_samples, samples.len());
    assert!(marker.fill_pct > 0.0 && !marker.segments.is_empty());
    for sample in samples.iter() {
        assert!(marker.present(i64::from(sample.frame())));
    }

    let mut export = crate::c3d::Source::read(path).unwrap();
    export.apply(snapshot);
    let mut bytes = Vec::new();
    export.write(&crate::c3d::Options { unlabeled: false, ..Default::default() }, &mut bytes).unwrap();
    assert!(bytes.windows(name.len()).any(|w| w == name.as_bytes()));
    let parent = marker.parent.unwrap();
    let sets = snapshot.definition_groups().unwrap();
    let group = sets.iter().find(|g| g.uid == parent).unwrap();
    assert!(export.take().label_groups.iter().any(|g| g.uid == parent && g.name == group.name));
    if group.name.is_ascii() {
        let mut qualified = Vec::new();
        export.write(&crate::c3d::Options { unlabeled: false,
            names: crate::c3d::NameSyntax::AssetColonMarker, ..Default::default() }, &mut qualified).unwrap();
        let expected = format!("{}:{name}", group.name);
        assert!(qualified.windows(expected.len()).any(|w| w == expected.as_bytes()));
    }

    let source = source_data(path).unwrap();
    let stream = |key: &str| -> std::sync::Arc<[u8]> {
        source.streams.iter().find(|s| s.name == key).unwrap().bytes.as_slice().into()
    };
    let mut remote = crate::remote::RemoteEditStreams {
        nodes: stream("Nodes.dat"), channels: stream("Channels.dat"), metadata: stream("MetaData.dat"),
    };
    let (nodes, channels) = remote.serialize(snapshot).unwrap();
    remote.nodes = nodes.into();
    remote.channels = channels.into();
    let (_, take) = remote.prepare(path, source.streams.iter().map(|s| s.bytes.len()).sum()).unwrap();
    let loaded = ViewData::build(take);
    let row = loaded.markers.iter().find(|m| m.uid == marker.uid).unwrap();
    assert_eq!(row.name, name);
    assert_eq!((row.color, row.fill_pct, row.slot), (marker.color, marker.fill_pct, marker.slot));
    assert_eq!(&*row.segments, &*marker.segments);
}

fn fixture(dir: &Path) -> PathBuf {
    let data = crate::sample_tak::sample_tak_for_definitions();
    let path = dir.join("definitions.takm");
    takm::write(
        &mut File::create(&path).unwrap(),
        &data,
        "fixture.tak",
        "2026-12-14T00:00:00Z",
    )
    .unwrap();
    path
}

fn open(path: &Path) -> EditDocument {
    let (prepared, _) = PreparedInput::read_from_path(path).unwrap();
    let mut doc = EditDocument::unloaded(path.into());
    doc.install_prepared(doc.revision(), prepared).unwrap();
    doc
}

fn save(doc: &mut EditDocument, src: &Path, dst: &Path) {
    let snapshot = doc.snapshot();
    TakmSave
        .save(SaveRequest {
            snapshot: snapshot.clone(),
            source: src.into(),
            destination: dst.into(),
            expected_source: FileVersion::capture(src).unwrap(),
            expected_destination: FileVersion::capture(dst).unwrap(),
        })
        .unwrap();
    doc.mark_saved(&snapshot, dst.into()).unwrap();
}

fn check(before: &SourceData, path: &Path, expected: &[u8], names: &[&str]) {
    let after = source_data(path).unwrap();
    assert_eq!(before.tail, after.tail);
    assert_eq!(before.streams.len(), after.streams.len());
    for (a, b) in before.streams.iter().zip(&after.streams) {
        assert_eq!((&a.name, a.index), (&b.name, b.index));
        let bytes = if a.name == "Nodes.dat" {
            expected
        } else {
            &a.bytes
        };
        assert!(
            bytes == b.bytes,
            "{} differs at {:?}",
            a.name,
            bytes.iter().zip(&b.bytes).position(|(x, y)| x != y)
        );
    }
    let take = tak::read_take(path).unwrap();
    assert_eq!(
        take.label_groups[0]
            .labels
            .iter()
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>(),
        names
    );
}

#[test]
fn definition_move_delete_and_undo_restore_bytes() {
    let dir = TempDir::new("definitions");
    let path = fixture(&dir);
    let original = source_data(&path).unwrap();
    let nodes = &original
        .streams
        .iter()
        .find(|s| s.name == "Nodes.dat")
        .unwrap()
        .bytes;
    let mut doc = open(&path);
    let mut patches = Vec::new();
    for (action, rows, slots) in [
        (MoveTo(0), vec![("B", 3), ("Empty", 1), ("A", 2)], [2, 0]),
        (Delete, vec![("B", 3), ("Empty", 1)], [-1, 0]),
    ] {
        let patch = doc
            .snapshot()
            .edit_definition(key(2), action, EditSelection::default())
            .unwrap();
        doc.apply(&patch, true).unwrap();
        patches.push(patch);
        save(&mut doc, &path, &path);
        let mut expected = nodes[..5].to_vec();
        expected.extend(group(&rows));
        for (uid, slot) in [1u8, 2].into_iter().zip(slots) {
            let mut node = doc
                .snapshot()
                .input()
                .unwrap()
                .tracks
                .iter()
                .find(|t| t.uid == [uid; 16])
                .unwrap()
                .records
                .node
                .to_vec();
            let n = node.len();
            if slot < 0 {
                node[n - 20..].fill(0);
            } else {
                node[n - 4..].copy_from_slice(&(slot as u32).to_le_bytes());
            }
            expected.extend(node);
        }
        check(
            &original,
            &path,
            &expected,
            &rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        );
    }
    for patch in patches.iter().rev() {
        doc.apply(patch, false).unwrap();
    }
    save(&mut doc, &path, &path);
    check(&original, &path, nodes, &["Empty", "A", "B"]);
}

#[test]
fn definition_rename_linked_and_empty() {
    let dir = TempDir::new("rename");
    let path = fixture(&dir);
    let mut doc = open(&path);
    let original = source_data(&path).unwrap();
    let mut expected = vec![2, 3, 0, 0, 0];
    expected.extend(group(&[("빈", 1), ("Left", 2), ("B", 3)]));
    for t in &doc.snapshot().input().unwrap().tracks {
        let mut node = t.records.node.to_vec();
        if t.uid == [1; 16] {
            let at = memchr::memmem::find(&node, b"A\0").unwrap();
            node.splice(at..at + 2, *b"L\0e\0f\0t\0");
            node[8] += 3;
        }
        expected.extend(node);
    }
    for (slot, name) in [(0, "빈"), (1, "Left")] {
        let patch = doc
            .snapshot()
            .edit_definition(key(slot), Rename(name.into()), EditSelection::default())
            .unwrap();
        doc.apply(&patch, true).unwrap();
    }
    save(&mut doc, &path, &path);
    check(&original, &path, &expected, &["빈", "Left", "B"]);
    let reopened = open(&path).snapshot();
    let track = reopened.track(&[1; 16]).unwrap();
    assert_eq!(track.name, "Left");
    assert_eq!(track.label, Some(key(1)));
    assert!(!track.samples.is_empty());
}

#[test]
fn definition_empty_row_move_delete_redo() {
    let dir = TempDir::new("empty");
    let path = fixture(&dir);
    let mut doc = open(&path);
    let mut selection = EditSelection {
        armed_label: Some(key(0)),
        ..Default::default()
    };
    for (slot, action, target, names) in [
        (0, MoveTo(1), Some(key(1)), vec!["A", "Empty", "B"]),
        (1, MoveTo(2), Some(key(2)), vec!["A", "B", "Empty"]),
        (2, MoveTo(1), Some(key(1)), vec!["A", "Empty", "B"]),
        (1, Delete, None, vec!["A", "B"]),
    ] {
        let patch = doc
            .snapshot()
            .edit_definition(key(slot), action, selection.clone())
            .unwrap();
        doc.apply(&patch, true).unwrap();
        doc.apply(&patch, false).unwrap();
        assert_eq!(doc.snapshot().label(&key(slot)).unwrap().name, "Empty");
        doc.apply(&patch, true).unwrap();
        selection = patch.selection_after.clone();
        assert_eq!(selection.armed_label, target);
        save(&mut doc, &path, &path);
        let reopened = open(&path).snapshot();
        let groups = reopened.definition_groups().unwrap();
        assert_eq!(
            groups[0]
                .labels
                .iter()
                .map(|r| r.0.as_str())
                .collect::<Vec<_>>(),
            names
        );
        for track in reopened.tracks() {
            assert_eq!(
                reopened.label(&track.label.unwrap()).unwrap().name,
                track.name
            );
        }
    }
}

#[test]
fn definition_refuses_unrelated_node_difference() {
    let dir = TempDir::new("conflict");
    let path = fixture(&dir);
    let doc = open(&path);
    let patch = doc
        .snapshot()
        .edit_definition(key(1), Rename("Left".into()), EditSelection::default())
        .unwrap();
    let raw = source_data(&path).unwrap();
    let mut nodes = raw
        .streams
        .iter()
        .find(|s| s.name == "Nodes.dat")
        .unwrap()
        .bytes
        .clone();
    let channels = &raw
        .streams
        .iter()
        .find(|s| s.name == "Channels.dat")
        .unwrap()
        .bytes;
    let at = memchr::memmem::find(&nodes, b"t\0r\0u\0e\0").unwrap();
    nodes[at] = b'T';
    assert!(serialize_markers(&patch.after_snapshot(), &nodes, channels).is_err());
}

#[test]
fn definition_reject_invalid_edits() {
    let dir = TempDir::new("reject");
    let snap = open(&fixture(&dir)).snapshot();
    for (k, action) in [
        (key(1), Rename("B".into())),
        (key(0), Rename(" ".into())),
        (key(2), MoveTo(3)),
        (
            LabelKey {
                parent: [77; 16],
                slot: 1,
            },
            Delete,
        ),
    ] {
        assert!(snap
            .edit_definition(k, action, EditSelection::default())
            .is_err());
    }
}

