mod scene_marker_menu {
    use super::*;
    use eframe::egui::{Event, PointerButton, Pos2, Rect, Shape};
    use tak_core::edit::{EditDocument, PreparedInput, RawSample, RawTrack};

    fn menu_item(output: &egui::FullOutput, name: &str) -> Rect {
        fn find(shape: &Shape, name: &str) -> Option<Rect> {
            match shape {
                Shape::Text(text) if text.galley.text() == name => {
                    Some(Rect::from_min_size(text.pos, text.galley.size()))
                }
                Shape::Vec(items) => items.iter().find_map(|shape| find(shape, name)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| find(&shape.shape, name))
            .unwrap_or_else(|| panic!("missing menu item {name}"))
    }

    fn open(ctx: &egui::Context, app: &mut TakViewerApp, at: Pos2) -> egui::FullOutput {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame_with(ctx, app, vec![Event::PointerMoved(at)]);
        frame_with(ctx, app, vec![button(true)]);
        frame_with(ctx, app, vec![button(false)]);
        assert!(app.scene_marker_menu.is_open());
        frame_with(ctx, app, vec![])
    }

    fn hover(ctx: &egui::Context, app: &mut TakViewerApp, at: Pos2) -> egui::FullOutput {
        frame_with(ctx, app, vec![Event::PointerMoved(at)]);
        frame_with(ctx, app, vec![])
    }

    fn sample(track: &RawTrack, frame: u32) -> Option<RawSample> {
        track
            .samples
            .iter()
            .find(|sample| sample.frame() == frame)
            .copied()
    }

    fn read_saved(path: PathBuf) -> DocumentSnapshot {
        let (prepared, _) = PreparedInput::read_from_path(&path).unwrap();
        let mut document = EditDocument::unloaded(path);
        document
            .install_prepared(document.revision(), prepared)
            .unwrap();
        document.snapshot()
    }

    fn assert_same_tracks(left: &DocumentSnapshot, right: &DocumentSnapshot) {
        assert_eq!(left.tracks().count(), right.tracks().count());
        for track in left.tracks() {
            let other = right.track(&track.uid).expect("same UID");
            assert_eq!(track.label, other.label);
            assert_eq!(track.samples, other.samples, "exact 16-byte samples");
        }
    }

    fn save_and_read(
        ctx: &egui::Context,
        app: &mut TakViewerApp,
        path: PathBuf,
    ) -> DocumentSnapshot {
        app.save_markers(ctx, 0, false, false);
        wait(ctx, app, |app| !app.marker_saving(0));
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
        read_saved(path)
    }

    // live2 §7. Confirm range and entire take separately.
    #[test]
    fn live2_delete_confirmation_and_undo() {
        for range in [Some((3, 7)), None] {
            let ctx = egui::Context::default();
            let (_dir, mut app) = fixture(&ctx);
            app.views[0].range = range;
            app.views[0].select(0, false);
            app.quiet();
            for choice in ["No", "Yes"] {
                run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
                assert!(!app.marker_job_running(0));
                assert!(app.marker_delete.is_some(), "{choice}: {:?}", key_focus::target(&ctx));
                frame_with(&ctx, &mut app, vec![]);
                let output = frame_with(&ctx, &mut app, vec![]);
                menu_item(&output, "Delete selected markers?");
                menu_item(&output, "(for labeled markers this removes marker data only)");
                click_at(&ctx, &mut app, menu_item(&output, choice).center());
                if choice == "No" { assert!(!app.marker_job_running(0) && !app.views[0].marker_dirty()); }
            }
            wait(&ctx, &mut app, |app| !app.marker_job_running(0));
            let edited = snapshot(&app);
            let a = edited.track(&A).unwrap();
            assert_eq!(a.label, Some(KEY_A));
            assert!(sample(a, 3).is_none() && sample(a, 7).is_none());
            assert_eq!(sample(a, 8).is_some(), range.is_some());
            undo_key(&ctx, &mut app);
            wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
            assert!(sample(snapshot(&app).track(&A).unwrap(), 3).is_some());
        }
    }

    // Motive live2 §5, shots 35, 37 and 39. Test actual nested menus.

    // Motive live2 §2, shots 45–53 and 63. Only edit a temporary TAKM.

    // Motive live2 §2, shots 56, 71 and 77. Pick B before A despite UID order.
    #[test]
    fn live2_release_order_suffix_and_relabel() {
        let ctx = egui::Context::default();
        let (dir, mut app) = fixture(&ctx);
        let names = |doc: &DocumentSnapshot| doc.track_order().iter()
            .filter_map(|id| doc.track(id)).filter(|t| t.label.is_none())
            .map(|t| t.name.clone()).collect::<Vec<_>>();
        app.views[0].select(1, false);
        app.views[0].select(0, true);
        app.unlabel_selected(&ctx, 0);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        let first = snapshot(&app);
        assert_eq!(names(&first), ["FKA-B", "FKA-A"]);
        app.views[0].set_range(8, 9);
        app.views[0].pb.set_frame(8, 0.0);
        app.views[0].select(1, false);
        app.unlabel_selected(&ctx, 0);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        let second = snapshot(&app);
        assert_eq!(names(&second), ["FKA-B", "FKA-A", "FKA-B (2)"]);
        app.assign_label_to_point(&ctx, 0, *second.track_order().last().unwrap(), KEY_B);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        assert_eq!(names(&snapshot(&app)), names(&first));
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_eq!(names(&snapshot(&app)), names(&second));
        let saved = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
        assert_eq!(names(&saved), names(&second));
        assert_same_tracks(&saved, &second);
    }

    // Motive live2 §3. Click B with A armed. Preserve displaced A bytes under FKA-B.
    #[test]
    fn live2_collision_uses_clicked_name() {
        let ctx = egui::Context::default();
        let (dir, mut app) = fixture(&ctx);
        let original = read_saved(dir.join("labels.takm"));
        app.label_sample(&ctx, 0, B);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        let edited = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
        let free = edited.tracks().find(|t| t.label.is_none()).unwrap();
        assert_eq!(free.name, "FKA-B");
        for f in 2..=8 {
            let a = sample(original.track(&A).unwrap(), f);
            let b = sample(original.track(&B).unwrap(), f);
            let moved = (3..=7).contains(&f) && b.is_some();
            assert_eq!(sample(edited.track(&A).unwrap(), f), if moved { b } else { a });
            assert_eq!(sample(edited.track(&B).unwrap(), f), if moved { None } else { b });
            assert_eq!(sample(free, f), if moved { a } else { None });
        }
    }

    #[test]
    fn live2_named_point_menu_disables_label_and_omits_remove() {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture(&ctx);
        app.settings.graph_float = false;
        frame_with(&ctx, &mut app, vec![]);
        let point = marker_on_screen(&app, 0);
        let output = open(&ctx, &mut app, point);
        let label = menu_item(&output, "Label Marker");
        assert!(menu_item(&output, "Marker Info").top() < label.top());
        assert!(label.top() < menu_item(&output, "Unlabel Marker(s)").top());
        assert!(text_rects(&output, "Remove Marker").is_empty());
        let hover = hover(&ctx, &mut app, label.center());
        assert_eq!(text_rects(&hover, "A").len(), text_rects(&output, "A").len());
        assert!(!app.views[0].marker_dirty());
    }

    #[test]
    fn marker_menu_label_matches_quicklabel_bytes_and_keeps_the_armed_label() {
        let ctx = egui::Context::default();
        let (dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        app.settings.scene.unlabeled = true;
        app.settings.graph_float = false;
        let path = dir.join("labels.takm");
        let original = read_saved(path.clone());
        app.views[0].select(6, false);
        app.views[0].cam.pivot = app.views[0].data.as_ref().unwrap().markers[6].position(5).unwrap();
        app.views[0].armed_label = Some(KEY_B);
        frame_with(&ctx, &mut app, vec![]);
        app.quiet();

        let before_count = steps(&app, 0).0;
        let before_selection = app.views[0].edit_selection_state();
        let point = marker_on_screen(&app, 6);
        let output = open(&ctx, &mut app, point);
        assert_eq!(app.views[0].edit_selection_state(), before_selection);
        menu_item(&output, "Selected Markers (1)");

        let submenu = hover(&ctx, &mut app, menu_item(&output, "Label Marker").center());
        let destination = menu_item(&submenu, "A").center();
        click_at(&ctx, &mut app, destination);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        assert_eq!(steps(&app, 0), (before_count + 1, 0), "{:?}", app.takm_note);
        let edited = snapshot(&app);
        let after_selection = app.views[0].edit_selection_state();
        assert_eq!(app.views[0].armed_label, Some(KEY_B));

        let source = original.track(&[7; 16]).unwrap();
        let target = original.track(&A).unwrap();
        let displaced = edited.tracks().find(|track| track.label.is_none() && sample(track, 5).is_some()).unwrap();
        for frame in [3, 5, 7] {
            assert_eq!(
                sample(edited.track(&A).unwrap(), frame),
                sample(source, frame)
            );
            assert_eq!(sample(displaced, frame), sample(target, frame));
        }
        assert_eq!(sample(edited.track(&A).unwrap(), 4), sample(source, 4));
        assert_eq!(sample(edited.track(&[7; 16]).unwrap(), 8), sample(source, 8));
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &original);
        assert_eq!(app.views[0].edit_selection_state(), before_selection);
        redo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &edited);
        assert_eq!(app.views[0].edit_selection_state(), after_selection);
        assert_same_tracks(&save_and_read(&ctx, &mut app, path), &edited);

        let quick_ctx = egui::Context::default();
        let (_dir, mut quick) = fixture_from(&quick_ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        quick.settings.scene.unlabeled = true;
        quick.settings.graph_float = false;
        quick.views[0].cam.pivot = quick.views[0].data.as_ref().unwrap().markers[6].position(5).unwrap();
        frame_with(&quick_ctx, &mut quick, vec![]);
        let point = marker_on_screen(&quick, 6);
        click_at(&quick_ctx, &mut quick, point);
        wait(&quick_ctx, &mut quick, |app| !app.marker_job_running(0));
        let quick_edit = snapshot(&quick);
        for uid in [A, [7; 16]] {
            assert_eq!(
                edited.track(&uid).unwrap().samples,
                quick_edit.track(&uid).unwrap().samples
            );
        }
        assert_eq!(
            displaced.samples,
            quick_edit
                .tracks()
                .find(|t| t.label.is_none() && sample(t, 5).is_some())
                .unwrap()
                .samples
        );
        assert_eq!(quick.views[0].armed_label, Some(KEY_B));
    }

    #[test]
    fn marker_menu_unlabels_the_named_selection_and_reopens_exact_samples() {
        let ctx = egui::Context::default();
        let (dir, mut app) = fixture(&ctx);
        app.settings.graph_float = false;
        let path = dir.join("labels.takm");
        app.views[0].select(1, true);
        frame_with(&ctx, &mut app, vec![]);
        app.quiet();
        let before = app.views[0].edit_selection_state();
        let point = marker_on_screen(&app, 0);
        let output = open(&ctx, &mut app, point);
        assert_eq!(app.views[0].edit_selection_state(), before);
        menu_item(&output, "Selected Markers (2)");

        let info = hover(&ctx, &mut app, menu_item(&output, "Marker Info").center());
        menu_item(&info, &format!("Distance  {}", app.views[0].measurement(true).unwrap().text()));
        let p = app.views[0].data.as_ref().unwrap().markers[1]
            .position(5)
            .unwrap();
        menu_item(&info, &format!("X  {:.2} mm", p.x * 1000.0));
        menu_item(&info, &format!("Y  {:.2} mm", p.y * 1000.0));
        menu_item(&info, &format!("Z  {:.2} mm", p.z * 1000.0));
        let undo = steps(&app, 0).0;
        let unlabel = menu_item(&output, "Unlabel Marker(s)").center();
        hover(&ctx, &mut app, unlabel);
        click_at(&ctx, &mut app, unlabel);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        // Fully labeled file: Unlabel copies a labeled marker record (no Unlabeled donor needed).
        assert_eq!(steps(&app, 0), (undo + 1, 0), "{:?}", app.takm_note);
        assert!(snapshot(&app).tracks().any(|t| t.label.is_none()));
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert!(snapshot(&app).tracks().all(|t| t.label.is_some()));

        // Keep both named points at frame 5, and create an Unlabeled point at frame 3.
        app.views[0].set_range(3, 3);
        app.assign_label_to_point(&ctx, 0, B, KEY_A);
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        let original = save_and_read(&ctx, &mut app, path.clone());
        assert_eq!(
            original
                .tracks()
                .filter(|track| track.label.is_none())
                .count(),
            1
        );
        app.views[0].set_range(3, 7);
        app.views[0].select_many(vec![0, 1], Some(1), false);
        frame_with(&ctx, &mut app, vec![]);
        app.quiet();
        let before = app.views[0].edit_selection_state();
        let undo = steps(&app, 0).0;
        let point = marker_on_screen(&app, 0);
        let output = open(&ctx, &mut app, point);
        click_at(
            &ctx,
            &mut app,
            menu_item(&output, "Unlabel Marker(s)").center(),
        );
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        let edited = snapshot(&app);
        assert_eq!(steps(&app, 0), (undo + 1, 0), "{:?}", app.takm_note);
        for uid in [A, B] {
            let track = original.track(&uid).unwrap();
            for sample in track
                .samples
                .iter()
                .filter(|sample| (3..=7).contains(&sample.frame()))
            {
                assert_eq!(
                    self::sample(edited.track(&uid).unwrap(), sample.frame()),
                    None
                );
                assert!(edited
                    .tracks()
                    .any(|t| t.label.is_none() && t.samples.contains(sample)));
            }
        }
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &original);
        assert_eq!(app.views[0].edit_selection_state(), before);
        redo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_same_tracks(&snapshot(&app), &edited);
        assert_same_tracks(&save_and_read(&ctx, &mut app, path), &edited);
    }

    #[test]
    fn marker_menu_unlabel_uses_the_right_clicked_view_and_ignores_popup_undo() {
        let ctx = egui::Context::default();
        let (dir, mut app) = fixture(&ctx);
        app.settings.graph_float = false;
        let path = dir.join("other.takm");
        std::fs::copy(dir.join("labels.takm"), &path).unwrap();
        dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
        app.open_in(&ctx, 1, path);
        wait(&ctx, &mut app, |app| {
            app.views[1].data.is_some() && !app.views[1].busy()
        });
        app.activate(0);
        app.views[1].pb.set_frame(5, 0.0);
        frame_with(&ctx, &mut app, vec![]);
        app.quiet();
        let view = &app.views[1];
        let xyz = view.data.as_ref().unwrap().markers[1].position(5).unwrap();
        let point = view.cam.view(view.scene_rect).project(xyz).unwrap().0;
        assert_eq!(markers_at(&app, 1, point), Some(1));
        let output = open(&ctx, &mut app, point);
        menu_item(&output, "Selected Markers (1)");
        assert_eq!(app.views[1].primary, Some(1));
        let history = steps(&app, 1);
        undo_key(&ctx, &mut app);
        assert_eq!(steps(&app, 1), history);
        assert_eq!(app.views[1].primary, Some(1));
        assert!(app.scene_marker_menu.is_open());

        app.active = 0;
        click_at(&ctx, &mut app, menu_item(&output, "Unlabel Marker(s)").center());
        wait(&ctx, &mut app, |app| !app.marker_job_running(1));
        assert!(app.views[1].marker_dirty(), "{:?}", app.takm_note);
        assert!(!app.views[0].marker_dirty());
        assert!(!app.views[1].data.as_ref().unwrap().markers[1].present(5));
        assert!(app.views[0].data.as_ref().unwrap().markers[1].present(5));
    }
}
