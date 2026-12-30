use super::*;
use super::fixture::{self, ASSET, GROUP, RAW_GROUP};
use crate::edit::delete::{delete_samples, DeleteRequest};
use crate::edit::fill::{FillMethod, FillRequest, NumericalFill};
use crate::edit::label::{CreationStreams, LabelEditor, LabelRequest, LabelScope};
use crate::edit::{DefinitionEdit, EditDocument, EditSelection, LabelKey, RawSample};
use crate::test_support::TempDir;
use std::sync::atomic::AtomicBool;

fn raw_tracks() -> Vec<fixture::Track> {
    let special = |f: u32| -> RawSample {
        if f == 0 { RawSample::new(0, [f32::from_bits(0x7fc0_1234), -0.0, 1.5]) }
        else { RawSample::new(f, [0.25 + f as f32 * 0.01, -0.5, 2.0]) }
    };
    vec![
        fixture::track("Unlabeled 5", 50, None, 0, vec![
            RawSample::new(2, [1.0, 2.0, 3.0]), RawSample::new(3, [1.0, 2.0, 3.0]),
            RawSample::new(4, [1.0, 2.0, 3.0]), RawSample::new(5, [1.0, 2.0, 3.0]),
            RawSample::new(25, [9.0, 9.0, 9.0]),
        ]),
        fixture::track("LASI", 51, Some(RAW_GROUP), 0, (0..=29).map(special).collect()),
        fixture::track("FKA-LASI", 52, None, 0, fixture::frames(0..=29, 4.0)),
        fixture::track("Active 256", 53, None, 0, fixture::frames(0..=29, 5.0)),
        fixture::track("Unlabeled 001", 54, None, 0, fixture::frames(0..=29, 6.0)),
        fixture::track("RASI", 55, Some(RAW_GROUP), 1, fixture::frames(5..=29, 7.0)),
        fixture::track("Unlabeled 99", 56, None, 0, vec![]),
        fixture::track("C7", 57, Some(ASSET), 3, fixture::frames(0..=29, 8.0)),
    ]
}

fn open_tracks() -> Vec<fixture::Track> {
    vec![
        fixture::track("LASI", 100, Some(ASSET), 1, fixture::frames(0..=19, 10.0)),
        fixture::track("OLD1", 101, Some(GROUP), 0, fixture::frames(0..=19, 20.0)),
        fixture::track("Unlabeled 7", 102, None, 0, fixture::frames(0..=19, 30.0)),
        fixture::track("FKA-OLD1", 103, None, 0, fixture::frames(0..=19, 40.0)),
        fixture::track("Active 256", 104, None, 0, fixture::frames(0..=19, 50.0)),
    ]
}

fn write_pair(dir: &TempDir, raw_fps: f64, raw_start: u32, raw_end: u32, raw_tracks: &[fixture::Track]) -> (std::path::PathBuf, std::path::PathBuf) {
    let open = dir.join("open.tak");
    let raw = dir.join("raw.tak");
    fixture::write(&open, &fixture::build_tak(100.0, 0, 19, true,
        &[("OpenSet", GROUP, &[("OLD1", 1), ("OLD2", 2)])], &open_tracks(), true));
    fixture::write(&raw, &fixture::build_tak(raw_fps, raw_start, raw_end, true,
        &[("RawSet", RAW_GROUP, &[("LASI", 1), ("RASI", 2)])], raw_tracks, false));
    (open, raw)
}

fn open_doc(open: &std::path::Path) -> EditDocument {
    let (doc, _, _) = fixture::open_document(open);
    doc
}

fn raw_input(path: &std::path::Path) -> ReconstructInput {
    read_reconstruct_input(path, &AtomicBool::new(false)).unwrap()
}

fn creation_streams(open: &std::path::Path) -> CreationStreams {
    CreationStreams::read_from_path(open).unwrap()
}

fn check_snapshot_tracks(snapshot: &DocumentSnapshot, expected: &[(u8, &str, u32, u32)]) {
    assert_eq!(snapshot.track_order().len(), expected.len());
    for (uid, (byte, name, first, last)) in snapshot.track_order().iter().zip(expected) {
        assert_eq!(uid, &[ *byte; 16 ]);
        let track = snapshot.track(uid).unwrap();
        assert_eq!(track.name, *name);
        assert_eq!(track.label, None);
        assert_eq!(track.samples.first().map(|s| s.frame()), Some(*first));
        assert_eq!(track.samples.last().map(|s| s.frame()), Some(*last));
    }
}

#[test]
fn reconstruct_replaces_all_tracks_and_undo_redo_restore() {
    let dir = TempDir::new("reconstruct_replace");
    let raw_tracks = raw_tracks();
    let (open_path, raw_path) = write_pair(&dir, 100.0, 0, 29, &raw_tracks);
    let raw_bytes = std::fs::read(&raw_path).unwrap();
    let mut doc = open_doc(&open_path);
    crate::edit::shift_first_sample(&mut doc, 1.5);
    let before = doc.snapshot();
    let before_revision = before.revision();
    let open_input = before.input().unwrap().clone();
    let creation = creation_streams(&open_path);
    let outcome = reconstruct(&doc.snapshot(), &raw_input(&raw_path), &creation, &AtomicBool::new(false)).unwrap();
    let patch = outcome.patch.expect("reconstruct changes the tracks");
    doc.apply(&patch, true).unwrap();
    let after = doc.snapshot();
    let expected = [(50, "Unlabeled 5", 2, 5), (51, "Unlabeled 1", 0, 19), (52, "Unlabeled 2", 0, 19),
        (53, "Unlabeled 3", 0, 19), (54, "Unlabeled 001", 0, 19), (55, "Unlabeled 4", 5, 19), (57, "Unlabeled 6", 0, 19)];
    check_snapshot_tracks(&after, &expected);
    for (byte, _, first, last) in expected {
        let uid = [byte; 16];
        let raw = raw_tracks.iter().find(|track| track.uid == byte).unwrap();
        let track = after.track(&uid).unwrap();
        let wanted: Vec<_> = raw.samples.iter().copied().filter(|s| (0..=19).contains(&s.frame())).collect();
        assert_eq!(track.samples.as_ref(), wanted.as_slice(), "raw {byte}");
        assert_eq!(wanted.first().unwrap().frame(), first);
        assert_eq!(wanted_last(&wanted), last);
    }
    assert_eq!(after.track(&[51; 16]).unwrap().samples[0].xyz()[0].to_bits(), 0x7fc0_1234);
    assert_eq!(after.track(&[51; 16]).unwrap().samples[0].xyz()[1].to_bits(), (-0.0f32).to_bits());
    assert!(after.track(&[56; 16]).is_none(), "a raw track without samples is left out");
    assert_eq!(after.input().unwrap().tracks, open_input.tracks, "original input stays for creation proofs");
    assert_eq!(after.labels().count(), before.labels().count());
    for label in before.labels() { assert_eq!(after.label(&label.key), Some(label)); }
    assert_eq!(after.definition_groups().unwrap().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["OpenSet"]);
    assert!(doc.is_dirty());
    assert_eq!(std::fs::read(&raw_path).unwrap(), raw_bytes, "raw file is only read");

    doc.apply(&patch, false).unwrap();
    let undone = doc.snapshot();
    assert_eq!(undone.revision(), before_revision);
    assert_eq!(undone.track_order(), before.track_order());
    for uid in before.track_order() {
        assert_eq!(undone.track(uid), before.track(uid), "track {uid:?}");
    }
    doc.apply(&patch, true).unwrap();
    assert_eq!(doc.snapshot().track_order(), after.track_order());
    for uid in after.track_order() {
        assert_eq!(doc.snapshot().track(uid), after.track(uid));
    }

    let again = reconstruct(&doc.snapshot(), &raw_input(&raw_path), &creation, &AtomicBool::new(false)).unwrap();
    assert!(again.patch.is_none(), "a second run changes nothing");
    assert!(again.result.message.contains("바꿀 내용이 없어요"), "{}", again.result.message);
    assert_eq!(doc.snapshot().revision(), after.revision());
    doc.apply(&patch, false).unwrap();
    assert_eq!(doc.snapshot().revision(), before_revision);
}

fn wanted_last(samples: &[RawSample]) -> u32 { samples.last().unwrap().frame() }

#[test]
fn reconstruct_refusals_leave_document_unchanged() {
    let dir = TempDir::new("reconstruct_refuse");
    let (open_path, raw_path) = write_pair(&dir, 100.0, 0, 29, &raw_tracks());
    let doc = open_doc(&open_path);
    let before = doc.snapshot();
    let revision = doc.revision();
    let unchanged = |doc: &EditDocument| {
        assert_eq!(doc.revision(), revision);
        assert!(!doc.is_dirty());
        assert_eq!(doc.snapshot().track_order(), before.track_order());
    };
    let creation = creation_streams(&open_path);
    let input = raw_input(&raw_path);
    let unloaded = EditDocument::unloaded(open_path.clone());
    assert_eq!(reconstruct(&unloaded.snapshot(), &input, &creation, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::NotLoaded);
    let not_raw = dir.join("raw.takm");
    fixture::write(&not_raw, b"not a raw tak");
    assert_eq!(read_reconstruct_input(&not_raw, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::NotRawTak);
    let missing = dir.join("missing.tak");
    assert!(matches!(read_reconstruct_input(&missing, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::RawRead(_)));
    let slow = dir.join("slow.tak");
    fixture::write(&slow, &fixture::build_tak(50.0, 0, 29, true, &[], &raw_tracks(), false));
    assert_eq!(reconstruct(&before, &raw_input(&slow), &creation, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::FrameRateDiffers);
    let far = dir.join("far.tak");
    let far_tracks = vec![fixture::track("Far", 50, None, 0, fixture::frames(100..=110, 1.0))];
    fixture::write(&far, &fixture::build_tak(100.0, 100, 110, false, &[], &far_tracks, false));
    assert_eq!(reconstruct(&before, &raw_input(&far), &creation, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::NoCommonFrames);
    let broken = dir.join("broken.tak");
    fixture::write(&broken, &fixture::corrupt_marker_trailer(&std::fs::read(&raw_path).unwrap()));
    assert_eq!(read_reconstruct_input(&broken, &AtomicBool::new(false)).unwrap_err(), ReconstructRefusal::UnverifiedRawMarkers(1));
    assert_eq!(reconstruct(&before, &input, &creation, &AtomicBool::new(true)).unwrap_err(), ReconstructRefusal::Cancelled);
    unchanged(&doc);
}

#[test]
fn every_refusal_has_words_for_a_person() {
    for refusal in [ReconstructRefusal::NotLoaded, ReconstructRefusal::NotRawTak,
        ReconstructRefusal::UnsupportedOpen, ReconstructRefusal::FrameRateUnknown,
        ReconstructRefusal::FrameRateDiffers, ReconstructRefusal::NoCommonFrames,
        ReconstructRefusal::UnsupportedRawLayout, ReconstructRefusal::UnverifiedRawMarkers(2),
        ReconstructRefusal::RawRead("detail".into()), ReconstructRefusal::Cancelled,
        ReconstructRefusal::TrackLengthsDiffer, ReconstructRefusal::FramesNotRising,
        ReconstructRefusal::NonFinitePosition, ReconstructRefusal::NoTracks,
        ReconstructRefusal::InvalidUnlabeledNumber] {
        let words = refusal.to_string();
        let ends = if matches!(refusal, ReconstructRefusal::RawRead(_)) { words.ends_with(')') } else { words.ends_with("요.") };
        assert!(ends && !words.contains(&format!("{refusal:?}")), "{refusal:?}: {words}");
    }
}

#[test]
fn edits_after_reconstruct_work_like_a_fresh_file() {
    let dir = TempDir::new("reconstruct_edits");
    let (open_path, raw_path) = write_pair(&dir, 100.0, 0, 29, &raw_tracks());
    let mut doc = open_doc(&open_path);
    let creation = creation_streams(&open_path);
    let patch = reconstruct(&doc.snapshot(), &raw_input(&raw_path), &creation, &AtomicBool::new(false)).unwrap().patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let streams = CreationStreams::read_from_path(&open_path).unwrap();
    let selection = |uid| {
        let mut s = EditSelection::default();
        s.selected.insert(uid);
        s.order.push(uid);
        s.primary = Some(uid);
        s
    };
    // Label a raw free track into an open declaration.
    let source = [51; 16];
    let samples_before = doc.snapshot().track(&source).unwrap().samples.clone();
    let request = LabelRequest { source, target: LabelKey { parent: GROUP, slot: 0 }, current_frame: 0,
        scope: LabelScope::default(), backward: false, forward: true, increment: false,
        visible_labels: vec![], selection: selection(source) };
    let label = LabelEditor::with_creation_streams(&streams).label(&doc.snapshot(), &request).unwrap().unwrap();
    doc.apply(&label, true).unwrap();
    let named = doc.snapshot().tracks().find(|t| t.name == "OLD1").unwrap().clone();
    assert_eq!(named.label, Some(LabelKey { parent: GROUP, slot: 0 }));
    assert_eq!(named.samples, samples_before);
    assert!(doc.snapshot().track(&source).unwrap().samples.is_empty());
    doc.apply(&label, false).unwrap();
    assert_eq!(doc.snapshot().track(&source).unwrap().samples, samples_before);
    assert!(doc.snapshot().tracks().all(|t| t.name != "OLD1"));
    doc.apply(&label, true).unwrap();
    // Delete and fill on a raw track.
    let del = delete_samples(&doc.snapshot(), &DeleteRequest { selection: selection([52; 16]), range: Some((5, 5)), current_frame: 5 })
        .unwrap().patch.unwrap();
    doc.apply(&del, true).unwrap();
    assert!(doc.snapshot().track(&[52; 16]).unwrap().samples.iter().all(|s| s.frame() != 5));
    let fill = NumericalFill.fill_detailed(&doc.snapshot(), &FillRequest {
        method: FillMethod::Linear, targets: vec![[52; 16]], range: (0, 19), max_gap: 5,
        selection: selection([52; 16]),
    }).unwrap().patch.unwrap();
    doc.apply(&fill, true).unwrap();
    let frames: Vec<_> = doc.snapshot().track(&[52; 16]).unwrap().samples.iter().map(|s| s.frame()).collect();
    assert_eq!(frames, (0..=19).collect::<Vec<_>>());
    // Add an additional marker to an open set.
    let add = LabelEditor::with_creation_streams(&streams).add_additional(&doc.snapshot(), &LabelRequest {
        source: [53; 16], target: LabelKey { parent: GROUP, slot: 2 }, current_frame: 0,
        scope: LabelScope::default(), backward: false, forward: true, increment: false,
        visible_labels: vec![], selection: selection([53; 16]),
    }, "NEW").unwrap();
    doc.apply(&add, true).unwrap();
    let added = doc.snapshot().tracks().find(|t| t.name == "NEW").unwrap().clone();
    assert_eq!(added.label, Some(LabelKey { parent: GROUP, slot: 2 }));
    // Rename a set label after reconstruct.
    let rename = doc.snapshot().edit_definition(LabelKey { parent: GROUP, slot: 0 },
        DefinitionEdit::Rename("LEFT".into()), EditSelection::default()).unwrap();
    doc.apply(&rename, true).unwrap();
    assert!(doc.snapshot().tracks().any(|t| t.name == "LEFT"));
    assert_eq!(doc.snapshot().label(&LabelKey { parent: GROUP, slot: 0 }).unwrap().name, "LEFT");
}

fn one_track_input(frames: Vec<u32>, positions: Vec<[f32; 3]>) -> ReconstructInput {
    ReconstructInput {
        first_frame: 0, last_frame: 19, frame_rate: Some(100.0),
        tracks: vec![ReconstructTrack { number: Some("1".into()), uid: Some([50; 16]), frames, positions }],
    }
}

#[test]
fn bad_in_memory_input_is_refused_and_changes_nothing() {
    let dir = TempDir::new("reconstruct_bad_input");
    let (open_path, _) = write_pair(&dir, 100.0, 0, 29, &raw_tracks());
    let doc = open_doc(&open_path);
    let before = doc.snapshot();
    let creation = creation_streams(&open_path);
    let check = |input: ReconstructInput, expected: ReconstructRefusal| {
        assert_eq!(reconstruct(&before, &input, &creation, &AtomicBool::new(false)).unwrap_err(), expected);
    };
    check(one_track_input(vec![0, 1], vec![[0.0; 3]]), ReconstructRefusal::TrackLengthsDiffer);
    check(one_track_input(vec![1, 0], vec![[0.0; 3], [0.0; 3]]), ReconstructRefusal::FramesNotRising);
    check(one_track_input(vec![0], vec![[f32::INFINITY, 0.0, 0.0]]), ReconstructRefusal::NonFinitePosition);
    let mut no_tracks = one_track_input(vec![], vec![]);
    no_tracks.tracks.clear();
    check(no_tracks, ReconstructRefusal::NoTracks);
    let mut far = one_track_input(vec![100, 101], vec![[0.0; 3], [0.0; 3]]);
    far.first_frame = 100;
    far.last_frame = 110;
    check(far, ReconstructRefusal::NoCommonFrames);
    let mut slow = one_track_input(vec![0], vec![[0.0; 3]]);
    slow.frame_rate = Some(50.0);
    check(slow, ReconstructRefusal::FrameRateDiffers);
    let mut bad_number = one_track_input(vec![0], vec![[0.0; 3]]);
    bad_number.tracks[0].number = Some("x".into());
    check(bad_number, ReconstructRefusal::InvalidUnlabeledNumber);
    assert_eq!(doc.revision(), before.revision());
    assert!(!doc.is_dirty());
    assert_eq!(doc.snapshot().track_order(), before.track_order());
}

#[test]
fn tracks_without_number_or_uid_get_free_ones() {
    let dir = TempDir::new("reconstruct_free");
    let (open_path, _) = write_pair(&dir, 100.0, 0, 29, &raw_tracks());
    let mut doc = open_doc(&open_path);
    let creation = creation_streams(&open_path);
    let before = doc.snapshot();
    let input = ReconstructInput {
        first_frame: 0, last_frame: 19, frame_rate: Some(100.0),
        tracks: vec![
            ReconstructTrack { number: None, uid: None, frames: vec![0, 1, 2],
                positions: vec![[1.0, 2.0, 3.0], [1.5, 2.5, 3.5], [2.0, 3.0, 4.0]] },
            ReconstructTrack { number: None, uid: None, frames: vec![5, 6],
                positions: vec![[4.0, 5.0, 6.0], [4.5, 5.5, 6.5]] },
        ],
    };
    let patch = reconstruct(&doc.snapshot(), &input, &creation, &AtomicBool::new(false)).unwrap().patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let after = doc.snapshot();
    assert_eq!(after.track_order().len(), 2);
    for (index, uid) in after.track_order().iter().enumerate() {
        assert_ne!(*uid, [0; 16]);
        assert!(before.track_order().iter().all(|old| old != uid));
        let track = after.track(uid).unwrap();
        assert_eq!(track.name, format!("Unlabeled {}", index + 1));
        assert_eq!(track.label, None);
        assert!(crate::edit::label::strict_track(track).is_ok());
    }
    assert_ne!(after.track_order()[0], after.track_order()[1]);
    assert_eq!(after.track(&after.track_order()[0]).unwrap().samples[2].xyz(), [2.0, 3.0, 4.0]);
    assert_eq!(after.track(&after.track_order()[1]).unwrap().samples[0].frame(), 5);
}

#[test]
fn two_sources_with_the_same_points_give_the_same_document() {
    let dir = TempDir::new("reconstruct_same_points");
    let raw_tracks = raw_tracks();
    let (open_path, raw_path) = write_pair(&dir, 100.0, 0, 29, &raw_tracks);
    let creation = creation_streams(&open_path);
    let from_file = raw_input(&raw_path);
    let tracks = raw_tracks.iter().map(|track| {
        let number = if track.parent.is_none() {
            track.name.strip_prefix("Unlabeled ")
                .filter(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
                .map(str::to_owned)
        } else {
            None
        };
        ReconstructTrack {
            number,
            uid: Some([track.uid; 16]),
            frames: track.samples.iter().map(|sample| sample.frame()).collect(),
            positions: track.samples.iter().map(|sample| sample.xyz()).collect(),
        }
    }).collect();
    let from_memory = ReconstructInput { first_frame: 0, last_frame: 29, frame_rate: Some(100.0), tracks };
    let mut first = open_doc(&open_path);
    let mut second = open_doc(&open_path);
    let a = reconstruct(&first.snapshot(), &from_file, &creation, &AtomicBool::new(false)).unwrap();
    let b = reconstruct(&second.snapshot(), &from_memory, &creation, &AtomicBool::new(false)).unwrap();
    first.apply(&a.patch.unwrap(), true).unwrap();
    second.apply(&b.patch.unwrap(), true).unwrap();
    let (left, right) = (first.snapshot(), second.snapshot());
    assert_eq!(left.track_order(), right.track_order());
    for uid in left.track_order() {
        assert_eq!(left.track(uid), right.track(uid), "track {uid:?}");
    }
    let groups = |snapshot: &DocumentSnapshot| snapshot.definition_groups().unwrap().into_iter()
        .map(|group| (group.uid, group.name, group.labels)).collect::<Vec<_>>();
    assert_eq!(groups(&left), groups(&right));
    assert_eq!(a.result.message, b.result.message);
}
