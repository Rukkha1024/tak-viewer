//! Compact profile conversion and marker saves.
use super::*;
use crate::edit::batch;
use crate::edit::label::CreationStreams;
use crate::edit::reconstruct::fixture;
use crate::edit::reconstruct::{reconstruct, ReconstructInput};
use crate::edit::rescue::Rescue;
use crate::edit::{EditDocument, LabelKey};
use crate::test_support::TempDir;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn cancel() -> AtomicBool { AtomicBool::new(false) }

fn open_doc(path: &Path) -> (EditDocument, FileVersion, Arc<CreationStreams>, Rescue) {
    let (prepared, version, rescue, _) = PreparedInput::read_local_edit_with_check(
        path, takm::canonical_target(path).unwrap(), false).unwrap();
    let mut doc = EditDocument::unloaded(path.to_path_buf());
    doc.install_prepared(doc.revision(), prepared).unwrap();
    let creation = rescue.creation().clone();
    (doc, version, creation, rescue)
}

fn save_in_place(doc: &mut EditDocument, path: &Path, expected: &FileVersion) -> FileVersion {
    let snapshot = doc.snapshot();
    let outcome = TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.into(), destination: path.into(),
        expected_source: expected.clone(), expected_destination: expected.clone(),
    }, &Records::File(&[]), &cancel()).unwrap();
    doc.mark_saved(&snapshot, outcome.destination.clone()).unwrap();
    outcome.version
}

fn compact_state(path: &Path) -> (crate::takm::compact::State, crate::takm::compact::Origin) {
    let bytes = std::fs::read(path).unwrap();
    let doc = crate::takm::compact::decode(&bytes).unwrap();
    (doc.first, doc.origin)
}

fn first_points(path: &Path) -> (ReconstructInput, takm::FirstPointsOrigin) {
    takm::first_points(path, &cancel()).unwrap().expect("compact first points")
}

fn fingerprint(state: &crate::takm::compact::State) -> [u8; 32] {
    crate::takm::compact::fingerprint(state).unwrap()
}

fn progress(path: &Path) -> Option<i64> {
    let file = File::open(path).unwrap();
    tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0
}

fn comment_ids(path: &Path) -> Vec<u64> {
    takm::read_comments(path).unwrap().events.iter().map(|e| e.id).collect()
}

fn with_progress(tak: Vec<u8>, value: i64) -> Vec<u8> {
    let c = tak::container::Container::parse(&tak).unwrap();
    let mut streams = Vec::new();
    for (name, entry) in c.streams().unwrap() {
        let mut bytes = c.read_stream(entry).unwrap();
        if name == "MetaData.dat" {
            bytes = tak::metadata::patch_progress(&bytes, None, Some(value)).unwrap();
        }
        streams.push((name, bytes));
    }
    let refs: Vec<(&str, Vec<u8>)> = streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    crate::sample_tak::cfb(&refs)
}

fn named_tak(frames: u32, gap: bool) -> Vec<u8> {
    let mut lasi = fixture::frames(0..=frames - 1, 10.0);
    if gap { lasi.retain(|s| !(5..=7).contains(&s.frame())); }
    let tracks = vec![
        fixture::track("LASI", 100, Some(fixture::ASSET), 1, lasi),
        fixture::track("OLD1", 101, Some(fixture::GROUP), 0, fixture::frames(0..=frames - 1, 20.0)),
        fixture::track("Unlabeled 7", 102, None, 0, fixture::frames(0..=frames - 1, 30.0)),
    ];
    let raw = fixture::build_tak(100.0, 0, frames - 1, true,
        &[("OpenSet", fixture::GROUP, &[("OLD1", 1), ("OLD2", 2)])], &tracks, true);
    with_progress(raw, 7)
}

fn with_comments(tak: &Path) {
    let mut text = comments::header_line().to_string();
    for id in [1u64, 2] {
        text.push_str(&comments::encode(&event(id, "kept".into())));
    }
    std::fs::write(comments::path_for(tak), text).unwrap();
}

fn convert_named(dir: &TempDir, frames: u32, gap: bool) -> PathBuf {
    let tak = dir.join("named.tak");
    std::fs::write(&tak, named_tak(frames, gap)).unwrap();
    with_comments(&tak);
    let out = takm::convert(&tak, Some(dir)).unwrap().out;
    let (_, origin) = first_points(&out);
    assert_eq!(origin, takm::FirstPointsOrigin::Imported);
    assert_eq!(progress(&out), Some(7));
    assert_eq!(comment_ids(&out), [1, 2]);
    out
}

fn state_bits(snapshot: &DocumentSnapshot) -> Vec<(crate::tak::Uid, String, Option<LabelKey>, Vec<u32>, Vec<[u32; 3]>)> {
    snapshot.track_order().iter().map(|uid| {
        let track = snapshot.track(uid).unwrap();
        (*uid, track.name.clone(), track.label, track.samples.iter().map(|s| s.frame()).collect(),
            track.samples.iter().map(|s| s.xyz().map(f32::to_bits)).collect())
    }).collect()
}

fn check_first_state(path: &Path, expected: &crate::takm::compact::State, expected_origin: crate::takm::compact::Origin, context: &str) {
    let (state, origin) = compact_state(path);
    assert_eq!(fingerprint(&state), fingerprint(expected), "{context}: first state");
    assert_eq!(origin, expected_origin, "{context}: origin");
}

fn check_first_input(input: &ReconstructInput, state: &crate::takm::compact::State, context: &str) {
    assert_eq!(input.tracks.len(), state.tracks.len(), "{context}: track count");
    for (input, track) in input.tracks.iter().zip(&state.tracks) {
        assert_eq!(input.frames, track.frames, "{context}: frames");
        assert_eq!(input.positions.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>(),
            track.xyz.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>(), "{context}: xyz");
    }
}

#[test]
fn convert_writes_compact_with_the_same_content_as_ordinary() {
    let dir = TempDir::new("compact_convert");
    let tak = dir.join("pair.tak");
    std::fs::write(&tak, crate::takm::v2::compact_pair_take(30)).unwrap();
    let made = takm::convert(&tak, Some(&dir)).unwrap();
    let bytes = std::fs::read(&made.out).unwrap();
    assert_eq!(made.takm_size, bytes.len() as u64);
    let doc = crate::takm::compact::decode(&bytes).unwrap();
    assert_eq!(doc.origin, crate::takm::compact::Origin::Imported);
    let (first, origin) = first_points(&made.out);
    assert_eq!(origin, takm::FirstPointsOrigin::Imported);
    let present = doc.present().unwrap();
    assert_eq!(fingerprint(&doc.first), fingerprint(&present));
    check_first_input(&first, &present, "convert");
    let file = File::open(&made.out).unwrap();
    let (fixed, tail, _) = takm::restore_for_write(&file, bytes.len() as u64).unwrap();
    let ordinary = dir.join("ordinary.takm");
    let written = takm::v2_write::archive(&mut File::create(&ordinary).unwrap(), &fixed, &tail).unwrap();
    assert!(made.takm_size < written.size, "compact {} ordinary {}", made.takm_size, written.size);
    let ordinary_file = File::open(&ordinary).unwrap();
    let (ofixed, otail, _) = takm::restore_for_write(&ordinary_file, written.size).unwrap();
    assert_eq!(ofixed, fixed);
    assert_eq!(otail, tail);
    assert_eq!(std::fs::read(&ordinary).unwrap().len() as u64, written.size);
    assert!(takm::verify_fixed(&made.out).is_ok());
    assert!(takm::matches_source(&made.out, &tak).unwrap());
}

#[test]
fn compact_edit_save_edit_save_reopen_keeps_first_points() {
    let dir = TempDir::new("compact_edit_save");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let original_fp = fingerprint(&original);
    let (mut doc, mut version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 1.0);
    version = save_in_place(&mut doc, &path, &version);
    check_first_state(&path, &original, origin, "first save");
    assert_eq!(progress(&path), Some(7));
    assert_eq!(comment_ids(&path), [1, 2]);
    crate::edit::shift_first_sample(&mut doc, 2.0);
    version = save_in_place(&mut doc, &path, &version);
    check_first_state(&path, &original, origin, "second save");
    let (reopened, _, _, _) = open_doc(&path);
    let saved = reopened.snapshot();
    let current = doc.snapshot();
    assert_eq!(state_bits(&saved), state_bits(&current));
    assert_eq!(progress(&path), Some(7));
    assert_eq!(comment_ids(&path), [1, 2]);
    assert_eq!(fingerprint(&compact_state(&path).0), original_fp);
    let _ = version;
}

#[test]
fn compact_undo_after_save_then_save_keeps_first_points() {
    let dir = TempDir::new("compact_undo_save");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, mut version, _creation, _rescue) = open_doc(&path);
    let before = doc.snapshot();
    let patch = crate::edit::shift_first_sample(&mut doc, 3.0);
    version = save_in_place(&mut doc, &path, &version);
    check_first_state(&path, &original, origin, "save before undo");
    doc.apply(&patch, false).unwrap();
    version = save_in_place(&mut doc, &path, &version);
    check_first_state(&path, &original, origin, "save after undo");
    let (reopened, _, _, _) = open_doc(&path);
    assert_eq!(state_bits(&reopened.snapshot()), state_bits(&before));
    assert_eq!(progress(&path), Some(7));
    assert_eq!(comment_ids(&path), [1, 2]);
    let _ = version;
}

#[test]
fn compact_edits_saved_then_reconstruct_restores_first_points_in_one_step() {
    let frames = 120u32;
    let cases = [
        ("smooth_all", r#"{"op":"smooth","tracks":"all"}"#.to_owned(), false),
        ("delete", format!(r#"{{"op":"delete","tracks":["LASI"],"range":[1,2]}}"#), false),
        ("fill", r#"{"op":"fill","tracks":["LASI"],"method":"linear"}"#.to_owned(), true),
        ("rename", r#"{"op":"rename","target":"OLD1","name":"LEFT"}"#.to_owned(), false),
        ("swap", r#"{"op":"exchange","tracks":["LASI","OLD1"]}"#.to_owned(), false),
        ("new_marker", r#"{"op":"add_additional","source":"Unlabeled 7","name":"NEWM","group":1}"#.to_owned(), false),
        ("removed_marker", format!(r#"{{"op":"delete","tracks":["OLD1"],"range":[0,{}]}}"#, frames - 1), false),
    ];
    for (name, row, gap) in cases {
        let dir = TempDir::new(&format!("compact_ops_{name}"));
        let path = convert_named(&dir, frames, gap);
        let (original, origin) = compact_state(&path);
        let original_fp = fingerprint(&original);
        let progress_before = progress(&path);
        let comments_before = comment_ids(&path);
        let (mut doc, mut version, creation, _rescue) = open_doc(&path);
        batch::apply_rows(&mut doc, format!("[{row}]").as_bytes(), &creation, 1.0).unwrap();
        version = save_in_place(&mut doc, &path, &version);
        check_first_state(&path, &original, origin, &format!("{name}: save"));
        assert_eq!(progress(&path), progress_before, "{name}: Progress");
        assert_eq!(comment_ids(&path), comments_before, "{name}: Comments");
        let (input, input_origin) = first_points(&path);
        assert_eq!(input_origin, takm::FirstPointsOrigin::Imported, "{name}: input origin");
        check_first_input(&input, &original, &format!("{name}: input"));
        let before = doc.snapshot();
        let outcome = reconstruct(&before, &input, &creation, &cancel()).unwrap();
        let patch = outcome.patch.unwrap_or_else(|| panic!("{name}: reconstruct changes"));
        doc.apply(&patch, true).unwrap();
        let after = doc.snapshot();
        let names: Vec<String> = after.track_order().iter().map(|uid| after.track(uid).unwrap().name.clone()).collect();
        assert!(names.iter().all(|n| n.starts_with("Unlabeled ")), "{name}: names {names:?}");
        assert_eq!(after.track_order().len(), original.tracks.len(), "{name}: track count");
        for (uid, track) in after.track_order().iter().zip(&original.tracks) {
            let now = after.track(uid).unwrap();
            assert_eq!(Some(*uid), track.uid, "{name}: uid");
            assert_eq!(now.samples.iter().map(|s| s.frame()).collect::<Vec<_>>(), track.frames, "{name}: frames");
            assert_eq!(now.samples.iter().map(|s| s.xyz().map(f32::to_bits)).collect::<Vec<_>>(),
                track.xyz.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>(), "{name}: xyz");
        }
        doc.apply(&patch, false).unwrap();
        assert_eq!(state_bits(&doc.snapshot()), state_bits(&before), "{name}: one undo");
        doc.apply(&patch, true).unwrap();
        version = save_in_place(&mut doc, &path, &version);
        check_first_state(&path, &original, origin, &format!("{name}: save after reconstruct"));
        assert_eq!(progress(&path), progress_before, "{name}: Progress after reconstruct");
        assert_eq!(comment_ids(&path), comments_before, "{name}: Comments after reconstruct");
        let (again, _) = first_points(&path);
        check_first_input(&again, &original, &format!("{name}: first points after reconstruct"));
        assert_eq!(fingerprint(&compact_state(&path).0), original_fp);
        let _ = version;
    }
}

#[test]
fn compact_save_as_keeps_compact_and_first_points() {
    let dir = TempDir::new("compact_save_as");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 1.5);
    let copy = dir.join("copy.takm");
    let snapshot = doc.snapshot();
    TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.clone(), destination: copy.clone(),
        expected_source: version, expected_destination: FileVersion::vacant(&copy).unwrap(),
    }, &Records::File(&[]), &cancel()).unwrap();
    check_first_state(&copy, &original, origin, "save as compact");
    assert_eq!(progress(&copy), Some(7));
    assert_eq!(comment_ids(&copy), [1, 2]);
    // An ordinary file stays ordinary on Save As.
    let tak = dir.join("opaque.tak");
    std::fs::write(&tak, crate::sample_tak::sample_tak()).unwrap();
    let ordinary = takm::convert(&tak, Some(&dir)).unwrap().out;
    assert!(takm::first_points(&ordinary, &cancel()).unwrap().is_none());
    let (mut odoc, over, _creation, _rescue) = open_doc(&ordinary);
    crate::edit::shift_first_sample(&mut odoc, 1.0);
    let ocopy = dir.join("ordinary_copy.takm");
    let osnap = odoc.snapshot();
    TakmSave.save_cancellable(SaveRequest {
        snapshot: osnap, source: ordinary.clone(), destination: ocopy.clone(),
        expected_source: over, expected_destination: FileVersion::vacant(&ocopy).unwrap(),
    }, &Records::File(&[]), &cancel()).unwrap();
    assert!(takm::first_points(&ocopy, &cancel()).unwrap().is_none());
    assert!(crate::takm::compact::decode(&std::fs::read(&ocopy).unwrap()).is_err());
    // Save As from a .tak converts through the same decision.
    let from_tak = dir.join("from_tak.tak");
    std::fs::write(&from_tak, named_tak(120, false)).unwrap();
    let (mut tdoc, tver, _creation, _rescue) = open_doc(&from_tak);
    crate::edit::shift_first_sample(&mut tdoc, 0.5);
    let tout = dir.join("from_tak.takm");
    let tsnap = tdoc.snapshot();
    TakmSave.save_cancellable(SaveRequest {
        snapshot: tsnap, source: from_tak.clone(), destination: tout.clone(),
        expected_source: tver, expected_destination: FileVersion::vacant(&tout).unwrap(),
    }, &Records::File(&[]), &cancel()).unwrap();
    let (tfirst, torigin) = first_points(&tout);
    assert_eq!(torigin, takm::FirstPointsOrigin::Imported);
    assert_eq!(tfirst.tracks.len(), 3);
}

#[test]
fn compact_save_conflict_keeps_edits_and_file() {
    let dir = TempDir::new("compact_conflict");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, version, _creation, rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 1.0);
    let other = dir.join("other.takm");
    std::fs::copy(&path, &other).unwrap();
    let (mut odoc, over, _creation, _rescue) = open_doc(&other);
    crate::edit::shift_first_sample(&mut odoc, 9.0);
    let osnap = odoc.snapshot();
    TakmSave.save_cancellable(SaveRequest {
        snapshot: osnap, source: other.clone(), destination: other.clone(),
        expected_source: over.clone(), expected_destination: over,
    }, &Records::File(&[]), &cancel()).unwrap();
    let theirs = std::fs::read(&other).unwrap();
    std::fs::write(&path, &theirs).unwrap();
    let before = doc.snapshot();
    let result = TakmSave.save_cancellable(SaveRequest {
        snapshot: before.clone(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version.clone(),
    }, &Records::File(&[]), &cancel());
    assert_eq!(result.unwrap_err(), EditError::FileChangedOnDisk);
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    assert!(doc.is_dirty());
    // Rescue from memory keeps the compact form and its first points.
    let out = dir.join("rescued.takm");
    let parsed = takm::read_comments(&path).unwrap();
    let comments = parsed.comments();
    let shown = comments.list();
    let snap = doc.snapshot();
    TakmSave.save_cancellable(SaveRequest {
        snapshot: snap, source: path.clone(), destination: out.clone(),
        expected_source: version, expected_destination: FileVersion::vacant(&out).unwrap(),
    }, &Records::Memory(&rescue, &shown), &cancel()).unwrap();
    check_first_state(&out, &original, origin, "conflict rescue");
    assert_eq!(progress(&out), Some(7));
    assert_eq!(comment_ids(&out), [1, 2]);
}

#[test]
fn compact_save_fails_whole_at_every_replacement_step() {
    let stages = ["before_write", "during_write", "before_sync", "after_write", "after_validate", "before_replace", "after_replace"];
    for stage in stages {
        let dir = TempDir::new(&format!("compact_fail_{stage}"));
        let path = convert_named(&dir, 120, false);
        let (original, origin) = compact_state(&path);
        let before = std::fs::read(&path).unwrap();
        let (mut doc, version, _creation, _rescue) = open_doc(&path);
        crate::edit::shift_first_sample(&mut doc, 2.0);
        let request = SaveRequest {
            snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version,
        };
        let result = save_inner(request, &Records::File(&[]), |at| {
            if at == stage { Err(error(std::io::Error::from_raw_os_error(28))) } else { Ok(()) }
        });
        assert!(result.is_err(), "{stage}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{stage}: bytes");
        assert!(takm::verify_fixed(&path).is_ok(), "{stage}: valid");
        check_first_state(&path, &original, origin, stage);
        assert!(doc.is_dirty(), "{stage}: edits kept");
    }
    // Linux /dev/full exercises a real full-disk error at write and sync.
    #[cfg(target_os = "linux")]
    for stage in ["during_write", "before_sync", "after_replace"] {
        let dir = TempDir::new(&format!("compact_full_{stage}"));
        let path = convert_named(&dir, 120, false);
        let (original, origin) = compact_state(&path);
        let before = std::fs::read(&path).unwrap();
        let (mut doc, version, _creation, _rescue) = open_doc(&path);
        crate::edit::shift_first_sample(&mut doc, 2.0);
        let request = SaveRequest {
            snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version,
        };
        let result = save_inner(request, &Records::File(&[]), |at| {
            if at != stage { return Ok(()); }
            let full = OpenOptions::new().write(true).open("/dev/full").unwrap()
                .write_all(&[1]).unwrap_err();
            Err(error(full))
        });
        assert!(result.is_err(), "{stage}: full disk");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{stage}: bytes");
        check_first_state(&path, &original, origin, stage);
        assert!(doc.is_dirty());
    }
}

fn damage_first_points(path: &Path) {
    let fixed = takm::verify_fixed_seal(path).unwrap().0 as usize;
    let mut bytes = std::fs::read(path).unwrap();
    let at = bytes[..fixed].windows(8).position(|w| w == b"TAKMFP1\0").expect("first-points header");
    bytes[at + 8] ^= 1;
    let seal = Sha256::digest(&bytes[..fixed]);
    bytes[fixed + 512..fixed + 512 + 32].copy_from_slice(&seal);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn damaged_first_points_refuse_save_and_leave_the_file_unchanged() {
    let dir = TempDir::new("compact_damaged_first");
    let path = convert_named(&dir, 120, false);
    damage_first_points(&path);
    let before = std::fs::read(&path).unwrap();
    assert!(takm::verify_fixed(&path).is_ok(), "outer seal repaired");
    let (mut doc, version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 2.0);
    let snapshot = doc.snapshot();
    let result = TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version,
    }, &Records::File(&[]), &cancel());
    assert_eq!(result.unwrap_err().to_string(), FIRST_POINTS_UNSAVED);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(doc.is_dirty());
    assert_eq!(doc.snapshot().track(&snapshot.track_order()[0]).unwrap().samples,
        snapshot.track(&snapshot.track_order()[0]).unwrap().samples);
}

#[test]
fn saved_compact_copy_opens_with_the_part_two_reader() {
    let dir = TempDir::new("compact_reader");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 2.0);
    let version = save_in_place(&mut doc, &path, &version);
    let bytes = std::fs::read(&path).unwrap();
    let opened = crate::takm::compact::decode(&bytes).unwrap();
    assert_eq!(fingerprint(&opened.first), fingerprint(&original));
    assert_eq!(opened.origin, origin);
    let file = File::open(&path).unwrap();
    let archive = takm::v2::Archive::open(&file, bytes.len() as u64).unwrap();
    let (first, origin) = archive.compact_first_points(&cancel()).unwrap().unwrap();
    assert_eq!(fingerprint(&first), fingerprint(&original));
    assert_eq!(origin, takm::FirstPointsOrigin::Imported);
    let _ = version;
}


#[test]
fn compact_save_keeps_existing_action_rows_and_first_points() {
    let dir = TempDir::new("compact_action_rows");
    let tak = dir.join("named.tak");
    let raw = named_tak(120, false);
    std::fs::write(&tak, &raw).unwrap();
    let mut legacy = Vec::new();
    takm::write(&mut legacy, &raw, "named.tak", "test").unwrap();
    let hybrid_path = dir.join("hybrid.takm");
    takm::write_v2_from_v1(&mut File::create(&hybrid_path).unwrap(), &legacy).unwrap();
    let action = "@AR1,action,0000019abc1234560123456789abcdef0123456789abcdef,0,5000,end,zstd,3,45ced8db35428120508657ee4f080dbf14bba0f42d0ea27505e56f2bdab22534,KLUv/SADGQAAe30K,,";
    takm::append_lines(&hybrid_path, &[action.to_string()]).unwrap();
    let hybrid = std::fs::read(&hybrid_path).unwrap();
    let compact = crate::takm::v2::compact_from_hybrid(&hybrid, takm::FirstPointsOrigin::Imported).unwrap();
    let path = dir.join("compact.takm");
    std::fs::write(&path, compact).unwrap();
    let (original, origin) = compact_state(&path);
    let before_tail = takm::read_tail_text(&path).unwrap();
    assert!(before_tail.contains(action));
    let (mut doc, version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 2.0);
    save_in_place(&mut doc, &path, &version);
    check_first_state(&path, &original, origin, "action rows");
    assert_eq!(takm::read_tail_text(&path).unwrap(), before_tail);
    assert_eq!(progress(&path), Some(7));
}

#[test]
fn compact_queued_save_reuses_retained_archive_and_keeps_first_points() {
    let dir = TempDir::new("compact_queued");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, version, _creation, rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 1.0);
    let request = SaveRequest {
        snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version,
    };
    let mut hit = false;
    let (_, next) = save_verified(request, &Records::Prepared(&rescue, &[]), None, |stage| {
        if stage == "after_reuse" { hit = true; }
        Ok(())
    }).unwrap();
    assert!(hit, "compact queued save reuses the retained archive");
    check_first_state(&path, &original, origin, "queued save");
    assert_eq!(progress(&path), Some(7));
    assert_eq!(comment_ids(&path), [1, 2]);
    crate::edit::shift_first_sample(&mut doc, 1.0);
    let request = SaveRequest {
        snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
        expected_source: next.version().clone(), expected_destination: next.version().clone(),
    };
    save_verified(request, &Records::Prepared(&next, &[]), None, |_| Ok(())).unwrap();
    check_first_state(&path, &original, origin, "second queued save");
}

#[test]
fn compact_save_6000_frame_timing() {
    let dir = TempDir::new("compact_timing");
    let tak = dir.join("long.tak");
    let raw = named_tak(6000, false);
    std::fs::write(&tak, &raw).unwrap();
    let mut legacy = Vec::new();
    takm::write(&mut legacy, &raw, "long.tak", "test").unwrap();
    let old_path = dir.join("old.takm");
    takm::write_v2_from_v1(&mut File::create(&old_path).unwrap(), &legacy).unwrap();
    let new_path = takm::convert(&tak, Some(&dir)).unwrap().out;
    assert!(takm::first_points(&new_path, &cancel()).unwrap().is_some());
    let mut timings = [0.0f64; 2];
    for (index, path) in [&old_path, &new_path].into_iter().enumerate() {
        let (mut doc, version, _creation, _rescue) = open_doc(path);
        crate::edit::shift_first_sample(&mut doc, 1.0);
        let started = std::time::Instant::now();
        let _ = save_in_place(&mut doc, path, &version);
        timings[index] = started.elapsed().as_secs_f64() * 1e3;
    }
    eprintln!("{:.3} {:.3}", timings[0], timings[1]);
}

fn logical(path: &Path) -> (Vec<u8>, Vec<u8>) {
    let file = File::open(path).unwrap();
    let len = file.metadata().unwrap().len();
    let (fixed, tail, _) = takm::restore_for_write(&file, len).unwrap();
    (fixed, tail)
}

fn twin_pair(dir: &TempDir) -> (PathBuf, PathBuf) {
    let raw = named_tak(120, false);
    let legacy = dir.join("twin_legacy.takm");
    takm::write(&mut File::create(&legacy).unwrap(), &raw, "named.tak", "test").unwrap();
    let ordinary = dir.join("ordinary.takm");
    takm::write_v2_from_v1(&mut File::create(&ordinary).unwrap(), &std::fs::read(&legacy).unwrap()).unwrap();
    takm::append_events(&ordinary, &[event(1, "kept".into()), event(2, "둘째".into())]).unwrap();
    let hybrid = std::fs::read(&ordinary).unwrap();
    let compact = crate::takm::v2::compact_from_hybrid(&hybrid, takm::FirstPointsOrigin::Imported).unwrap();
    let compact_path = dir.join("compact.takm");
    std::fs::write(&compact_path, &compact).unwrap();
    (compact_path, ordinary)
}

fn check_unchanged_first(path: &Path, expected: &crate::takm::compact::State, origin: crate::takm::compact::Origin, context: &str) {
    check_first_state(path, expected, origin, context);
    let (input, now_origin) = first_points(path);
    let want = match origin {
        crate::takm::compact::Origin::Recorded => takm::FirstPointsOrigin::Recorded,
        crate::takm::compact::Origin::Imported => takm::FirstPointsOrigin::Imported,
        crate::takm::compact::Origin::Recomputed => panic!("{context}: recomputed origin"),
    };
    assert_eq!(now_origin, want, "{context}: input origin");
    check_first_input(&input, expected, context);
}

#[test]
fn compact_and_ordinary_twins_agree_after_each_write() {
    let dir = TempDir::new("compact_twins");
    let (compact_path, ordinary) = twin_pair(&dir);
    let (original, origin) = compact_state(&compact_path);
    let (mut cdoc, mut cver, _cc, _cr) = open_doc(&compact_path);
    let (mut odoc, mut over, _oc, _or) = open_doc(&ordinary);
    let check = |context: &str| {
        check_unchanged_first(&compact_path, &original, origin, context);
        assert_eq!(logical(&compact_path), logical(&ordinary), "{context}: reopened content");
    };
    // Comment event.
    takm::append_events(&compact_path, &[event(3, "same".into())]).unwrap();
    takm::append_events(&ordinary, &[event(3, "same".into())]).unwrap();
    check("comment");
    // Progress.
    save_progress(&compact_path, Some(7), Some(9), None, None).unwrap();
    save_progress(&ordinary, Some(7), Some(9), None, None).unwrap();
    cver = FileVersion::capture(&compact_path).unwrap();
    over = FileVersion::capture(&ordinary).unwrap();
    check("progress");
    assert_eq!((progress(&compact_path), progress(&ordinary)), (Some(9), Some(9)));
    // Marker save.
    crate::edit::shift_first_sample(&mut cdoc, 1.0);
    crate::edit::shift_first_sample(&mut odoc, 1.0);
    cver = save_in_place(&mut cdoc, &compact_path, &cver);
    over = save_in_place(&mut odoc, &ordinary, &over);
    check("marker save");
    // Recorded action and recording edit.
    let action = "@AR1,action,0000019abc1234560123456789abcdef0123456789abcdef,0,5000,end,zstd,3,45ced8db35428120508657ee4f080dbf14bba0f42d0ea27505e56f2bdab22534,KLUv/SADGQAAe30K,,";
    let id = "0000019abc1234560123456789abcdef0123456789abcdef";
    takm::append_lines(&compact_path, &[action.to_string()]).unwrap();
    takm::append_lines(&ordinary, &[action.to_string()]).unwrap();
    takm::actions::write_edits(&compact_path, id, 1, b"same-edit").unwrap();
    takm::actions::write_edits(&ordinary, id, 1, b"same-edit").unwrap();
    check("recording");
    // Remove the recording.
    remove_recordings(&compact_path, &[id.to_string()], None, false).unwrap();
    remove_recordings(&ordinary, &[id.to_string()], None, false).unwrap();
    check("removal");
    assert!(takm::actions::list(&compact_path).unwrap().is_empty());
    // Undo the marker save and save again.
    let c_patch = crate::edit::shift_first_sample(&mut cdoc, 1.0);
    let o_patch = crate::edit::shift_first_sample(&mut odoc, 1.0);
    cver = save_in_place(&mut cdoc, &compact_path, &cver);
    over = save_in_place(&mut odoc, &ordinary, &over);
    check("second marker save");
    cdoc.apply(&c_patch, false).unwrap();
    odoc.apply(&o_patch, false).unwrap();
    cver = save_in_place(&mut cdoc, &compact_path, &cver);
    over = save_in_place(&mut odoc, &ordinary, &over);
    check("undo");
    assert_eq!(comment_ids(&compact_path), [1, 2, 3]);
    assert_eq!(progress(&compact_path), Some(9));
    let _ = (cver, over);
}

#[test]
fn compact_mixed_chain_keeps_first_points() {
    let dir = TempDir::new("compact_chain");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let original_fp = fingerprint(&original);
    let (mut doc, mut version, creation, _rescue) = open_doc(&path);
    // Comment.
    takm::append_events(&path, &[event(3, "chain".into())]).unwrap();
    check_unchanged_first(&path, &original, origin, "chain comment");
    // Progress.
    save_progress(&path, Some(7), Some(9), None, None).unwrap();
    version = FileVersion::capture(&path).unwrap();
    check_unchanged_first(&path, &original, origin, "chain progress");
    // Marker save.
    crate::edit::shift_first_sample(&mut doc, 1.0);
    version = save_in_place(&mut doc, &path, &version);
    check_unchanged_first(&path, &original, origin, "chain marker save");
    // Recording.
    let mut recording = takm::actions::Recording::open(&path).unwrap();
    recording.append(0, 100, b"{\"kind\":\"a\"}\n").unwrap();
    recording.finish(1, 200, b"{\"kind\":\"stop\"}\n").unwrap();
    let id = recording.id().to_owned();
    drop(recording);
    assert_eq!(takm::actions::list(&path).unwrap().len(), 1);
    check_unchanged_first(&path, &original, origin, "chain recording");
    // Removal and its Undo (put the recording back).
    let done = remove_recordings(&path, &[id.clone()], None, false).unwrap();
    assert!(takm::actions::list(&path).unwrap().is_empty());
    check_unchanged_first(&path, &original, origin, "chain removal");
    restore_recordings(&path, &done, None).unwrap();
    assert_eq!(takm::actions::list(&path).unwrap().len(), 1);
    check_unchanged_first(&path, &original, origin, "chain removal undo");
    // Save the still edited markers, then reconstruct from the kept first points.
    version = save_in_place(&mut doc, &path, &version);
    check_unchanged_first(&path, &original, origin, "chain save");
    let (input, input_origin) = first_points(&path);
    assert_eq!(input_origin, takm::FirstPointsOrigin::Imported);
    let outcome = reconstruct(&doc.snapshot(), &input, &creation, &cancel()).unwrap();
    let rpatch = outcome.patch.expect("reconstruct changes");
    doc.apply(&rpatch, true).unwrap();
    version = save_in_place(&mut doc, &path, &version);
    check_unchanged_first(&path, &original, origin, "chain reconstruct save");
    assert_eq!(fingerprint(&compact_state(&path).0), original_fp);
    assert_eq!(progress(&path), Some(9));
    assert_eq!(comment_ids(&path), [1, 2, 3]);
    assert_eq!(takm::actions::list(&path).unwrap().len(), 1);
    let names: Vec<_> = doc.snapshot().track_order().iter()
        .map(|uid| doc.snapshot().track(uid).unwrap().name.clone()).collect();
    assert!(names.iter().all(|name| name.starts_with("Unlabeled ")), "{names:?}");
    // One more save keeps the same first points.
    crate::edit::shift_first_sample(&mut doc, 0.5);
    version = save_in_place(&mut doc, &path, &version);
    check_unchanged_first(&path, &original, origin, "chain final save");
    let _ = version;
}

#[test]
fn two_programs_writing_a_compact_file_serialize() {
    let dir = TempDir::new("compact_two_writers");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (p1, p2) = (path.clone(), path.clone());
    let (b1, b2) = (barrier.clone(), barrier.clone());
    let progress_writer = std::thread::spawn(move || {
        b1.wait();
        save_progress(&p1, Some(7), Some(4), None, None)
    });
    let comment_writer = std::thread::spawn(move || {
        b2.wait();
        takm::append_events(&p2, &[event(5, "parallel".into())])
    });
    progress_writer.join().unwrap().unwrap();
    comment_writer.join().unwrap().unwrap();
    assert_eq!(progress(&path), Some(4));
    assert_eq!(comment_ids(&path), [1, 2, 5]);
    check_unchanged_first(&path, &original, origin, "two writers");
    // Two Comment writers at once keep both events.
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let mut writers = Vec::new();
    for (id, text) in [(6u64, "left"), (7, "right")] {
        let (p, b) = (path.clone(), barrier.clone());
        writers.push(std::thread::spawn(move || {
            b.wait();
            takm::append_events(&p, &[event(id, text.into())])
        }));
    }
    for writer in writers { writer.join().unwrap().unwrap(); }
    let mut ids = comment_ids(&path);
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 5, 6, 7]);
    check_unchanged_first(&path, &original, origin, "two comment writers");
}

#[test]
fn compact_progress_failure_and_recording_removal_faults_leave_the_file_whole() {
    let dir = TempDir::new("compact_remove_fault");
    let path = dir.join("remove.takm");
    std::fs::write(&path, crate::takm::v2::compact_pair_archive(30)).unwrap();
    let (original, origin) = compact_state(&path);
    let before = std::fs::read(&path).unwrap();
    assert!(save_progress(&path, Some(999), Some(4), None, None).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before, "failed Progress keeps the old file");
    check_unchanged_first(&path, &original, origin, "failed progress");
    for n in 0..2 {
        let mut recording = takm::actions::Recording::open(&path).unwrap();
        recording.finish(0, 100 + n, b"{\"kind\":\"stop\"}\n").unwrap();
    }
    let ids: Vec<_> = takm::actions::list(&path).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids.len(), 2);
    check_unchanged_first(&path, &original, origin, "recordings before removal");
    let old = std::fs::read(&path).unwrap();
    let files_before: std::collections::HashSet<_> = std::fs::read_dir(dir.to_path_buf()).unwrap()
        .map(|e| e.unwrap().file_name()).collect();
    for step in ["planned", "created", "written", "checked", "replaced"] {
        std::fs::write(&path, &old).unwrap();
        let mut hit = false;
        let result = super::super::recordings::remove_with(&path, &ids[..1], None, false, &mut |here| {
            if here == step && !hit {
                hit = true;
                return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into());
            }
            Ok(())
        });
        match step {
            "replaced" => assert!(result.is_ok(), "a crash after replacement leaves the new file whole"),
            _ => {
                assert_eq!(result.err(), Some(Refused::DiskFull), "{step}");
                assert_eq!(std::fs::read(&path).unwrap(), old, "{step}: old file whole");
            }
        }
        let now: std::collections::HashSet<_> = std::fs::read_dir(dir.to_path_buf()).unwrap()
            .map(|e| e.unwrap().file_name()).collect();
        assert_eq!(now, files_before, "{step}: no temporary file left");
        check_unchanged_first(&path, &original, origin, &format!("removal fault {step}"));
    }
    // Removing and putting back on the compact file works and keeps first points.
    std::fs::write(&path, &old).unwrap();
    let done = remove_recordings(&path, &ids[..1], None, false).unwrap();
    assert_eq!(takm::actions::list(&path).unwrap().len(), 1);
    check_unchanged_first(&path, &original, origin, "removal");
    restore_recordings(&path, &done, None).unwrap();
    assert_eq!(takm::actions::list(&path).unwrap().len(), 2);
    check_unchanged_first(&path, &original, origin, "removal undo");
}

#[test]
fn compact_marker_save_with_pending_comments_builds_new_journal() {
    let dir = TempDir::new("compact_save_comments");
    let path = convert_named(&dir, 120, false);
    let (original, origin) = compact_state(&path);
    let (mut doc, version, _creation, _rescue) = open_doc(&path);
    crate::edit::shift_first_sample(&mut doc, 2.0);
    let snapshot = doc.snapshot();
    let mut pending = event(5, "saved with markers".into());
    pending.operation = Some("pending-comment-save".into());
    let outcome = TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version,
    }, &Records::File(std::slice::from_ref(&pending)), &cancel()).unwrap();
    doc.mark_saved(&snapshot, outcome.destination.clone()).unwrap();
    check_first_state(&path, &original, origin, "pending comment save");
    assert_eq!(comment_ids(&path), [1, 2, 5]);
    assert_eq!(progress(&path), Some(7));
    let (reopened, _, _, _) = open_doc(&path);
    assert_eq!(state_bits(&reopened.snapshot()), state_bits(&doc.snapshot()));
    let file = File::open(&path).unwrap();
    let len = file.metadata().unwrap().len();
    let archive = takm::v2::Archive::open(&file, len).unwrap();
    let journal = archive.journal().unwrap();
    assert!(!journal.cut);
    assert_eq!(journal.bytes, takm::read_tail_text(&path).unwrap().into_bytes());
    assert_eq!(archive.fixed_len(), outcome.fixed_len);
    // Saving the same pending event again does not duplicate it.
    crate::edit::shift_first_sample(&mut doc, 1.0);
    let snapshot = doc.snapshot();
    let next = TakmSave.save_cancellable(SaveRequest {
        snapshot: snapshot.clone(), source: path.clone(), destination: path.clone(),
        expected_source: outcome.version.clone(), expected_destination: outcome.version,
    }, &Records::File(std::slice::from_ref(&pending)), &cancel()).unwrap();
    doc.mark_saved(&snapshot, next.destination.clone()).unwrap();
    assert_eq!(comment_ids(&path), [1, 2, 5]);
    check_first_state(&path, &original, origin, "repeated pending comment save");
}

/// A take whose device samples hold, by chance, the sixteen bytes of a short marker id.
fn take_with_id_in_samples(with_device: bool) -> Vec<u8> {
    let row = |frame: u32| [frame.to_le_bytes(), 0f32.to_le_bytes()].concat();
    let short: crate::tak::Uid = [row(5), row(6)].concat().try_into().unwrap();
    let tak = named_tak(120, false);
    let c = tak::container::Container::parse(&tak).unwrap();
    let mut streams = Vec::new();
    for (name, entry) in c.streams().unwrap() {
        let mut bytes = c.read_stream(entry).unwrap();
        if name == "Nodes.dat" || name == "Channels.dat" {
            let at: Vec<usize> = memchr::memmem::find_iter(&bytes, &[100u8; 16]).collect();
            assert_eq!(at.len(), 1, "{name}");
            bytes[at[0]..at[0] + 16].copy_from_slice(&short);
        }
        if with_device && name == "Channels.dat" {
            bytes.extend(12u16.to_le_bytes());
            bytes.extend(b"FloatChannel\x04");
            let label: Vec<u16> = "AnalogChannel0".encode_utf16().collect();
            bytes.extend((label.len() as u16).to_le_bytes());
            bytes.extend(label.iter().flat_map(|u| u.to_le_bytes()));
            bytes.extend([77u8; 16]);
            bytes.extend([0u8; 4]);
            bytes.extend(120u32.to_le_bytes());
            for frame in 0..120 { bytes.extend(row(frame)); }
            let count = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) + 1;
            bytes[6..10].copy_from_slice(&count.to_le_bytes());
            assert_eq!(memchr::memmem::find_iter(&bytes, &short).count(), 2);
        }
        streams.push((name, bytes));
    }
    crate::sample_tak::cfb(&streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>())
}

#[test]
fn a_short_marker_id_found_by_chance_in_samples_does_not_refuse_a_save() {
    let dir = TempDir::new("short_id_in_samples");
    let convert = |name: &str, with_device| {
        let tak = dir.join(name);
        std::fs::write(&tak, take_with_id_in_samples(with_device)).unwrap();
        takm::convert(&tak, Some(&dir)).unwrap().out
    };
    let (input, _) = first_points(&convert("plain.tak", false));
    let path = convert("device.tak", true);
    let (mut doc, mut version, creation, _rescue) = open_doc(&path);
    // Every marker replaced.
    let outcome = reconstruct(&doc.snapshot(), &input, &creation, &cancel()).unwrap();
    doc.apply(&outcome.patch.expect("names go"), true).unwrap();
    version = save_in_place(&mut doc, &path, &version);
    assert_eq!(state_bits(&open_doc(&path).0.snapshot()), state_bits(&doc.snapshot()));
    // One marker deleted, saved, brought back by Undo and saved again.
    let before = state_bits(&doc.snapshot());
    let uid = doc.snapshot().track_order()[0];
    let row = format!(r#"[{{"op":"delete","tracks":[{{"uid":"{}"}}],"range":[0,119]}}]"#,
        uid.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let (mut doc, _, creation, _rescue) = open_doc(&path);
    let patch = batch::prepare_rows(&doc, row.as_bytes(), &creation, 1.0, Default::default()).unwrap().0.unwrap();
    doc.apply(&patch, true).unwrap();
    version = save_in_place(&mut doc, &path, &version);
    assert!(open_doc(&path).0.snapshot().track(&uid).is_none_or(|t| t.samples.is_empty()));
    doc.apply(&patch, false).unwrap();
    save_in_place(&mut doc, &path, &version);
    assert_eq!(state_bits(&open_doc(&path).0.snapshot()), before);
}

/// A marker node with a duplicated non-NodeName property is accepted by the ordinary
/// writer/reader; the compact writer and reader must agree with it too.
#[test]
fn duplicate_marker_property_converts_and_opens_like_ordinary() {
    let dir = TempDir::new("compact_dup_prop");
    let base = crate::takm::v2::compact_pair_take(30);
    let c = tak::container::Container::parse(&base).unwrap();
    let mut streams = Vec::new();
    for (name, entry) in c.streams().unwrap() {
        let mut bytes = c.read_stream(entry).unwrap();
        if name == "Nodes.dat" {
            let at = bytes.windows(8).position(|w| w == b"\x06\x00Marker").unwrap();
            let chars = u16::from_le_bytes([bytes[at + 8], bytes[at + 9]]) as usize;
            let end = at + 10 + chars * 2;
            let units: Vec<u16> = bytes[at + 10..end].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            let old = String::from_utf16(&units).unwrap();
            let new = format!("{},{{\"name\":\"NodeVisible\",\"value\":\"true\"}},{{\"name\":\"NodeVisible\",\"value\":\"false\"}}]}}",
                old.trim_end_matches("]}"));
            let text: Vec<u8> = new.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let mut rebuilt = bytes[..at + 8].to_vec();
            rebuilt.extend(((text.len() / 2) as u16).to_le_bytes());
            rebuilt.extend(&text);
            rebuilt.extend_from_slice(&bytes[end..]);
            bytes = rebuilt;
        }
        streams.push((name, bytes));
    }
    let refs: Vec<(&str, Vec<u8>)> = streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    let tak = dir.join("dup.tak");
    std::fs::write(&tak, crate::sample_tak::cfb(&refs)).unwrap();
    // Ordinary layout 2 keeps the node JSON as-is and opens.
    let mut legacy = Vec::new();
    takm::write(&mut legacy, &std::fs::read(&tak).unwrap(), "dup.tak", "test").unwrap();
    let mut ordinary = Vec::new();
    takm::write_v2_from_v1(&mut ordinary, &legacy).unwrap();
    let ordinary_path = dir.join("ordinary.takm");
    std::fs::write(&ordinary_path, &ordinary).unwrap();
    assert!(crate::tak::read_take(&ordinary_path).is_ok(), "ordinary twin opens");
    // Compact conversion must also succeed and read back.
    let made = takm::convert(&tak, Some(&dir)).unwrap_or_else(|e| panic!("compact conversion failed: {e}"));
    let take = crate::tak::read_take(&made.out).unwrap_or_else(|e| panic!("compact read failed: {e}"));
    assert_eq!(take.trajectories.len(), 2);
}
