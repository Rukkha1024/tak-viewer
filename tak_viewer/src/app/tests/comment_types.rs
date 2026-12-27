use crate::app::*;
use super::support::*;

// ───────────── Comment types (Comment plan step 5) ─────────────

/// The comment the type strip is for (None = no strip).
fn strip_for(app: &TakViewerApp) -> Option<u64> {
    app.type_strip.as_ref().map(|s| s.id)
}

/// The `Comment` button of view 0's bar.
fn comment_button_at(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::Pos2 {
    let out = frame_with(ctx, app, vec![]);
    let r = app.views[0].scene_rect;
    text_rects(&out, "Comment").into_iter().find(|t| t.top() > r.bottom()).expect("Comment button").center()
}

#[test]
fn custom_type_buttons_menu_key_and_sort_share_the_list_and_save_meanings() {
    use tak_core::comment_types::{Definition, TypeList};
    let ctx = egui::Context::default();
    let dir = comment_dir("custom_type_paths");
    let path = dir.join("a.takm");
    typed_on_disk(&dir, &[(1, 2, ""), (2, 3, ""), (3, 4, "Old label"), (4, 5, "Feet OK")]);
    let original = std::fs::read(&path).unwrap();
    let fixed = fixed_part(&path);
    let original_tail = tak_core::takm::read_tail_text(&path).unwrap();
    let mut app = comments_tab_app(&ctx, &dir, false);
    assert_eq!(type_of(&app, 3), "Old label");
    assert!(comment(&app, 3).type_meaning.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let list = |a: &str, b: &str| TypeList::validate(vec![
        Definition { name: a.into(), meaning: "발이 정상이에요.".into() },
        Definition { name: b.into(), meaning: "다시 봐요.".into() },
    ]).unwrap();
    app.comment_types.types = list("Feet OK", "Check feet");
    let [_, _, note, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, note);
    let out = frame_with(&ctx, &mut app, vec![]);
    tap(&ctx, &mut app, text_rects(&out, "Check feet")[0].center());
    assert_eq!(comment(&app, 1).type_meaning.as_deref(), Some("다시 봐요."));
    let [_, _, note, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, note);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(comment(&app, 2).type_meaning.as_deref(), Some("발이 정상이에요."));
    open_type_list(&ctx, &mut app, 2);
    let item = item_at(&ctx, &mut app, "Check feet");
    tap(&ctx, &mut app, item);
    assert_eq!(comment(&app, 2).type_meaning.as_deref(), Some("다시 봐요."));
    // A changed definition does not alter a historic Comment or its undo/redo snapshot.
    app.comment_types.types = list("Check feet", "Feet OK");
    undo_key(&ctx, &mut app);
    assert!(comment(&app, 2).type_meaning.is_none(), "consecutive T and menu picks undo together");
    redo_key(&ctx, &mut app);
    assert_eq!(comment(&app, 2).type_meaning.as_deref(), Some("다시 봐요."));
    let h = header(&ctx, &mut app, "Type");
    tap(&ctx, &mut app, h);
    assert_eq!(shown_ids(&ctx, &mut app), vec![1, 2, 4, 3]);
    until_saved(&ctx, &mut app);
    let disk = tak_core::takm::read_comments(&path).unwrap().comments();
    for id in 1..=4 { assert_eq!(disk.get(id), app.views[0].comments.list.get(id)); }
    assert!(tak_core::takm::read_tail_text(&path).unwrap().starts_with(&original_tail));
    assert_fixed_part_preserved(&path, &fixed);
}

#[test]
fn one_click_types_an_existing_agent_comment_and_keeps_the_legacy_tail() {
    let ctx = egui::Context::default();
    let dir = comment_dir("type_agent_legacy_tail");
    let retired = [(1, 2, "Jitter"), (2, 3, "Marker swap"), (3, 4, "No problem"), (4, 5, "Keep this only")];
    let path = dir.join("a.takm");
    make_v1_takm(&path);
    typed_on_disk(&dir, &retired);
    let added = tak_core::comment_command::add(
        &path,
        br#"[{"markers":[],"start":5,"end":5,"text":"agent review"}]"#,
        Default::default(),
        capture::local_iso_time,
    ).unwrap();
    let added = serde_json::to_value(added).unwrap();
    let agent = added["added"][0]["id"].as_u64().unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    expand_lower_pane(&mut app);
    app.show_pane(Pane::Comments);
    let open = |app: &mut TakViewerApp| {
        app.open(&ctx, path.clone());
        let deadline = Instant::now() + Duration::from_secs(60);
        while app.views[0].comments.list.get(agent).is_none() {
            assert!(Instant::now() < deadline, "open did not load Comments: {:?}", app.error);
            frame_with(&ctx, app, vec![]);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    open(&mut app);
    let [_, _, note_cell, _] = cells_of(&ctx, &mut app, 4);
    tap(&ctx, &mut app, note_cell);
    assert_eq!((picked(&app), type_of(&app, 4).as_str()), (Some(4), "Keep this only"));
    app.close_view(0);
    assert_eq!(std::fs::read(&path).unwrap(), original, "open, pick and close are byte-identical");

    open(&mut app);
    let [_, _, note_cell, _] = cells_of(&ctx, &mut app, agent);
    tap(&ctx, &mut app, note_cell);
    assert_eq!((picked(&app), type_of(&app, agent).as_str(), list_open(&app)), (Some(agent), "", None));
    let out = frame_with(&ctx, &mut app, vec![]);
    let pane = place_of(&app, Pane::Comments);
    let table = row_of(&ctx, &mut app, 1);
    let buttons: Vec<_> = comments::TYPES.iter().map(|kind| {
        let r = text_rects(&out, kind).into_iter().find(|r| r.bottom() < table.top()).unwrap();
        assert!(pane.contains_rect(r), "{kind} is visible within {pane:?}");
        r
    }).collect();
    tap(&ctx, &mut app, buttons.last().unwrap().center());
    let last_kind = *comments::TYPES.last().unwrap();
    assert_eq!(type_of(&app, agent), last_kind);
    until_saved(&ctx, &mut app);
    assert!(std::fs::read(&path).unwrap().starts_with(&original), "edit appends after every original byte");
    undo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, agent), "");
    redo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, agent), last_kind);
    until_saved(&ctx, &mut app);
    let parsed = tak_core::takm::read_comments(&path).unwrap();
    for (id, _, kind) in retired {
        assert_eq!(parsed.comments().get(id).unwrap().comment_type, kind);
        assert_eq!(parsed.events.iter().filter(|event| event.id == id).count(), 1);
    }
    app.close_view(0);
    assert!(std::fs::read(path).unwrap().starts_with(&original), "undo, redo and close preserve the original bytes");
}

#[test]
fn post_create_type_buttons_wrap_and_fit_the_narrow_playback_bar() {
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        let font = egui::FontId::proportional(13.0);
        for (width, wraps) in [(220.0, true), (362.0, false)] {
            let deck = egui::Rect::from_min_size(egui::pos2(20.0, 400.0), egui::vec2(width, 60.0));
            let buttons = playback::type_strip_rects(ctx, deck, &tak_core::comment_types::TypeList::default());
            let strip = playback::type_strip_rect(&buttons);
            assert_eq!(buttons.len(), comments::TYPES.len());
            assert!(strip.left() >= deck.left() && strip.right() <= deck.right());
            assert!(strip.bottom() <= deck.top());
            assert_eq!(buttons.last().unwrap().top() > buttons[0].top(), wraps, "{width} pt");
            for (kind, r) in comments::TYPES.iter().zip(&buttons) {
                let label_width = ctx.fonts(|f| f.layout_no_wrap((*kind).to_owned(), font.clone(), egui::Color32::WHITE).size().x);
                assert!(r.width() > label_width && strip.contains_rect(*r), "{kind} fits its button");
            }
            for (index, a) in buttons.iter().enumerate() {
                assert!(buttons[index + 1..].iter().all(|b| !a.intersects(*b)));
            }
        }
    });
}

#[test]
fn hotkey_editor_captures_a_key_rejects_conflicts_and_adds_one_typed_comment() {
    let ctx = egui::Context::default();
    let dir = comment_dir("hotkey-type");
    let mut app = comment_app(&ctx, &dir, false);
    app.show_settings = true;
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let menu = text_rects(&out, "Hotkey…")[0].center();
    assert_eq!(text_rects(&out, "Open keyboard shortcuts for Comment types and viewer.").len(), 1);
    click_at(&ctx, &mut app, menu);
    assert!(app.hotkey_window.open);
    assert!(!app.show_settings);
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Keybinding").len(), 1);
    let command = text_rects(&out, "Add Comment: File bad")[0].center();
    let prompt = "Press desired key combination and then press ENTER.";
    let out = click_at(&ctx, &mut app, command);
    assert!(text_rects(&out, prompt).is_empty(), "first row click only selects");
    let out = click_at(&ctx, &mut app, command);
    assert_eq!(text_rects(&out, prompt).len(), 1);
    let centered = || {
        let (hotkey, capture) = ctx.memory(|memory| (
            memory.area_rect(egui::Id::new("Hotkey")).unwrap(),
            memory.area_rect(egui::Id::new("hotkey_capture")).unwrap(),
        ));
        assert!((hotkey.center() - capture.center()).length() < 1.0, "{hotkey:?} / {capture:?}");
        assert!((capture.width() - 420.0).abs() < 1.0);
    };
    centered();
    let key = Modifiers::ALT;
    let out = frame_with(&ctx, &mut app, vec![
        key_event(Key::Space, true, Modifiers::NONE),
        key_event(Key::Space, false, Modifiers::NONE),
    ]);
    assert_eq!(text_rects(&out, "같은 키를 ‘Play or Stop’에서 쓰고 있어요.").len(), 1);
    centered();
    assert!(!app.views[0].pb.playing);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert!(app.settings.comment_hotkeys.is_empty());
    run_frame(&ctx, &mut app, &[(key, Key::K), (Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.settings.comment_hotkeys["File bad"], "Alt+K");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, prompt).is_empty());
    let hotkey = ctx.memory(|memory| memory.area_rect(egui::Id::new("Hotkey")).unwrap());
    let pencil = egui::pos2(hotkey.left() + 24.0, command.y);
    let out = click_at(&ctx, &mut app, pencil);
    assert_eq!(text_rects(&out, prompt).len(), 1);
    run_frame(&ctx, &mut app, &[(key, Key::J), (Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.settings.comment_hotkeys["File bad"], "Alt+K");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, prompt).is_empty());
    run_frame(&ctx, &mut app, &[(key, Key::K)]);
    assert!(ids(&app).is_empty(), "viewer shortcut is blocked in Hotkey");

    click_at(&ctx, &mut app, text_rects(&out, "< Settings")[0].center());
    assert!(!app.hotkey_window.open && app.show_settings);
    app.show_settings = false;
    let scene_center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, scene_center);
    app.views[0].select(0, false);
    app.views[0].range = Some((2, 5));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::K)]);
    assert!(ids(&app).is_empty(), "modifiers must match exactly");
    frame_with(&ctx, &mut app, vec![key_event(Key::K, true, key)]);
    frame_with(&ctx, &mut app, vec![key_event(Key::K, true, key)]);
    frame_with(&ctx, &mut app, vec![key_event(Key::K, false, key)]);
    assert_eq!(ids(&app), vec![1], "key repeat never adds another Comment");
    let comment = app.views[0].comments.list.get(1).unwrap();
    assert_eq!((&*comment.comment_type, comment.type_meaning.as_deref()),
        ("File bad", Some("the whole file has a problem")));
    assert_eq!((comment.start, comment.end, comment.markers.as_slice()), (2, 5, &["M".to_owned()][..]));

    app.start_comment_edit(1, Field::Text);
    run_frame(&ctx, &mut app, &[(key, Key::K)]);
    assert_eq!(ids(&app), vec![1], "Comment text edit keeps the key");
    app.cancel_comment_edit();
    file_matches_memory(&ctx, &mut app, &dir);
    let events = file_events(&dir);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::Add);
    assert_eq!(events[0].comment_type, "File bad");
    undo_key(&ctx, &mut app);
    assert!(ids(&app).is_empty());
    assert_eq!(app.views[0].range, Some((2, 5)));
    redo_key(&ctx, &mut app);
    assert_eq!(ids(&app), vec![1]);
    until_saved(&ctx, &mut app);
}

#[test]
fn hotkey_shift_digit_records_searches_and_runs_the_same_comment_command() {
    let ctx = egui::Context::default();
    let dir = comment_dir("hotkey-shift-digit");
    let mut app = comment_app(&ctx, &dir, false);
    let ctrl_alt = Modifiers { alt: true, ..ctrl() };
    let shifted = Modifiers { shift: true, ..ctrl_alt };
    let tap = |logical, physical, modifiers| [true, false].map(|pressed| egui::Event::Key {
        key: logical, physical_key: Some(physical), pressed, repeat: false, modifiers,
    }).to_vec();
    app.hotkey_window.open();
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let shifted_row = text_rects(&out, "Add Comment: File bad")[0].center();
    let end_row = text_rects(&out, "Add Comment: Range bad")[0].center();
    let hint = text_rects(&out, "Type to search in keybindings")[0];
    let edge = ctx.memory(|m| m.area_rect(egui::Id::new("Hotkey")).unwrap().right());
    let record = egui::pos2(edge - 48.0, hint.center().y);

    click_at(&ctx, &mut app, shifted_row);
    click_at(&ctx, &mut app, shifted_row);
    hotkeys::note_native_digit(Key::Num1, true);
    frame_with(&ctx, &mut app, tap(Key::End, Key::Num1, ctrl_alt));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.settings.comment_hotkeys["File bad"], "Ctrl+Alt+Shift+1");

    click_at(&ctx, &mut app, end_row);
    click_at(&ctx, &mut app, end_row);
    frame_with(&ctx, &mut app, tap(Key::End, Key::End, ctrl_alt));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.settings.comment_hotkeys["Range bad"], "Ctrl+Alt+End");

    click_at(&ctx, &mut app, record);
    for (logical, physical, modifiers, native, expected, other) in [
        (Key::End, Key::Num1, ctrl_alt, Some(true), "File bad", "Range bad"),
        (Key::End, Key::Num1, shifted, Some(true), "File bad", "Range bad"),
        (Key::Num1, Key::Num1, shifted, Some(false), "File bad", "Range bad"),
        (Key::End, Key::End, ctrl_alt, None, "Range bad", "File bad"),
        (Key::End, Key::Num1, ctrl_alt, Some(false), "Range bad", "File bad"),
    ] {
        if let Some(native) = native {
            hotkeys::note_native_digit(physical, native);
        }
        let out = frame_with(&ctx, &mut app, tap(logical, physical, modifiers));
        assert_eq!(text_rects(&out, &format!("Add Comment: {expected}")).len(), 1);
        assert!(text_rects(&out, &format!("Add Comment: {other}")).is_empty());
    }
    assert!(ids(&app).is_empty());

    app.hotkey_window.close();
    frame_with(&ctx, &mut app, vec![]);
    let scene = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, scene);
    app.views[0].select(0, false);
    app.views[0].range = Some((2, 5));
    for (logical, physical, modifiers, native, expected) in [
        (Key::End, Key::Num1, ctrl_alt, Some(true), "File bad"),
        (Key::End, Key::Num1, shifted, Some(true), "File bad"),
        (Key::Num1, Key::Num1, shifted, Some(false), "File bad"),
        (Key::End, Key::End, ctrl_alt, None, "Range bad"),
        (Key::End, Key::Num1, ctrl_alt, Some(false), "Range bad"),
    ] {
        let before = ids(&app).len();
        if let Some(native) = native {
            hotkeys::note_native_digit(physical, native);
        }
        frame_with(&ctx, &mut app, tap(logical, physical, modifiers));
        let ids = ids(&app);
        assert_eq!(ids.len(), before + 1);
        assert_eq!(app.views[0].comments.list.get(*ids.last().unwrap()).unwrap().comment_type, expected);
    }
    until_saved(&ctx, &mut app);
}

#[test]
fn hotkey_search_records_exact_keys_sorts_and_clears_only_selected_comment_keys() {
    let ctx = egui::Context::default();
    let dir = comment_dir("hotkey-table");
    let mut app = comment_app(&ctx, &dir, false);
    app.start_test_action_log(&ctx, dir.join("hotkey_log"));
    app.settings.comment_hotkeys.insert("Range OK".into(), "Alt+K".into());
    app.settings.comment_hotkeys.insert("Range bad".into(), "Alt+Shift+K".into());
    app.hotkey_window.open();
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let hint = text_rects(&out, "Type to search in keybindings")[0];
    let edge = ctx.memory(|memory| memory.area_rect(egui::Id::new("Hotkey")).unwrap().right());
    let sort = egui::pos2(edge - 24.0, hint.center().y);
    let record = sort - egui::vec2(24.0, 0.0);
    let y = |out, label| text_rects(out, label)[0].center().y;
    assert!(y(&out, "Add Comment: File bad") < y(&out, "Add Comment: Range OK"));
    let out = click_at(&ctx, &mut app, sort);
    assert!(y(&out, "Add Comment: Range OK") < y(&out, "Add Comment: File bad"));
    let out = click_at(&ctx, &mut app, sort);
    assert!(y(&out, "Add Comment: File bad") < y(&out, "Add Comment: Range OK"));

    click_at(&ctx, &mut app, hint.center());
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Range bad".into())]);
    let out = click_at(&ctx, &mut app, record);
    assert_eq!(text_rects(&out, "Press a key to search").len(), 1);
    let out = frame_with(&ctx, &mut app, vec![
        key_event(Key::K, true, Modifiers::ALT),
        key_event(Key::K, false, Modifiers::ALT),
        egui::Event::Text("k".into()),
    ]);
    assert_eq!(text_rects(&out, "Add Comment: Range OK").len(), 1);
    assert!(text_rects(&out, "Add Comment: Range bad").is_empty());
    assert!(ids(&app).is_empty());
    let out = click_at(&ctx, &mut app, record - egui::vec2(24.0, 0.0));
    assert_eq!(text_rects(&out, "Add Comment: Range bad").len(), 1);
    let out = click_at(&ctx, &mut app, record);
    assert_eq!(text_rects(&out, "Add Comment: Range bad").len(), 1);
    assert!(text_rects(&out, "Add Comment: Range OK").is_empty());
    let out = click_at(&ctx, &mut app, record - egui::vec2(24.0, 0.0));
    assert_eq!(text_rects(&out, "Add Comment: Range OK").len(), 1);

    for (name, key) in [("Range OK", Key::Delete), ("Range bad", Key::Backspace)] {
        let out = frame_with(&ctx, &mut app, vec![]);
        let row = text_rects(&out, &format!("Add Comment: {name}"))[0].center();
        click_at(&ctx, &mut app, row);
        click_at(&ctx, &mut app, hint.center());
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        assert!(!app.settings.comment_hotkeys[name].is_empty(), "search owns its editing keys");
        click_at(&ctx, &mut app, row);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        assert_eq!(app.settings.comment_hotkeys[name], "");
    }
    assert!(ids(&app).is_empty());
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<_> = std::fs::read_to_string(path).unwrap().lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()).collect();
    for (kind, by, via) in [
        ("hotkey_search", "keyboard", "text_field"),
        ("hotkey_search", "mouse", "button"),
        ("hotkey_sort", "mouse", "button"),
        ("hotkey_record", "mouse", "button"),
        ("hotkey_settings", "keyboard", "list"),
    ] {
        assert!(rows.iter().any(|r| r["kind"] == kind && r["source"]["by"] == by
            && r["source"]["via"] == via && r["source"]["shortcut"].is_null()), "{kind} {by} {via}");
    }
    for row in rows.iter().filter(|r| r["kind"] == "hotkey_search") {
        assert!(!row.to_string().contains("Range bad"), "search text leaked");
    }
}

#[test]
fn a_type_strip_follows_each_new_comment_a_click_sets_the_type_and_the_next_action_closes_it() {
    // M creates a Comment and briefly shows the type buttons by the bar.
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("strip");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    // Select before creating the Comment: later direct marker picks now clear its
    // representative, while this test needs T to keep targeting the new Comment.
    app.views[0].select(0, false);
    let button_before = comment_button_at(&ctx, &mut app);
    let scene_before = app.views[0].scene_rect;
    // M short: comment 1, its strip with the full names, over the 3D right above the
    // bar's right end; nothing in the bar or the 3D moved.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!((ids(&app), strip_for(&app)), (vec![1], Some(1)));
    let out = frame_with(&ctx, &mut app, vec![]);
    let s = app.type_strip.clone().unwrap();
    let pane = place_of(&app, Pane::Comments);
    for &t in comments::TYPES {
        let rects = text_rects(&out, t);
        assert_eq!(rects.iter().filter(|r| s.rect.contains(r.center())).count(), 1, "{t} on the strip");
        assert_eq!(rects.iter().filter(|r| pane.contains(r.center())).count(), 1, "{t} in COMMENTS");
        assert_eq!(rects.len(), 2, "{t} appears only in those two places");
    }
    let scene = app.views[0].scene_rect;
    assert_eq!(scene, scene_before, "the 3D keeps its place");
    assert_eq!(comment_button_at(&ctx, &mut app), button_before, "the bar keeps its place");
    assert!(scene.contains_rect(s.rect) && s.rect.bottom() > scene.bottom() - 40.0 && s.rect.right() > scene.right() - 20.0, "over the 3D, right above the bar's right end: {:?} in {scene:?}", s.rect);
    assert!((s.rect.right() - button_before.x).abs() < 80.0, "by the Comment button");
    // No hover text on it, no action, nothing written for showing it.
    until_saved(&ctx, &mut app);
    let lines = line_count(&dir);
    let kinds = app.history.kinds();
    // Mouse moves and playback running leave it open.
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(scene.center())]);
    app.views[0].pb.toggle(ctx.input(|i| i.time));
    for _ in 0..5 {
        frame_with(&ctx, &mut app, vec![]);
    }
    app.views[0].pb.playing = false;
    // A click on the strip must not reach the selected marker in the 3D under it.
    assert_eq!(app.views[0].selected, BTreeSet::from([0]));
    app.quiet();
    assert_eq!(strip_for(&app), Some(1), "still open");
    // T (the keyboard path, the new comment is the selected one): the next type, the strip
    // stays open and marks it.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!((type_of(&app, 1).as_str(), strip_for(&app)), ("File bad", Some(1)));
    // A click on Range OK: that type, one edit line; the strip closes. With the T just
    // before it is one action (type changes of one comment in a row).
    let at = strip_button(&ctx, &mut app, 1);
    tap(&ctx, &mut app, at);
    assert_eq!((type_of(&app, 1).as_str(), strip_for(&app)), ("Range OK", None));
    assert_eq!(note(&app), "Comment 1 · Range OK");
    assert_eq!(app.history.kinds().len(), kinds.len() + 1);
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Comment"));
    file_matches_memory(&ctx, &mut app, &dir);
    let ev = file_events(&dir);
    let types: Vec<(comments::Kind, &str)> = ev[lines..].iter().map(|e| (e.kind, e.comment_type.as_str())).collect();
    assert_eq!(types, vec![(comments::Kind::Edit, "File bad"), (comments::Kind::Edit, "Range OK")]);
    assert_eq!(app.views[0].selected, BTreeSet::from([0]), "the click on the strip did not reach the 3D");
    // Ctrl+Z / Ctrl+Y: the type goes and comes back (edit lines).
    undo_key(&ctx, &mut app);
    assert_eq!((type_of(&app, 1).as_str(), note(&app).as_str()), ("", "Undo · Comment 1 edited"));
    redo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, 1), "Range OK");
    file_matches_memory(&ctx, &mut app, &dir);
    // M held over frames: the strip comes when M goes up.
    app.views[0].pb.set_frame(2, 0.0);
    app.quiet();
    key_down(&ctx, &mut app, Key::M);
    assert_eq!(strip_for(&app), None);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!((ids(&app), strip_for(&app)), (vec![1, 2], Some(2)));
    // A key elsewhere closes it and still does its job (→ steps a frame); no type.
    let f = app.views[0].pb.frame;
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    assert_eq!((app.views[0].pb.frame, strip_for(&app), type_of(&app, 2).as_str()), (f + 1, None, ""));
    // The Comment button: a strip for comment 3; a click in the seek zone closes it and
    // still moves the frame.
    let b = comment_button_at(&ctx, &mut app);
    tap(&ctx, &mut app, b);
    assert_eq!((ids(&app), strip_for(&app)), (vec![1, 2, 3], Some(3)));
    let bar = Bar::of(&app, 0);
    tap(&ctx, &mut app, bar.seek(5.0));
    assert_eq!((app.views[0].pb.frame, strip_for(&app)), (5, None));
    // The wheel closes it too; Esc closes it and still clears the range.
    tap(&ctx, &mut app, b);
    assert_eq!(strip_for(&app), Some(4));
    frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), modifiers: Modifiers::NONE }]);
    assert_eq!(strip_for(&app), None);
    tap(&ctx, &mut app, b);
    app.views[0].range = Some((1, 2));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!((strip_for(&app), app.views[0].range), (None, None));
    // Its comment deleted (Ctrl+Z of the add): it closes.
    tap(&ctx, &mut app, b);
    assert_eq!(strip_for(&app), Some(6));
    let last =app.views[0].comments.list.get(6).cloned().unwrap();
    let _ = app.write_change(&ctx, 0, EventKind::Delete, &last);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(strip_for(&app), None);
    assert!(file_events(&dir).iter().all(|e| e.kind != comments::Kind::Edit || e.id == 1), "only comment 1 got a type");
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn no_type_strip_where_comments_cannot_be_written_and_a_picture_strip_writes_nothing() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("strip_off");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 3, "")]);
    let before = std::fs::read(dir.join("a.takm")).unwrap();
    // A command run: M and the button make nothing, so no strip.
    let mut app = comment_app(&ctx, &dir, true);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!((ids(&app), strip_for(&app)), (vec![1], None));
    // `--type-strip` (pictures): drawn, but a click on it writes nothing.
    app.type_strip = Some(TypeStrip { slot: 0, file_id: app.views[0].file_id, id: 1, number: 1, rect: egui::Rect::NOTHING, note: None, buttons: Vec::new(), shot: true });
    let out = frame_with(&ctx, &mut app, vec![]);
    let strip = app.type_strip.as_ref().unwrap().rect;
    let pane = place_of(&app, Pane::Comments);
    let rects = text_rects(&out, "Range bad");
    assert_eq!(rects.iter().filter(|r| strip.contains(r.center())).count(), 1, "shown for the picture");
    assert_eq!(rects.iter().filter(|r| pane.contains(r.center())).count(), 1, "also in COMMENTS");
    assert_eq!(rects.len(), 2);
    let at = strip_button(&ctx, &mut app, 0);
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, 1), "");
    assert!(app.comments.writer.is_none());
    // T in a command run: nothing either.
    app.views[0].picked = Some(1);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 1), "");
    assert_eq!(std::fs::read(dir.join("a.takm")).unwrap(), before, "nothing written");
}

#[test]
fn t_cycles_the_selected_comments_type_and_presses_in_a_row_are_one_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("t_key");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 2, "Keep this only"), (2, 7, "")]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    // Nothing selected: T does nothing.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!((type_of(&app, 1), type_of(&app, 2), line_count(&dir)), ("Keep this only".into(), String::new(), 2));
    assert!(app.history.actions.is_empty());
    // Comment 2 selected (a row click): T goes round; back at none the presses cancel out.
    let [_, at, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, at);
    let kinds = app.history.kinds();
    for want in comment_list::type_choices(&tak_core::comment_types::TypeList::default()) {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
        assert_eq!(type_of(&app, 2), want);
        assert_eq!(type_of(&app, 1), "Keep this only", "only the selected one");
    }
    assert_eq!(app.history.kinds(), kinds, "a full cycle removes the undo action");
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), 2 + comments::TYPES.len() + 1, "one edit line per press");
    // Two presses: one action, its note; the tab shows the short form.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!((type_of(&app, 2).as_str(), note(&app).as_str()), ("Range OK", "Comment 2 · Range OK"));
    assert_eq!(app.history.kinds().len(), kinds.len() + 1);
    let out = frame_with(&ctx, &mut app, vec![]);
    let cell = comment_list::type_cell(app.comment_rows.iter().find(|r| r.0 == 2).unwrap().1);
    assert_eq!(text_rects(&out, "Range OK").iter().filter(|t| cell.contains(t.center())).count(), 1, "stored name in the Type box");
    // One Ctrl+Z takes both presses back; Ctrl+Y does them again.
    undo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, 2), "");
    redo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, 2), "Range OK");
    // After a frame move the next press is a new action.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 2), "Range bad");
    let k = &app.history.actions;
    assert_eq!(k[k.len() - 2..], ["Frame", "Comment"]);
    assert_eq!(app.history.kinds().len(), kinds.len() + 2, "a step of its own");
    // A held T repeats (egui marks the presses while it is down): only the real press counts.
    key_down(&ctx, &mut app, Key::T);
    assert_eq!(type_of(&app, 2), "File OK");
    for _ in 0..3 {
        frame_with(&ctx, &mut app, vec![key_event(Key::T, true, Modifiers::NONE)]);
    }
    key_up(&ctx, &mut app, Key::T);
    assert_eq!(type_of(&app, 2), "File OK", "the auto-repeat did nothing");
    // During a cell edit (here the note box has the keys): T does nothing.
    let [_, _, note_cell, _] = cells_of(&ctx, &mut app, 2);
    double_click(&ctx, &mut app, note_cell);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Text));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 2), "File OK");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    // The type list open (type-combo; no text box): T and M do nothing, the list stays.
    let t = comment_list::type_point(row_of(&ctx, &mut app, 2));
    tap(&ctx, &mut app, t);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Type));
    assert!(!ctx.wants_keyboard_input());
    until_saved(&ctx, &mut app);
    let lines = line_count(&dir);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!((type_of(&app, 2).as_str(), ids(&app), line_count(&dir)), ("File OK", vec![1, 2], lines));
    assert_eq!(app.comment_edit.as_ref().map(|e| (e.id, e.field)), Some((2, Field::Type)), "still open");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.comment_edit.is_none());
    // A text field has the keys (path dialog): T is a letter there.
    app.open_path_dialog();
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 2), "File OK");
    app.path_input = None;
    let [_, at, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, at);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 1), "");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(type_of(&app, 1), "File bad");
    undo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, 1), "Keep this only");
    file_matches_memory(&ctx, &mut app, &dir);
}
