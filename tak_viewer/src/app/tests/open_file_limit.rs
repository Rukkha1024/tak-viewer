use crate::app::*;
use super::support::*;

fn fill_hidden_tabs(ctx: &egui::Context, app: &mut TakViewerApp) {
    let first = app.layout_tabs.active_id().unwrap();
    let others: Vec<_> = (0..MAX_OPEN_FILES - 1)
        .map(|i| PathBuf::from(format!("other_{i}.tak"))).collect();
    app.new_layout_tab();
    app.open_shot_tabs(ctx, &others);
    assert!(app.switch_layout_tab_internal(first));
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
}

#[test]
fn bundle1_actions_01_page_keys_replace_one_of_thirty_files_once() {
    let ctx = egui::Context::default();
    let dir = comment_dir("bundle1_cap");
    let (mut app, files) = overlay_app(&ctx, &dir, &["001.tak", "002.tak"]);
    assert!(app.open_workspace(dir.to_path_buf()));
    until_listed(&ctx, &mut app);
    fill_hidden_tabs(&ctx, &mut app);
    let _log = super::shortcut_routes::record(&ctx, &mut app, "bundle1_cap_log");
    let turns = [(Key::PageDown, 1), (Key::PageUp, 0)];
    for (key, next) in turns {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        assert_eq!(app.view().target(), Some(files[next].as_path()));
        assert_eq!(app.open_file_identities(None).len(), 30);
        arrive(&ctx, &mut app, 0);
        assert_eq!(app.current_path(), Some(files[next].as_path()));
        assert_eq!(app.open_file_identities(None).len(), 30);
    }
    assert!(app.notice.is_none());
    let rows = super::shortcut_routes::finish(&mut app, false);
    let events = |kind: &str| rows.iter().filter(|r| r["kind"] == kind).collect::<Vec<_>>();
    let requests = events("load_request");
    let changes = events("file_replace");
    let results = events("load_result");
    assert_eq!((requests.len(), changes.len(), results.len()), (2, 2, 2));
    for (i, (key, next)) in turns.into_iter().enumerate() {
        for event in [requests[i], changes[i], results[i]] {
            assert_eq!(event["source"]["by"], "keyboard", "{event}");
            assert_eq!(event["source"]["via"], "shortcut", "{event}");
            assert_eq!(event["source"]["shortcut"], key.name(), "{event}");
        }
        let change = &changes[i]["details"]["data"]["parts"][0]["data"];
        assert_eq!(change["before"]["files"][0], serde_json::json!(files[1 - next]));
        assert_eq!(change["after"]["files"][0], serde_json::json!(files[next]));
        assert_eq!(requests[i]["details"]["data"]["path"], change["after"]["files"][0]);
        assert_eq!(results[i]["source"]["cause"], requests[i]["seq"]);
        assert!(results[i]["details"]["error"].is_null());
    }
}

#[test]
fn v2a_01_page_down_replaces_the_last_reference_at_the_cap() {
    let ctx = egui::Context::default();
    let dir = comment_dir("page_at_cap");
    let (mut app, files) = overlay_app(&ctx, &dir, &["001.tak", "002.tak"]);
    assert!(app.open_workspace(dir.to_path_buf()));
    until_listed(&ctx, &mut app);
    fill_hidden_tabs(&ctx, &mut app);
    for (key, index) in [(Key::PageDown, 1), (Key::PageUp, 0)] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        assert_eq!(app.view().target(), Some(files[index].as_path()), "{key:?}: {:?}", app.notice);
        assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES, "while reading");
        assert!(app.allow_open_file(&files[index], None), "a second view can join that read");
        assert!(!app.allow_open_file(&files[1 - index], None), "the old display is not a free file");
        assert!(app.notice.take().is_some_and(|s| s.contains("30개까지")));
        arrive(&ctx, &mut app, 0);
        assert_eq!(app.current_path(), Some(files[index].as_path()));
        assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    }
    app.open_side(&ctx, files[1].clone());
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.notice.take().is_some_and(|s| s.contains("30개까지")));
    let original = app.open_file_identities(None);
    app.open(&ctx, files[1].clone());
    app.views[0].held.take().unwrap().send(views::LoadMsg::Markers(Err("failed".into()))).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.view().target(), Some(files[0].as_path()));
    assert_eq!(app.open_file_identities(None), original, "failure releases the replacement");
}

#[test]
fn v2a_01_replacement_counts_hidden_primary_overlay_and_pending_references() {
    let ctx = egui::Context::default();
    for reference in ["primary", "overlay", "pending"] {
        let mut app = one_view(&ctx);
        app.hold_loads = true;
        let first = app.layout_tabs.active_id().unwrap();
        let old = app.current_path().unwrap().to_path_buf();
        fill_hidden_tabs(&ctx, &mut app);
        let last = app.layout_tabs.tabs().last().unwrap().id;
        app.switch_layout_tab_internal(last);
        match reference {
            "primary" => app.open_side(&ctx, old.clone()),
            "overlay" => {
                arrive(&ctx, &mut app, 0);
                app.start_overlay(&ctx, 0, old.clone(), false);
                frame_with(&ctx, &mut app, vec![]);
                assert_eq!(app.views[0].overlay_target(), Some(old.as_path()));
            }
            _ => {
                let slot = app.add_empty_view(None).unwrap();
                app.views[slot].hold_load(old.clone(), None);
            }
        }
        app.switch_layout_tab_internal(first);
        assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
        app.open(&ctx, "extra.c3d".into());
        assert_eq!(app.view().target(), Some(old.as_path()), "{reference}");
        assert!(app.notice.take().is_some_and(|s| s.contains("30개까지")), "{reference}");
    }
}

#[test]
fn v2a_01_desktop_drop_counts_the_same_files_in_preview_and_on_release() {
    use crate::platform::desktop_drop::Target;
    let ctx = egui::Context::default();
    let dir = comment_dir("drop_at_cap");
    let mut app = one_view(&ctx);
    app.hold_loads = true;
    fill_hidden_tabs(&ctx, &mut app);
    for target in [Target::View(0, dock::DropZone::Center), Target::Fallback] {
        let path = dir.join(if target == Target::Fallback { "fallback.c3d" } else { "center.takm" });
        let paths = std::slice::from_ref(&path);
        assert_eq!(app.desktop_refusal(Target::NewTab, paths, None), Some(desktop_drop::Refusal::Files));
        assert_eq!(app.desktop_refusal(target, paths, None), None);
        app.desktop_drop_files(&ctx, target, paths.to_vec());
        assert_eq!(app.view().target(), Some(path.as_path()));
        arrive(&ctx, &mut app, 0);
        assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    }
}

#[test]
fn reopen_tab_key_obeys_cap_and_keeps_refused_tab_in_history() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.hold_loads = true;
    let original = app.layout_tabs.active_id().unwrap();
    let document = app.views[0].document_id().unwrap();
    app.close_layout_tab(original);

    let files: Vec<_> = (0..MAX_OPEN_FILES - 1)
        .map(|index| PathBuf::from(format!("reopen_limit_{index}.tak"))).collect();
    app.open_shot_tabs(&ctx, &files);
    let active = app.layout_tabs.active_id();
    let reopen = [(Modifiers { shift: true, ..ctrl() }, Key::T)];
    run_frame(&ctx, &mut app, &reopen);
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    assert_eq!(app.layout_tabs.active_id(), Some(original));
    assert_eq!(app.views[0].document_id(), Some(document));

    app.close_layout_tab(original);
    app.switch_layout_tab_internal(active.unwrap());
    assert_eq!(app.layout_tabs.active_id(), active);
    app.open_side(&ctx, "reopen_limit_last.tak".into());
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    let file_id = app.next_file_id;
    let live = app.open_file_identities(None);
    let seen = app.history.seen;
    run_frame(&ctx, &mut app, &reopen);
    assert!(app.layout_tabs.tab(original).is_none());
    assert_eq!(app.layout_tabs.active_id(), active);
    assert_eq!(app.open_file_identities(None), live);
    assert_eq!(app.next_file_id, file_id);
    assert_eq!(app.history.seen, seen);
    assert!(app.notice.as_ref().is_some_and(|s| s.contains("30개까지")));
    assert!(matches!(app.layout_tabs.last_closed(), Some(layout_tabs::ClosedItem::Tab(tab)) if tab.tab.id == original));
}

#[test]
fn settings_restore_caps_distinct_sources_before_starting_file_loads() {
    let ctx = egui::Context::default();
    let dir = comment_dir("settings_file_cap");
    let names: Vec<_> = (0..=MAX_OPEN_FILES).map(|index| format!("saved_{index}.tak")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let files = take_files(&dir, &names);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    app.settings.layout_tabs = Some(files.chunks(MAX_VIEWS).map(|group| {
        let slots: Vec<_> = (0..group.len() as u8).collect();
        SavedLayoutTab {
            layout: dock::editor_layout(&dock::default_layout_for(&slots)),
            views: group.iter().enumerate().map(|(slot, path)| SavedLayoutView {
                slot: slot as u8, path: path.to_string_lossy().into_owned(), spot: None,
            }).collect(),
            ..Default::default()
        }
    }).collect());
    app.restore_layout_tabs(&ctx);
    let files_open = app.open_file_identities(None);
    assert_eq!(files_open.len(), MAX_OPEN_FILES);
    let readers = app.views.iter().chain(app.layout_tabs.tabs().iter()
        .filter_map(|tab| tab.layout.as_ref()).flat_map(|runtime| runtime.views.iter()));
    assert_eq!(readers.filter(|view| view.loading.is_some()).count(), MAX_OPEN_FILES);
    assert!(!files_open.contains(&app.known_identity(&files[MAX_OPEN_FILES])));
    assert!(app.notice.as_ref().is_some_and(|s| s.contains("30개까지")));
}

#[test]
fn reopening_a_tab_with_a_pending_replacement_counts_its_displayed_file() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.hold_loads = true;
    let original = app.layout_tabs.active_id().unwrap();
    let files: Vec<_> = (0..MAX_OPEN_FILES).map(|index| PathBuf::from(format!("pending_restore_{index}.tak"))).collect();
    app.views[0].wait_for_shared(files[0].clone(), None);
    assert!(app.close_layout_tab_internal(original));
    app.open_shot_tabs(&ctx, &files);
    let live = app.open_file_identities(None);
    assert_eq!(live.len(), MAX_OPEN_FILES);
    run_frame(&ctx, &mut app, &[(Modifiers { shift: true, ..ctrl() }, Key::T)]);
    assert!(app.layout_tabs.tab(original).is_none());
    assert_eq!(app.open_file_identities(None), live);
    assert!(app.notice.as_ref().is_some_and(|s| s.contains("30개까지")));
}
