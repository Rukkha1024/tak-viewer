//! The complete review sequence in one process, on generated data only.
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::Path, process::Command};
use tak_core::edit::{
    delete::{delete_samples, DeleteRequest},
    fill::{FillMethod, FillRequest, NumericalFill},
    smooth::{NumericalSmooth, SmoothRequest},
    EditDocument, EditSelection, RawSample,
};

const ROWS: &str = r#"
[{"op":"delete","tracks":["LSHO"],"range":[100,102]},
{"op":"fill","method":"constant","tracks":["LSHO"],"range":[100,102]},
{"op":"delete","tracks":["LSHO"],"range":[150,152]},
{"op":"fill","method":"linear","tracks":["LSHO"],"range":[150,152]},
{"op":"delete","tracks":["LSHO"],"range":[200,202]},
{"op":"fill","method":"cubic","tracks":["LSHO"],"range":[200,202]},
{"op":"delete","tracks":["LSHO"],"range":[250,252]},
{"op":"fill","method":"pattern","tracks":["LSHO"],"range":[250,252]},
{"op":"smooth","tracks":["LSHO"],"range":[300,340]},
{"op":"assign","source":"LSHO","target":"STRN","range":[400,402]},
{"op":"unlabel","tracks":["LSHO"],"range":[410,412]},
{"op":"merge","tracks":["LSHO","STRN"],"direction":"up","range":[420,422]},
{"op":"merge","tracks":["LSHO","STRN"],"direction":"down","range":[430,432]},
{"op":"exchange","tracks":["LSHO","STRN"],"range":[440,460]},
{"op":"delete","tracks":["LSHO"],"range":[480,482]},
{"op":"move","target":"RMKN","index":2},
{"op":"rename","target":"RMKN","name":"ReviewKnee"},
{"op":"delete_definition","target":"ReviewKnee"}]
"#;

fn read(path: &Path) -> EditDocument {
    let (input, _) = tak_core::edit::PreparedInput::read_from_path(path).unwrap();
    let mut doc = EditDocument::unloaded(path.to_owned());
    doc.install_prepared(doc.revision(), input).unwrap();
    doc
}

// Use numerical operations directly without batch dispatch, CLI defaults or the file writer.
fn expected_numerics(doc: &mut EditDocument) {
    let uid = doc.snapshot().tracks().find(|t| t.name == "LSHO").unwrap().uid;
    let selection = EditSelection {
        selected: [uid].into(), order: vec![uid], primary: Some(uid), armed_label: None,
    };
    for (start, method) in [(100, FillMethod::Constant), (150, FillMethod::Linear),
        (200, FillMethod::Cubic), (250, FillMethod::PatternBased)]
    {
        let range = (start, start + 2);
        let delete = delete_samples(&doc.snapshot(), &DeleteRequest {
            selection: selection.clone(), range: Some(range), current_frame: start,
        }).unwrap();
        doc.apply(&delete.patch.unwrap(), true).unwrap();
        let fill = NumericalFill.fill_detailed(&doc.snapshot(), &FillRequest {
            method, targets: vec![uid], range, max_gap: 1000, selection: selection.clone(),
        }).unwrap();
        assert!(fill.skipped.is_empty(), "{:?}", fill.skipped);
        doc.apply(&fill.patch.unwrap(), true).unwrap();
    }
    let smooth = NumericalSmooth.smooth_detailed(&doc.snapshot(), &SmoothRequest {
        targets: vec![uid], range: (300, 340), ui_cutoff_hz: 6., sample_rate_hz: 100., selection,
    }).unwrap();
    doc.apply(&smooth.patch.unwrap(), true).unwrap();
}

#[test]
fn every_edit_in_one_list_matches_all_saved_tracks_and_frames() {
    let dir = tak_core::test_support::TempDir::new("edit_all");
    let src = dir.join("source.takm");
    tak_core::takm::write(&mut fs::File::create(&src).unwrap(),
        &tak_core::sample_tak::sample_tak_for_edit_list(), "generated.tak", "test").unwrap();
    let original = fs::read(&src).unwrap();
    fs::write(dir.join("rows.json"), ROWS).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tak_viewer")).current_dir(dir.as_path())
        .args(["--edit", "source.takm", "--from", "rows.json", "--out", "result.takm"])
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(fs::read(&src).unwrap(), original);
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = receipt["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 18);
    assert_eq!(receipt["verified"], true);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["row"], i + 1);
        assert_eq!(row["changed"], true, "{row}");
        assert_eq!(row["skipped"].as_array().unwrap().len(), 0, "{row}");
    }

    let mut doc = read(&src);
    expected_numerics(&mut doc);
    let baseline = doc.snapshot();
    let actual = read(&dir.join("result.takm")).snapshot();
    let groups = actual.definition_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].labels, [("Spare1".to_owned(), 0), ("Spare2".to_owned(), 1)]);

    // Model point ownership directly. STRN precedes LSHO in this file. Both merges
    // have collisions, so the destination keeps its own points and releases the source.
    let mut expected: BTreeMap<&str, Vec<Option<RawSample>>> = BTreeMap::new();
    for t in baseline.tracks() {
        let saved = actual.track(&t.uid).unwrap();
        assert_eq!((&saved.name, saved.label), (&t.name, t.label));
        let mut frames = vec![None; 500];
        for p in t.samples.iter() { frames[p.frame() as usize] = Some(*p); }
        assert!(expected.insert(&t.name, frames).is_none());
    }
    for name in ["FKA-LSHO", "FKA-LSHO (2)", "FKA-LSHO (3)", "FKA-STRN"] {
        expected.insert(name, vec![None; 500]);
    }
    for (source, target, start) in [
        ("STRN", "FKA-LSHO", 400), ("LSHO", "STRN", 400),
        ("LSHO", "FKA-LSHO (2)", 410), ("LSHO", "FKA-LSHO (3)", 420),
        ("STRN", "FKA-STRN", 430),
    ] {
        for i in start..start + 3 {
            let point = expected.get_mut(source).unwrap()[i].take().unwrap();
            assert!(expected.get_mut(target).unwrap()[i].replace(point).is_none());
        }
    }
    for i in 440..=460 {
        let left = expected["LSHO"][i];
        let right = expected["STRN"][i];
        expected.get_mut("LSHO").unwrap()[i] = right;
        expected.get_mut("STRN").unwrap()[i] = left;
    }
    expected.get_mut("LSHO").unwrap()[480..=482].fill(None);
    assert_eq!(actual.track_order().len(), expected.len());
    for t in actual.tracks() {
        if baseline.track(&t.uid).is_none() { assert!(t.label.is_none()); }
        let frames = expected.remove(t.name.as_str()).unwrap();
        let mut points = t.samples.iter().copied().peekable();
        for (f, want) in frames.into_iter().enumerate() {
            assert_eq!(points.next_if(|p| p.frame() == f as u32), want, "{} {f}", t.name);
        }
        assert!(points.next().is_none());
    }
    assert!(expected.is_empty());
}
