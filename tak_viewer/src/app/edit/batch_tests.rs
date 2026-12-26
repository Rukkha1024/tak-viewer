//! Compare the public edit-list path with the command the window runs on its worker.
use super::*;
use super::run::run_marker_command;
use tak_core::edit::EditSelection;
use serde_json::{json, Value};
use tak_core::edit::{batch, DocumentInput, EditDocument, RawSample, RawTrack, RecordBytes};

fn fixture() -> EditDocument {
    let tracks = (1u8..=3).map(|id| {
        let frames = match id { 1 => 4..80, 2 => 0..76, _ => 0..80 };
        let y = match id { 1 => 0.03, 2 => 0.08, _ => 0.0 };
        RawTrack {
            uid: [id; 16], name: format!("marker{id}"),
            label: (id != 3).then_some(LabelKey { parent: [7; 16], slot: if id == 1 { 1 } else { -1 } }),
            records: RecordBytes {
                node: Arc::from([]), translation_header: Arc::from([]), serialization_verified: true,
            },
            samples: frames.filter(|&frame| frame != 30)
                .map(|frame| RawSample::new(frame, [frame as f32 * 0.005, y, 0.0]))
                .collect::<Vec<_>>().into(),
        }
    }).collect();
    let prepared = PreparedInput::new(DocumentInput {
        streams: Arc::from([]), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]),
        tracks, labels: vec![], first_frame: 0, last_frame: 79,
    }).unwrap().with_pattern_source(100.0, vec![[7; 16]]);
    let mut doc = EditDocument::unloaded("fixture.takm".into());
    doc.install_prepared(doc.revision(), prepared).unwrap();
    doc
}

fn compare(doc: &mut EditDocument, row: Value, command: MarkerCommand) {
    let session = PreparedSession {
        creation: Arc::new(CreationStreams::from_streams(vec![], vec![])),
        _original_version: None, current_version: None, rescue: None,
    };
    let (patch, _, _) = run_marker_command(&doc.snapshot(), &session, command, None, None).unwrap();
    let window = patch.expect("window must change samples").after_snapshot();
    let bytes = serde_json::to_vec(&[&row]).unwrap();
    batch::apply_rows(doc, &bytes, &session.creation, 1.0).unwrap();
    let actual = doc.snapshot();
    assert_eq!(actual.track_order(), window.track_order());
    for uid in window.track_order() {
        assert_eq!(actual.track(uid), window.track(uid), "{row}");
    }
}

#[test]
fn batch_matches_window_delete_fill_and_smooth() {
    let tools = EditToolsState { sample_rate_hz: Some(100.0), ..Default::default() };
    let selection = EditSelection {
        selected: [[1; 16]].into(), order: vec![[1; 16]], primary: Some([1; 16]), armed_label: None,
    };
    for (value, method) in [
        (Some("constant"), FillMethod::Constant),
        (Some("linear"), FillMethod::Linear),
        (None, tools.interpolation),
        (Some("pattern"), FillMethod::PatternBased),
    ] {
        let mut doc = fixture();
        let mut row = json!({"op":"fill","tracks":["marker1"],"range":[30,30]});
        let mut range = Some((30, 30));
        let mut chosen = selection.clone();
        if let Some(name) = value { row["method"] = json!(name); }
        if method == FillMethod::PatternBased {
            // The gap at frame 30 lacks all reference points. The edge gaps are recoverable.
            row["tracks"] = json!(["marker2","marker1"]);
            row["range"] = json!([1,78]);
            range = Some((1, 78));
            chosen.selected.insert([2; 16]);
            chosen.order.insert(0, [2; 16]);
        }
        compare(&mut doc, row, MarkerCommand::Fill {
            method, scope: CoreFillScope::Selected, range,
            max_gap: tools.parsed_max_gap().unwrap(), selection: chosen,
        });
        if method == FillMethod::Constant {
            // The held point makes the ramp uneven, so the filter really changes samples.
            compare(&mut doc, json!({"op":"smooth","tracks":"all","range":[25,35]}),
                MarkerCommand::Smooth {
                    scope: CoreSmoothScope::AllInRange, range: Some((25, 35)),
                    cutoff: tools.parsed_ui_cutoff().unwrap(), rate: tools.sample_rate_hz.unwrap(),
                    selection: EditSelection::default(),
                });
        }
        compare(&mut doc, json!({"op":"delete","tracks":["marker1"],"range":[20,22]}),
            MarkerCommand::Delete(DeleteRequest {
                selection: selection.clone(), range: Some((20, 22)), current_frame: 20,
            }));
    }
}

#[test]
fn batch_keeps_skipped_spans_and_no_change_rows() {
    let streams = CreationStreams::from_streams(vec![], vec![]);
    let mut doc = fixture();
    let rows = br#"[
        {"op":"delete","tracks":["marker1"],"range":[29,31]},
        {"op":"delete","tracks":["marker1"],"range":[29,31]},
        {"op":"fill","tracks":["marker1"],"range":[29,31],"max_gap":2},
        {"op":"fill","tracks":["marker1"],"range":[29,31],"max_gap":3}
    ]"#;
    let receipts = batch::apply_rows(&mut doc, rows, &streams, 1.0).unwrap();
    assert_eq!(receipts[0]["changed_frames"], json!([[29,29],[31,31]]));
    assert_eq!(receipts[0]["skipped"][0]["range"], json!([30,30]));
    assert_eq!(receipts[1]["changed"], false);
    assert_eq!(receipts[1]["skipped"][0]["range"], json!([29,31]));
    assert_eq!(receipts[2]["changed"], false);
    assert_eq!(receipts[2]["skipped"][0]["range"], json!([29,31]));
    assert!(receipts[2]["skipped"][0]["reason"].as_str().unwrap().contains("Max. Gap"));
    assert_eq!(receipts[3]["changed_frames"], json!([[29,31]]));
}

#[test]
fn batch_refuses_invalid_sample_options() {
    let streams = CreationStreams::from_streams(vec![], vec![]);
    for row in [
        json!({"op":"delete","tracks":[],"range":[1,2]}),
        json!({"op":"delete","tracks":["marker1","marker1"],"range":[1,2]}),
        json!({"op":"fill","tracks":"all","method":"pattern"}),
        json!({"op":"fill","tracks":"all","range":[1,2]}),
        json!({"op":"fill","tracks":["marker1"],"max_gap":0}),
        json!({"op":"smooth","tracks":["marker1"],"cutoff_hz":0}),
        json!({"op":"smooth","tracks":"all","range":[10,80]}),
        json!({"op":"smooth","tracks":"all","max_gap":5}),
    ] {
        let bytes = serde_json::to_vec(&[&row]).unwrap();
        assert!(batch::apply_rows(&mut fixture(), &bytes, &streams, 1.0).is_err(), "{row}");
    }
}
