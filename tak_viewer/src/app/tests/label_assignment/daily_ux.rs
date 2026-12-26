mod daily_ux {
    use super::*;
    use super::scene_marker_menu::{hover, label_pane, menu_item, open};
    use egui::{pos2, Pos2, Rect};
    use std::sync::mpsc;
    use tak_core::view_data::ViewData;

    // UX audit 2026-12-22: steps, hidden sides, Comment text, label menu, messages.

    #[test]
    fn s_and_a_go_down_the_left_column_then_the_right_and_stop_at_the_ends() {
        let ctx = egui::Context::default();
        let mut app = window_app();
        let mut take = views::sample_take("steps.tak", &["LA", "RA", "LB", "RB", "C7"]);
        for (i, t) in take.trajectories.iter_mut().enumerate() {
            t.kind = tak_core::tak::MarkerKind::Template;
            t.parent_uid = Some([90; 16]);
            t.slot = Some(i as i32 + 1);
        }
        let (_tx, rx) = mpsc::channel();
        app.views[0].show(ViewData::build(take), rx, 11, 1.0, 0.0);
        app.views[0].fresh = false;
        frame_with(&ctx, &mut app, vec![]);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.marker_ui[0].labeling.pane_columns.get(), 2);
        let armed = |app: &TakViewerApp| app.views[0].armed_label.map(|k| ["LA", "RA", "LB", "RB", "C7"][k.slot as usize - 1]);
        for want in ["LA", "LB", "C7", "RA", "RB", "RB"] {
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::S)]);
            assert_eq!(armed(&app), Some(want));
        }
        for want in ["RA", "C7", "LB", "LA", "LA"] {
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::A)]);
            assert_eq!(armed(&app), Some(want));
        }
        // One column on screen: its own order.
        label_pane(&ctx, &mut app, 200.0, vec![]);
        assert_eq!(app.marker_ui[0].labeling.pane_columns.get(), 1);
        app.labeling_action(&ctx, 0, crate::ui::labeling::LabelingAction::StepLabel { forward: true });
        assert_eq!(armed(&app), Some("RA"));
    }

    #[test]
    fn ctrl_alt_b_twice_keeps_two_panels_side_by_side_in_the_window() {
        let ctx = egui::Context::default();
        let mut app = window_app();
        dock::hide(&mut app.dock, Pane::EditTools);
        dock::hide(&mut app.dock, Pane::Selected);
        let (_, node, _) = app.dock.find_tab(&Pane::Labeling).unwrap();
        app.dock.main_surface_mut().split_right(node, 0.52, vec![Pane::EditTools]);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let rects = |app: &TakViewerApp| [Pane::Explorer, Pane::Labeling, Pane::EditTools].map(|p| {
            let (surface, node, _) = app.dock.find_tab(&p).unwrap();
            app.dock[surface][node].rect().unwrap()
        });
        let before = rects(&app);
        assert!(before[1].right() <= before[2].left() && before[1].top() == before[2].top());
        let mods = Modifiers { alt: true, ..ctrl() };
        run_frame(&ctx, &mut app, &[(mods, Key::B)]);
        assert!(!dock::has(&app.dock, Pane::Labeling) && !dock::has(&app.dock, Pane::EditTools));
        run_frame(&ctx, &mut app, &[(mods, Key::B)]);
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        for (a, b) in rects(&app).into_iter().zip(before) {
            assert!((a.min - b.min).length() < 0.5 && (a.max - b.max).length() < 0.5, "{a:?} {b:?}");
        }
    }

    fn strip_text(app: &TakViewerApp) -> Option<String> {
        app.type_strip.as_ref()?.note.as_ref().map(|n| n.text.clone())
    }

    fn typed(s: &str) -> Vec<egui::Event> {
        vec![egui::Event::Text(s.into())]
    }

    #[test]
    fn enter_after_m_writes_the_comment_text_with_the_comments_panel_closed() {
        let ctx = egui::Context::default();
        let dir = comment_dir("strip_text");
        let mut app = comment_app(&ctx, &dir, false);
        assert!(!dock::has(&app.dock, Pane::Comments));
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(text_rects(&out, "Enter = write").len(), 1);
        assert!(!ctx.wants_keyboard_input(), "M alone takes no keyboard");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert_eq!(strip_text(&app), Some(String::new()));
        assert!(ctx.wants_keyboard_input());
        // Letters that are shortcuts are text now: keys and their text arrive together.
        let (frame, armed, picks) = (app.views[0].pb.frame, app.views[0].armed_label, app.views[0].selected.clone());
        for (key, letter) in [(Key::F, "f"), (Key::T, "t"), (Key::Space, " "), (Key::X, "x"), (Key::M, "m"), (Key::S, "s")] {
            frame_with(&ctx, &mut app, vec![key_event(key, true, Modifiers::NONE), egui::Event::Text(letter.into()), key_event(key, false, Modifiers::NONE)]);
        }
        assert_eq!(strip_text(&app).as_deref(), Some("ft xms"));
        assert_eq!((app.views[0].pb.frame, app.views[0].armed_label, &app.views[0].selected, app.views[0].pb.playing), (frame, armed, &picks, false));
        assert_eq!((ids(&app), type_of(&app, 1)), (vec![1], String::new()));
        // The last letter and Enter in one frame; the wheel and mouse moves change nothing.
        frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), modifiers: Modifiers::NONE }]);
        let steps_before = app.history.kinds().len();
        frame_with(&ctx, &mut app, vec![egui::Event::Text("가".into()), key_event(Key::Enter, true, Modifiers::NONE)]);
        assert_eq!((comment(&app, 1).text.as_str(), app.type_strip.is_none()), ("ft xms가", true));
        assert!(!ctx.wants_keyboard_input());
        assert_eq!(app.history.kinds().len(), steps_before + 1, "one undo step");
        until_saved(&ctx, &mut app);
        assert_eq!(tail_read(&dir.join("a.takm")).unwrap().unwrap().comments().get(1).unwrap().text, "ft xms가");
        undo_key(&ctx, &mut app);
        assert_eq!((ids(&app), comment(&app, 1).text.as_str()), (vec![1], ""));
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn comment_text_esc_click_types_and_held_enter() {
        let ctx = egui::Context::default();
        let dir = comment_dir("strip_text_ends");
        let mut app = comment_app(&ctx, &dir, false);
        let open = |app: &mut TakViewerApp| {
            run_frame(&ctx, app, &[(Modifiers::NONE, Key::M)]);
            run_frame(&ctx, app, &[(Modifiers::NONE, Key::Enter)]);
            assert_eq!(strip_text(app), Some(String::new()));
        };
        // Esc: the Comment stays, without text. The yellow range is not cleared by it.
        open(&mut app);
        app.views[0].range = Some((1, 2));
        frame_with(&ctx, &mut app, typed("no"));
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert_eq!((ids(&app), comment(&app, 1).text.as_str(), app.type_strip.is_none()), (vec![1], "", true));
        assert_eq!(app.views[0].range, Some((1, 2)));
        app.views[0].range = None;
        // An Enter key held down opens it and does not store at once.
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        for _ in 0..3 { key_down(&ctx, &mut app, Key::Enter); }
        key_up(&ctx, &mut app, Key::Enter);
        assert!(app.type_strip.is_some());
        // A type button: the type is set, the text goes on.
        frame_with(&ctx, &mut app, typed("left"));
        let at = strip_button(&ctx, &mut app, 1);
        tap(&ctx, &mut app, at);
        assert_eq!((type_of(&app, 2).as_str(), strip_text(&app).as_deref()), ("Range OK", Some("left")));
        frame_with(&ctx, &mut app, typed(" foot"));
        // A click elsewhere stores the text and still does its own work.
        let bar = Bar::of(&app, 0);
        tap(&ctx, &mut app, bar.seek(5.0));
        assert_eq!((comment(&app, 2).text.as_str(), type_of(&app, 2).as_str()), ("left foot", "Range OK"));
        assert_eq!((app.views[0].pb.frame, app.type_strip.is_none()), (5, true));
        // Without a new Comment, Enter belongs to others.
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert!(app.type_strip.is_none() && !ctx.wants_keyboard_input());
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn esc_leaves_only_the_text_field_and_a_failed_write_keeps_the_text() {
        let ctx = egui::Context::default();
        let dir = comment_dir("strip_text_fail");
        let mut app = comment_app(&ctx, &dir, false);
        app.views[0].select(0, false);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        app.views[0].range = Some((1, 2));
        app.show_help = true;
        frame_with(&ctx, &mut app, typed("left"));
        // Held Esc: the field only. Help, range, picks and the Comment stay.
        for _ in 0..3 { key_down(&ctx, &mut app, Key::Escape); }
        key_up(&ctx, &mut app, Key::Escape);
        assert!(app.type_strip.is_none() && app.show_help && !ctx.wants_keyboard_input());
        assert_eq!((app.views[0].range, app.views[0].selected.clone(), comment(&app, 1).text.as_str()), (Some((1, 2)), BTreeSet::from([0]), ""));
        app.show_help = false;
        app.views[0].range = None;
        // Not writable now: the field and its text stay, and a Notice says why.
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        frame_with(&ctx, &mut app, typed("keep me"));
        until_saved(&ctx, &mut app);
        app.no_persist = true;
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert_eq!(strip_text(&app).as_deref(), Some("keep me"));
        assert!(app.notice.as_ref().is_some_and(|n| n.contains("저장하지 못했어요")), "{:?}", app.notice);
        // Esc closes that Notice first; then the text can be saved.
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(app.notice.is_none());
        assert_eq!(strip_text(&app).as_deref(), Some("keep me"));
        app.no_persist = false;
        frame_with(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert_eq!((comment(&app, 2).text.as_str(), app.type_strip.is_none()), ("keep me", true));
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn closing_the_window_stores_the_text_being_typed() {
        let ctx = egui::Context::default();
        let dir = comment_dir("strip_text_close");
        let mut app = comment_app(&ctx, &dir, false);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        frame_with(&ctx, &mut app, typed("last words"));
        app.request_exit(&ctx);
        assert_eq!(comment(&app, 1).text, "last words");
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn m_during_playback_and_t_work_as_before_and_enter_keeps_playing() {
        let ctx = egui::Context::default();
        let dir = comment_dir("strip_text_play");
        let mut app = comment_app(&ctx, &dir, false);
        app.views[0].pb.toggle(ctx.input(|i| i.time));
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
        assert_eq!((type_of(&app, 1).as_str(), app.views[0].pb.playing), ("File bad", true));
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        assert_eq!(ids(&app), vec![1, 2], "the next M marks again");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        frame_with(&ctx, &mut app, typed("ok"));
        assert!(app.views[0].pb.playing);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert_eq!((comment(&app, 2).text.as_str(), app.views[0].pb.playing), ("ok", true));
        // Space stops playback again: the keyboard is free.
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
        assert!(!app.views[0].pb.playing);
        until_saved(&ctx, &mut app);
    }

    #[test]
    fn label_menu_shows_every_name_in_two_columns_inside_the_window_edges() {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        app.settings.graph_float = false;
        app.settings.scene.unlabeled = true;
        // The 3D over the whole window, so that the point can be at any edge.
        for pane in Pane::PANELS { dock::hide(&mut app.dock, pane); }
        app.views[0].select(6, false);
        frame_with(&ctx, &mut app, vec![]);
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 960.0));
        let names: Vec<String> = (0..24).map(|i| format!("L{i:02}")).chain((0..23).map(|i| format!("R{i:02}"))).collect();
        let scene = app.views[0].scene_rect.shrink(12.0);
        for at in [scene.center(), pos2(scene.left(), scene.top() + 60.0), pos2(scene.right(), scene.top() + 60.0), pos2(scene.right(), scene.bottom()), pos2(scene.right() - 300.0, scene.center().y)] {
            app.views[0].select(6, false);
            // Bring the point under the pointer.
            let point = app.views[0].data.as_ref().unwrap().markers[6].position(5).unwrap();
            let view = &mut app.views[0];
            view.cam.pivot = point;
            for _ in 0..30 {
                let now = view.cam.view(view.scene_rect).project(point).unwrap().0;
                if (at - now).length() < 0.5 { break; }
                let (d, rect) = (at - now, view.scene_rect);
                view.cam.pan(d.x, d.y, rect);
            }
            assert_eq!(markers_at(&app, 0, at), Some(6), "{at:?}");
            let menu = open(&ctx, &mut app, at);
            crate::app::edit::scene_menu::use_names(&mut app, &names);
            let list = hover(&ctx, &mut app, menu_item(&menu, "Label Marker").center());
            let group = menu_item(&list, "Set").center();
            hover(&ctx, &mut app, group);
            let shown = hover(&ctx, &mut app, group);
            let rects: Vec<Rect> = names.iter().map(|n| menu_item(&shown, n)).collect();
            for r in &rects { assert!(screen.contains_rect(*r) && !r.expand(6.0).contains(group), "{at:?}: {r:?}"); }
            for i in 0..23 {
                assert!(rects[i].top() == rects[24 + i].top() && rects[i].right() < rects[24 + i].left());
            }
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
            assert!(!app.scene_marker_menu.is_open());
        }
    }

    #[test]
    fn edit_messages_name_the_marker() {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        let note = |app: &TakViewerApp| app.takm_note.as_ref().unwrap().0.clone();
        let done = |a: &TakViewerApp| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none();
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::C)]);
        wait(&ctx, &mut app, done);
        assert_eq!(note(&app), "Fill · Cubic · A · 1 gaps · 1 frames · 0 skipped");
        run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::D)]);
        wait(&ctx, &mut app, done);
        assert!(note(&app).starts_with("Unlabel · A · 5 samples"), "{}", note(&app));
        // Gaps left out: names and frames first, three at most, every one on hover.
        for (i, add) in [(1, false), (2, true), (3, true), (4, true)] { app.views[0].select(i, add); }
        app.views[0].set_range(0, 1);
        app.request_marker_delete(&ctx, 0);
        wait(&ctx, &mut app, done);
        assert_eq!(note(&app), "Delete · 4 tracks · 8 samples");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::C)]);
        wait(&ctx, &mut app, done);
        let text = "Fill · 채울 수 있는 빈 구간이 없어요. · 4 skipped · B 0–1, C 0–1, D 0–1: 빈 구간 앞과 뒤에 점이 있어야 해요. · 외 1구간";
        assert_eq!(note(&app), text);
        let out = frame_with(&ctx, &mut app, vec![]);
        let line = *text_rects(&out, text).first().expect("shown whole");
        assert!(line.right() < 1600.0 - 100.0, "{line:?}");
        let detail = &app.note_detail.as_ref().unwrap().1;
        assert_eq!(detail.lines().map(|l| l.split(':').next().unwrap()).collect::<Vec<_>>(), ["B 0–1", "C 0–1", "D 0–1", "E 0–1"]);
        // A longer line stops before the version text.
        app.takm_note = Some((text.repeat(3), ctx.input(|i| i.time)));
        let out = frame_with(&ctx, &mut app, vec![]);
        let version = text_rects(&out, &format!("TAK Viewer v{}", crate::platform::version::VERSION))[0];
        let right = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text.starts_with("Fill · ") => Some(t.pos.x + t.galley.size().x),
            _ => None,
        }).fold(0.0, f32::max);
        assert!(right > 800.0 && right < version.left(), "{right} {version:?}");
    }
}
