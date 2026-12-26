//! Window worker and edit-list parity with a gap in each of two named tracks.
use super::*;
use super::{actions::label_scope, run::run_marker_command};
use tak_core::edit::label::LabelScope;
use crate::model::views::View;
use serde_json::{Value, json};
use tak_core::edit::{EditDocument, batch};

fn fixture() -> (View, EditDocument, PreparedSession) {
    let dir = tak_core::test_support::TempDir::new("batch_window_labels");
    let path = dir.join("labels.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak_for_label_walk(), "labels.tak", "").unwrap();
    let (input, take) = PreparedInput::read_from_path(&path).unwrap();
    let session = PreparedSession {
        creation: Arc::new(CreationStreams::read_from_path(&path).unwrap()),
        _original_version: None, current_version: None, rescue: None,
    };
    let mut doc = EditDocument::unloaded(path);
    doc.install_prepared(doc.revision(), input).unwrap();
    let mut view = View::default();
    let (_tx, rx) = mpsc::channel();
    view.show(ViewData::build(take), rx, 1, 1., 0.);
    (view, doc, session)
}

fn compare(doc: &EditDocument, session: &PreparedSession, command: MarkerCommand, row: Value, scale: f32) {
    let (patch, _, _) = run_marker_command(&doc.snapshot(), session, command, None, None).unwrap();
    let expected = patch.unwrap().after_snapshot();
    let mut staged = doc.clone();
    batch::apply_rows(&mut staged, &serde_json::to_vec(&[&row]).unwrap(), &session.creation, scale).unwrap();
    let actual = staged.snapshot();
    assert_eq!(actual.track_order().len(), expected.track_order().len());
    // Each execution generates its own ID for each newly released track.
    for (a, b) in actual.track_order().iter().zip(expected.track_order()) {
        let got = actual.track(a).unwrap();
        let want = expected.track(b).unwrap();
        if doc.snapshot().track(b).is_some() { assert_eq!(a, b); }
        assert_eq!(got.name, want.name, "{row}");
        assert_eq!(got.label, want.label, "{row}");
        assert_eq!(got.samples, want.samples, "{row}");
    }
}

#[test]
fn batch_matches_window_label_and_unlabel_defaults() {
    let (mut view, doc, session) = fixture();
    view.select(0, false);
    let data = view.data.as_ref().unwrap();
    let source = data.markers[0].uid;
    let target = doc.snapshot().track(&data.markers[1].uid).unwrap().label.unwrap();
    let ui = LabelingState::default();
    let selection = view.edit_selection_state();
    let scope = label_scope(&ui, None, data, Some(&data.markers[0]));
    let request = LabelRequest {
        source, target, current_frame: 5, scope: scope.clone(), backward: ui.backward, forward: ui.forward,
        increment: false, visible_labels: Vec::new(), selection: selection.clone(),
    };
    compare(&doc, &session, MarkerCommand::Label { request, keep_armed: true },
        json!({"op":"assign","source":"A","target":"B","frame":5}), data.unit_scale);
    let scope = label_scope(&ui, None, data, None);
    let unlabel = UnlabelRequest {
        tracks: selection.order.clone(), current_frame: 5, scope,
        backward: ui.backward, forward: ui.forward, selection,
    };
    compare(&doc, &session, MarkerCommand::Unlabel(unlabel),
        json!({"op":"unlabel","tracks":["A"],"frame":5}), data.unit_scale);
}

#[test]
fn batch_matches_window_whole_free_track_across_spikes() {
    let (mut view, doc, session) = fixture();
    let index = view.data.as_ref().unwrap().markers.iter().position(|m| m.uid == [7; 16]).unwrap();
    view.select(index, false);
    let data = view.data.as_ref().unwrap();
    let marker = &data.markers[index];
    let target = doc.snapshot().track(&data.markers[1].uid).unwrap().label.unwrap();
    let mut ui = LabelingState::default();
    ui.spike_limit = 0;
    let scope = label_scope(&ui, None, data, Some(marker));
    assert!(matches!(scope, LabelScope::SelectedOrAll { range: None }));
    let request = LabelRequest {
        source: marker.uid, target, current_frame: 5, scope, backward: ui.backward, forward: ui.forward,
        increment: false, visible_labels: Vec::new(), selection: view.edit_selection_state(),
    };
    compare(&doc, &session, MarkerCommand::Label { request, keep_armed: true },
        json!({"op":"assign","source":"Unlabeled 001","target":"B","frame":5,"max_spike_mm":0}), data.unit_scale);
}

#[test]
fn batch_matches_window_merge_in_reverse_pick_order() {
    let (mut view, doc, session) = fixture();
    view.select(1, false);
    view.select(0, true);
    let data = view.data.as_ref().unwrap();
    let upper = data.markers[*view.selected.first().unwrap()].uid;
    assert_eq!(Some(&upper), doc.snapshot().track_order().first());
    for (up, direction) in [(true, "up"), (false, "down")] {
        let command = MarkerCommand::Merge { up, upper, range: None, selection: view.edit_selection_state() };
        compare(&doc, &session, command,
            json!({"op":"merge","tracks":["B","A"],"direction":direction}), data.unit_scale);
    }
}
