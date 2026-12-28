use super::*;
use crate::edit::label::{CreationStreams, LabelEditor, LabelRequest, LabelScope};

fn new_set_request() -> LabelRequest {
    LabelRequest {
        source: [1; 16],
        target: LabelKey { parent: [0; 16], slot: 0 },
        current_frame: 6, // gap in the source track
        scope: LabelScope::default(),
        backward: false,
        forward: true,
        increment: true,
        visible_labels: vec![],
        selection: EditSelection::default(),
    }
}

fn setup(dir: &Path) -> (PathBuf, EditDocument, CreationStreams, LabelRequest) {
    let path = fixture(dir);
    let mut doc = open(&path);
    let delete = doc.snapshot().edit_definition(key(1), Delete, EditSelection::default()).unwrap();
    doc.apply(&delete, true).unwrap();
    save(&mut doc, &path, &path);
    let doc = open(&path);
    let streams = CreationStreams::read_from_path(&path).unwrap();
    (path, doc, streams, new_set_request())
}

#[test]
fn additional_new_set_cut_at_each_save_stage_keeps_original_and_next_save_works() {
    // `after_reuse` is only reached through `Records::Prepared` with a layout 2 archive source.
    for stage in ["after_drain", "after_locks", "before_write", "after_create", "during_write",
                  "before_sync", "after_write", "after_validate", "before_replace", "after_replace"] {
        let dir = TempDir::new("additional_cut");
        let (path, mut doc, streams, request) = setup(&dir);
        let before = doc.snapshot();
        let source_samples = before.track(&request.source).unwrap().samples.clone();
        let original = std::fs::read(&path).unwrap();
        let patch = LabelEditor::with_creation_streams(&streams)
            .add_additional_in(&before, &request, "LMEL", Some("Arms")).unwrap();
        let uid = patch.selection_after.primary.unwrap();
        let set_uid = patch.selection_after.armed_label.unwrap().parent;
        doc.apply(&patch, true).unwrap();
        assert_eq!(doc.snapshot().definition_groups().unwrap().len(), 2, "{stage}");
        let version = FileVersion::capture(&path).unwrap();
        let mut stopped = false;
        let result = save_inner(SaveRequest {
            snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version,
        }, &Records::File(&[]), |step| {
            if step == stage { stopped = true; return Err(error("injected")); }
            Ok(())
        });
        assert!(stopped, "{stage} was not reached");
        assert_eq!(result.unwrap_err(), error("injected"), "{stage}");
        assert_eq!(std::fs::read(&path).unwrap(), original, "{stage} changed the original");
        let opened = open(&path).snapshot();
        let groups = opened.definition_groups().unwrap();
        assert_eq!(groups.len(), 1, "{stage}");
        assert_eq!(groups[0].name, "Set", "{stage}");
        assert!(opened.track(&uid).is_none(), "{stage}");
        assert_eq!(opened.track(&request.source).unwrap().samples, source_samples, "{stage}");
        assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            !name.ends_with(".tmp.takm") && !name.ends_with(".backup")
        }), "{stage} left a temporary file");

        save(&mut doc, &path, &path);
        let loaded = open(&path).snapshot();
        let groups = loaded.definition_groups().unwrap();
        assert_eq!(groups.len(), 2, "{stage}");
        assert_eq!(groups[1].name, "Arms", "{stage}");
        assert_eq!(groups[1].uid, set_uid, "{stage}");
        assert_eq!(groups[1].labels, vec![("LMEL".to_owned(), 0)], "{stage}");
        let track = loaded.track(&uid).unwrap();
        assert_eq!(track.label, Some(LabelKey { parent: set_uid, slot: 0 }), "{stage}");
        assert_eq!(track.samples, source_samples, "{stage}");
        assert!(loaded.track(&request.source).unwrap().samples.is_empty(), "{stage}");
    }
}

#[test]
fn additional_new_set_cut_at_prepared_reuse_keeps_original_and_next_save_works() {
    let dir = TempDir::new("additional_cut_reuse");
    let path = fixture(&dir);
    let legacy = std::fs::read(&path).unwrap();
    takm::write_v2_from_v1(&mut File::create(&path).unwrap(), &legacy).unwrap();
    let mut doc = open(&path);
    let delete = doc.snapshot().edit_definition(key(1), Delete, EditSelection::default()).unwrap();
    doc.apply(&delete, true).unwrap();
    save(&mut doc, &path, &path);
    let (input, version, rescue, _) =
        PreparedInput::read_local_edit_with_check(&path, takm::canonical_target(&path).unwrap(), false).unwrap();
    let mut doc = EditDocument::unloaded(path.clone());
    doc.install_prepared(doc.revision(), input).unwrap();
    let streams = CreationStreams::read_from_path(&path).unwrap();
    let request = new_set_request();
    let before = doc.snapshot();
    let source_samples = before.track(&request.source).unwrap().samples.clone();
    let original = std::fs::read(&path).unwrap();
    let patch = LabelEditor::with_creation_streams(&streams)
        .add_additional_in(&before, &request, "LMEL", Some("Arms")).unwrap();
    let uid = patch.selection_after.primary.unwrap();
    let set_uid = patch.selection_after.armed_label.unwrap().parent;
    doc.apply(&patch, true).unwrap();
    assert_eq!(doc.snapshot().definition_groups().unwrap().len(), 2);
    let mut stopped = false;
    let result = save_verified(SaveRequest {
        snapshot: doc.snapshot(), source: path.clone(), destination: path.clone(),
        expected_source: version.clone(), expected_destination: version,
    }, &Records::Prepared(&rescue, &[]), None, |stage| {
        if stage == "after_reuse" { stopped = true; return Err(error("injected")); }
        Ok(())
    });
    assert!(stopped, "after_reuse was not reached");
    assert_eq!(result.unwrap_err(), error("injected"));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let opened = open(&path).snapshot();
    let groups = opened.definition_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Set");
    assert!(opened.track(&uid).is_none());
    assert_eq!(opened.track(&request.source).unwrap().samples, source_samples);
    save(&mut doc, &path, &path);
    let loaded = open(&path).snapshot();
    let groups = loaded.definition_groups().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1].name, "Arms");
    assert_eq!(groups[1].uid, set_uid);
    assert_eq!(groups[1].labels, vec![("LMEL".to_owned(), 0)]);
    let track = loaded.track(&uid).unwrap();
    assert_eq!(track.label, Some(LabelKey { parent: set_uid, slot: 0 }));
    assert_eq!(track.samples, source_samples);
    assert!(loaded.track(&request.source).unwrap().samples.is_empty());
}
