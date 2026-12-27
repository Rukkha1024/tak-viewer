use crate::app::*;
use super::support::*;

// The number a person reads = the Comment's place among the live Comments, in ID order.

/// What each drawn COMMENTS row says in its # column, top to bottom.
fn row_numbers(ctx: &egui::Context, app: &mut TakViewerApp) -> Vec<String> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(egui::Rect, String)>) {
        match shape {
            egui::Shape::Text(t) => found.push((egui::Rect::from_min_size(t.pos, t.galley.size()), t.galley.text().to_owned())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let out = frame_with(ctx, app, vec![]);
    let mut texts = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
    let mut rows: Vec<_> = app.comment_rows.iter().map(|r| r.1).collect();
    rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rows.into_iter().map(|row| {
        texts.iter().filter(|(at, _)| row.contains(at.center()))
            .min_by(|a, b| a.0.left().total_cmp(&b.0.left())).expect("a number in the row").1.clone()
    }).collect()
}

/// `long | short` text of the timeline blocks, in ID order.
fn block_texts(app: &TakViewerApp) -> Vec<String> {
    playback::BlockCache::default().get(&app.views[0].comments.list, 1, 0, 9, 0.0, 900.0)
        .iter().map(|b| format!("{} | {}", b.label, b.short)).collect()
}

#[test]
fn comment_number_after_a_second_opening_is_the_next_one_in_the_list_block_and_messages() {
    let ctx = egui::Context::default();
    let dir = comment_dir("number_reopen");
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.add_comment(&ctx, 0, vec!["M".into()], 1, 2);
    until_saved(&ctx, &mut app);
    drop(app);
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.add_comment(&ctx, 0, vec!["N".into()], 4, 6);
    until_saved(&ctx, &mut app);
    assert_eq!(ids(&app), [1, 1025], "the stored IDs stay as they were");
    assert_eq!(row_numbers(&ctx, &mut app), ["1", "2"]);
    assert_eq!(block_texts(&app), ["1 M | 1", "2 N | 2"]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Comment 2 · Double-click # to jump · Double-click to edit").len(), 1);
    assert_eq!(app.views[0].picked_words(), "Comment 2 selected");

    app.set_comment_type(&ctx, 0, 1025, "Range OK");
    assert_eq!(note(&app), "Comment 2 · Range OK");
    for (field, line) in [
        (Field::Frames, "Frames #2 · Drag ↑ +1 (Shift +10) · Enter save · Esc cancel"),
        (Field::Type, "Comment 2 type · ↑ ↓ Enter · Esc close"),
        (Field::Text, "Edit Comment 2 Comment · Enter save · Esc cancel"),
    ] {
        app.start_comment_edit(1025, field);
        let reason = app.comment_ready(0).unwrap_err();
        assert!(reason.starts_with("Comment 2"), "{reason}");
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(text_rects(&out, line).len(), 1, "{line}");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(app.comment_edit.is_none());
    }
    app.quiet();
    app.delete_comments(&ctx, 0, &[1025], true);
    assert_eq!(note(&app), concat!("Comment 2 deleted · ", command_key!(), "+Z"));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert!(note(&app).contains("Comment 2 added"), "{}", note(&app));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Y)]);
    assert!(note(&app).contains("Comment 2 removed"), "{}", note(&app));
    until_saved(&ctx, &mut app);
    let events = file_events(&dir);
    assert_eq!(events.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 1025, 1025, 1025, 1025, 1025], "the file keeps IDs");
}

#[test]
fn comment_number_closes_up_after_a_delete_and_comes_back_with_undo() {
    let ctx = egui::Context::default();
    let dir = comment_dir("number_delete");
    comments_on_disk(&dir, &[(1, &["M"], 1, 2), (1025, &["N"], 3, 4), (21504, &[], 6, 8)]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    assert_eq!(row_numbers(&ctx, &mut app), ["1", "2", "3"]);
    app.delete_comments(&ctx, 0, &[1025], true);
    assert_eq!(note(&app), concat!("Comment 2 deleted · ", command_key!(), "+Z"), "the number it had");
    assert_eq!(ids(&app), [1, 21504]);
    assert_eq!(row_numbers(&ctx, &mut app), ["1", "2"]);
    assert_eq!(block_texts(&app)[1], "2 | 2");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!(ids(&app), [1, 1025, 21504]);
    assert_eq!(row_numbers(&ctx, &mut app), ["1", "2", "3"]);
    until_saved(&ctx, &mut app);
}

#[test]
fn comment_number_stays_with_its_comment_under_another_sort() {
    let ctx = egui::Context::default();
    let dir = comment_dir("number_sort");
    comments_on_disk(&dir, &[(1, &["N"], 7, 8), (1025, &["M"], 1, 2), (2049, &[], 4, 5)]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.set_comment_sort(comment_list::Sort { key: comment_list::SortKey::Frames, desc: false });
    assert_eq!(shown_ids(&ctx, &mut app), [1025, 2049, 1]);
    assert_eq!(row_numbers(&ctx, &mut app), ["2", "3", "1"]);
    app.set_comment_sort(comment_list::Sort { key: comment_list::SortKey::Id, desc: true });
    assert_eq!(shown_ids(&ctx, &mut app), [2049, 1025, 1]);
    assert_eq!(row_numbers(&ctx, &mut app), ["3", "2", "1"]);
}

#[test]
fn comment_number_is_its_own_for_two_comments_with_one_id() {
    let ctx = egui::Context::default();
    let dir = comment_dir("number_twins");
    comments_on_disk(&dir, &[(7, &["M"], 1, 2), (7, &["N"], 4, 5), (9, &[], 7, 8)]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    assert_eq!(ids(&app), [7, 7, 9]);
    assert_eq!(row_numbers(&ctx, &mut app), ["1", "2", "3"]);
    assert_eq!(block_texts(&app), ["1 M | 1", "2 N | 2", "3 | 3"]);
}

#[test]
fn comment_number_in_a_notice_is_the_last_one_shown_when_the_comment_or_file_is_gone() {
    let ctx = egui::Context::default();
    let dir = comment_dir("number_notice");
    comments_on_disk(&dir, &[(1, &["M"], 1, 2), (1025, &["N"], 3, 4)]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let words = "Comment 2에 쓰던 글을 저장하지 못했어요.";
    for gone_file in [false, true] {
        app.start_comment_edit(1025, Field::Text);
        app.comment_edit.as_mut().unwrap().text = "typed".into();
        frame_with(&ctx, &mut app, vec![]);
        let (kept, file_id) = (app.views[0].comments.list.clone(), app.views[0].file_id);
        if gone_file {
            // Another file took the view: its own Comments must not give the number.
            app.views[0].file_id += 1000;
            app.views[0].comments.list = Default::default();
        } else {
            app.views[0].comments.list.reload_one(1025, None);
        }
        app.comment_edit_keys(&ctx);
        let notice = app.notice.take().unwrap_or_default();
        assert!(notice.starts_with(words) && notice.ends_with("typed"), "{notice}");
        app.views[0].comments.list = kept;
        app.views[0].file_id = file_id;
    }
}
