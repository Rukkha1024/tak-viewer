/// `Export to C3D…`: the window's choices, unsaved edits, several files (user: menu bar and
/// Explorer right click only, same as Motive).
mod c3d_export {
    use super::*;
    use super::close_wait_until as wait;
    use tak_core::c3d::{Options, Units, VISUAL_3D};
    use tak_core::edit::{DefinitionEdit, LabelKey};
    use tak_core::test_support::TempDir;

    fn opened(ctx: &egui::Context) -> (TempDir, PathBuf, TakViewerApp) {
        let dir = TempDir::new("tak_viewer_c3d");
        let path = dir.join("walk.takm");
        tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), &tak_core::sample_tak::sample_tak_for_definitions(), "walk.tak", "").unwrap();
        let mut app = TakViewerApp::build(ctx, None, vec![path.clone()], None, None);
        wait(ctx, &mut app, |app| app.views[0].path() == Some(path.as_path()) && !app.views[0].busy());
        (dir, path, app)
    }

    /// Export through the app and return its note.
    fn export(ctx: &egui::Context, app: &mut TakViewerApp, files: Vec<PathBuf>, to: PathBuf) -> String {
        app.open_c3d_export(files);
        app.export_c3d(ctx, move |_| Some(to));
        wait(ctx, app, |app| app.c3d_job.is_none());
        app.takm_note.as_ref().unwrap().0.clone()
    }

    #[test]
    fn unsaved_edits_are_exported_as_they_would_be_after_saving() {
        let ctx = egui::Context::default();
        let (dir, path, mut app) = opened(&ctx);
        let before = export(&ctx, &mut app, vec![path.clone()], dir.join("before.c3d"));
        assert!(before.starts_with("Exported before.c3d · "), "{before}");
        app.change_definition(&ctx, 0, LabelKey { parent: [90; 16], slot: 1 }, DefinitionEdit::Rename("Left".into()));
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        export(&ctx, &mut app, vec![path.clone()], dir.join("unsaved.c3d"));
        assert!(app.views[0].marker_dirty(), "an export saves nothing");
        app.save_markers(&ctx, 0, false, false);
        wait(&ctx, &mut app, |a| !a.views[0].marker_dirty());
        export(&ctx, &mut app, vec![path], dir.join("saved.c3d"));
        let bytes = |name: &str| std::fs::read(dir.join(name)).unwrap();
        assert_eq!(bytes("unsaved.c3d"), bytes("saved.c3d"));
        assert_ne!(bytes("before.c3d"), bytes("saved.c3d"));
        assert!(bytes("saved.c3d").windows(6).any(|w| w == b"Left  "));
    }

    #[test]
    fn the_window_starts_with_the_working_range_and_the_last_choices() {
        let ctx = egui::Context::default();
        let (dir, path, mut app) = opened(&ctx);
        app.views[0].pb.set_working_range(3, 7, 0.0);
        app.settings.c3d_export = Some(Options { units: Units::Millimeters, axes: VISUAL_3D, ..Options::default() });
        assert!(export(&ctx, &mut app, vec![path.clone()], dir.join("a.c3d")).contains(" 5 frames "));
        assert!(std::fs::read(dir.join("a.c3d")).unwrap().windows(4).any(|w| w == b"mm  "));
        assert_eq!(app.settings.c3d_export.as_ref().unwrap().units, Units::Millimeters);
        // Every row draws, Escape closes.
        app.open_c3d_export(vec![path]);
        let out = frame_with(&ctx, &mut app, vec![]);
        let out = if text_rects(&out, "Marker Name Syntax").is_empty() { frame_with(&ctx, &mut app, vec![]) } else { out };
        for row in ["Start Frame", "End Frame", "Use Zero Based Frame Index", "Export Unlabeled Markers", "Rename Unlabeled Markers as _000X", "Units",
            "Axis Convention", "X Axis", "Y Axis", "Z Axis", "Scale", "Marker Name Syntax", "Export…", "Cancel"] {
            assert_eq!(text_rects(&out, row).len(), 1, "{row}");
        }
        frame_with(&ctx, &mut app, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(app.c3d_window.is_none());
    }

    #[test]
    fn several_files_go_to_one_folder_and_existing_ones_stay() {
        let ctx = egui::Context::default();
        let (dir, path, mut app) = opened(&ctx);
        let second = dir.join("second.takm");
        std::fs::copy(&path, &second).unwrap();
        std::fs::write(dir.join("second.c3d"), b"mine").unwrap();
        let note = export(&ctx, &mut app, vec![path.clone(), second], dir.to_path_buf());
        assert!(note.starts_with("Exported 1 C3D files · 1개는 못 했어요."), "{note}");
        assert!(dir.join("walk.c3d").is_file());
        assert_eq!(std::fs::read(dir.join("second.c3d")).unwrap(), b"mine");
        // A server file has no such window.
        app.open_c3d_export(vec![dir.join("notes.txt")]);
        assert!(app.c3d_window.is_none());
    }
}
