//! Inject encoder faults before staging. A read-back vs encoder comparison alone
//! succeeds for every case here. Publication must still refuse the staged file.
use super::*;
use crate::c3d::{tests::{device, marker, source}, Options, Taken};
use crate::edit::{AffectedFrames, DefinitionEdit, EditDocument, EditPatch, TrackChange};
use crate::test_support::TempDir;

fn document(file: &Opened) -> EditDocument {
    let mut doc = EditDocument::unloaded(file.take().path.clone());
    doc.install_prepared(doc.revision(), file.prepare().unwrap().0).unwrap();
    doc
}

fn reject(file: &mut Opened, doc: &EditDocument, damaged: Vec<u8>, fault: &str) {
    let path = file.take().path.clone();
    let target = file.window_target(None).unwrap();
    let mut staged = false;
    let result = file.publish_bytes(Some(&doc.snapshot()), target, damaged, |at| {
        staged |= at == "write";
        Ok(())
    });
    assert!(staged && result.is_err(), "{fault}: {result:?}");
    assert_eq!(fs::read(&path).unwrap(), file.original, "{fault}");
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "{fault}");
    assert!(doc.is_dirty(), "{fault}");
    assert!(file.saved.is_none(), "{fault}");
}

#[test]
#[cfg(unix)]
fn opening_link_cannot_switch_to_an_identical_file() {
    let dir = TempDir::new("link_changed");
    let path = dir.join("first.c3d");
    let other = dir.join("second.c3d");
    let link = dir.join("link.c3d");
    source(vec![]).save(&Options::default(), &path, Taken::Refuse).unwrap();
    fs::copy(&path, &other).unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut file = open(&link).unwrap();
    let mut doc = document(&file);
    let snap = doc.snapshot();
    let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
    let patch = snap.edit_definition(key, DefinitionEdit::Rename("Edited".into()), Default::default()).unwrap();
    doc.apply(&patch, true).unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&other, &link).unwrap();
    assert!(file.save(Some(&doc.snapshot())).unwrap_err().to_string().contains("Save As"));
    assert_eq!(fs::read(&other).unwrap(), file.original);
}

#[test]
fn last_handoff_checks_stage_identity_and_destination() {
    for fault in ["destination", "stage", "replace_stage"] {
        let dir = TempDir::new(fault);
        let path = dir.join("file.c3d");
        source(vec![]).save(&Options::default(), &path, Taken::Refuse).unwrap();
        let mut file = open(&path).unwrap();
        let mut doc = document(&file);
        let snap = doc.snapshot();
        let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
        let patch = snap.edit_definition(key, DefinitionEdit::Rename("Edited".into()), Default::default()).unwrap();
        doc.apply(&patch, true).unwrap();
        let target = file.window_target(None).unwrap();
        let result = file.publish(Some(&doc.snapshot()), target, |at| {
            if at == "replace" {
                if fault == "destination" {
                    fs::write(&path, b"external").unwrap();
                } else {
                    let tmp = fs::read_dir(&*dir).unwrap().flatten().map(|e| e.path())
                        .find(|p| p.extension().is_some_and(|x| x == "part")).unwrap();
                    if fault == "replace_stage" {
                        fs::rename(&tmp, dir.join("detached")).unwrap();
                    }
                    fs::write(tmp, b"other").unwrap();
                }
            }
            Ok(())
        });
        assert!(result.is_err() && doc.is_dirty(), "{fault}");
        let expected: &[u8] = if fault == "destination" { b"external" } else { &file.original };
        assert_eq!(fs::read(&path).unwrap(), expected);
    }
}

#[test]
fn staged_faults_leave_opening_bytes_and_dirty_edits() {
    let dir = TempDir::new("save_faults");
    let path = dir.join("walk.c3d");
    source(vec![device(1, false, 2.), device(1, true, 3.)])
        .save(&Options { units: Units::Millimeters, ..Default::default() }, &path, Taken::Refuse).unwrap();
    let mut original = fs::read(&path).unwrap();
    let start = (word(&original, 16).unwrap() - 1) * 512;
    // Nonzero residual on the point that will change tracks.
    original[start + 12..start + 16].copy_from_slice(&257f32.to_le_bytes());
    original[start - 1] = 91;
    fs::write(&path, &original).unwrap();
    let mut file = open(&path).unwrap();
    let mut doc = document(&file);
    let snap = doc.snapshot();
    let change = |i: usize, samples: Vec<RawSample>| {
        let uid = snap.track_order()[i];
        let before = snap.track(&uid).unwrap().clone();
        let mut after = (*before).clone();
        after.samples = samples.into();
        TrackChange { uid, before: Some(before), after: Some(after.into()) }
    };
    let sample = |i: usize| snap.track(&snap.track_order()[i]).unwrap().samples[0];
    let patch = EditPatch::prepare(&snap, vec![
        change(0, vec![RawSample::new(2, [0.125, 0.5, -0.875])]),
        change(1, vec![sample(0), sample(1)]),
    ], Default::default(), Default::default(), AffectedFrames { first: 0, last: 2 }, Default::default()).unwrap()
        .with_transfers(|_| vec![(snap.track_order()[0], snap.track_order()[1], 0)]);
    doc.apply(&patch, true).unwrap();
    let snap = doc.snapshot();
    let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
    let rename = snap.edit_definition(key, DefinitionEdit::Rename("LongName".repeat(6)), Default::default()).unwrap();
    doc.apply(&rename, true).unwrap();
    let snapshot = doc.snapshot();
    let good = file.encode(Some(&snapshot), &[]).unwrap();
    let copy = decode(&path, good.clone()).unwrap();
    file.verify_bytes(&copy, &snapshot).unwrap();
    let first = copy.start;
    let second = first + copy.stride;
    let third = second + copy.stride;
    assert_eq!(&good[first+16..first+32], &original[start..start+16]);
    let p = Params::parse(&good[..first]).unwrap();
    let labels = p.field("POINT.LABELS").unwrap();
    for (fault, at) in [
        ("one step on a changed point", third),
        ("one step on a retained point", second + 16),
        ("one step on a moved point", first + 16),
        ("residual on moved point", first + 28),
        ("residual on retained point", second + 28),
        ("residual on edited point", third + 12),
        ("deleted cell", first),
        ("missing cell", second),
        ("camera bits on missing cell", second + 12),
        ("device value", first + 32),
        ("plate corner", p.field("FORCE_PLATFORM.CORNERS").unwrap().at),
        ("point name", labels.at),
        ("label description", labels.record.end - 1),
        ("label padding", labels.at + 90),
        ("manufacturer", p.field("MANUFACTURER.VERSION_LABEL").unwrap().at),
        ("point count", 2), ("data pointer", 16), ("header filler", 40),
        ("parameter filler", first - 1), ("section size", 514),
        ("point used", p.field("POINT.USED").unwrap().at),
        ("parameter data pointer", p.field("POINT.DATA_START").unwrap().at),
    ] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        reject(&mut file, &doc, bad, fault);
    }
    for fault in ["shifted", "dropped", "added", "swapped", "short", "long"] {
        let mut bad = good.clone();
        match fault {
            "shifted" => bad[third..third+4].copy_from_slice(&999f32.to_le_bytes()),
            "dropped" => bad[third+12..third+16].copy_from_slice(&(-1f32).to_le_bytes()),
            "added" => bad[second+12..second+16].fill(0),
            "swapped" => for j in 0..16 { bad.swap(first + 16 + j, second + 16 + j); },
            "short" => { bad.pop(); }
            _ => bad.push(0),
        }
        reject(&mut file, &doc, bad, fault);
    }
    file.save(Some(&snapshot)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), good);
}

#[test]
fn coincident_points_keep_the_released_columns_residual() {
    use crate::edit::label::{LabelEditor, LabelScope, UnlabelRequest};
    let dir = TempDir::new("same_position");
    let path = dir.join("walk.c3d");
    let mut src = source(vec![]);
    src.take.trajectories = (1..=2).map(|i| marker(i, &format!("P{i}"), true,
        &[(10, [1., 2., 3.]), (12, [2., 3., 4.])])).collect();
    src.save(&Options::default(), &path, Taken::Refuse).unwrap();
    let mut original = fs::read(&path).unwrap();
    let at = (word(&original, 16).unwrap() - 1) * 512;
    original[at+28..at+32].copy_from_slice(&257f32.to_le_bytes());
    fs::write(&path, &original).unwrap();
    let mut file = open(&path).unwrap();
    let (input, streams) = file.prepare().unwrap();
    let mut doc = EditDocument::unloaded(path.clone());
    doc.install_prepared(doc.revision(), input).unwrap();
    let snap = doc.snapshot();
    let patch = LabelEditor::with_creation_streams(&streams).unlabel_with_outcome(&snap, &UnlabelRequest {
        tracks: vec![snap.track_order()[1]], current_frame: 0,
        scope: LabelScope::SelectedOrAll { range: Some((0, 0)) },
        backward: true, forward: true, selection: Default::default(),
    }).unwrap().patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let snap = doc.snapshot();
    let mut candidate = file.encode(Some(&snap), &columns::new_tracks(&snap).unwrap()).unwrap();
    let to = (word(&candidate, 16).unwrap() - 1) * 512 + 32;
    assert_eq!(&candidate[to..to+16], &original[at+16..at+32]);
    candidate[to..to+16].copy_from_slice(&original[at..at+16]);
    reject(&mut file, &doc, candidate, "residual from first coincident column");
    file.save(Some(&snap)).unwrap();
    doc.apply(&patch, false).unwrap();
    file.save(Some(&doc.snapshot())).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn appended_column_keeps_all_other_words_and_label_descriptions() {
    use crate::edit::label::{LabelEditor, LabelScope, UnlabelRequest};
    let dir = TempDir::new("new_column");
    let path = dir.join("walk.c3d");
    let mut src = source(vec![device(1, true, 1.)]);
    src.take.trajectories = (1..=255).map(|i| marker(i, &format!("P{i}"), true,
        &[(10, [1., i as f32, 2.]), (12, [2., i as f32, 3.])])).collect();
    src.save(&Options::default(), &path, Taken::Refuse).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    let desc = Params::parse(&bytes).unwrap().field("POINT.LABELS").unwrap().record.end - 1;
    bytes[desc] = b'!';
    fs::write(&path, bytes).unwrap();
    let mut file = open(&path).unwrap();
    let (input, streams) = file.prepare().unwrap();
    let mut doc = EditDocument::unloaded(path.clone());
    doc.install_prepared(doc.revision(), input).unwrap();
    let snap = doc.snapshot();
    let patch = LabelEditor::with_creation_streams(&streams).unlabel_with_outcome(&snap, &UnlabelRequest {
        tracks: vec![snap.track_order()[0]], current_frame: 0,
        scope: LabelScope::SelectedOrAll { range: Some((0, 0)) },
        backward: true, forward: true, selection: Default::default(),
    }).unwrap().patch.unwrap();
    doc.apply(&patch, true).unwrap();
    let snap = doc.snapshot();
    let bytes = file.encode(Some(&snap), &columns::new_tracks(&snap).unwrap()).unwrap();
    let copy = decode(&path, bytes.clone()).unwrap();
    file.verify_bytes(&copy, &snap).unwrap();
    assert_eq!(bytes[desc], b'!');
    let p = Params::parse(&bytes[..copy.start]).unwrap();
    let added = p.field("POINT.LABELS2").unwrap();
    for (fault, at) in [
        ("old description", desc), ("continuation description", added.record.end - 1),
        ("new label", added.at), ("moved residual", copy.start + 255 * 16 + 12),
        ("device after new point", copy.start + 256 * 16),
    ] {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1;
        reject(&mut file, &doc, damaged, fault);
    }
}

#[test]
#[ignore = "release timing, run with --ignored --nocapture"]
fn verify_25mb() {
    let dir = TempDir::new("save_timing");
    let path = dir.join("walk.c3d");
    let mut src = source(vec![]);
    src.take.end_frame = 31_259;
    let samples: Vec<_> = (10..=31_259).map(|f| (f, [f as f32 / 1000., 1., 2.])).collect();
    src.take.trajectories = (1..=50).map(|i| marker(i, &format!("P{i}"), true, &samples)).collect();
    src.save(&Options::default(), &path, Taken::Refuse).unwrap();
    drop(src);
    let file = open(&path).unwrap();
    let mut doc = document(&file);
    let snap = doc.snapshot();
    let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
    let patch = snap.edit_definition(key, DefinitionEdit::Rename("Changed".into()), Default::default()).unwrap();
    doc.apply(&patch, true).unwrap();
    let snap = doc.snapshot();
    let bytes = file.encode(Some(&snap), &[]).unwrap();
    let begin = std::time::Instant::now();
    let reopened = decode(&path, bytes).unwrap();
    let guard = std::time::Instant::now();
    file.verify_bytes(&reopened, &snap).unwrap();
    eprintln!("{} bytes, comparison {:?}, decode + comparison {:?}", reopened.original.len(), guard.elapsed(), begin.elapsed());
}
