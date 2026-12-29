use super::*;
use crate::app::tests::next_empty_tab;

#[test]
fn ssh_failures_keep_diagnostics_out_of_action_lines_and_visible_notices() {
    let temp = tak_core::test_support::TempDir::new("ssh_action_failure");
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.start_test_action_log(&ctx, temp.join("record"));
    let diagnostic = "Permission denied: private-key-path /synthetic/confidential";
    app.remote_save_failure(&ctx, "lab", diagnostic, diagnostic);
    app.remote_action(&ctx, SshAction::Failure {
        host: "lab".into(), action: "Change Python", message: diagnostic.into(),
    });
    app.apply_ssh_events(&ctx, vec![SshEvent::Error {
        request_id: None, host: "lab".into(), message: diagnostic.into(), kind: SshErrorKind::Lost,
    }]);
    assert!(app.takm_note.as_ref().unwrap().0.contains(diagnostic));
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.frame(ctx));
    let path = app.finish_action_log().unwrap().unwrap();
    let contents = std::fs::read_to_string(path).unwrap();
    assert!(!contents.contains("private-key-path"));
    let lines: Vec<serde_json::Value> = contents.lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    for action in ["Save take", "Change Python", "SSH connection"] {
        assert!(lines.iter().any(|line| {
            let data = &line["details"]["data"];
            line["kind"] == "notice" && data["action"] == action && data["host"] == "lab"
                && data["reason"].as_str().is_some_and(|reason| reason.ends_with("어요."))
        }), "{action}: {contents}");
    }
}

fn pending(app: &mut TakViewerApp, request: u64, location: &RemoteLocation) {
    app.views[0].remote_loading = Some((request, location.clone(), location.memory_key()));
    app.track_remote_read(request, 0, location.clone());
}

fn painted_frame(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>) -> egui::FullOutput {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
        focused: true,
        events,
        ..Default::default()
    };
    ctx.run(raw, |ctx| app.frame(ctx))
}

fn click_fake_ssh_row(ctx: &egui::Context, app: &mut TakViewerApp,
                     textures: &mut crate::pictures::soft_render::Textures) {
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Empty);
    assert!(app.open_views().is_empty(), "start from an empty editor");
    let frame = painted_frame(ctx, app, vec![]);
    textures.set(&frame.textures_delta);
    let row = frame.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "gait_001.tak" => {
            let pos = text.pos + text.galley.size() * 0.5;
            shape.clip_rect.contains(pos).then_some(pos)
        }
        _ => None,
    }).expect("SSH file row is visible");
    for pressed in [true, false] {
        let out = painted_frame(ctx, app, vec![egui::Event::PointerMoved(row), egui::Event::PointerButton {
            pos: row, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        }]);
        textures.set(&out.textures_delta);
    }
    assert_eq!(app.open_views(), vec![0], "list click creates a 3D pane in the real dock");
}

#[test]
fn ssh_list_empty_tab_paints_marker_pixels_before_forceplates() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let server = app.remote.manager.fake_open_list();
    let mut textures = crate::pictures::soft_render::Textures::default();
    click_fake_ssh_row(&ctx, &mut app, &mut textures);
    let (id, location, _) = server.opened();

    let marker_color = [237, 11, 193];
    let mut data = views::sample_data(location.memory_key().to_str().unwrap(), &["M"]);
    data.markers[0].color = tak_core::view_data::ColorSource::File(marker_color.map(|value| f32::from(value) / 255.0));
    data.analog_pending = true;
    app.remote.manager.fake_marker_reply(id, location, data);
    app.poll_ssh(&ctx);
    assert!(app.views[0].data.is_some());
    assert_eq!(server.analog_released(), None, "install alone cannot start forceplates");

    let out = painted_frame(&ctx, &mut app, vec![]);
    textures.set(&out.textures_delta);
    let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
    let image = crate::pictures::soft_render::paint(&primitives, &textures, [1280, 900], out.pixels_per_point, egui::Color32::BLACK);
    let scene = app.views[0].scene_rect;
    let target = egui::Color32::from_rgb(marker_color[0], marker_color[1], marker_color[2]);
    let marker_pixels = image.pixels.iter().enumerate().filter(|&(i, pixel)| {
        *pixel == target && scene.contains(egui::pos2((i % 1280) as f32, (i / 1280) as f32))
    }).count();
    assert!(marker_pixels >= 4, "the first frame must contain the marker: {marker_pixels} pixels");
    assert_eq!(server.analog_released(), None, "first frame still has no forceplate request");
    painted_frame(&ctx, &mut app, vec![]);
    assert_eq!(server.analog_released(), Some(id));
    assert_eq!(server.analog_released(), None, "one release per open");
}

#[test]
fn headless_timeline_uses_the_list_open_and_proves_first_pose_pixels() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.set_command_run();
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Empty);
    let server = app.remote.manager.fake_open_list();
    let directory = tak_core::test_support::TempDir::new("ssh_timeline");
    let output = directory.join("timeline.json");
    let shots = directory.join("shots");
    let trace = crate::command::ssh_timeline::Timeline::new(output.clone(), Some(shots.clone())).unwrap();
    app.remote.manager.timeline = Some(trace.clone());
    let mut textures = crate::pictures::soft_render::Textures::default();
    let mut measured = crate::command::ssh_timeline::Evidence::default();
    app.ssh_probe_open(&ctx, "CHO_workstation", "~/data/2_gait/gait_001.tak", Some(5));
    let first = painted_frame(&ctx, &mut app, vec![]);
    textures.set(&first.textures_delta);
    let (id, location, _) = server.opened();
    assert_eq!(app.open_views(), vec![0]);
    let take = views::sample_take(location.memory_key().to_str().unwrap(), &["M"]);
    // The archived pose precedes the requested frame. Expected presence and Comments already
    // cover the requested frame, although no coordinates for it have arrived.
    let mut still = take.clone();
    for track in &mut still.trajectories {
        track.frames = vec![3].into();
        track.xyz = vec![track.xyz[3]].into();
    }
    let pose = ViewData::build_archive_first_pose(still,
        tak_core::remote::PreviewMotion::synthetic(3, vec![vec![(3, 9)]]));
    let list = comments::parse("t,add,1,M,3,6,,review,1,,file,\r\n").comments();
    app.remote.manager.fake_marker_reply_with_comments(id, location.clone(), pose, list.clone());
    app.remote.manager.fake_marker_reply_with_comments(id, location.clone(), preview_at_five(take.clone()), list);
    let first_pose = painted_frame(&ctx, &mut app, vec![]);
    textures.set(&first_pose.textures_delta);
    measured.frame(&trace, &app, &ctx, &first_pose, &textures, Duration::ZERO, egui::Color32::BLACK);
    assert!(app.view().is_first_pose());
    assert_eq!(app.view().pb.frame, 3);
    assert_eq!(app.view().comments.list.len(), 1);
    let marker = &app.view().data.as_ref().unwrap().markers[0];
    assert!(marker.present(5));
    assert!(marker.position(5).is_none());
    assert!(!app.quick_label_available(&ctx, 0));
    assert!(app.comment_writable(0).is_err());
    assert!(app.view().data.as_ref().unwrap().markers[0].fill_pct.is_nan());
    let view = app.view_mut();
    view.pb.play(0.0);
    view.pb.set_frame(7, 0.0);
    assert!(!view.pb.playing);
    assert_eq!(view.pb.frame, 3);
    view.range = Some((2, 7));
    view.select(0, false);
    view.cam.yaw += 0.2;
    let (yaw, file_id) = (view.cam.yaw, view.file_id);
    let mut exact = ViewData::build(take);
    exact.ssh_marker_proof = Some(tak_core::remote::ChannelProof { sha256: "abc".into(), samples: 10 });
    app.remote.manager.fake_exact_reply(id, location, exact);
    let preview = painted_frame(&ctx, &mut app, vec![]);
    textures.set(&preview.textures_delta);
    measured.frame(&trace, &app, &ctx, &preview, &textures, Duration::ZERO, egui::Color32::BLACK);
    assert!(!app.view().is_first_pose() && app.view().is_ssh_preview());
    assert_eq!(app.view().data.as_ref().unwrap().markers[0].fill_pct, 100.0);
    assert_eq!(app.view().pb.frame, 5);
    assert_eq!(app.view().comments.list.len(), 1);
    app.view_mut().pb.set_frame(6, 0.0);
    let exact = painted_frame(&ctx, &mut app, vec![]);
    textures.set(&exact.textures_delta);
    measured.frame(&trace, &app, &ctx, &exact, &textures, Duration::ZERO, egui::Color32::BLACK);
    assert!(!app.view().is_ssh_preview());
    assert_eq!(app.view().file_id, file_id);
    assert_eq!(app.view().comments.list.len(), 1);
    assert_eq!(app.view().pb.frame, 6);
    assert_eq!(app.view().range, Some((2, 7)));
    assert_eq!(app.view().primary, Some(0));
    assert_eq!(app.view().cam.yaw, yaw);
    assert_eq!(measured.finish(&trace, 0, false), 0);
    let value = std::fs::read_to_string(output).unwrap();
    let rows = value.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    for expected in ["click", "first_pose_installed", "first_pose_frame", "first_marker_pixels",
        "preview_installed", "exact_installed", "exact_frame"] {
        assert!(rows.iter().any(|row| row["event"] == expected), "{expected} {value}");
    }
    assert!(rows.last().unwrap()["swap_frame_ms"].as_f64().is_some());
    assert!(shots.join("first_marker_pixels.png").is_file());
    assert!(shots.join("first_pose_frame.png").is_file());
    let marker = rows.iter().find(|row| row["event"] == "first_marker_pixels").unwrap();
    let installed = rows.iter().find(|row| row["event"] == "exact_installed").unwrap();
    assert_eq!(installed["sha256"], "abc");
    assert_eq!(installed["samples"], 10);
    assert_eq!(marker["draw_frame"], 3);
    assert_eq!(marker["first_pose"], true);
}

#[test]
fn ssh_preview_swaps_in_place_and_releases_plates_after_exact_paint() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let server = app.remote.manager.fake_open_list();
    click_fake_ssh_row(&ctx, &mut app, &mut crate::pictures::soft_render::Textures::default());
    let (id, location, _) = server.opened();
    let exact = views::sample_take(location.memory_key().to_str().unwrap(), &["M"]);
    let preview = preview_at_five(exact.clone());
    app.remote.manager.fake_marker_reply(id, location.clone(), preview);
    let out = painted_frame(&ctx, &mut app, vec![]);
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
        if t.galley.text() == "Preview · loading full motion")));
    assert!(!app.quick_label_available(&ctx, 0));
    assert!(app.comment_writable(0).is_err());
    app.save_remote(&ctx, 0, false);
    assert!(app.takm_note.as_ref().unwrap().0.contains("전체 마커"));
    assert_eq!(app.view().pb.frame, 5);
    let view = app.view_mut();
    view.pb.set_frame(6, 0.0);
    view.range = Some((2, 7));
    view.select(0, false);
    view.cam.yaw += 0.2;
    let yaw = view.cam.yaw;
    let file_id = view.file_id;
    painted_frame(&ctx, &mut app, vec![]);
    assert_eq!(server.analog_released(), None, "preview never releases forceplates");

    let mut exact = ViewData::build(exact);
    exact.analog_pending = true;
    app.remote.manager.fake_exact_reply(id, location, exact);
    app.poll_ssh(&ctx);
    let v = app.view();
    assert!(!v.is_ssh_preview());
    assert_eq!(v.file_id, file_id);
    assert_eq!(v.pb.frame, 6);
    assert_eq!(v.range, Some((2, 7)));
    assert_eq!(v.primary, Some(0));
    assert_eq!(v.cam.yaw, yaw);
    assert!(app.quick_label_available(&ctx, 0));
    assert!(app.comment_writable(0).is_ok());
    app.save_remote(&ctx, 0, false);
    assert!(app.takm_note.as_ref().unwrap().0.contains("파일을 읽는 중"));
    assert_eq!(server.analog_released(), None);
    painted_frame(&ctx, &mut app, vec![]);
    assert_eq!(server.analog_released(), None);
    painted_frame(&ctx, &mut app, vec![]);
    assert_eq!(server.analog_released(), Some(id));
}

fn first_pose_at_five(mut take: tak_core::tak::Take) -> ViewData {
    for t in &mut take.trajectories {
        t.frames = vec![5].into();
        t.xyz = vec![t.xyz[5]].into();
    }
    ViewData::build_ssh_first_pose(take, 5)
}

fn preview_at_five(mut take: tak_core::tak::Take) -> ViewData {
    for t in &mut take.trajectories {
        t.frames = vec![0, 5, 8].into();
        t.xyz = [0, 5, 8].map(|i| t.xyz[i]).to_vec().into();
    }
    let runs = vec![vec![(0, 9)]; take.trajectories.len()];
    ViewData::build_ssh_preview(take, None, tak_core::remote::PreviewMotion::synthetic(5, runs))
}

#[test]
fn ssh_preview_keeps_cancelled_data_and_rejects_closed_or_replaced_remainder() {
    for end in ["cancel", "close", "replace"] {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let server = app.remote.manager.fake_open_list();
        click_fake_ssh_row(&ctx, &mut app, &mut crate::pictures::soft_render::Textures::default());
        let (id, location, cancel) = server.opened();
        let exact = views::sample_take(location.memory_key().to_str().unwrap(), &["M"]);
        app.remote.manager.fake_marker_reply(id, location.clone(), preview_at_five(exact.clone()));
        app.poll_ssh(&ctx);
        match end {
            "cancel" => app.remote.manager.cancel_request(id),
            "close" => app.close_view(0),
            "replace" => app.open_remote_in(&ctx, 0, RemoteLocation {
                host: location.host.clone(),
                path: "~/data/2_gait/gait_002.tak".into(),
            }, false),
            _ => unreachable!(),
        }
        assert!(cancel.is_cancelled());
        app.remote.manager.fake_exact_reply(id, location, ViewData::build(exact));
        app.poll_ssh(&ctx);
        assert!(!app.remote.reads.contains_key(&id));
        if end == "cancel" {
            assert_eq!(app.view().preview_status(), Some("Preview · incomplete"));
            assert!(!app.quick_label_available(&ctx, 0));
        } else if end == "close" {
            assert!(app.view().data.is_none());
        } else {
            assert!(app.view().remote_loading.is_some());
            assert!(app.view().is_ssh_preview(), "old exact coordinates must not install");
        }
    }
}

#[test]
fn cancelling_ssh_first_pose_rejects_a_preview_already_queued_for_the_next_frame() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let server = app.remote.manager.fake_open_list();
    click_fake_ssh_row(&ctx, &mut app, &mut crate::pictures::soft_render::Textures::default());
    let (id, location, cancel) = server.opened();
    let take = views::sample_take(location.memory_key().to_str().unwrap(), &["M"]);
    app.remote.manager.fake_marker_reply(id, location.clone(), first_pose_at_five(take.clone()));
    app.remote.manager.fake_marker_reply(id, location, preview_at_five(take));
    app.poll_ssh(&ctx);
    assert!(app.view().is_first_pose());
    assert_eq!(app.remote.next_frame.len(), 1);
    app.remote.manager.cancel_request(id);
    assert!(cancel.is_cancelled());
    app.poll_ssh(&ctx);
    assert!(app.view().is_first_pose());
    assert_eq!(app.view().preview_status(), Some("Preview · incomplete"));
    assert!(!app.quick_label_available(&ctx, 0));
    assert!(!app.remote.reads.contains_key(&id));
}

#[test]

fn hidden_ssh_open_waits_for_first_paint_or_close() {
    for close in [false, true] {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let server = app.remote.manager.fake_open_list();
        click_fake_ssh_row(&ctx, &mut app, &mut crate::pictures::soft_render::Textures::default());
        let original = app.layout_tabs.active_id().unwrap();
        let (id, location, cancel) = server.opened();
        next_empty_tab(&mut app);
        // No samples at the first frame still counts as a paint once the tab is shown.
        let mut data = views::sample_data(location.memory_key().to_str().unwrap(), &[]);
        data.analog_pending = true;
        app.remote.manager.fake_marker_reply(id, location, data);
        painted_frame(&ctx, &mut app, vec![]);
        painted_frame(&ctx, &mut app, vec![]);
        assert_eq!(server.analog_released(), None);
        if close {
            app.close_layout_tab(original);
            assert!(cancel.is_cancelled());
        } else {
            assert!(app.switch_layout_tab_internal(original));
            painted_frame(&ctx, &mut app, vec![]);
            assert_eq!(server.analog_released(), None);
            painted_frame(&ctx, &mut app, vec![]);
            assert!(!cancel.is_cancelled());
        }
        assert_eq!(server.analog_released(), Some(id), "paint releases the job; close wakes the cancelled job");
    }
}

#[test]
fn markers_and_cancel_route_to_original_hidden_tab_despite_reused_slot() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let first = app.layout_tabs.active_id();
    let location = RemoteLocation { host: "host".into(), path: "/a.takm".into() };
    pending(&mut app, 91, &location);
    next_empty_tab(&mut app);
    let other = RemoteLocation { host: "host".into(), path: "/b.takm".into() };
    let key = other.memory_key();
    app.show_remote(&ctx, 0, other.clone(), Arc::new(views::sample_data(key.to_str().unwrap(), &["B"])), comments::Comments::default());
    let visible = app.views[0].data.clone().unwrap();
    app.cancel_remote_load(0);
    assert!(app.remote.reads.contains_key(&91), "cancelling reused slot must not cancel another tab");
    let key = location.memory_key();
    let mut data = views::sample_data(key.to_str().unwrap(), &["A"]);
    data.analog_pending = true;
    app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id: 91, location: location.clone(), data: Arc::new(data), comments: comments::Comments::default() }]);
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), &visible));
    let owner = RemoteOwner { tab: first, slot: 0 };
    assert_eq!(app.remote_view(owner).unwrap().remote.as_ref(), Some(&location));
    app.apply_ssh_events(&ctx, vec![SshEvent::Cancelled { request_id: 91 }]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.remote_view(owner).unwrap().data.as_ref().unwrap().analog_pending {
        app.poll_hidden_file_work(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(app.remote_view(owner).unwrap().remote_warning.is_some());
    assert!(app.views[0].remote_warning.is_none());
    assert_eq!(app.views[0].remote.as_ref(), Some(&other));
}

#[test]
fn duplicate_remote_open_shares_force_data_and_editable_comment_target() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let first = app.layout_tabs.active_id();
    let location = RemoteLocation { host: "host".into(), path: "/a.takm".into() };
    pending(&mut app, 92, &location);
    next_empty_tab(&mut app);
    app.open_remote_in(&ctx, 0, location.clone(), false);
    assert_eq!(app.views[0].waiting_shared_path(), Some(location.memory_key().as_path()));
    assert_eq!(app.remote.reads.len(), 1);
    assert!(app.views[0].loading.is_none(), "opaque keys never reach the local reader");
    let key = location.memory_key();
    let mut data = views::sample_data(key.to_str().unwrap(), &["A"]);
    data.analog_pending = true;
    app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id: 92, location: location.clone(), data: Arc::new(data), comments: comments::Comments::default() }]);
    let owner = RemoteOwner { tab: first, slot: 0 };
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), app.remote_view(owner).unwrap().data.as_ref().unwrap()));
    assert!(app.views[0].shares_document(app.remote_view(owner).unwrap()));
    assert_eq!(app.views[0].remote.as_ref(), Some(&location));
    assert!(app.comment_writable(0).is_ok());
    assert!(app.takm_allowed(Some(&key)).is_err());
    app.views[0].pb.set_frame(7, 0.0);
    app.views[0].select(0, false);
    let target = app.views[0].data.as_ref().unwrap().analog_target();
    let analog = vec![tak_core::tak::AnalogDevice { channels: vec![tak_core::tak::AnalogChannel {
        name: "AnalogChannel0".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![42.0].into(),
    }] }];
    app.apply_ssh_events(&ctx, vec![SshEvent::Analog { request_id: 92, location: location.clone(), part: tak_core::view_data::AnalogPart::prepare(analog, None, &target) }]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.views[0].data.as_ref().unwrap().analog_pending {
        app.poll_hidden_file_work(&ctx);
        app.views[0].poll_analog();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), app.remote_view(owner).unwrap().data.as_ref().unwrap()));
    assert_eq!(app.views[0].data.as_ref().unwrap().take.analog[0].channels[0].values, [42.0]);
    assert_eq!(app.views[0].pb.frame, 7);
    assert_eq!(app.views[0].primary, Some(0));
    assert!(app.remote.reads.is_empty());
}

#[test]
fn closing_initial_remote_owner_hands_request_to_waiting_tab() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let first = app.layout_tabs.active_id().unwrap();
    let location = RemoteLocation { host: "host".into(), path: "/a.takm".into() };
    pending(&mut app, 93, &location);
    let second = next_empty_tab(&mut app);
    app.open_remote_in(&ctx, 0, location.clone(), false);
    app.switch_layout_tab_internal(first);
    app.cancel_remote_load(0);
    drop_later(app.views[0].clear());
    assert_eq!(app.remote.reads[&93].owner.tab, Some(second));
    let key = location.memory_key();
    app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id: 93, location: location.clone(), data: Arc::new(views::sample_data(key.to_str().unwrap(), &["A"])), comments: comments::Comments::default() }]);
    assert!(app.views[0].data.is_none());
    assert_eq!(app.remote_view(RemoteOwner { tab: Some(second), slot: 0 }).unwrap().remote.as_ref(), Some(&location));
}

/// The read goes to the waiting view when its owner closes, or is asked for anew, or a reread answers for all.
#[test]
fn a_view_that_waits_for_a_server_file_gets_everything_back() {
    for way in ["owner closed", "asked anew", "reread elsewhere", "first pose before the Comments"] {
        let ctx = egui::Context::default();
        let mut app = remote(&ctx);
        let location = app.views[0].remote.clone().unwrap();
        let key = location.memory_key();
        let (data, list) = (app.views[0].data.clone().unwrap(), app.views[0].comments.list.clone());
        let first = app.layout_tabs.active_id().unwrap();
        if way != "reread elsewhere" { drop_later(app.views[0].clear()); }
        let second = next_empty_tab(&mut app);
        app.views[0].wait_for_shared(key.clone(), views::sample_restore(key.to_str().unwrap(), "RKNE"));
        app.switch_layout_tab_internal(first);
        let request_id = if way == "asked anew" {
            let server = app.remote.manager.fake_open_list();
            assert!(app.promote_remote_shared_waiter(&ctx, &key));
            server.opened().0
        } else {
            pending(&mut app, 98, &location);
            if way == "owner closed" { app.cancel_remote_load(0); }
            98
        };
        if way == "first pose before the Comments" {
            let pose = ViewData::build_ssh_first_pose(views::sample_take(key.to_str().unwrap(), &["LKNE", "RKNE"]), 4);
            app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id, location: location.clone(), data: Arc::new(pose), comments: comments::Comments::default() }]);
        }
        app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id, location: location.clone(), data, comments: list }]);
        app.visit_remote_views(|_, view| { view.sync_shared(); });
        let view = app.remote_view(RemoteOwner { tab: Some(second), slot: 0 }).unwrap();
        assert_eq!(view.remote.as_ref(), Some(&location), "{way}");
        println!("{way}");
        views::assert_restored(view, "RKNE");
    }
}

#[test]
fn hidden_initial_failure_clears_waiters_without_touching_their_previous_file() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let previous = app.views[0].data.clone().unwrap();
    let first = app.layout_tabs.active_id().unwrap();
    let location = RemoteLocation { host: "host".into(), path: "/missing.takm".into() };
    pending(&mut app, 94, &location);
    let second = next_empty_tab(&mut app);
    app.open_remote_in(&ctx, 0, location.clone(), false);
    let kept = || views::sample_restore(location.memory_key().to_str().unwrap(), "RKNE");
    app.views[0].restore = kept();
    app.layout_tabs.tab_mut(first).unwrap().layout.as_mut().unwrap().views[0].restore = kept();
    app.apply_ssh_events(&ctx, vec![SshEvent::Error { request_id: Some(94), host: "host".into(), message: "읽지 못했어요".into(), kind: SshErrorKind::Failed }]);
    assert!(app.views[0].waiting_shared_path().is_none());
    assert!(app.views[0].restore.spot.is_none() && app.views[0].restore.picked.is_none());
    assert!(app.remote.reads.is_empty());
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    let owner = app.remote_view(RemoteOwner { tab: Some(first), slot: 0 }).unwrap();
    assert!(owner.remote_loading.is_none());
    assert!(owner.restore.spot.is_none() && owner.restore.picked.is_none());
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), &previous));
}

#[test]
fn prepared_close_and_remote_promotion_keep_opaque_keys_out_of_local_reader() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let location = RemoteLocation { host: "host".into(), path: "/a.takm".into() };
    let key = location.memory_key();
    app.remote.sources.insert(key.clone(), location.clone());
    pending(&mut app, 95, &location);
    app.prepare_close_remote_view(0);
    assert!(app.remote.reads.is_empty());
    assert!(app.views[0].remote_loading.is_none());
    assert_eq!(app.views[0].waiting_shared_path(), Some(key.as_path()));
    assert!(app.promote_remote_shared_waiter(&ctx, &key));
    assert!(app.views[0].loading.is_none(), "disconnected SSH must not use local file IO");
    assert!(app.views[0].remote_loading.is_none());
    assert!(app.views[0].waiting_shared_path().is_none());
    assert!(app.ssh_note.as_ref().unwrap().0.contains("연결"));
    assert!(!app.promote_remote_shared_waiter(&ctx, Path::new("local.tak")));
}

#[test]
fn remote_distinct_cap_includes_hidden_tabs_and_allows_repeated_shared_file() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let first = RemoteLocation { host: "host".into(), path: "/0.takm".into() };
    for start in (0..MAX_OPEN_FILES).step_by(MAX_VIEWS) {
        if start > 0 { next_empty_tab(&mut app); }
        for slot in 0..(MAX_OPEN_FILES - start).min(MAX_VIEWS) {
            app.ensure_open_view(slot);
            if !app.open_views().contains(&slot) { dock::add_view(&mut app.dock, slot as u8, dock::NOMINAL_AREA); }
            let location = RemoteLocation { host: "host".into(), path: format!("/{}.takm", start + slot) };
            let key = location.memory_key();
            app.show_remote(&ctx, slot, location, Arc::new(views::sample_data(key.to_str().unwrap(), &["M"])), comments::Comments::default());
        }
    }
    next_empty_tab(&mut app);
    let extra = RemoteLocation { host: "host".into(), path: "/source_31.takm".into() };
    app.open_remote_in(&ctx, 0, extra.clone(), false);
    assert!(app.notice.as_ref().unwrap().contains("30개까지"));
    assert!(app.views[0].data.is_none() && app.remote.reads.is_empty());
    app.open_remote_in(&ctx, 0, first.clone(), false);
    assert_eq!(app.views[0].remote.as_ref(), Some(&first));
    let opened = app.open_views().len();
    app.remote_action(&ctx, SshAction::Open { location: extra, side: true });
    assert_eq!(app.open_views().len(), opened, "a refused beside-open must not allocate a view");
    app.remote_action(&ctx, SshAction::Open { location: first, side: true });
    assert_eq!(app.open_views().len(), opened + 1);
    assert!(app.views[0].shares_document(&app.views[1]));
    assert!(app.comment_writable(1).is_ok());
}

#[test]
fn remote_emg_completion_in_hidden_requester_updates_every_shared_view() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let location = app.views[0].remote.clone().unwrap();
    let mut take = app.views[0].data.as_ref().unwrap().take.clone();
    take.analog = vec![tak_core::tak::AnalogDevice { channels: vec![tak_core::tak::AnalogChannel {
        name: "EMG".into(), kind: "Analog".into(), dim: 1, frames: vec![].into(), values: vec![].into(),
    }] }];
    let mut data = ViewData::build(take);
    data.emg_pending = true;
    app.views[0].data = Some(Arc::new(data));
    next_empty_tab(&mut app);
    app.open_remote_in(&ctx, 0, location.clone(), false);
    let second = app.layout_tabs.active_id().unwrap();
    app.views[0].emg_requested = true;
    app.track_remote_read(96, 0, location.clone());
    let target = app.views[0].data.as_ref().unwrap().analog_target();
    app.switch_layout_tab_internal(first);
    let analog = vec![tak_core::tak::AnalogDevice { channels: vec![tak_core::tak::AnalogChannel {
        name: "EMG".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![17.0].into(),
    }] }];
    app.apply_ssh_events(&ctx, vec![SshEvent::Analog { request_id: 96, location,
        part: tak_core::view_data::AnalogPart::prepare_selected(analog, None, &target, vec![0], false) }]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.views[0].data.as_ref().unwrap().emg_pending {
        app.poll_hidden_file_work(&ctx);
        app.views[0].poll_analog();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let hidden = app.remote_view(RemoteOwner { tab: Some(second), slot: 0 }).unwrap();
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), hidden.data.as_ref().unwrap()));
    assert_eq!(app.views[0].data.as_ref().unwrap().take.analog[0].channels[0].values, [17.0]);
    assert!(app.remote.reads.is_empty());
}

#[test]
fn fresh_remote_markers_replace_old_aliases_and_keep_their_selection_by_uid() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let first = app.layout_tabs.active_id();
    let location = app.views[0].remote.clone().unwrap();
    app.views[0].pb.set_frame(6, 0.0);
    app.views[0].select(1, false);
    let previous = app.views[0].data.clone().unwrap();
    next_empty_tab(&mut app);
    app.open_remote_in(&ctx, 0, location.clone(), false);
    pending(&mut app, 97, &location);
    let key = location.memory_key();
    app.apply_ssh_events(&ctx, vec![SshEvent::Markers { request_id: 97, location: location.clone(),
        data: Arc::new(views::sample_data(key.to_str().unwrap(), &["Changed A", "Changed B"])), comments: comments::Comments::default() }]);
    let alias = app.remote_view(RemoteOwner { tab: first, slot: 0 }).unwrap();
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), alias.data.as_ref().unwrap()));
    assert!(!Arc::ptr_eq(alias.data.as_ref().unwrap(), &previous));
    assert_eq!(alias.data.as_ref().unwrap().markers[alias.primary.unwrap()].uid, [2; 16]);
    assert_eq!(alias.pb.frame, 6);
    assert_eq!(alias.remote.as_ref(), Some(&location));
    assert!(matches!(&alias.comments.target, Some(Ok(path)) if path == &location.memory_key()));
}

#[test]
fn first_remote_open_from_zero_tabs_is_one_tab_action() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let location = app.views[0].remote.clone().unwrap();
    app.cache_remote(0);
    let previous = app.layout_tabs.active_id().unwrap();
    assert!(app.close_layout_tab_internal(previous));
    app.history = History::default();
    app.observe(false);
    assert!(app.layout_tabs.tabs().is_empty());
    app.open_remote_in(&ctx, 0, location.clone(), true);
    assert_eq!(app.layout_tabs.tabs().len(), 1);
    assert_eq!(app.views[0].remote.as_ref(), Some(&location));
    assert_eq!(app.history.actions, ["TabLifecycle"]);
    assert!(app.remote.reads.is_empty());
    assert!(app.views[0].data.is_some());
    assert!(app.views[0].loading.is_none() && app.remote.reads.is_empty());
    assert!(app.comment_writable(0).is_ok());
}
fn remote(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let location = RemoteLocation {
        host: "CHO_workstation".into(),
        path: "/data/gait_001.takm".into(),
    };
    let key = location.memory_key();
    let data = Arc::new(views::sample_data(key.to_str().unwrap(), &["LKNE", "RKNE"]));
    let c = Comment {
        id: 1,
        markers: vec!["LKNE".into()],
        start: 2,
        end: 4,
        comment_type: "Jitter".into(),
        type_meaning: None,
        text: "서버의 Comment".into(),
    };
    let mut list = comments::Comments::default();
    list.apply(&Event::of(EventKind::Add, &c, String::new(), String::new()));
    app.remote.sources.insert(key, location.clone());
    app.show_remote(ctx, 0, location, data, list);
    app
}

#[test]
fn server_save_answer_after_a_painted_frame_clears_the_pending_comment() {
    use crate::storage::ssh::RemoteWritten;
    use tak_core::remote::{RemoteTake, RemoteWriteOutcome};

    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    app.make_comment(&ctx, 0);
    let id = app.views[0].document_id().unwrap();
    let location = app.views[0].remote.clone().unwrap();
    let view = views::sample_data(location.memory_key().to_str().unwrap(), &["LKNE", "RKNE"]);
    let loaded = RemoteTake::synthetic(view.take.clone(), location.host.clone(), location.path.clone());
    let answer = RemoteWritten {
        outcome: RemoteWriteOutcome {
            source: loaded.source.clone(), path: location.path.clone(), source_bytes: 100,
            output_bytes: 150, fixed_len: 100, existing: false, imported_comments: 0,
        },
        loaded, view, prepared: None, comments: app.views[0].comments.list.clone(),
        creation: Arc::new(tak_core::edit::label::CreationStreams::from_streams(vec![], vec![])),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let state = app.remote.edits.get_mut(&id).unwrap();
    assert_eq!(state.queued.len(), 1);
    let request = crate::model::action_source::Request::detached(crate::model::action_source::ActionSource::program());
    state.job = Some(RemoteWriteJob { request, location, rx, snapshot: None, count: 1, discard: false });
    assert!(!painted_frame(&ctx, &mut app, vec![]).shapes.is_empty());
    assert!(app.views[0].unsaved());
    assert!(app.remote_saving(0));
    assert_eq!(app.views[0].comments.pending, 1);
    assert!(tx.send(Ok(answer)).is_ok());
    painted_frame(&ctx, &mut app, vec![]);
    assert!(!app.views[0].unsaved());
    assert!(!app.remote_saving(0));
    assert!(app.remote.edits[&id].queued.is_empty());
    assert_eq!(app.views[0].comments.pending, 0);
    assert_eq!(app.views[0].comments.list.len(), 2);
    assert!(app.views[0].comments.failed.is_none());
}

#[test]
fn remote_edits_use_memory_queue_and_never_local_writer_or_persistence() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let key = app.views[0].path().unwrap().to_path_buf();
    assert!(app.comment_writable(0).is_ok());
    assert_eq!(app.comment_target(0).unwrap().0,key);
    assert!(app.takm_allowed(Some(&key)).is_err());
    app.overlay_on(&ctx, PathBuf::from("b.tak"));
    assert!(app.overlay_note.as_ref().unwrap().0.contains("원격"));
    let c = app.views[0].comments.list.get(1).unwrap().clone();
    assert!(app.write_change(&ctx, 0, EventKind::Delete, &c));
    assert!(app.views[0].comments.list.is_empty());
    assert_eq!(app.views[0].comments.pending,1);
    assert!(app.comments_unsaved(0));
    assert!(app.comments.writer.is_none());
    app.start_menu_capture();
    assert!(app.capture.is_none());
    app.sync_settings();
    assert!(app.settings.views.is_empty());
    assert!(app.settings.recent.is_empty());
    assert!(app.settings.file_memory.is_empty());
    app.set_command_run();
    assert!(app.comment_writable(0).is_err(),"ordinary headless runs remain read-only");
    assert!(app.comment_target(0).is_none());
    assert!(app.comments.writer.is_none() && app.takm_job.is_none());
}

#[test]
fn remote_close_and_reopen_restores_snapshot_without_network() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    app.views[0].pb.set_frame(3, 0.0);
    app.views[0].range = Some((2, 4));
    app.quiet();
    app.close_view(0);
    assert!(app.views[0].data.is_none());
    app.reopen_layout_item_with_context(&ctx);
    assert!(app.views[0].remote.is_some());
    assert_eq!(app.views[0].pb.frame, 3);
    assert_eq!(app.views[0].range, Some((2, 4)));
    assert_eq!(app.views[0].comments.list.list().len(), 1);
    assert!(app.views[0].loading.is_none() && app.views[0].remote_loading.is_none());
}

#[test]
fn unregistered_remote_key_never_falls_through_to_local_reader() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let location = RemoteLocation {
        host: "host".into(),
        path: "C:\\data\\a.tak".into(),
    };
    app.open_in(&ctx, 0, location.memory_key());
    assert!(app.views[0].loading.is_none());
    assert!(app.ssh_note.as_ref().unwrap().0.contains("SSH 목록"));
}

#[test]
fn saving_settings_does_not_cancel_a_remote_read() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let location = app.views[0].remote.clone().unwrap();
    app.views[0].remote_loading = Some((99, location.clone(), location.memory_key()));
    app.track_remote_read(99, 0, location);
    app.sync_settings();
    assert_eq!(app.views[0].remote_loading.as_ref().unwrap().0, 99);
    assert!(app.remote.reads.contains_key(&99));
    assert!(app.settings.views.is_empty());
}
#[test]
fn staged_events_keep_marker_allocation_and_ignore_late_analog() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let location = RemoteLocation {
        host: "CHO_workstation".into(),
        path: "/data/a.tak".into(),
    };
    let key = location.memory_key();
    let mut data = views::sample_data(key.to_str().unwrap(), &["LKNE"]);
    data.analog_pending = true;
    app.views[0].remote_loading = Some((5, location.clone(), key));
    app.track_remote_read(5, 0, location.clone());
    app.apply_ssh_events(
        &ctx,
        vec![SshEvent::Markers {
            request_id: 5,
            location: location.clone(),
            data: Arc::new(data),
            comments: comments::Comments::default(),
        }],
    );
    let marker_allocation = Arc::as_ptr(app.views[0].data.as_ref().unwrap());
    let target = app.views[0].data.as_ref().unwrap().analog_target();
    app.cache_remote(0);
    assert!(
        app.remote.cache.is_empty(),
        "an active analog read keeps its Arc unique"
    );
    let part = tak_core::view_data::AnalogPart::prepare(vec![], None, &target);
    app.apply_ssh_events(
        &ctx,
        vec![SshEvent::Analog {
            request_id: 5,
            location: location.clone(),
            part,
        }],
    );
    assert_eq!(
        Arc::as_ptr(app.views[0].data.as_ref().unwrap()),
        marker_allocation
    );
    assert!(!app.views[0].data.as_ref().unwrap().analog_pending);
    let part = tak_core::view_data::AnalogPart::prepare(vec![], None, &target);
    app.apply_ssh_events(
        &ctx,
        vec![SshEvent::Analog {
            request_id: 99,
            location,
            part,
        }],
    );
    assert_eq!(
        Arc::as_ptr(app.views[0].data.as_ref().unwrap()),
        marker_allocation
    );
}

#[test]
fn source_changed_warning_applies_to_one_file_on_a_shared_host() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    let location = app.views[0].remote.clone().unwrap();
    let other = RemoteLocation {
        host: location.host.clone(),
        path: "/data/b.takm".into(),
    };
    let key = other.memory_key();
    let data = Arc::new(views::sample_data(key.to_str().unwrap(), &["LKNE"]));
    app.show_remote(&ctx, 1, other, data, comments::Comments::default());
    app.track_remote_read(5, 0, location);
    app.apply_ssh_events(
        &ctx,
        vec![SshEvent::Error {
            request_id: Some(5),
            host: "CHO_workstation".into(),
            message: String::new(),
            kind: SshErrorKind::Changed,
        }],
    );
    assert_eq!(app.views[0].remote_warning.as_deref(), Some(CHANGED));
    assert!(app.views[1].remote_warning.is_none());
}

#[test]
fn disconnected_emg_access_reports_once_and_preserves_cached_markers() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    Arc::get_mut(app.views[0].data.as_mut().unwrap()).unwrap().emg_pending = true;
    let before = tak_core::remote::verification_data(&app.views[0].data.as_ref().unwrap().take);
    let location = app.views[0].remote.clone().unwrap();
    app.quiet();
    app.remember(0);
    drop_later(app.views[0].clear());
    app.observe(true);
    app.open_remote_in(&ctx, 0, location, true);
    assert!(app.views[0].data.as_ref().unwrap().emg_pending);
    app.views[0].graph.request_emg = true;
    app.poll_remote_emg(&ctx);
    assert!(app.views[0].emg_requested);
    assert!(app.views[0].emg_failure.as_ref().unwrap().contains("연결"));
    assert!(app.remote.reads.is_empty());
    assert_eq!(tak_core::remote::verification_data(&app.views[0].data.as_ref().unwrap().take), before);
    app.ssh_note = None;
    app.views[0].graph.request_emg = true;
    app.poll_remote_emg(&ctx);
    assert!(app.ssh_note.is_none(), "repeated access must not retry a failed request");
}

#[test]
fn initial_remote_analog_error_or_cancel_finishes_wait_and_preserves_samples() {
    for cancelled in [false, true] {
        for shared in [false, true] {
            let ctx = egui::Context::default();
            let mut app = remote(&ctx);
            let location = app.views[0].remote.clone().unwrap();
            let mut take = app.views[0].data.as_ref().unwrap().take.clone();
            take.analog = vec![tak_core::tak::AnalogDevice { channels:(0..3).map(|i| tak_core::tak::AnalogChannel {
                name:format!("AnalogChannel{i}"), kind:"FloatChannel".into(), dim:1,
                frames:vec![0, 1].into(), values:vec![i as f32 + 1.0, i as f32 + 2.0].into(),
            }).collect() }];
            take.plates = vec![tak_core::tak::ForcePlate { name: "받은 힘판".into(), ..Default::default() }];
            let mut data = ViewData::build(take);
            data.analog_pending = true;
            data.emg_pending = true;
            app.views[0].data = Some(Arc::new(data));
            let before = tak_core::remote::verification_data(&app.views[0].data.as_ref().unwrap().take);
            let plates = format!("{:?}", app.views[0].data.as_ref().unwrap().plates);
            let _held = shared.then(|| app.views[0].data.clone());
            app.track_remote_read(42, 0, location);
            let event = if cancelled { SshEvent::Cancelled { request_id:42 } }
                else { SshEvent::Error { request_id:Some(42), host:"CHO_workstation".into(), message:"힘판 읽기에 실패했어요.".into(), kind:SshErrorKind::Failed } };
            app.apply_ssh_events(&ctx, vec![event]);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while app.views[0].data.as_ref().unwrap().analog_pending && std::time::Instant::now() < deadline {
                app.views[0].poll_analog();
                std::thread::yield_now();
            }
            let data = app.views[0].data.as_ref().unwrap();
            assert!(!data.analog_pending, "cancelled={cancelled}, shared={shared}");
            assert!(data.emg_pending, "an initial failure must not claim EMG was loaded");
            let after = tak_core::remote::verification_data(&data.take);
            assert_eq!(after["marker_samples"], before["marker_samples"]);
            assert_eq!(after["analog_samples"], before["analog_samples"]);
            assert_eq!(format!("{:?}", data.plates), plates);
            assert!(!data.take.warnings.is_empty());
            assert!(app.views[0].remote_warning.is_some());
            assert!(app.remote.reads.is_empty());
        }
    }
}

#[test]
fn host_loss_finishes_initial_wait_and_keeps_the_received_markers() {
    let ctx = egui::Context::default();
    let mut app = remote(&ctx);
    Arc::get_mut(app.views[0].data.as_mut().unwrap()).unwrap().analog_pending = true;
    let before = tak_core::remote::verification_data(&app.views[0].data.as_ref().unwrap().take);
    app.apply_ssh_events(&ctx, vec![SshEvent::Error {
        request_id:None, host:"CHO_workstation".into(), message:LOST.into(), kind:SshErrorKind::Lost,
    }]);
    let data = app.views[0].data.as_ref().unwrap();
    assert!(!data.analog_pending);
    assert_eq!(tak_core::remote::verification_data(&data.take)["marker_samples"], before["marker_samples"]);
    assert_eq!(app.views[0].remote_warning.as_deref(), Some(LOST));
}

#[test]
fn old_remote_failure_never_finishes_the_current_files_initial_wait() {
    for cancelled in [false, true] {
        let ctx = egui::Context::default();
        let mut app = remote(&ctx);
        Arc::get_mut(app.views[0].data.as_mut().unwrap()).unwrap().analog_pending = true;
        app.track_remote_read(42, 0, RemoteLocation { host:"CHO_workstation".into(), path:"/data/older.takm".into() });
        let event = if cancelled { SshEvent::Cancelled { request_id:42 } }
            else { SshEvent::Error { request_id:Some(42), host:"CHO_workstation".into(), message:"지난 파일 오류".into(), kind:SshErrorKind::Failed } };
        app.apply_ssh_events(&ctx, vec![event]);
        assert!(app.views[0].data.as_ref().unwrap().analog_pending);
        assert!(app.views[0].data.as_ref().unwrap().take.warnings.is_empty());
        assert!(app.views[0].remote_warning.is_none());
    }
}

/// One frame, then the titles of view 0's server file: tab, status bar, window, and the star of its OPEN EDITORS row.
fn server_titles(ctx: &egui::Context, app: &mut TakViewerApp) -> [String; 4] {
    let out = painted_frame(ctx, app, vec![]);
    let mut painted: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().contains(" · lab") => Some((text.pos.y, text.galley.text().to_owned())),
        _ => None,
    }).collect();
    painted.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The tag over the 3D repeats the text of the tab under it.
    let Some(((_, status), tabs)) = painted.split_last() else { panic!("no title") };
    assert!(!tabs.is_empty() && tabs.iter().all(|tab| *tab == tabs[0]), "{painted:?}");
    let row = if app.editor_groups(&[0])[0].entries[0].dirty { "*" } else { "" };
    [tabs[0].1.clone(), status.clone(), app.window.title_shown.clone(), row.into()]
}

#[test]
fn a_server_tab_keeps_its_star_until_everything_of_the_file_is_saved() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let location = RemoteLocation { host: "lab".into(), path: "/data/a.tak".into() };
    let key = location.memory_key();
    app.remote.sources.insert(key.clone(), location.clone());
    app.show_remote(&ctx, 0, location.clone(), Arc::new(views::sample_data(key.to_str().unwrap(), &["M"])), comments::Comments::default());
    let window = |name: &str| crate::platform::version::window_title(Some(name));
    // The status bar and the window name the file without a star.
    let saved = ["a.tak · lab".to_owned(), "a.tak · lab".into(), window("a.tak · lab"), "".into()];
    let unsaved = ["a.tak · lab*".to_owned(), "a.tak · lab".into(), window("a.tak · lab"), "*".into()];
    assert_eq!(server_titles(&ctx, &mut app), saved);

    app.make_comment(&ctx, 0);
    assert_eq!(server_titles(&ctx, &mut app), unsaved, "a Comment waits for Ctrl+S");
    app.save_remote(&ctx, 0, false);
    assert!(app.views[0].comments.failed.is_some(), "no server is connected");
    assert_eq!(server_titles(&ctx, &mut app), unsaved, "a failed save keeps the star");

    // A title of a file being read stays as it is.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].loading = Some((PathBuf::from("here.tak"), rx));
    assert_eq!(server_titles(&ctx, &mut app)[0], "a.tak · lab …");
    app.views[0].loading = None;
    let next = RemoteLocation { host: "lab".into(), path: "/data/next.tak".into() };
    app.views[0].remote_loading = Some((99, next.clone(), next.memory_key()));
    let shown = server_titles(&ctx, &mut app);
    assert_eq!((shown[0].as_str(), &shown[2]), ("next.tak · lab", &window("next.tak · lab")));
    app.views[0].remote_loading = None;

    // Markers are edited too. Each answer of the server clears only what it wrote.
    let view = &mut app.views[0];
    let input = views::sample_document(&view.data.as_ref().unwrap().take);
    let mut document = view.edit_document.as_ref().unwrap().lock().unwrap();
    let revision = document.revision();
    document.install_input(revision, input).unwrap();
    let before = document.snapshot();
    drop(document);
    let patch = tak_core::edit::delete::delete_samples(&before, &tak_core::edit::delete::DeleteRequest {
        selection: tak_core::edit::EditSelection { selected: BTreeSet::from([before.track_order()[0]]), ..Default::default() },
        range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    view.apply_marker_patch(&patch, true).unwrap();
    let edited = view.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let data = Arc::new(view.data.as_ref().unwrap().rebuild_markers(&edited).unwrap());
    let answer = |app: &mut TakViewerApp, markers: Option<&tak_core::edit::DocumentSnapshot>, waiting: usize| {
        let view = &mut app.views[0];
        apply_remote_saved_markers(view, markers, &key, false, &mut None, &data);
        view.comments.pending = waiting;
        view.comments.failed = None;
        view.publish_shared_file();
    };
    answer(&mut app, None, 0);
    assert_eq!(server_titles(&ctx, &mut app), unsaved, "Comments saved, markers not yet");
    answer(&mut app, Some(&edited), 1);
    assert_eq!(server_titles(&ctx, &mut app), unsaved, "markers saved, a newer Comment not yet");
    answer(&mut app, None, 0);
    assert_eq!(server_titles(&ctx, &mut app), saved);
}

/// The answer of the server to a save of view 0, as the worker sends it.
fn save_answered(ctx: &egui::Context, app: &mut TakViewerApp, failure: WriteFailure) {
    let (id, location) = (app.views[0].document_id().unwrap(), app.views[0].remote.clone().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(Err(failure)).is_ok());
    let state = app.remote.edits.entry(id).or_default();
    let request = crate::model::action_source::Request::detached(crate::model::action_source::ActionSource::program());
    state.job = Some(RemoteWriteJob { request, location, rx, snapshot: None, count: state.queued.len(), discard: false });
    app.poll_remote_writes(ctx);
}

#[test]
fn a_save_that_did_not_come_back_is_not_called_a_failed_save() {
    let ctx = egui::Context::default();
    let temp = tak_core::test_support::TempDir::new("ssh_save_unread_note");
    let mut app = remote(&ctx);
    app.start_test_action_log(&ctx, temp.join("record"));
    app.make_comment(&ctx, 0);
    for error in ["io_error: [Errno 13] Permission denied: '/data/a.takm'", "source_changed: Source changed since open", "SSH pipe closed unexpectedly"] {
        save_answered(&ctx, &mut app, WriteFailure::NotShown(error.into()));
        let note = app.takm_note.clone().unwrap().0;
        assert!(note.starts_with("서버에 저장했지만") && !note.contains("못 했어요") && !note.contains("바뀌었어요"), "{note}");
        let (text, tip, warn) = app.comment_status(0, 0.0).unwrap();
        assert!(warn && !text.contains("저장 못 함") && !tip.contains("저장하지 못했어요") && tip.contains(&note), "{text}, {tip}");
        // Nothing is taken out of the queue: the next save sends it again, the server knows what it has.
        assert!(app.comments_unsaved(0));
        assert_eq!((app.views[0].comments.pending, app.remote.edits.values().next().unwrap().queued.len()), (1, 1));
    }
    let refused = |words: &str| WriteFailure::NotSaved { words: words.into(), error: "io_error: [Errno 13] Permission denied".into() };
    save_answered(&ctx, &mut app, refused("서버의 파일이나 폴더에 쓸 수 없어요."));
    assert_eq!(app.takm_note.as_ref().unwrap().0, "서버에 저장 못 했어요: 서버의 파일이나 폴더에 쓸 수 없어요.");
    let (text, tip, warn) = app.comment_status(0, 0.0).unwrap();
    assert!(warn && text.contains("저장 못 함") && tip.contains("이유: 서버의 파일이나 폴더에 쓸 수 없어요."), "{text}, {tip}");
    // The record tells a save that failed from a file that did not come back.
    let path = app.finish_action_log().unwrap().unwrap();
    let kept: Vec<(String, String)> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|line| line["details"]["data"]["channel"] == "ssh")
        .map(|line| ["action", "reason"].map(|key| line["details"]["data"][key].as_str().unwrap().to_owned()).into()).collect();
    assert_eq!(kept.first(), Some(&("Read take".into(), "접근 권한이 없어요.".into())), "{kept:?}");
    assert_eq!(kept.last(), Some(&("Save take".into(), "접근 권한이 없어요.".into())), "{kept:?}");
}
