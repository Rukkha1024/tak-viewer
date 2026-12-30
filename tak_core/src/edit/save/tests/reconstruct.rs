//! Reconstruct save, undo, reopen, twice, crash and lost-track checks.
use super::*;
use crate::edit::delete::{delete_samples, DeleteRequest};
use crate::edit::label::{CreationStreams, LabelEditor, LabelRequest, LabelScope};
use crate::edit::reconstruct::{read_reconstruct_input, reconstruct, ReconstructInput, ReconstructOutcome, ReconstructTrack};
use crate::edit::rescue::Rescue;
use crate::edit::reconstruct::fixture::{self, ASSET, GROUP, RAW_GROUP};
use crate::edit::{DefinitionEdit, EditDocument, EditPatch, EditSelection, LabelKey};

fn raw_input(path: &Path) -> ReconstructInput {
    read_reconstruct_input(path, &atomic_bool(false)).unwrap()
}

fn reconstruct_raw(doc: &EditDocument, raw: &Path, creation: &CreationStreams) -> ReconstructOutcome {
    reconstruct(&doc.snapshot(), &raw_input(raw), creation, &atomic_bool(false)).unwrap()
}
use std::sync::atomic::AtomicBool;

struct Case { dir: crate::test_support::TempDir, open_takm: PathBuf, raw_tak: PathBuf }

fn case(name: &str, layout: u8) -> Case {
    let dir = crate::test_support::TempDir::new(name);
    let open_tak = dir.join("open.tak");
    let raw_tak = dir.join("raw.tak");
    let open_tracks = vec![
        fixture::track("LASI", 100, Some(ASSET), 1, fixture::frames(0..=19, 10.0)),
        fixture::track("OLD1", 101, Some(GROUP), 0, fixture::frames(0..=19, 20.0)),
        fixture::track("Unlabeled 7", 102, None, 0, fixture::frames(0..=19, 30.0)),
    ];
    let raw_tracks = vec![
        fixture::track("Unlabeled 5", 50, None, 0, fixture::frames(2..=25, 1.0)),
        fixture::track("LASI", 51, Some(RAW_GROUP), 0, fixture::frames(0..=29, 2.0)),
        fixture::track("FKA-LASI", 52, None, 0, fixture::frames(0..=29, 3.0)),
        fixture::track("Active 256", 53, None, 0, fixture::frames(0..=29, 4.0)),
        fixture::track("Unlabeled 001", 54, None, 0, fixture::frames(0..=29, 5.0)),
        fixture::track("RASI", 55, Some(RAW_GROUP), 1, fixture::frames(5..=29, 6.0)),
        fixture::track("C7", 57, Some(ASSET), 3, fixture::frames(0..=29, 7.0)),
    ];
    fixture::write(&open_tak, &fixture::build_tak(100.0, 0, 19, true,
        &[("OpenSet", GROUP, &[("OLD1", 1), ("OLD2", 2)])], &open_tracks, true));
    fixture::write(&raw_tak, &fixture::build_tak(100.0, 0, 29, true,
        &[("RawSet", RAW_GROUP, &[("LASI", 1), ("RASI", 2)])], &raw_tracks, false));
    let open_takm = match layout {
        1 => { let path = dir.join("open.takm"); fixture::layout1(&open_tak, &path); path }
        _ => fixture::layout2(&open_tak, &dir),
    };
    Case { dir, open_takm, raw_tak }
}

fn open(case: &Case) -> (EditDocument, Rescue, FileVersion) { fixture::open_document(&case.open_takm) }

fn save_in_place(doc: &mut EditDocument, path: &Path, expected: &FileVersion) -> FileVersion {
    let snapshot = doc.snapshot();
    let outcome = TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.into(), destination: path.into(),
        expected_source: expected.clone(), expected_destination: expected.clone(),
    }, &Records::File(&[]), &AtomicBool::new(false)).unwrap();
    doc.mark_saved(&snapshot, outcome.destination.clone()).unwrap();
    outcome.version
}

fn atomic_bool(value: bool) -> AtomicBool { AtomicBool::new(value) }

fn sorted_labels(snapshot: &DocumentSnapshot) -> Vec<crate::edit::DeclaredLabel> {
    let mut labels: Vec<_> = snapshot.labels().cloned().collect();
    labels.sort_by_key(|label| (label.key.parent, label.key.slot));
    labels
}

fn progress(path: &Path) -> Option<i64> {
    let file = File::open(path).unwrap();
    tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0
}

fn expected_raw() -> Vec<(u8, &'static str, u32, u32)> {
    vec![(50, "Unlabeled 5", 2, 19), (51, "Unlabeled 1", 0, 19), (52, "Unlabeled 2", 0, 19),
        (53, "Unlabeled 3", 0, 19), (54, "Unlabeled 001", 0, 19), (55, "Unlabeled 4", 5, 19), (57, "Unlabeled 6", 0, 19)]
}

fn check_reconstructed(path: &Path) {
    let (input, _) = PreparedInput::read_from_path(path).unwrap();
    let mut doc = EditDocument::unloaded(path.to_path_buf());
    doc.install_prepared(doc.revision(), input).unwrap();
    let snapshot = doc.snapshot();
    let expected = expected_raw();
    assert_eq!(snapshot.track_order().len(), expected.len());
    for (uid, (byte, name, first, last)) in snapshot.track_order().iter().zip(&expected) {
        assert_eq!(uid, &[*byte; 16]);
        let track = snapshot.track(uid).unwrap();
        assert_eq!(track.name, *name);
        assert_eq!(track.label, None);
        assert_eq!(track.samples.first().map(|s| s.frame()), Some(*first));
        assert_eq!(track.samples.last().map(|s| s.frame()), Some(*last));
    }
}

#[test]
fn reconstruct_save_preserves_other_records_and_reopens_raw_state() {
    for layout in [1, 2] {
        let case = case("reconstruct_save", layout);
        save_progress(&case.open_takm, None, Some(4), None, None).unwrap();
        takm::append_events(&case.open_takm, &[event(1, "keep".into())]).unwrap();
        takm::append_lines(&case.open_takm, &[format!("@AR1,action,{},7,1,part,zstd,3,abc", "00000000000000000000000000000001")]).unwrap();
        let raw_bytes = std::fs::read(&case.raw_tak).unwrap();
        let before_source = source_data(&case.open_takm).unwrap();
        let before_tail = takm::read_tail_text(&case.open_takm).unwrap();
        let before_progress = progress(&case.open_takm);
        let (mut doc, rescue, mut version) = open(&case);
        // Unsaved edit before reconstruct: change a sample and add a set label.
        crate::edit::shift_first_sample(&mut doc, 1.0);
        let streams = rescue.creation().clone();
        let selection = {
            let mut s = EditSelection::default(); s.selected.insert([100; 16]); s.order.push([100; 16]); s.primary = Some([100; 16]); s
        };
        let add = LabelEditor::with_creation_streams(&streams).add_additional(&doc.snapshot(), &LabelRequest {
            source: [102; 16], target: LabelKey { parent: GROUP, slot: 2 }, current_frame: 0,
            scope: LabelScope::default(), backward: false, forward: true, increment: false,
            visible_labels: vec![], selection,
        }, "TEMP").unwrap();
        doc.apply(&add, true).unwrap();
        let open_state = doc.snapshot();
        let open_prefix = open_state.definition_prefix().map(|p| p.to_vec())
            .unwrap_or_else(|| open_state.input().unwrap().nodes_prefix.to_vec());
        let open_labels = sorted_labels(&open_state);
        let open_groups = open_state.definition_groups().unwrap();
        let patch = reconstruct_raw(&doc, &case.raw_tak, &streams).patch.unwrap();
        doc.apply(&patch, true).unwrap();
        let reconstructed = doc.snapshot();
        version = save_in_place(&mut doc, &case.open_takm, &version);
        assert_eq!(std::fs::read(&case.raw_tak).unwrap(), raw_bytes, "layout {layout}: raw stays");
        assert_eq!(progress(&case.open_takm), before_progress, "layout {layout}: Progress");
        assert_eq!(takm::read_tail_text(&case.open_takm).unwrap(), before_tail, "layout {layout}: Comments and action rows");
        takm::verify_fixed(&case.open_takm).unwrap();
        let after_source = source_data(&case.open_takm).unwrap();
        assert_eq!(after_source.table["source"], before_source.table["source"], "layout {layout}: source");
        assert_eq!(after_source.table["dropped"], before_source.table["dropped"], "layout {layout}: dropped");
        for old in &before_source.streams {
            if old.name == "Nodes.dat" || old.name == "Channels.dat" { continue; }
            let now = after_source.streams.iter().find(|s| s.name == old.name && s.index == old.index).unwrap();
            assert_eq!(now.bytes, old.bytes, "layout {layout}: stream {}", old.name);
        }
        check_reconstructed(&case.open_takm);
        let (input, _) = PreparedInput::read_from_path(&case.open_takm).unwrap();
        let mut reopened = EditDocument::unloaded(case.open_takm.clone());
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let after = reopened.snapshot();
        assert_eq!(after.input().unwrap().nodes_prefix[5..], open_prefix[5..], "layout {layout}: declarations/assets");
        assert_eq!(sorted_labels(&after), open_labels, "layout {layout}: labels");
        let groups = after.definition_groups().unwrap();
        assert_eq!(groups.len(), open_groups.len(), "layout {layout}: unsaved group label kept");
        assert!(groups[0].labels.iter().any(|(name, _)| name == "TEMP"));
        for uid in reconstructed.track_order() {
            let a = after.track(uid).unwrap();
            let b = reconstructed.track(uid).unwrap();
            assert_eq!(a.name, b.name, "layout {layout}: reopened track name");
            assert_eq!(a.label, b.label, "layout {layout}: reopened track label");
            assert_eq!(a.samples, b.samples, "layout {layout}: reopened track samples");
            assert_eq!(a.records.node, b.records.node, "layout {layout}: reopened track node");
        }
        // Save As writes a layout 2 TAKM and never a .tak.
        let copy = case.dir.join("copy.takm");
        let snapshot = doc.snapshot();
        let saved = TakmSave.save_cancellable(SaveRequest {
            snapshot: snapshot.clone(), source: case.open_takm.clone(), destination: copy.clone(),
            expected_source: version.clone(), expected_destination: FileVersion::vacant(&copy).unwrap(),
        }, &Records::File(&[]), &atomic_bool(false)).unwrap();
        assert!(saved.destination.exists());
        check_reconstructed(&copy);
        let bad = case.dir.join("bad.tak");
        let refused = TakmSave.save_cancellable(SaveRequest {
            snapshot, source: case.open_takm.clone(), destination: bad.clone(),
            expected_source: version, expected_destination: FileVersion::vacant(&bad).unwrap(),
        }, &Records::File(&[]), &atomic_bool(false));
        assert!(refused.is_err());
        assert!(!bad.exists(), "layout {layout}: never writes a .tak");
    }
}

#[test]
fn undo_save_reopen_and_redo_save_reopen() {
    for layout in [1, 2] {
        let case = case("reconstruct_undo_save", layout);
        let (mut doc, rescue, mut version) = open(&case);
        let creation = rescue.creation().clone();
        crate::edit::shift_first_sample(&mut doc, 2.0);
        let before = doc.snapshot();
        let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
        doc.apply(&patch, true).unwrap();
        let raw_state = doc.snapshot();
        doc.apply(&patch, false).unwrap();
        version = save_in_place(&mut doc, &case.open_takm, &version);
        let (input, _) = PreparedInput::read_from_path(&case.open_takm).unwrap();
        let mut reopened = EditDocument::unloaded(case.open_takm.clone());
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let undone = reopened.snapshot();
        assert_eq!(undone_order(&undone), before.track_order(), "layout {layout}");
        for uid in before.track_order() {
            let a = undone.track(uid).unwrap();
            let b = before.track(uid).unwrap();
            assert_eq!(a.name, b.name, "layout {layout}: name");
            assert_eq!(a.label, b.label, "layout {layout}: label");
            assert_eq!(a.samples, b.samples, "layout {layout}: samples");
            assert_eq!(a.records.node, b.records.node, "layout {layout}: node");
        }
        doc.apply(&patch, true).unwrap();
        let _ = save_in_place(&mut doc, &case.open_takm, &version);
        check_reconstructed(&case.open_takm);
        let (input, _) = PreparedInput::read_from_path(&case.open_takm).unwrap();
        let mut reopened = EditDocument::unloaded(case.open_takm.clone());
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let redone = reopened.snapshot();
        for uid in raw_state.track_order() {
            let a = redone.track(uid).unwrap();
            let b = raw_state.track(uid).unwrap();
            assert_eq!(a.name, b.name, "layout {layout}: redo name");
            assert_eq!(a.label, b.label, "layout {layout}: redo label");
            assert_eq!(a.samples, b.samples, "layout {layout}: redo samples");
            assert_eq!(a.records.node, b.records.node, "layout {layout}: redo node");
        }
        assert_eq!(redone.track_order(), raw_state.track_order());
    }
}

fn undone_order(snapshot: &DocumentSnapshot) -> &[crate::tak::Uid] { snapshot.track_order() }

#[test]
fn two_times_in_a_row_saves_and_reopens_the_raw_state() {
    for layout in [1, 2] {
        let case = case("reconstruct_twice", layout);
        let (mut doc, rescue, mut version) = open(&case);
        let creation = rescue.creation().clone();
        let first = reconstruct_raw(&doc, &case.raw_tak, &creation);
        doc.apply(&first.patch.unwrap(), true).unwrap();
        let again = reconstruct_raw(&doc, &case.raw_tak, &creation);
        assert!(again.patch.is_none(), "layout {layout}: second run is a no-op");
        version = save_in_place(&mut doc, &case.open_takm, &version);
        assert!(version.exists());
        check_reconstructed(&case.open_takm);
    }
}

#[test]
fn save_failure_leaves_the_old_file_whole() {
    for layout in [1, 2] {
        let case = case("reconstruct_failure", layout);
        let (mut doc, rescue, version) = open(&case);
        let creation = rescue.creation().clone();
        let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
        doc.apply(&patch, true).unwrap();
        let old = std::fs::read(&case.open_takm).unwrap();
        let raw = std::fs::read(&case.raw_tak).unwrap();
        for stage in ["during_write", "before_sync", "after_write", "after_validate", "before_replace"] {
            let request = SaveRequest {
                snapshot: doc.snapshot(), source: case.open_takm.clone(), destination: case.open_takm.clone(),
                expected_source: version.clone(), expected_destination: version.clone(),
            };
            let result = save_inner(request, &Records::File(&[]), |here| {
                if here == stage { Err(error("injected")) } else { Ok(()) }
            });
            assert!(result.is_err(), "layout {layout}: {stage}");
            assert_eq!(std::fs::read(&case.open_takm).unwrap(), old, "layout {layout}: {stage}");
            assert!(takm::verify_fixed(&case.open_takm).is_ok(), "layout {layout}: {stage}");
            assert_eq!(std::fs::read(&case.raw_tak).unwrap(), raw);
        }
    }
}

#[test]
fn ordinary_edit_with_a_lost_track_is_still_refused() {
    let case = case("reconstruct_lost", 1);
    let (mut doc, rescue, _) = open(&case);
    let creation = rescue.creation().clone();
    crate::edit::shift_first_sample(&mut doc, 1.0);
    let snapshot = doc.snapshot();
    let uid = snapshot.track_order()[0];
    let before = snapshot.track(&uid).unwrap().clone();
    let removal = EditPatch::prepare(&snapshot, vec![TrackChange { uid, before: Some(before), after: None }],
        EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 19 }, EditResult::default());
    assert_eq!(removal.unwrap_err(), EditError::UnsupportedLayout);
    let raw = source_data(&case.open_takm).unwrap();
    let nodes = &raw.streams.iter().find(|s| s.name == "Nodes.dat").unwrap().bytes;
    let channels = &raw.streams.iter().find(|s| s.name == "Channels.dat").unwrap().bytes;
    let (lost_nodes, lost_channels) = remove_marker_track(nodes, channels);
    assert!(serialize_markers(&snapshot, &lost_nodes, &lost_channels).is_err(), "a lost track is refused");
    // The same refusal holds for a track of a reconstructed marker base.
    let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let after = doc.snapshot();
    let uid = after.track_order()[0];
    let before = after.track(&uid).unwrap().clone();
    let removal = EditPatch::prepare(&after, vec![TrackChange { uid, before: Some(before), after: None }],
        EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 19 }, EditResult::default());
    assert_eq!(removal.unwrap_err(), EditError::UnsupportedLayout);
}

fn remove_marker_track(nodes: &[u8], channels: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let assets = crate::tak::nodes::skeleton_asset_set(nodes).unwrap();
    let markers = crate::tak::nodes::parse_marker_nodes(nodes, &assets).unwrap();
    let props = crate::tak::nodes::property_records(nodes, &crate::tak::nodes::MARKER_SIGNATURES).unwrap();
    let uid = markers[0].uid;
    let (start, end) = (props[0].start, props[0].end + 68);
    let mut out_nodes = nodes.to_vec();
    out_nodes.drain(start..end);
    let count = u32::from_le_bytes(out_nodes[1..5].try_into().unwrap()) - 1;
    out_nodes[1..5].copy_from_slice(&count.to_le_bytes());
    let inventory = crate::tak::channels::iter_channel_inventory(channels).unwrap();
    let rec = inventory.iter().find(|r| r.uid == uid && r.kind == "Vector3fChannel" && r.name == "Translation").unwrap();
    let mut out_channels = channels.to_vec();
    out_channels.drain(rec.start..rec.end);
    let count = u32::from_le_bytes(out_channels[6..10].try_into().unwrap()) - 1;
    out_channels[6..10].copy_from_slice(&count.to_le_bytes());
    (out_nodes, out_channels)
}

#[test]
fn saved_reconstruct_is_verified_against_raw_samples() {
    let case = case("reconstruct_verify", 1);
    let (mut doc, rescue, version) = open(&case);
    let creation = rescue.creation().clone();
    let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let snapshot = doc.snapshot();
    save_in_place(&mut doc, &case.open_takm, &version);
    let tmp = case.dir.join("tampered.takm");
    let mut data = source_data(&case.open_takm).unwrap();
    let channels = &mut data.streams.iter_mut().find(|s| s.name == "Channels.dat").unwrap().bytes;
    let inventory = crate::tak::channels::iter_channel_inventory(channels).unwrap();
    let rec = inventory.iter().find(|r| r.kind == "Vector3fChannel" && r.name == "Translation").unwrap();
    channels[rec.data_start + 4] ^= 1;
    write_takm(&mut File::create(&tmp).unwrap(), &mut data, &mut |_| Ok(())).unwrap();
    let (parsed, _) = PreparedInput::read_from_path(&tmp).unwrap();
    assert!(parsed.verify_saved_markers(&snapshot).is_err(), "raw sample byte difference is refused");
}

#[test]
fn reconstruct_save_keeps_devices_plates_and_analog() {
    for layout in [1, 2] {
        let dir = crate::test_support::TempDir::new("reconstruct_devices");
        let open_tak = dir.join("open.tak");
        let raw_tak = dir.join("raw.tak");
        std::fs::write(&open_tak, crate::sample_tak::sample_tak_with_devices()).unwrap();
        let raw_tracks = vec![
            fixture::track("Unlabeled 5", 50, None, 0, fixture::frames(0..=299, 1.0)),
            fixture::track("RawA", 51, None, 0, fixture::frames(0..=299, 2.0)),
            fixture::track("FKA", 52, None, 0, fixture::frames(0..=299, 3.0)),
        ];
        fixture::write(&raw_tak, &fixture::build_tak(100.0, 0, 299, true, &[], &raw_tracks, false));
        let open_takm = match layout {
            1 => { let path = dir.join("open.takm"); fixture::layout1(&open_tak, &path); path }
            _ => fixture::layout2(&open_tak, &dir),
        };
        let (mut doc, rescue, version) = fixture::open_document(&open_takm);
        let creation = rescue.creation().clone();
        let before = tak::read_take(&open_takm).unwrap();
        let raw_bytes = std::fs::read(&raw_tak).unwrap();
        let patch = reconstruct_raw(&doc, &raw_tak, &creation).patch.unwrap();
        doc.apply(&patch, true).unwrap();
        save_in_place(&mut doc, &open_takm, &version);
        assert_eq!(std::fs::read(&raw_tak).unwrap(), raw_bytes);
        let after = tak::read_take(&open_takm).unwrap();
        assert_eq!(after.plates.len(), before.plates.len(), "layout {layout}: plates");
        for (a, b) in after.plates.iter().zip(&before.plates) {
            assert_eq!(a.name, b.name, "layout {layout}: plate name");
            assert_eq!(a.corners, b.corners, "layout {layout}: plate corners");
        }
        assert_eq!(after.analog.len(), before.analog.len(), "layout {layout}: analog devices");
        for (a, b) in after.analog.iter().zip(&before.analog) {
            assert_eq!(a.channels.len(), b.channels.len(), "layout {layout}: analog channels");
            for (x, y) in a.channels.iter().zip(&b.channels) {
                assert_eq!((&x.name, &x.kind, x.dim), (&y.name, &y.kind, y.dim), "layout {layout}: channel");
                assert_eq!(&x.frames[..], &y.frames[..], "layout {layout}: frames");
                assert_eq!(&x.values[..], &y.values[..], "layout {layout}: values");
            }
        }
        assert_eq!(after.assets.len(), before.assets.len(), "layout {layout}: assets");
        for (a, b) in after.assets.iter().zip(&before.assets) {
            assert_eq!((&a.name, &a.markerset_name), (&b.name, &b.markerset_name), "layout {layout}: asset");
        }
        let (input, _) = PreparedInput::read_from_path(&open_takm).unwrap();
        let mut reopened = EditDocument::unloaded(open_takm.clone());
        reopened.install_prepared(reopened.revision(), input).unwrap();
        let snapshot = reopened.snapshot();
        assert_eq!(snapshot.track_order().len(), 3);
        assert!(snapshot.tracks().all(|t| t.label.is_none()));
        let names: Vec<&str> = snapshot.track_order().iter()
            .map(|uid| snapshot.track(uid).unwrap().name.as_str()).collect();
        assert_eq!(names, ["Unlabeled 5", "Unlabeled 1", "Unlabeled 2"]);
    }
}

fn selection(uid: crate::tak::Uid) -> EditSelection {
    let mut s = EditSelection::default();
    s.selected.insert(uid);
    s.order.push(uid);
    s.primary = Some(uid);
    s
}

fn delete_first_sample(doc: &mut EditDocument, uid: crate::tak::Uid) {
    let frame = doc.snapshot().track(&uid).unwrap().samples[0].frame();
    let patch = delete_samples(&doc.snapshot(), &DeleteRequest {
        selection: selection(uid), range: Some((frame, frame)), current_frame: frame,
    }).unwrap().patch.unwrap();
    doc.apply(&patch, true).unwrap();
}

fn rename_definition(doc: &mut EditDocument, key: LabelKey, name: &str) -> EditPatch {
    let patch = doc.snapshot().edit_definition(key, DefinitionEdit::Rename(name.into()), EditSelection::default()).unwrap();
    doc.apply(&patch, true).unwrap();
    patch
}

fn ordinary_fixture(name: &str, bytes: &[u8]) -> (crate::test_support::TempDir, PathBuf) {
    let dir = crate::test_support::TempDir::new(name);
    let path = dir.join("fixture.takm");
    takm::write(&mut File::create(&path).unwrap(), bytes, "fixture.tak", "2026-12-14T00:00:00Z").unwrap();
    (dir, path)
}

fn open_at(path: &Path) -> (EditDocument, FileVersion) {
    let (prepared, _) = PreparedInput::read_from_path(path).unwrap();
    let mut doc = EditDocument::unloaded(path.to_path_buf());
    doc.install_prepared(doc.revision(), prepared).unwrap();
    (doc, FileVersion::capture(path).unwrap())
}

fn free_track(doc: &EditDocument) -> crate::tak::Uid {
    doc.snapshot().tracks().find(|t| t.label.is_none()).unwrap().uid
}

fn label_request(source: crate::tak::Uid, target: LabelKey, frame: u32) -> LabelRequest {
    LabelRequest { source, target, current_frame: frame, scope: LabelScope::default(),
        backward: false, forward: true, increment: false, visible_labels: vec![], selection: selection(source) }
}

#[test]
fn ordinary_save_twice_after_renamed_marker() {
    let (_dir, path) = ordinary_fixture("ordinary_rename_marker", &crate::sample_tak::sample_tak_for_definitions());
    let (mut doc, mut version) = open_at(&path);
    rename_definition(&mut doc, LabelKey { parent: [90; 16], slot: 1 }, "Left");
    version = save_in_place(&mut doc, &path, &version);
    delete_first_sample(&mut doc, [1; 16]);
    version = save_in_place(&mut doc, &path, &version);
    let (reopened, _) = open_at(&path);
    assert_eq!(reopened.snapshot().track(&[1; 16]).unwrap().name, "Left");
    assert_eq!(reopened.snapshot().label(&LabelKey { parent: [90; 16], slot: 1 }).unwrap().name, "Left");
    let _ = version;
}

#[test]
fn ordinary_save_twice_after_renamed_set_marker() {
    let (_dir, path) = ordinary_fixture("ordinary_rename_set", &crate::sample_tak::sample_duplicate_labels());
    let (mut doc, mut version) = open_at(&path);
    rename_definition(&mut doc, LabelKey { parent: [90; 16], slot: 1 }, "Foot");
    version = save_in_place(&mut doc, &path, &version);
    delete_first_sample(&mut doc, [1; 16]);
    version = save_in_place(&mut doc, &path, &version);
    let (reopened, _) = open_at(&path);
    assert_eq!(reopened.snapshot().track(&[1; 16]).unwrap().name, "Foot");
    assert_eq!(reopened.snapshot().label(&LabelKey { parent: [90; 16], slot: 1 }).unwrap().name, "Foot");
    let _ = version;
}

#[test]
fn ordinary_save_twice_after_new_set() {
    let (_dir, path) = ordinary_fixture("ordinary_new_set", &crate::sample_tak::sample_additional_sets(&["Set"]));
    let (mut doc, mut version) = open_at(&path);
    let streams = crate::edit::label::CreationStreams::read_from_path(&path).unwrap();
    let source = free_track(&doc);
    let frame = doc.snapshot().track(&source).unwrap().samples[0].frame();
    let patch = LabelEditor::with_creation_streams(&streams)
        .add_additional_in(&doc.snapshot(), &label_request(source, LabelKey { parent: [0; 16], slot: 0 }, frame), "Point", Some("Extra")).unwrap();
    doc.apply(&patch, true).unwrap();
    version = save_in_place(&mut doc, &path, &version);
    let uid = doc.snapshot().tracks().find(|t| t.name == "Point").unwrap().uid;
    delete_first_sample(&mut doc, uid);
    version = save_in_place(&mut doc, &path, &version);
    let (reopened, _) = open_at(&path);
    assert!(reopened.snapshot().tracks().any(|t| t.name == "Point"));
    assert!(reopened.snapshot().definition_groups().unwrap().iter().any(|g| g.name == "Extra"));
    let _ = version;
}

#[test]
fn ordinary_save_twice_after_undo_of_rename() {
    let (_dir, path) = ordinary_fixture("ordinary_undo_rename", &crate::sample_tak::sample_tak_for_definitions());
    let (mut doc, mut version) = open_at(&path);
    let patch = rename_definition(&mut doc, LabelKey { parent: [90; 16], slot: 1 }, "Left");
    version = save_in_place(&mut doc, &path, &version);
    doc.apply(&patch, false).unwrap();
    delete_first_sample(&mut doc, [1; 16]);
    version = save_in_place(&mut doc, &path, &version);
    let (reopened, _) = open_at(&path);
    assert_eq!(reopened.snapshot().track(&[1; 16]).unwrap().name, "A");
    assert_eq!(reopened.snapshot().label(&LabelKey { parent: [90; 16], slot: 1 }).unwrap().name, "A");
    let _ = version;
}

#[test]
fn ordinary_save_twice_with_reconstruct_before_rename() {
    let case = case("reconstruct_before_rename", 1);
    let (mut doc, rescue, mut version) = open(&case);
    let creation = rescue.creation().clone();
    let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let streams = rescue.creation().clone();
    let source = [51; 16];
    let request = LabelRequest { source, target: LabelKey { parent: GROUP, slot: 0 }, current_frame: 0,
        scope: LabelScope::default(), backward: false, forward: true, increment: false,
        visible_labels: vec![], selection: selection(source) };
    let label = LabelEditor::with_creation_streams(&streams).label(&doc.snapshot(), &request).unwrap().unwrap();
    doc.apply(&label, true).unwrap();
    rename_definition(&mut doc, LabelKey { parent: GROUP, slot: 0 }, "LEFT");
    version = save_in_place(&mut doc, &case.open_takm, &version);
    let uid = doc.snapshot().tracks().find(|t| t.name == "LEFT").unwrap().uid;
    delete_first_sample(&mut doc, uid);
    version = save_in_place(&mut doc, &case.open_takm, &version);
    let (reopened, _) = open_at(&case.open_takm);
    assert_eq!(reopened.snapshot().label(&LabelKey { parent: GROUP, slot: 0 }).unwrap().name, "LEFT");
    assert_eq!(reopened.snapshot().track(&uid).unwrap().name, "LEFT");
    let _ = version;
}

#[test]
fn ordinary_save_twice_with_reconstruct_after_rename() {
    let case = case("reconstruct_after_rename", 1);
    let (mut doc, rescue, mut version) = open(&case);
    let creation = rescue.creation().clone();
    rename_definition(&mut doc, LabelKey { parent: GROUP, slot: 0 }, "LEFT");
    let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
    doc.apply(&patch, true).unwrap();
    version = save_in_place(&mut doc, &case.open_takm, &version);
    let uid = doc.snapshot().track_order()[0];
    delete_first_sample(&mut doc, uid);
    version = save_in_place(&mut doc, &case.open_takm, &version);
    let (reopened, _) = open_at(&case.open_takm);
    assert_eq!(reopened.snapshot().label(&LabelKey { parent: GROUP, slot: 0 }).unwrap().name, "LEFT");
    let _ = version;
}

#[test]
fn in_memory_source_undo_redo_save_reopen() {
    for layout in [1, 2] {
        let case = case("reconstruct_memory", layout);
        let (mut doc, rescue, mut version) = open(&case);
        let creation = rescue.creation().clone();
        let before = doc.snapshot();
        let input = ReconstructInput {
            first_frame: 0, last_frame: 19, frame_rate: Some(100.0),
            tracks: vec![
                ReconstructTrack { number: Some("5".into()), uid: Some([50; 16]),
                    frames: vec![2, 3, 4],
                    positions: vec![[1.0, 2.0, 3.0], [1.5, 2.5, 3.5], [2.0, 3.0, 4.0]] },
                ReconstructTrack { number: None, uid: Some([51; 16]),
                    frames: vec![0, 1],
                    positions: vec![[4.0, 5.0, 6.0], [4.5, 5.5, 6.5]] },
            ],
        };
        let patch = reconstruct(&doc.snapshot(), &input, &creation, &atomic_bool(false)).unwrap().patch.unwrap();
        doc.apply(&patch, true).unwrap();
        let after = doc.snapshot();
        assert_eq!(after.track_order(), &[[50; 16], [51; 16]], "layout {layout}");
        assert_eq!(after.track(&[50; 16]).unwrap().name, "Unlabeled 5");
        assert_eq!(after.track(&[51; 16]).unwrap().name, "Unlabeled 1");
        doc.apply(&patch, false).unwrap();
        assert_eq!(doc.snapshot().track_order(), before.track_order(), "layout {layout}: undo");
        doc.apply(&patch, true).unwrap();
        version = save_in_place(&mut doc, &case.open_takm, &version);
        let (prepared, _) = PreparedInput::read_from_path(&case.open_takm).unwrap();
        let mut reopened = EditDocument::unloaded(case.open_takm.clone());
        reopened.install_prepared(reopened.revision(), prepared).unwrap();
        let reopened = reopened.snapshot();
        assert_eq!(reopened.track_order(), after.track_order(), "layout {layout}: reopen");
        for uid in after.track_order() {
            let a = reopened.track(uid).unwrap();
            let b = after.track(uid).unwrap();
            assert_eq!(a.name, b.name, "layout {layout}: name");
            assert_eq!(a.label, b.label, "layout {layout}: label");
            assert_eq!(a.samples, b.samples, "layout {layout}: samples");
            assert_eq!(a.records.node, b.records.node, "layout {layout}: node");
        }
        let _ = version;
    }
}

#[test]
fn unapplied_creation_does_not_let_a_foreign_track_through() {
    let case = case("reconstruct_foreign", 1);
    let (mut doc, rescue, _) = open(&case);
    let creation = rescue.creation().clone();
    let before = doc.snapshot();
    let source = before.tracks().find(|track| track.label.is_none()).unwrap().uid;
    let frame = before.track(&source).unwrap().samples[0].frame();
    let request = LabelRequest { source, target: LabelKey { parent: GROUP, slot: 2 }, current_frame: frame,
        scope: LabelScope::default(), backward: false, forward: true, increment: false,
        visible_labels: vec![], selection: selection(source) };
    let prepared = LabelEditor::with_creation_streams(&creation).add_additional(&before, &request, "TEMP").unwrap();
    let created = prepared.changes.iter().find(|change| change.before.is_none()).unwrap().uid;
    assert!(!before.created_uids().contains(&created), "prepare alone must not register a created uid");
    let raw = source_data(&case.open_takm).unwrap();
    let stream = |name: &str| raw.streams.iter().find(|s| s.name == name).unwrap().bytes.clone();
    let (foreign_nodes, foreign_channels) = serialize_markers(&prepared.after_snapshot(), &stream("Nodes.dat"), &stream("Channels.dat")).unwrap();
    let patch = reconstruct_raw(&doc, &case.raw_tak, &creation).patch.unwrap();
    doc.apply(&patch, true).unwrap();
    assert_eq!(serialize_markers(&doc.snapshot(), &foreign_nodes, &foreign_channels).unwrap_err(), EditError::FileChangedOnDisk);
}
