mod undo_content {
    use super::*;
    use std::sync::Arc;
    use tak_core::edit::{AffectedFrames, DocumentInput, EditPatch, EditResult, EditSelection, RawSample, RawTrack, RecordBytes, TrackChange};

    const UID: [u8; 16] = [1; 16];

    fn show(app: &mut TakViewerApp, slot: usize, path: &str, id: usize) {
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[slot].show(views::sample_data(path, &["M", "N"]), rx, id, 1.0, 0.0);
        app.views[slot].fresh = false;
        app.views[slot].fit_pending = false;
        let view = &app.views[slot];
        let tracks = view.data.as_ref().unwrap().take.trajectories.iter().map(|t| RawTrack {
            uid: t.uid, name: t.name.clone(), label: None,
            records: RecordBytes { node: Arc::from([1]), translation_header: Arc::from([2]), serialization_verified: true },
            samples: t.frames.iter().zip(&t.xyz).map(|(&f, &xyz)| RawSample::new(f, xyz)).collect::<Vec<_>>().into(),
        }).collect();
        let input = DocumentInput { streams: Vec::new().into(), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]), tracks, labels: Vec::new(), first_frame: 0, last_frame: 9 };
        let mut doc = view.edit_document.as_ref().unwrap().lock().unwrap();
        let revision = doc.revision();
        doc.install_input(revision, input).unwrap();
    }

    fn one_file(ctx: &egui::Context) -> TakViewerApp {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        show(&mut app, 0, "a.tak", 1);
        app.observe(false);
        app
    }

    /// Height of the sample at `frame` of the first marker in the document of `slot`.
    fn height(app: &TakViewerApp, slot: usize, frame: usize) -> f32 {
        app.views[slot].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&UID).unwrap().samples[frame].xyz()[1]
    }

    /// One marker edit that lifts the first marker at `frame` to `value`.
    fn edit(app: &mut TakViewerApp, slot: usize, frame: u32, value: f32) {
        let snapshot = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        let before = snapshot.track(&UID).unwrap().clone();
        let mut after = (*before).clone();
        let mut samples = after.samples.to_vec();
        samples[frame as usize] = RawSample::new(frame, [0.0, value, 0.0]);
        after.samples = samples.into();
        let patch = EditPatch::prepare(&snapshot, vec![TrackChange { uid: UID, before: Some(before), after: Some(Arc::new(after)) }],
            EditSelection::default(), EditSelection::default(), AffectedFrames { first: frame, last: frame },
            EditResult { tracks: 1, samples: 1, message: "Label M".into(), ..EditResult::default() }).unwrap();
        app.commit_marker_edit(slot, Arc::new(patch)).unwrap();
        assert_eq!(height(app, slot, frame as usize), value);
    }

    #[test]
    fn looking_around_is_no_undo_step_and_stays_after_undo() {
        type Move = fn(&mut TakViewerApp, &egui::Context);
        let moves: [(&str, Move); 15] = [
            ("frame", |a, _| a.views[0].pb.set_frame(6, 0.0)),
            ("camera", |a, _| a.views[0].cam.yaw += 0.7),
            ("zoom", |a, _| a.views[0].cam.distance *= 2.0),
            ("selection", |a, _| a.views[0].select(1, false)),
            ("range", |a, _| a.views[0].set_range(2, 5)),
            ("working range", |a, _| a.views[0].pb.set_working_range(1, 8, 0.0)),
            ("speed", |a, _| a.views[0].pb.speed = 0.5),
            ("QuickLabel", |a, ctx| a.labeling_action(ctx, 0, crate::ui::labeling::LabelingAction::SetMode(crate::ui::labeling::LabelingMode::QuickLabel))),
            ("Comment sort", |a, _| a.set_comment_sort(a.comment_sort.clicked(comment_list::SortKey::Frames))),
            ("display option", |a, _| a.settings.scene.grid = !a.settings.scene.grid),
            ("opacity", |a, _| a.settings.graph_opacity = 33),
            ("Anatomy", |a, _| a.settings.scene.anatomy = !a.settings.scene.anatomy),
            ("panel closed", |a, _| if let Some(at) = a.dock.find_tab(&Pane::Labeling) { a.dock.remove_tab(at); }),
            ("second view", |a, _| dock::add_view(&mut a.dock, 1, dock::NOMINAL_AREA)),
            ("folder folded", |a, _| a.explorer.editors_collapsed = !a.explorer.editors_collapsed),
        ];
        for (what, act) in moves {
            let ctx = egui::Context::default();
            let mut app = one_file(&ctx);
            let original = height(&app, 0, 6);
            edit(&mut app, 0, 6, 7.5);
            app.views[0].pb.set_frame(6, 0.0);
            app.observe(true);
            let looks = |a: &TakViewerApp| (a.views[0].cam, a.views[0].range, a.views[0].pb.controls(), a.views[0].pb.speed, a.labeling_mode, a.comment_sort,
                a.settings.scene.clone(), a.settings.graph_opacity, dock::shape(&a.dock), a.explorer.editors_collapsed);
            act(&mut app, &ctx);
            app.observe(true);
            let seen = looks(&app);
            assert_eq!(app.history.kinds(), ["MarkerEdit"], "{what}");
            app.undo_redo(&ctx, false);
            assert_eq!(height(&app, 0, 6), original, "{what}: the first Ctrl+Z takes back the edit");
            assert!(looks(&app) == seen, "{what} stays");
            // Moving on does not throw the redo away.
            act(&mut app, &ctx);
            app.observe(true);
            app.undo_redo(&ctx, true);
            assert_eq!(height(&app, 0, 6), 7.5, "{what}: Ctrl+Y still works after moving on");
        }
    }

    #[test]
    fn tabs_and_closed_views_are_no_undo_step() {
        let ctx = egui::Context::default();
        let mut app = one_file(&ctx);
        edit(&mut app, 0, 3, 5.0);
        let first = app.layout_tabs.active_id().unwrap();
        let second = app.new_layout_tab();
        app.observe(true);
        assert_eq!(app.history.kinds(), ["MarkerEdit"]);
        // The change is in the other tab: that tab comes to the front.
        app.undo_redo(&ctx, false);
        assert_eq!(app.layout_tabs.active_id(), Some(first));
        assert_ne!(height(&app, 0, 3), 5.0);
        assert!(app.layout_tabs.tab(second).is_some(), "the new tab stays");
    }

    #[test]
    fn undo_goes_to_the_changed_frame_only_when_it_is_elsewhere() {
        let ctx = egui::Context::default();
        let mut app = one_file(&ctx);
        edit(&mut app, 0, 7, 5.0);
        let cam = app.views[0].cam;
        app.views[0].pb.set_frame(2, 0.0);
        app.undo_redo(&ctx, false);
        assert_eq!((app.views[0].pb.frame, app.views[0].cam), (7, cam));
        app.views[0].pb.set_frame(1, 0.0);
        app.undo_redo(&ctx, true);
        assert_eq!(app.views[0].pb.frame, 7);
        assert_eq!(app.history.kinds(), ["MarkerEdit"], "the jump is no step of its own");
    }

    #[test]
    fn edits_of_a_closed_file_wait_for_it_and_the_others_go_on() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
        show(&mut app, 0, "a.tak", 1);
        show(&mut app, 1, "b.tak", 2);
        app.observe(false);
        let (a, b) = (height(&app, 0, 4), height(&app, 1, 4));
        edit(&mut app, 0, 4, 5.0);
        edit(&mut app, 1, 4, 6.0);
        // b.tak goes away, as when its view is closed.
        let mut shut = std::mem::take(&mut app.views[1]);
        app.quiet();
        app.undo_redo(&ctx, false);
        assert_eq!(height(&app, 0, 4), a, "the edit of the open file");
        app.undo_redo(&ctx, false);
        assert_eq!(app.history.note.as_ref().unwrap().0, "b.tak 파일이 닫혀 있어요. Ctrl+Shift+T로 다시 연 뒤 해 주세요.");
        assert_eq!(app.history.undo.len(), 1, "nothing is lost");
        std::mem::swap(&mut app.views[1], &mut shut);
        app.quiet();
        app.undo_redo(&ctx, false);
        assert_eq!(height(&app, 1, 4), b);
        assert!(app.history.undo.is_empty());
    }

    #[test]
    fn a_comment_is_undone_where_its_file_is_shown_now() {
        let ctx = egui::Context::default();
        let guard = comment_dir("undo_content_moved");
        let mut app = comment_app(&ctx, &guard, false);
        app.views[0].select(0, false);
        app.quiet();
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        assert_eq!(app.views[0].comments.list.len(), 1);
        until_saved(&ctx, &mut app);
        // The view moves to another place of the window.
        dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
        app.views.swap(0, 1);
        app.quiet();
        undo_key(&ctx, &mut app);
        assert_eq!(app.views[1].comments.list.len(), 0, "{}", note(&app));
        assert!(note(&app).starts_with("Undo · Comment 1 removed"), "{}", note(&app));
        redo_key(&ctx, &mut app);
        assert_eq!(app.views[1].comments.list.len(), 1);
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn a_name_is_undone_without_the_display_changes_around_it() {
        let ctx = egui::Context::default();
        let mut app = one_file(&ctx);
        app.settings.marker_order = vec!["M".into()];
        app.settings.scene.grid = !app.settings.scene.grid;
        app.observe(true);
        assert_eq!(app.history.kinds(), ["Options"]);
        app.settings.graph_opacity = 41;
        app.observe(true);
        let (grid, opacity) = (app.settings.scene.grid, app.settings.graph_opacity);
        app.undo_redo(&ctx, false);
        assert!(app.settings.marker_order.is_empty());
        assert_eq!((app.settings.scene.grid, app.settings.graph_opacity), (grid, opacity));
        app.undo_redo(&ctx, true);
        assert_eq!(app.settings.marker_order, ["M"]);
        assert_eq!((app.settings.scene.grid, app.settings.graph_opacity), (grid, opacity));
    }

    #[test]
    fn a_saved_folder_comes_back_and_what_was_folded_since_stays() {
        let ctx = egui::Context::default();
        let temp = tak_core::test_support::TempDir::new("undo_content_folders");
        let mut app = one_file(&ctx);
        app.workspace.add_root(temp.as_ref().to_path_buf());
        app.observe(true);
        assert_eq!(app.history.kinds(), ["Folders"]);
        app.explorer.editors_collapsed = true;
        app.observe(true);
        assert_eq!(app.history.kinds(), ["Folders"], "folding is no step");
        app.undo_redo(&ctx, false);
        assert!(app.workspace.roots().is_empty() && app.explorer.editors_collapsed);
        app.undo_redo(&ctx, true);
        assert_eq!(app.workspace.roots(), [temp.as_ref().to_path_buf()]);
    }
}
