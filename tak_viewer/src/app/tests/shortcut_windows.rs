use super::{shortcut_routes::{finish, keys, record}, support::*};
use crate::app::*;

#[test]
fn escape_reports_the_window_reorder_and_view_picks_separately() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _dir = record(&ctx, &mut app, "escape_owners");
    app.show_help = true;
    run_frame(&ctx, &mut app, &[]);
    let esc = [(Modifiers::NONE, Key::Escape)];
    run_frame(&ctx, &mut app, &esc);
    assert!(!app.show_help);
    app.labeling_reorder = true;
    run_frame(&ctx, &mut app, &esc);
    assert!(!app.labeling_reorder);
    app.pick_views_for_shot(&[0]);
    run_frame(&ctx, &mut app, &esc);
    assert!(app.view_pick_order(0).is_none());
    let rows = finish(&mut app, false);
    for kind in ["escape", "label_reorder", "view_tag_pick"] {
        assert!(rows.iter().any(|r| r["kind"] == kind && r["source"]["shortcut"] == Key::Escape.name()), "{kind}");
    }
}

#[test]
fn unsaved_cancel_keeps_escape_across_dialog_draw() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    super::editor_batch::editor_batch_prepare_dirty(&mut app, 0);
    let _dir = record(&ctx, &mut app, "cancel_dirty");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert!(app.dirty_prompt.is_some());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.dirty_prompt.is_none());
    let rows = finish(&mut app, false);
    assert!(rows.iter().any(|r| r["details"]["data"]["item"] == "Cancel" && r["source"]["shortcut"] == Key::Escape.name()));
}

#[test]
fn bundle_declining_update_keeps_the_unsaved_edit_and_logs_one_choice() {
    let ctx = egui::Context::default();
    let dir = comment_dir("update_offer");
    let mut app = one_view(&ctx);
    super::editor_batch::editor_batch_prepare_dirty(&mut app, 0);
    let tab = app.layout_tabs.active_id();
    app.updater = crate::platform::update::Updater::offer_for_test(&dir);
    let _log = record(&ctx, &mut app, "update_offer_log");
    super::shortcut_routes::click_text(&ctx, &mut app, "Not now");
    assert_eq!(app.layout_tabs.active_id(), tab);
    assert!(app.views[0].marker_dirty() && app.dirty_prompt.is_none());
    assert!(!app.updater.is_open() && !app.updater.restarting() && !app.exit_approved);
    let rows = finish(&mut app, false);
    let clicks: Vec<_> = rows.iter().filter(|r| r["kind"] == "update").collect();
    assert_eq!(clicks.len(), 1);
    assert!(clicks[0]["text"].as_str().unwrap().starts_with("Not now"));
    assert_eq!(clicks[0]["source"]["by"], "mouse");
    assert_eq!(clicks[0]["source"]["via"], "button");
}

#[test]
fn restart_records_the_click_before_asking_about_a_hidden_edit() {
    use super::shortcut_routes::click_text;
    let ctx = egui::Context::default();
    let dir = comment_dir("restart_hidden");
    let mut app = one_view(&ctx);
    super::editor_batch::editor_batch_prepare_dirty(&mut app, 0);
    let edited = app.layout_tabs.active_id().unwrap();
    let clicked = next_empty_tab(&mut app);
    app.updater = crate::platform::update::Updater::installed_for_test(&dir, false);
    let _log = record(&ctx, &mut app, "restart_actions");
    click_text(&ctx, &mut app, "Restart");
    assert_eq!(app.layout_tabs.active_id(), Some(edited));
    assert!(app.dirty_prompt.is_some() && !app.updater.restarting() && !app.exit_approved);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.dirty_prompt.is_none() && app.updater.is_open() && !app.exit_approved);
    assert!(app.views[0].marker_dirty());

    let rows = finish(&mut app, false);
    let events: Vec<_> = rows.iter().filter(|r| r["kind"] == "update" || r["kind"] == "dirty_pending").collect();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["kind"], "update");
    assert!(events[0]["text"].as_str().unwrap().starts_with("Restart"));
    assert_eq!(events[0]["details"]["context"]["layout_tab"], clicked);
    assert_eq!(events[1]["kind"], "dirty_pending");
    assert_eq!(events[1]["details"]["context"]["layout_tab"], edited);
    for event in events {
        assert_eq!(event["source"]["actor"], "user");
        assert_eq!(event["source"]["by"], "mouse");
        assert_eq!(event["source"]["via"], "button");
    }
}

#[test]
fn refused_comment_does_not_restart_on_a_later_close() {
    let ctx = egui::Context::default();
    let dir = comment_dir("restart_conflict");
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.start_comment_edit(1, Field::Text);
    app.comment_edit.as_mut().unwrap().text = "mine".into();
    let mut other = comment(&app, 1);
    other.text = "theirs".into();
    app.views[0].comments.list.reload_one(1, Some(other));
    app.updater = crate::platform::update::Updater::installed_for_test(&dir, true);
    app.request_exit(&ctx);
    assert_eq!(app.comment_edit.as_ref().unwrap().text, "mine");
    assert!(!app.exit_approved && !app.updater.restarting());
    app.cancel_comment_edit();
    app.request_exit(&ctx);
    assert!(app.exit_approved && !app.updater.restarting());
}

#[test]
fn overlay_numbers_and_egui_zoom_keep_the_actual_key() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].overlays[0] = Some(views::Overlay::from_data(
        "other.tak".into(), views::sample_data("other.tak", &["M"])));
    let _dir = record(&ctx, &mut app, "overlay_zoom");
    let shortcuts = [(Modifiers::NONE, Key::Num2), (ctrl(), Key::Minus)];
    for key in shortcuts { run_frame(&ctx, &mut app, &[key]); }
    run_frame(&ctx, &mut app, &[]);
    assert!(!app.views[0].shown[1]);
    assert!(ctx.zoom_factor() < 1.0);
    let rows = finish(&mut app, false);
    keys(&rows, &shortcuts);
}

#[test]
fn escape_cancels_an_in_memory_ssh_request() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let _server = app.remote.manager.fake_open_list();
    let _dir = record(&ctx, &mut app, "ssh_cancel");
    app.ssh_probe_open(&ctx, "CHO_workstation", "~/data/2_gait/gait_001.tak", Some(5));
    run_frame(&ctx, &mut app, &[]);
    assert!(app.remote.manager.is_busy());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    let rows = finish(&mut app, false);
    assert!(rows.iter().any(|r| r["kind"] == "ssh" && r["details"]["data"]["command"] == "Cancel"
        && r["source"]["shortcut"] == Key::Escape.name()));
}

#[test]
fn ssh_path_enter_and_up_button_distinguish_input_devices() {
    for by in ["keyboard", "mouse"] {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let _server = app.remote.manager.fake_open_list();
        let _dir = record(&ctx, &mut app, "ssh_path");
        let out = frame_with(&ctx, &mut app, vec![]);
        let path = text_rects(&out, "~/data/2_gait")[0].center();
        if by == "keyboard" {
            click_at(&ctx, &mut app, path);
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        } else {
            let up = text_rects(&out, "↑").into_iter().find(|r| (r.center().y - path.y).abs() < 8.).unwrap();
            click_at(&ctx, &mut app, up.center());
        }
        let rows = finish(&mut app, false);
        assert!(rows.iter().any(|r| r["kind"] == "ssh" && r["details"]["data"]["command"] == "Open path"
            && r["source"]["by"] == by && r["source"]["shortcut"].is_null()), "{by}");
    }
}
