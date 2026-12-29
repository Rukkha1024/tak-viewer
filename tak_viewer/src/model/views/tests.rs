mod merge_tests;

#[test]
fn local_stages_keep_state_until_exact_and_gate_initial_analog() {
    use super::local_first::Stage;
    let ctx = egui::Context::default();
    let path = "stage.takm";
    let mut view = View::default();
    view.hold_load(path.into(), None);
    view.restore.spot = Some(Spot {
        path: path.into(), frame: 3, pivot: [0.0; 3], yaw: 0.0, pitch: 0.0,
        distance: 4.0, fov_y: 0.7, camera_mode: (Preset::Perspective, false),
        selected: vec!["A".into()], primary: Some("A".into()), plate: None,
        identities: vec![],
    });
    let markers = view.held.clone().unwrap();
    let (stage, stages) = channel();
    view.local_stages = Some(stages);
    view.pending_first_paint = Some(Arc::new(FirstPaint::default()));
    let first = ViewData::build_ssh_first_pose(sample_take(path, &["A"]), 0);
    let text = format!("{}2026-11-23T00:00:00+09:00,add,1,A,1,1,,note,1,,stage.takm|512,\r\n", comments::header_line());
    stage.send(Stage::First(first, CommentsLoad {
        target: Ok(path.into()),
        parsed: Some(comments::parse(&text)),
        label: Some("stage.takm|512".into()),
    })).unwrap();
    let mut next = 10;
    // A future start time must not hold the still back.
    view.open_started = Some(Instant::now() + Duration::from_secs(30));
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).is_none());
    assert!(view.is_first_pose(), "the queued still is shown on this poll");
    view.pb.set_frame(5, 0.0);
    assert_eq!(view.pb.frame, 3, "keep the saved cursor during the still");
    assert_eq!(view.primary, Some(0));
    assert_eq!(view.data.as_ref().unwrap().display_frame(3), 0);
    assert!(view.loading.is_some() && view.pending_first_paint().is_none());
    assert!(view.comments.list.get(1).is_some());
    assert!(view.shared_file().is_none());
    let id = view.document_id();

    let mut sparse = sample_take(path, &["A"]);
    let marker = &mut sparse.trajectories[0];
    marker.frames = vec![0, 8].into();
    marker.xyz = vec![marker.xyz[0], marker.xyz[8]].into();
    stage.send(Stage::Preview(ViewData::build_local_preview(sparse, 0, vec![vec![(0, 9)]], false))).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).is_none());
    assert!(view.is_ssh_preview() && !view.is_first_pose());
    assert!(view.data.as_ref().unwrap().markers[0].present(5));
    assert!(view.data.as_ref().unwrap().markers[0].position(5).is_none());
    view.select(0, false);
    view.pb.set_frame(5, 0.0);
    view.set_range(2, 7);
    view.cam.yaw = 1.25;
    view.select_comment(1);

    let mut exact = sample_data(path, &["A"]);
    exact.analog_pending = true;
    exact.emg_pending = true;
    markers.send(LoadMsg::Markers(Ok((exact, vec![])))).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).unwrap().1.is_ok());
    assert_eq!(view.file_id, 11);
    assert_eq!(view.document_id(), id);
    assert_eq!((view.primary, view.picked), (Some(0), Some(1)));
    assert_eq!((view.pb.frame, view.range, view.cam.yaw), (5, Some((2, 7)), 1.25));
    assert!(!view.is_ssh_preview());
    assert!(view.data.as_ref().unwrap().markers[0].position(5).is_some());
    assert!(view.pending_first_paint().is_some() && view.analog_rx.is_some());
    assert!(!view.emg_requested);
}

#[test]
fn local_stages_prefer_ready_exact_and_discard_late_cancelled_results() {
    use super::local_first::Stage;
    let ctx = egui::Context::default();
    let path = "stage.takm";
    let mut view = View::default();
    let first = || Stage::First(ViewData::build_ssh_first_pose(sample_take(path, &["A"]), 0),
        CommentsLoad { target: Ok(path.into()), parsed: None, label: None });
    let mut next = 0;
    view.hold_load(path.into(), None);
    let (stage, stages) = channel();
    view.local_stages = Some(stages);
    stage.send(first()).unwrap();
    view.held.as_ref().unwrap().send(LoadMsg::Markers(Ok((sample_data(path, &["A"]), vec![])))).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).unwrap().1.is_ok());
    assert!(!view.is_ssh_preview() && !view.local_stage_shown, "exact motion wins when both are ready");
    assert!(view.data.as_ref().unwrap().markers[0].position(5).is_some(), "exact data is installed");

    view.hold_load(path.into(), None);
    let old = view.held.clone().unwrap();
    let (stage, stages) = channel();
    view.local_stages = Some(stages);
    stage.send(first()).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).is_none());
    view.cancel_load();
    assert_eq!(view.preview_status(), Some("Preview · incomplete"));
    assert!(view.shared_file().is_none());
    view.hold_load("replacement.tak".into(), None);
    let _ = old.send(LoadMsg::Markers(Ok((sample_data(path, &["A"]), vec![]))));
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).is_none());
    view.held.as_ref().unwrap().send(LoadMsg::Markers(Ok((sample_data("replacement.tak", &["B"]), vec![])))).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).unwrap().1.is_ok());
    assert_eq!(view.path(), Some(Path::new("replacement.tak")));
    assert!(view.preview_status().is_none());
}

#[test]
fn local_stage_failure_keeps_its_last_pose_unshareable() {
    use super::local_first::Stage;
    let ctx = egui::Context::default();
    let path = "stage.takm";
    let mut view = View::default();
    view.hold_load(path.into(), None);
    let (stage, stages) = channel();
    view.local_stages = Some(stages);
    let data = ViewData::build_ssh_first_pose(sample_take(path, &["A"]), 0);
    stage.send(Stage::First(data, CommentsLoad { target: Ok(path.into()), parsed: None, label: None })).unwrap();
    let mut next = 0;
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).is_none());
    let before = view.data.as_ref().unwrap().clone();
    view.held.as_ref().unwrap().send(LoadMsg::Markers(Err("exact decode failed".into()))).unwrap();
    assert!(view.poll_local_open(&ctx, 1.0, &mut next).unwrap().1.is_err());
    assert!(Arc::ptr_eq(&before, view.data.as_ref().unwrap()));
    assert!(view.loading.is_none() && view.shared_file().is_none());
    assert_eq!(view.preview_status(), Some("Preview · incomplete"));
    assert!(view.pending_first_paint().is_none());
}

/// A small local file goes still then exact with no preview view built or sent.
#[test]
fn small_local_file_skips_preview_view_and_returns_exact_motion() {
    use super::local_first::Stage;
    let dir = tak_core::test_support::TempDir::new("local_small_no_preview");
    let tak = dir.join("small.tak");
    // sample_tak() carries untyped analog channels and converts to opaque-v1; this fixture
    // becomes a hybrid v2 archive that takes the staged local path.
    std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_assignments()).unwrap();
    let path = tak_core::takm::convert(&tak, None).unwrap().out;
    let ctx = egui::Context::default();
    let (tx, rx) = channel();
    let read = super::local_first::read(&path, &ctx, &AtomicBool::new(false), tx).unwrap();
    let stages: Vec<&str> = rx.try_iter().map(|stage| match stage {
        Stage::First(..) => "first",
        Stage::Preview(_) => "preview",
    }).collect();
    assert_eq!(stages, ["first"], "a small local file sends only the still stage");
    let exact = tak_core::tak::read_take(&path).unwrap();
    assert_eq!(read.take.trajectories.len(), exact.trajectories.len());
    for (got, want) in read.take.trajectories.iter().zip(&exact.trajectories) {
        assert_eq!(got.uid, want.uid);
        assert_eq!(got.frames.as_slice(), want.frames.as_slice());
        assert_eq!(got.xyz.as_slice(), want.xyz.as_slice());
    }
}

/// A small hybrid v2 `.takm` (no analog channels, so conversion keeps the staged layout).
fn small_hybrid_v2_takm(dir: &tak_core::test_support::TempDir) -> PathBuf {
    let tak = dir.join("small.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_assignments()).unwrap();
    tak_core::takm::convert(&tak, None).unwrap().out
}

/// Deterministic pseudo-random marker positions so PCo cannot shrink the motion.
fn pseudo_random_xyz(name: &str, frame: u32) -> [f32; 3] {
    let mut x = 0x9e37_79b9_7f4a_7c15u64 ^ (u64::from(frame) + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    for byte in name.bytes() {
        x = (x ^ u64::from(byte)).wrapping_mul(0x94d0_49bb_1331_11eb);
    }
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 10_000) as f32 / 10_000.0
    };
    [next(), next(), next()]
}

#[test]
fn preview_is_useful_uses_bytes_below_the_measurement_floor_and_50_ms_above_it() {
    use std::time::Duration;
    use tak_core::tak::fast_read::preview_is_useful;
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    // Too few bytes read: decide from bytes alone (4 MiB of exact motion).
    assert!(!preview_is_useful(4 * MIB - 1, 64 * KIB - 1, Duration::from_secs(1)));
    assert!(preview_is_useful(4 * MIB, 64 * KIB - 1, Duration::from_secs(1)));
    // Too little time used: decide from bytes alone.
    assert!(!preview_is_useful(4 * MIB - 1, 64 * KIB, Duration::from_micros(99)));
    assert!(preview_is_useful(4 * MIB, 64 * KIB, Duration::from_micros(99)));
    // Exactly 64 KiB read and 0.1 ms used are measured: rate = 655.36 MB/s.
    // 4.3 MB expected = 4.3e6 / 655.36e6 + 4.3e6 / 100e6 = 49.56 ms < 50 ms.
    assert!(!preview_is_useful(4_300_000, 64 * KIB, Duration::from_micros(100)));
    // 4.4 MB expected = 50.71 ms >= 50 ms.
    assert!(preview_is_useful(4_400_000, 64 * KIB, Duration::from_micros(100)));
    // 100 MB/s read rate for 1 s: expected = left / 100 MB/s + left / 100 MB/s.
    assert!(!preview_is_useful(2_499_999, 100_000_000, Duration::from_secs(1)));
    assert!(preview_is_useful(2_500_000, 100_000_000, Duration::from_secs(1)));
    assert!(preview_is_useful(2_500_001, 100_000_000, Duration::from_secs(1)));
}

#[test]
fn preview_is_useful_for_slow_reads() {
    use std::time::Duration;
    use tak_core::tak::fast_read::preview_is_useful;
    // 200 KB in 100 ms = 2 MB/s; 200 KB left takes 100 ms at that rate plus 2 ms at 100 MB/s.
    assert!(preview_is_useful(200_000, 200_000, Duration::from_millis(100)));
}

#[test]
fn large_local_file_still_sends_preview_view() {
    use super::local_first::Stage;
    let dir = tak_core::test_support::TempDir::new("local_large_preview");
    let tak = dir.join("large.tak");
    let raw = tak_core::sample_tak::sample_full_body_tak(10_000, |name, frame| Some(pseudo_random_xyz(name, frame)));
    std::fs::write(&tak, raw).unwrap();
    let path = tak_core::takm::convert(&tak, None).unwrap().out;
    let ctx = egui::Context::default();
    let (tx, rx) = channel();
    let read = super::local_first::read(&path, &ctx, &AtomicBool::new(false), tx).unwrap();
    let stages: Vec<&str> = rx.try_iter().map(|stage| match stage {
        Stage::First(..) => "first",
        Stage::Preview(_) => "preview",
    }).collect();
    assert_eq!(stages, ["first", "preview"], "a large local file keeps its preview view");
    let exact = tak_core::tak::read_take(&tak).unwrap();
    assert_eq!(read.take.trajectories.len(), exact.trajectories.len());
    for (got, want) in read.take.trajectories.iter().zip(&exact.trajectories) {
        assert_eq!(got.uid, want.uid);
        assert_eq!(got.frames.as_slice(), want.frames.as_slice());
        assert_eq!(got.xyz.as_slice(), want.xyz.as_slice());
    }
}

#[test]
fn failed_exact_read_after_skipped_preview_gives_the_same_error() {
    use tak_core::tak::fast_read::{read_take_staged, read_take_staged_local, LocalStageKind};
    let dir = tak_core::test_support::TempDir::new("local_damaged_exact");
    let path = small_hybrid_v2_takm(&dir);
    let digest = {
        let file = std::fs::File::open(&path).unwrap();
        let archive = tak_core::takm::v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
        let catalog: serde_json::Value = serde_json::from_slice(archive.catalog_bytes()).unwrap();
        catalog["parts"]["exact"][3].as_str().unwrap().to_owned()
    };
    assert_eq!(digest.len(), 64);
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.windows(digest.len()).position(|window| window == digest.as_bytes()).unwrap();
    bytes[at..at + digest.len()].fill(b'0');
    std::fs::write(&path, &bytes).unwrap();

    let mut public_stages = Vec::new();
    let public_error = read_take_staged(&path, false, |stage| {
        public_stages.push(stage.kind);
        Ok(())
    }).err().expect("the damaged exact member must fail");
    let mut local_stages = Vec::new();
    let local_error = read_take_staged_local(&path, false, |stage| {
        local_stages.push(stage.kind);
        Ok(())
    }, || Ok(())).err().expect("the damaged exact member must fail locally too");
    assert_eq!(public_stages, [LocalStageKind::FirstPose, LocalStageKind::Preview]);
    assert_eq!(local_stages, [LocalStageKind::FirstPose]);
    assert_eq!(local_error.0, public_error.0);
}

#[test]
fn local_display_polls_cancellation_between_still_and_exact() {
    use tak_core::tak::fast_read::{read_take_staged_local, LocalStageKind};
    let dir = tak_core::test_support::TempDir::new("local_cancel_between");
    let path = small_hybrid_v2_takm(&dir);
    let cancel = AtomicBool::new(false);
    let mut stages = Vec::new();
    let result = read_take_staged_local(&path, false, |stage| {
        stages.push(stage.kind);
        if stage.kind == LocalStageKind::FirstPose {
            cancel.store(true, Ordering::Release);
        }
        Ok(())
    }, || if cancel.load(Ordering::Acquire) {
        Err(tak_core::tak::TakError("파일 읽기를 멈췄어요.".into()))
    } else {
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(stages, [LocalStageKind::FirstPose]);
}
use super::*;
use super::selection::MAX_SPOTS;
use std::sync::atomic::Ordering;

fn selection_view() -> View {
    let mut view = View::default();
    let (_tx, rx) = channel();
    view.show(sample_data("selection.tak", &["A", "B", "C", "D"]), rx, 1, 1.0, 0.0);
    view
}

fn overlay_host() -> View {
    let mut view = View::default();
    let (_tx, rx) = channel();
    view.show(sample_data("host.tak", &["A", "B", "C", "D"]), rx, 7, 1.0, 0.0);
    view
}

fn editable_selection_view() -> View {
    let view = selection_view();
    let input = sample_document(&view.data.as_ref().unwrap().take);
    {
        let mut document = view.edit_document.as_ref().unwrap().lock().unwrap();
        let revision = document.revision();
        document.install_input(revision, input).unwrap();
    }
    view
}

#[test]
fn shared_overlay_consumes_marker_edit_publications_and_keeps_the_dirty_document_alive() {
    let mut owner = editable_selection_view();
    let mut host = overlay_host();
    host.start_shared_overlay(0, "selection.tak".into(), owner.shared_file().unwrap(), false);
    let (_, overlay, quiet) = host.poll_overlay().unwrap();
    assert!(!quiet);
    host.overlays[0] = Some(overlay.unwrap());
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), &host.overlays[0].as_ref().unwrap().data));
    assert_eq!(owner.document_id(), host.overlay_document_id());
    owner.select(0, false);
    let snapshot = owner.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = tak_core::edit::delete::delete_samples(&snapshot, &tak_core::edit::delete::DeleteRequest {
        selection: owner.edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    owner.apply_marker_patch(&patch, true).unwrap();
    assert!(host.overlays[0].as_ref().unwrap().marker_dirty(), "dirty status reads the same document before a marker rebuild");
    let updated = owner.data.as_ref().unwrap().rebuild_markers(&patch.after_snapshot()).unwrap();
    owner.publish_edited_view(updated).unwrap();
    host.sync_shared();
    assert!(!host.overlays[0].as_ref().unwrap().data.markers[0].present(0));
    let document = host.overlay_document_id();
    drop(owner);
    assert!(host.overlays[0].as_ref().unwrap().marker_dirty(), "the final overlay reference still needs Save/Discard/Cancel");
    let overlay_owner = host.overlay_owner_mut().unwrap();
    assert_eq!(overlay_owner.document_id(), document);
    let snapshot = overlay_owner.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let destination = PathBuf::from("overlay_saved.takm");
    overlay_owner.edit_document.as_ref().unwrap().lock().unwrap().mark_saved(&snapshot, destination.clone()).unwrap();
    let mut saved = overlay_owner.data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    saved.take.path = destination.clone();
    overlay_owner.edit_refresh = Some(snapshot.revision());
    overlay_owner.publish_edited_view(saved).unwrap();
    host.sync_shared();
    assert!(!host.overlays[0].as_ref().unwrap().marker_dirty());
    assert_eq!(host.overlay_owner().unwrap().shared_target(), Some(destination));
    assert_eq!(host.overlay_document_id(), document);
}

#[test]
fn overlay_only_file_opens_as_primary_without_reading_or_copying_markers() {
    let mut host = overlay_host();
    host.overlays[0] = Some(Overlay::from_data("selection.tak".into(), sample_data("selection.tak", &["A"])));
    let (tx, rx) = channel();
    let cancel = host.overlay_owner_mut().unwrap().load_cancel.clone();
    host.overlay_owner_mut().unwrap().analog_rx = Some((0, rx));
    let shared = host.shared_overlay_file(Path::new("selection.tak")).unwrap();
    let mut primary = View::default();
    primary.show_shared_file(shared, 12, 1.0, 0.0);
    assert!(Arc::ptr_eq(&host.overlays[0].as_ref().unwrap().data, primary.data.as_ref().unwrap()));
    assert!(primary.loading.is_none() && primary.comments_rx.is_none());
    assert!(host.transfer_overlay_work_to(&mut primary));
    assert!(host.overlay_owner().unwrap().analog_rx.is_none());
    assert!(Arc::ptr_eq(&cancel, &primary.load_cancel));
    let (id, moved_rx) = primary.analog_rx.as_ref().unwrap();
    assert_eq!(*id, 12);
    tx.send(LoadMsg::Analog(Err("sent through original reader".into()), 0.0)).unwrap();
    assert!(matches!(moved_rx.try_recv(), Ok(LoadMsg::Analog(Err(reason), _)) if reason == "sent through original reader"));
    host.take_overlay_at(0);
    assert!(!primary.load_cancel.load(Ordering::SeqCst));
}

#[test]
fn primary_reader_can_survive_in_an_overlay_and_transfer_back() {
    let mut owner = selection_view();
    let mut host = overlay_host();
    let shared = owner.shared_file().unwrap();
    host.start_shared_overlay(0, "selection.tak".into(), shared.clone(), false);
    host.overlays[0] = Some(host.poll_overlay().unwrap().1.unwrap());
    let (_tx, rx) = channel();
    owner.analog_rx = Some((owner.file_id, rx));
    let cancel = owner.load_cancel.clone();
    assert!(owner.transfer_primary_work_to_overlay(&mut host));
    assert!(owner.analog_rx.is_none());
    assert!(host.overlay_owner().unwrap().analog_rx.is_some());
    let mut next = View::default();
    next.show_shared_file(shared, 44, 1.0, 0.0);
    assert!(host.transfer_overlay_work_to(&mut next));
    assert!(next.analog_rx.is_some());
    assert!(Arc::ptr_eq(&cancel, &next.load_cancel));
}

#[test]
fn overlay_waiter_has_no_reader_and_keeps_previous_overlay_until_shared_attach() {
    let mut host = overlay_host();
    host.overlays[0] = Some(Overlay::from_data("old.tak".into(), sample_data("old.tak", &["M"])));
    host.wait_overlay_shared(0, "selection.tak".into(), true);
    assert_eq!(host.overlay_reading_path(), None);
    assert_eq!(host.overlay_waiting_shared_path(), Some(Path::new("selection.tak")));
    assert!(host.poll_overlay().is_none());
    assert_eq!(host.overlay_path(), Some(Path::new("old.tak")));
    let mut owner = selection_view();
    host.attach_overlay_shared(0, owner.shared_file().unwrap());
    let (path, overlay, quiet) = host.poll_overlay().unwrap();
    assert!(quiet);
    assert_eq!(path, Path::new("selection.tak"));
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), &overlay.unwrap().data));
}

#[test]
fn retained_closed_view_adopts_fresh_document_preserving_view_state_and_overlay() {
    let mut retained = selection_view();
    retained.file_id = 78;
    retained.pb.set_frame(6, 0.0);
    retained.cam.yaw = 1.25;
    retained.range = Some((2, 8));
    retained.select(2, false);
    retained.select(0, true);
    let comment = comments::Comment { id: 91, markers: vec![], start: 2, end: 8, comment_type: String::new(), type_meaning: None, text: "retained".into() };
    let event = comments::Event::of(comments::Kind::Add, &comment, String::new(), String::new());
    retained.comments.list.apply(&event);
    retained.select_comment(91);
    let selected = retained.edit_selection_state();
    retained.remote = Some(crate::storage::ssh::RemoteLocation { host: "readonly-server".into(), path: "selection.tak".into() });
    retained.remote_warning = Some("read only".into());
    retained.overlays[0] = Some(Overlay::from_data("second.tak".into(), sample_data("second.tak", &["M"])));
    retained.shown = [false, true, true];
    let overlay = retained.overlays[0].as_ref().unwrap().data.clone();
    let previous_document = retained.document_id();
    let mut fresh = selection_view();
    fresh.comments.list.apply(&event);
    let mut fresh_take = sample_take("selection.tak", &["A", "B", "C", "D"]);
    fresh_take.trajectories.rotate_left(1);
    fresh.data = Some(Arc::new(ViewData::build(fresh_take)));
    let shared = fresh.shared_file().unwrap();
    assert!(retained.adopt_shared_preserving_state(shared, 4.0));
    assert_ne!(retained.document_id(), previous_document);
    assert!(retained.shares_document(&fresh));
    assert!(Arc::ptr_eq(retained.data.as_ref().unwrap(), fresh.data.as_ref().unwrap()));
    assert_eq!(retained.file_id, 78);
    assert_eq!(retained.pb.frame, 6);
    assert_eq!(retained.cam.yaw, 1.25);
    assert_eq!(retained.range, Some((2, 8)));
    assert_eq!(retained.picked, Some(91));
    assert_eq!(retained.edit_selection_state(), selected);
    assert_eq!(retained.remote.as_ref().unwrap().host, "readonly-server");
    assert_eq!(retained.remote_warning.as_deref(), Some("read only"));
    assert_eq!(retained.shown, [false, true, true]);
    assert!(Arc::ptr_eq(&retained.overlays[0].as_ref().unwrap().data, &overlay));
}

#[test]
fn v2_join_12_retained_parent_change_keeps_only_identifiable_picks() {
    let mut retained = reader(&["Heel", "Heel", "Toe"], false);
    retained.select(2, false);
    retained.select(1, true);
    retained.link_labeling_to_scene(true);
    let mut fresh = reader(&["Heel", "Heel", "Toe"], false);
    Arc::make_mut(fresh.data.as_mut().unwrap()).markers[1].parent = Some([77; 16]);
    assert!(retained.adopt_shared_preserving_state(fresh.shared_file().unwrap(), 1.));
    assert_eq!(retained.ordered_selection(), [2]);
    assert_eq!(retained.primary, Some(2));
    assert!(retained.pick_warning);
    assert_eq!(retained.labels.linked_pick.track, None);
    assert_eq!(retained.edit_selection_state().order, [[3; 16]]);
}

#[test]
fn v2_join_12_shared_waiter_rejects_a_reused_uid_after_parent_change() {
    let mut fresh = reader(&["Heel", "Heel"], false);
    Arc::make_mut(fresh.data.as_mut().unwrap()).markers[1].parent = Some([77; 16]);
    let mut waiting = View::default();
    waiting.wait_for_shared("new.tak".into(), sample_restore("new.tak", "Heel"));
    waiting.show_shared_file(fresh.shared_file().unwrap(), 4, 1., 0.);
    assert!(waiting.pick_warning && waiting.selected.is_empty() && waiting.primary.is_none());
    assert_eq!(waiting.labels.linked_pick.track, None);
    assert!(waiting.edit_selection_state().selected.is_empty());
    assert_eq!(waiting.pb.frame, 4);
}

#[test]
fn retained_overlay_owner_can_adopt_but_independent_dirty_documents_cannot_be_erased() {
    let mut host = overlay_host();
    host.overlays[0] = Some(Overlay::from_data("selection.tak".into(), sample_data("selection.tak", &["A"])));
    let mut fresh = selection_view();
    assert!(host.overlay_owner_mut().unwrap().adopt_shared_preserving_state(fresh.shared_file().unwrap(), 1.0));
    host.sync_shared();
    assert_eq!(host.overlay_document_id(), fresh.document_id());
    assert!(Arc::ptr_eq(&host.overlays[0].as_ref().unwrap().data, fresh.data.as_ref().unwrap()));
    let mut dirty = editable_selection_view();
    dirty.select(0, false);
    let snapshot = dirty.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = tak_core::edit::delete::delete_samples(&snapshot, &tak_core::edit::delete::DeleteRequest {
        selection: dirty.edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    dirty.apply_marker_patch(&patch, true).unwrap();
    let old_document = dirty.document_id();
    let old_data = dirty.data.as_ref().unwrap().clone();
    assert!(!dirty.adopt_shared_preserving_state(fresh.shared_file().unwrap(), 1.0));
    assert_eq!(dirty.document_id(), old_document);
    assert!(dirty.marker_dirty());
    assert!(Arc::ptr_eq(&old_data, dirty.data.as_ref().unwrap()));
}

#[test]
fn retained_discarded_document_adopts_even_with_a_clean_deferred_marker_refresh() {
    let mut retained = editable_selection_view();
    retained.select(0, false);
    retained.pb.set_frame(5, 0.0);
    let snapshot = retained.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = tak_core::edit::delete::delete_samples(&snapshot, &tak_core::edit::delete::DeleteRequest {
        selection: retained.edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    retained.apply_marker_patch(&patch, true).unwrap();
    let edited = retained.data.as_ref().unwrap().rebuild_markers(&patch.after_snapshot()).unwrap();
    retained.publish_edited_view(edited).unwrap();
    assert!(!retained.data.as_ref().unwrap().markers[0].present(0));
    {
        let mut document = retained.edit_document.as_ref().unwrap().lock().unwrap();
        document.discard_unsaved();
        retained.edit_refresh = Some(document.revision());
    }
    assert!(!retained.marker_dirty());
    assert!(retained.edit_refresh.is_some(), "closed views do not run their deferred rebuild");
    let mut fresh = selection_view();
    assert!(retained.adopt_shared_preserving_state(fresh.shared_file().unwrap(), 1.0));
    assert!(retained.shares_document(&fresh));
    assert_eq!(retained.pb.frame, 5);
    assert!(retained.edit_refresh.is_none());
    assert!(retained.data.as_ref().unwrap().markers[0].present(0));
}

#[test]
fn overlay_emg_demand_is_not_started_while_controller_gates_a_save() {
    let ctx = egui::Context::default();
    let mut host = overlay_host();
    let mut data = sample_data("lazy_overlay.tak", &["M"]);
    data.emg_pending = true;
    host.overlays[0] = Some(Overlay::from_data("lazy_overlay.tak".into(), data));
    let (_tx, rx) = channel();
    let owner = host.overlay_owner_mut().unwrap();
    owner.lazy_job_rx = Some(rx);
    owner.graph.request_emg = true;
    let shared = owner.shared_file().unwrap();
    host.poll_overlay_file_work_gated(&ctx, |_| false);
    assert!(!shared.0.lock().unwrap().emg_demand);
    assert!(!host.overlay_owner().unwrap().emg_requested);
    host.poll_overlay_file_work_gated(&ctx, |_| true);
    assert!(shared.0.lock().unwrap().emg_demand);
}

#[test]
fn clearing_deferred_emg_preserves_loaded_data_active_jobs_and_demand() {
    let mut view = selection_view();
    let data = view.data.as_ref().unwrap().clone();
    let (_tx, lazy_rx) = channel();
    let (_analog_tx, analog_rx) = channel();
    let (_emg_tx, emg_rx) = channel();
    view.lazy_job_rx = Some(lazy_rx);
    view.analog_rx = Some((view.file_id, analog_rx));
    view.emg_rx = Some((view.file_id, emg_rx));
    view.graph.request_emg = true;
    view.emg_requested = true;
    view.emg_failure = Some("old read error".into());
    let cancel = view.load_cancel.clone();
    view.clear_deferred_emg_reader();
    assert!(view.lazy_job.is_none() && view.lazy_job_rx.is_none());
    assert!(view.analog_rx.is_some() && view.emg_rx.is_some());
    assert!(view.graph.request_emg && view.emg_requested);
    assert_eq!(view.emg_failure.as_deref(), Some("old read error"));
    assert!(Arc::ptr_eq(&data, view.data.as_ref().unwrap()));
    assert!(Arc::ptr_eq(&cancel, &view.load_cancel));
    assert!(!cancel.load(Ordering::SeqCst));
}

#[test]
fn installing_post_save_deferred_emg_reader_is_lazy_and_only_rearms_pending_data() {
    let Some(path) = tak_core::test_support::chosen_recording() else { return };
    let read = tak_core::tak::fast_read::read_take_fast(&path, false).unwrap();
    let (_, job) = read.analog.expect("fixture has device metadata").split();
    let job = job.expect("fixture has deferred EMG");
    let mut pending = sample_data("saved.takm", &["M"]);
    pending.emg_pending = true;
    let (_tx, rx) = channel();
    let mut view = View::default();
    view.show(pending, rx, 91, 1.0, 0.0);
    let data = view.data.as_ref().unwrap().clone();
    let (_lazy_tx, lazy_rx) = channel();
    view.lazy_job_rx = Some(lazy_rx);
    view.emg_requested = true;
    view.emg_failure = Some("stale offsets".into());
    view.load_cancel.store(true, Ordering::SeqCst);
    view.install_deferred_emg_reader(job);
    assert!(view.lazy_job.is_some() && view.lazy_job_rx.is_none());
    assert!(!view.emg_requested && view.emg_failure.is_none() && view.emg_rx.is_none());
    assert!(!view.load_cancel.load(Ordering::SeqCst));
    assert!(Arc::ptr_eq(&data, view.data.as_ref().unwrap()));
    let job = view.lazy_job.take().unwrap();
    let (_emg_tx, emg_rx) = channel();
    view.emg_rx = Some((view.file_id, emg_rx));
    view.install_deferred_emg_reader(job);
    assert!(view.emg_requested && view.emg_rx.is_some(), "an active read cannot be duplicated");
    let job = view.lazy_job.take().unwrap();
    let mut loaded = selection_view();
    let loaded_data = loaded.data.as_ref().unwrap().clone();
    loaded.emg_requested = true;
    loaded.emg_failure = Some("kept status".into());
    loaded.install_deferred_emg_reader(job);
    assert!(loaded.lazy_job.is_none() && loaded.emg_rx.is_none());
    assert!(loaded.emg_requested);
    assert_eq!(loaded.emg_failure.as_deref(), Some("kept status"));
    assert!(Arc::ptr_eq(&loaded_data, loaded.data.as_ref().unwrap()));
}

#[test]
fn repeated_views_share_data_document_and_source_but_keep_view_state_and_id_pools() {
    let mut owner = selection_view();
    owner.pb.set_frame(6, 0.0);
    owner.select(2, false);
    owner.comments.id_pool = Some(100..=200);
    owner.source_stamp = Some(Arc::new(Mutex::new(None)));
    let shared = owner.shared_file().unwrap();
    let mut other = View::default();
    other.show_shared_file(shared, 2, 0.5, 0.0);
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), other.data.as_ref().unwrap()));
    assert!(owner.shares_document(&other));
    assert!(Arc::ptr_eq(owner.source_stamp.as_ref().unwrap(), other.source_stamp.as_ref().unwrap()));
    assert_eq!(owner.pb.frame, 6);
    assert_eq!(other.pb.frame, 0);
    assert!(other.selected.is_empty());
    assert!(other.comments.id_pool.is_none(), "reserved IDs must not be issued by both views");
    assert_eq!(owner.comments.id_pool.as_mut().unwrap().next(), Some(100));
    other.pb.set_frame(3, 0.0);
    other.select(0, false);
    assert_eq!(owner.pb.frame, 6);
    assert_eq!(owner.primary, Some(2));
    assert_ne!(owner.file_id, other.file_id, "UI and writer tags remain per view");
}

#[test]
fn shared_waiter_keeps_previous_view_until_attach_without_a_second_reader() {
    let mut previous = selection_view();
    previous.pb.set_frame(4, 0.0);
    previous.select(1, false);
    let visible = previous.data.clone().unwrap();
    previous.wait_for_shared("new.tak".into(), None);
    assert_eq!(previous.target(), Some(Path::new("new.tak")));
    assert_eq!(previous.shared_target(), Some(PathBuf::from("new.tak")));
    assert_eq!(previous.waiting_shared_path(), Some(Path::new("new.tak")));
    assert_eq!(previous.path(), Some(Path::new("selection.tak")));
    assert!(Arc::ptr_eq(previous.data.as_ref().unwrap(), &visible));
    assert!(previous.loading.is_none() && previous.comments_rx.is_none());
    assert!(previous.busy());
    assert!(!previous.file_work_pending(), "a waiter owns no polling work");
    assert!(previous.shared_file().is_none(), "old visible data cannot satisfy the new target");
    assert_eq!(previous.take_shared_wait().map(|(path, _)| path), Some(PathBuf::from("new.tak")));
    assert_eq!(previous.target(), previous.path());
    assert_eq!((previous.pb.frame, previous.primary), (4, Some(1)));

    let mut owner = View::default();
    let (_tx, rx) = channel();
    owner.show(sample_data("new.tak", &["M"]), rx, 3, 1.0, 0.0);
    owner.pb.set_frame(6, 0.0);
    let restore = owner.spot();
    previous.wait_for_shared("new.tak".into(), restore);
    previous.show_shared_file(owner.shared_file().unwrap(), 4, 1.0, 0.0);
    assert!(previous.waiting_shared_path().is_none());
    assert_eq!(previous.path(), Some(Path::new("new.tak")));
    assert_eq!(previous.pb.frame, 6);
    assert!(previous.shares_document(&owner));
}

/// `selection_view` after its first picture: the camera is its own.
fn drawn_view() -> View {
    let mut view = selection_view();
    view.fit_pending = false;
    view
}

/// The file `new.tak`, read by another view, with or without its Comments.
fn reader(names: &[&str], comments: bool) -> View {
    let mut owner = View::default();
    let (_tx, rx) = channel();
    owner.show(sample_data("new.tak", names), rx, 3, 1.0, 0.0);
    if comments {
        let text = format!("{}2026-11-23T00:00:00+09:00,add,1,B,1,1,,note,1,,new.tak|512,\r\n", comments::header_line());
        owner.comments.take_load(CommentsLoad { target: Ok("new.tak".into()), parsed: Some(comments::parse(&text)), label: None });
    }
    owner
}

#[test]
fn a_waiting_view_gets_all_of_its_restore_back_however_the_wait_ends_well() {
    for comments_first in [true, false] {
        let mut owner = reader(&["A", "B"], comments_first);
        let mut view = drawn_view();
        view.wait_for_shared("new.tak".into(), sample_restore("new.tak", "B"));
        view.show_shared_file(owner.shared_file().unwrap(), 4, 1.0, 0.0);
        assert_restored(&view, "B");
        if !comments_first {
            let read = reader(&["A", "B"], true).comments;
            owner.comments.list = read.list;
            owner.comments.target = read.target;
            owner.publish_shared_file();
            assert!(view.sync_shared());
            assert_restored(&view, "B");
        }
    }

    // The reader closed. The saved identities still find the markers in a fresh document.
    let mut view = drawn_view();
    view.wait_for_shared("new.tak".into(), sample_restore("new.tak", "B"));
    let (path, restore) = view.take_shared_wait().unwrap();
    view.hold_load(path, restore);
    let (_tx, rx) = channel();
    view.show(sample_data("new.tak", &["A", "B"]), rx, 5, 1.0, 0.0);
    assert_restored(&view, "B");

    // Broken off while it reads, or with a first look at the file on screen, and begun again.
    for looked in [false, true] {
        let mut view = drawn_view();
        view.hold_load("new.tak".into(), sample_restore("new.tak", "B"));
        if looked {
            let rx = view.loading.take().unwrap().1;
            let (_tx, none) = channel();
            view.show(sample_data("new.tak", &["A", "B"]), none, 6, 1.0, 0.0);
            view.loading = Some(("new.tak".into(), rx));
        }
        let restore = view.take_restore();
        view.wait_for_shared("new.tak".into(), restore);
        view.show_shared_file(reader(&["A", "B"], true).shared_file().unwrap(), 7, 1.0, 0.0);
        assert_restored(&view, "B");
    }
}

#[test]
fn nothing_kept_for_a_file_that_did_not_come_reaches_another_one() {
    let untouched = |view: &View| {
        assert_eq!(view.path(), Some(Path::new("selection.tak")));
        assert_eq!((view.pb.frame, view.primary, view.picked, view.range), (4, Some(1), None, None));
    };
    let shown = || { let mut view = drawn_view(); view.pb.set_frame(4, 0.0); view.select(1, false); view };
    let mut waiter = shown();
    waiter.wait_for_shared("new.tak".into(), sample_restore("new.tak", "B"));
    waiter.clear_shared_wait();
    let mut failed = shown();
    failed.hold_load("new.tak".into(), sample_restore("new.tak", "B"));
    failed.held.as_ref().unwrap().send(LoadMsg::Markers(Err("damaged".into()))).unwrap();
    assert!(failed.poll_markers().unwrap().result.is_err());
    let mut given_up = shown();
    given_up.hold_load("new.tak".into(), sample_restore("new.tak", "B"));
    given_up.cancel_load();
    for mut view in [waiter, failed, given_up] {
        untouched(&view);
        view.show_shared_file(reader(&["A", "B"], true).shared_file().unwrap(), 8, 1.0, 0.0);
        assert_eq!((view.pb.frame, view.primary, view.picked, view.range), (0, None, None, None));
        assert_eq!(view.labels.list_selection, <[panels::ListSelectionState; 2]>::default());
        assert_eq!((view.comment_selection.len(), view.labels.linked_pick), (0, panels::LinkedLabelPick::default()));
    }
}

#[test]
fn a_waiting_view_finds_renumbered_markers_by_name_and_forgets_a_deleted_comment() {
    // Only an old name-only spot can follow B onto a different point.
    let mut owner = reader(&["B"], true);
    owner.comments.list = Default::default();
    for legacy in [true, false] {
        let mut restore = sample_restore("new.tak", "B");
        if legacy { restore.spot.as_mut().unwrap().identities.clear(); }
        let mut view = View::default();
        view.wait_for_shared("new.tak".into(), restore);
        view.show_shared_file(owner.shared_file().unwrap(), 4, 1.0, 0.0);
        assert_eq!(view.primary, legacy.then_some(0));
        assert_eq!(view.pick_warning, !legacy);
        assert_eq!(view.labels.linked_pick.track, None);
        assert_eq!((view.picked, view.comment_selection.len()), (None, 0));
    }
}

#[test]
fn shared_marker_edit_undo_and_save_change_one_document_in_every_view() {
    let mut owner = selection_view();
    let input = sample_document(&owner.data.as_ref().unwrap().take);
    {
        let mut doc = owner.edit_document.as_ref().unwrap().lock().unwrap();
        let revision = doc.revision();
        doc.install_input(revision, input).unwrap();
    }
    let shared = owner.shared_file().unwrap();
    let mut other = View::default();
    other.show_shared_file(shared, 2, 1.0, 0.0);
    owner.select(0, false);
    other.select(2, false);
    let other_selection = other.edit_selection_state();
    let snapshot = owner.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = tak_core::edit::delete::delete_samples(&snapshot, &tak_core::edit::delete::DeleteRequest {
        selection: owner.edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    owner.apply_marker_patch(&patch, true).unwrap();
    assert!(owner.marker_dirty() && other.marker_dirty());
    let updated = owner.data.as_ref().unwrap().rebuild_markers(&patch.after_snapshot()).unwrap();
    owner.publish_edited_view(updated).unwrap();
    other.sync_shared();
    assert!(!other.data.as_ref().unwrap().markers[0].present(0));
    assert_eq!(other.edit_selection_state(), other_selection);

    owner.apply_marker_patch(&patch, false).unwrap();
    let snapshot = owner.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let restored = owner.data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    owner.publish_edited_view(restored).unwrap();
    other.sync_shared();
    assert!(!owner.marker_dirty() && !other.marker_dirty());
    assert!(other.data.as_ref().unwrap().markers[0].present(0));

    owner.apply_marker_patch(&patch, true).unwrap();
    let snapshot = owner.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let destination = PathBuf::from("saved.takm");
    owner.edit_document.as_ref().unwrap().lock().unwrap().mark_saved(&snapshot, destination.clone()).unwrap();
    let mut saved = owner.data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    saved.take.path = destination.clone();
    owner.publish_edited_view(saved).unwrap();
    other.sync_shared();
    assert_eq!(other.path(), Some(destination.as_path()));
    assert!(!owner.marker_dirty() && !other.marker_dirty());
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), other.data.as_ref().unwrap()));
}

#[test]
fn shared_publications_keep_latest_comments_write_status_and_remap_selection_by_uid() {
    let mut owner = selection_view();
    let shared = owner.shared_file().unwrap();
    let mut other = View::default();
    other.show_shared_file(shared.clone(), 2, 1.0, 0.0);
    other.select(2, false);
    other.select(0, true);
    let selection = other.edit_selection_state();
    other.pb.set_frame(7, 0.0);
    let comment = comments::Comment { id: 9, markers: vec![], start: 2, end: 3, comment_type: String::new(), type_meaning: None, text: "latest".into() };
    owner.comments.list.apply(&comments::Event::of(comments::Kind::Add, &comment, String::new(), String::new()));
    owner.comments.pending = 1;
    owner.comments.pending_since = Some(Instant::now());
    assert!(owner.publish_shared_file());
    other.comments.pending = 88;
    assert!(!other.publish_shared_file(), "stale local metadata cannot erase a newer Comment");
    assert_eq!(other.comments.list.get(9), Some(&comment));
    assert_eq!(other.comments.pending, 1);

    let revision = owner.edit_document.as_ref().unwrap().lock().unwrap().revision();
    let mut take = sample_take("selection.tak", &["A", "B", "C", "D"]);
    take.trajectories.rotate_left(1);
    let mut updated = ViewData::build(take);
    updated.edit_revision = Some(revision);
    owner.edit_refresh = Some(revision);
    owner.publish_edited_view(updated).unwrap();
    assert!(other.sync_shared_file(&shared), "the old handle reads its latest publication");
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), other.data.as_ref().unwrap()));
    assert_eq!(other.edit_selection_state(), selection);
    assert_eq!(other.pb.frame, 7);
    assert_eq!(other.data.as_ref().unwrap().markers[other.primary.unwrap()].uid, [1; 16]);
    assert!(!other.sync_shared(), "an unchanged generation needs no cache or selection work");

    owner.comments.pending = 0;
    owner.comments.pending_since = None;
    owner.comments.saved_at = Some(2.0);
    owner.comments.target = Some(Ok("saved.takm".into()));
    assert!(owner.publish_shared_file());
    other.comments.id_pool = Some(400..=500);
    other.sync_shared();
    assert_eq!(other.comments.pending, 0);
    assert_eq!(other.comments.saved_at, Some(2.0));
    assert_eq!(other.comments.target, Some(Ok("saved.takm".into())));
    assert!(other.comments.id_pool.is_none(), "a save to another path invalidates old reservations");
}

#[test]
fn closing_shared_load_owner_hands_off_receivers_and_does_not_cancel_analog() {
    use tak_core::tak::{AnalogChannel, AnalogDevice};
    let mut data = sample_data("shared.tak", &["M"]);
    data.analog_pending = true;
    let target = data.analog_target();
    let (tx, rx) = channel();
    let mut owner = View::default();
    owner.show(data, rx, 1, 1.0, 0.0);
    let cancellation = owner.load_cancel.clone();
    let (lazy_tx, lazy_rx) = channel();
    owner.lazy_job_rx = Some(lazy_rx);
    let shared = owner.shared_file().unwrap();
    let mut other = View::default();
    other.show_shared_file(shared, 2, 1.0, 0.0);
    assert!(other.analog_rx.is_none());
    assert!(owner.transfer_shared_loads(&mut other));
    assert!(owner.analog_rx.is_none() && other.analog_rx.is_some());
    drop_later(owner.clear());
    assert!(!cancellation.load(Ordering::SeqCst));
    lazy_tx.send((None, None)).unwrap();
    let analog = vec![AnalogDevice { channels: vec![AnalogChannel { name: "AnalogChannel0".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![42.0].into() }] }];
    tx.send(LoadMsg::Analog(Ok(AnalogPart::prepare(analog, None, &target)), 1.0)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while other.analog_work_pending() {
        other.poll_analog();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!other.data.as_ref().unwrap().analog_pending);
    assert_eq!(other.data.as_ref().unwrap().take.analog[0].channels[0].values, [42.0]);
    assert!(other.lazy_job_rx.as_ref().unwrap().try_recv().is_ok(), "deferred EMG ownership survived");
}

#[test]
fn selection_order_survives_ctrl_deselection_reselection_and_undo_snapshots() {
    let mut view = selection_view();
    view.select(2, false);
    view.select(0, true);
    view.select(1, true);
    let before = view.selection();
    assert_eq!(before.order, vec![2, 0, 1]);
    view.select(1, true);
    assert_eq!((view.ordered_selection(), view.primary), (vec![2, 0], Some(0)));
    view.select(1, true);
    view.select(0, true);
    assert_eq!((view.ordered_selection(), view.primary), (vec![2, 1], Some(1)));
    view.set_selection(before.clone());
    assert_eq!(view.selection(), before);
    view.select(1, true);
    assert_eq!(view.primary, Some(0), "undo restores the preceding click, not the greatest index");
    view.clear_selection();
    assert!(view.ordered_selection().is_empty());
    assert!(view.selection_order.is_empty());
}

#[test]
fn box_selection_orders_new_markers_deterministically_and_its_primary_last() {
    let mut view = selection_view();
    view.select(2, false);
    view.select(0, true);
    view.select_many(vec![3, 1, 3], Some(3), true);
    assert_eq!(view.ordered_selection(), vec![2, 0, 1, 3]);
    view.select_many(vec![1, 0], Some(0), true);
    assert_eq!(view.ordered_selection(), vec![2, 1, 3, 0]);
    view.select(0, true);
    assert_eq!(view.primary, Some(3));
    view.select_many(vec![2, 0, 1], Some(0), false);
    assert_eq!(view.ordered_selection(), vec![1, 2, 0]);
    view.select_many(vec![], None, false);
    assert!(view.ordered_selection().is_empty());
    assert_eq!(view.primary, None);
}

#[test]
fn v2c_12_same_name_order_parent_and_old_text() {
    let mut data = sample_data("walk.takm", &["Heel", "Heel", "Toe"]);
    let mut first = [7; 16];
    first[15] = 5;
    data.markers[0].uid = first;
    data.markers[1].uid = [7; 16];
    data.markers[0].parent = Some(first);
    data.markers[1].parent = Some([7; 16]);
    let mut view = View::default();
    view.show(data, channel().1, 1, 1., 0.);
    view.select(1, false);
    view.select(2, true);
    view.select(0, true);
    let saved: Spot = ron::from_str(&ron::to_string(&view.spot().unwrap()).unwrap()).unwrap();
    Arc::make_mut(view.data.as_mut().unwrap()).markers.swap(0, 1);
    view.apply_spot(&saved, 0.);
    assert_eq!(view.ordered_selection(), [0, 2, 1]);
    assert_eq!(view.primary, Some(1));
    assert!(!view.pick_warning);
    view.select(0, false);
    let saved = view.spot().unwrap();
    Arc::make_mut(view.data.as_mut().unwrap()).markers[0].parent = Some(first);
    view.apply_spot(&saved, 0.);
    assert!(view.selected.is_empty() && view.pick_warning);
    let old: Spot = ron::from_str(r#"(path:"walk.takm",frame:5,pivot:(0.,0.,0.),yaw:0.,pitch:0.,
        distance:2.,fov_y:0.7,selected:["Heel"],primary:Some("Heel"))"#).unwrap();
    view.apply_spot(&old, 0.);
    assert_eq!(view.pb.frame, 5);
    assert!(view.pick_warning && view.primary.is_none() && view.selected.is_empty());
    assert_eq!(view.labels.linked_pick, Default::default());
}

#[test]
fn spots_keep_selection_chronology_and_old_settings_restore_primary_last() {
    let mut view = selection_view();
    view.select(2, false);
    view.select(0, true);
    view.select(1, true);
    let saved = view.spot().unwrap();
    assert_eq!(saved.selected, vec!["C", "A", "B"]);
    let decoded: Spot = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
    let mut restored = selection_view();
    restored.apply_spot(&decoded, 0.0);
    assert_eq!(restored.ordered_selection(), vec![2, 0, 1]);
    restored.select(1, true);
    assert_eq!(restored.primary, Some(0));

    let old = Spot { selected: vec!["A".into(), "B".into(), "C".into()], primary: Some("B".into()), identities: vec![], ..saved };
    restored.apply_spot(&old, 0.0);
    assert_eq!(restored.ordered_selection(), vec![0, 2, 1]);
    restored.select(1, true);
    assert_eq!(restored.primary, Some(2));
}

#[test]
fn uid_selection_keeps_chronology_when_an_edited_view_reorders_markers() {
    let mut view = selection_view();
    view.select(2, false);
    view.select(0, true);
    view.select(1, true);
    let selection = view.edit_selection_state();
    assert_eq!(selection.order, vec![[3; 16], [1; 16], [2; 16]]);
    let revision = view.edit_document.as_ref().unwrap().lock().unwrap().revision();
    view.edit_refresh = Some(revision);
    view.edit_selection = Some(selection.clone());
    let mut take = sample_take("selection.tak", &["A", "B", "C", "D"]);
    take.trajectories.rotate_left(1);
    let mut rebuilt = ViewData::build(take);
    rebuilt.edit_revision = Some(revision);
    view.publish_edited_view(rebuilt).unwrap();
    assert_eq!(view.edit_selection_state(), selection);
    let primary = view.primary.unwrap();
    view.select(primary, true);
    assert_eq!(view.edit_selection_state().primary, Some([1; 16]));
}

/// Two markers with one id: the id picks both, order and primary take the first of them.
#[test]
fn a_repeated_marker_id_picks_both_markers_and_the_first_is_the_primary() {
    let mut take = sample_take("twice.tak", &["A", "B", "C", "D"]);
    take.trajectories[2].uid = [1; 16];
    let mut view = View::default();
    let (_tx, rx) = channel();
    view.show(ViewData::build(take), rx, 1, 1.0, 0.0);
    let selection = EditSelection {
        selected: [[1; 16], [2; 16], [9; 16]].into_iter().collect(), order: vec![[1; 16], [9; 16], [2; 16]],
        primary: Some([1; 16]), armed_label: None,
    };
    view.apply_uid_selection(&selection);
    assert_eq!((view.selected.iter().copied().collect::<Vec<_>>(), view.ordered_selection(), view.primary), (vec![0, 1, 2], vec![1, 2, 0], Some(0)));
    view.apply_uid_selection(&EditSelection { primary: Some([9; 16]), ..selection });
    assert_eq!((view.ordered_selection(), view.primary), (vec![0, 1, 2], Some(2)), "an unknown primary: the last in order");
}

#[test]
fn later_user_selection_keeps_its_order_after_a_pending_view_rebuild() {
    let mut view = selection_view();
    view.select(2, false);
    let revision = view.edit_document.as_ref().unwrap().lock().unwrap().revision();
    view.edit_refresh = Some(revision);
    view.edit_selection = Some(view.edit_selection_state());
    view.select(1, false);
    view.select(0, true);
    let expected = view.edit_selection_state();
    let mut rebuilt = sample_data("selection.tak", &["A", "B", "C", "D"]);
    rebuilt.edit_revision = Some(revision);
    view.publish_edited_view(rebuilt).unwrap();
    assert_eq!(view.edit_selection_state(), expected);
    assert_eq!(view.ordered_selection(), vec![1, 0]);
}

#[test]
fn comment_selection_restores_an_order_and_markerless_comments_keep_click_order() {
    let mut view = selection_view();
    let comment = comments::Comment { id: 1, markers: vec!["C".into(), "A".into(), "B".into()], start: 2, end: 3, comment_type: String::new(), type_meaning: None, text: String::new() };
    let markerless = comments::Comment { id: 2, markers: vec![], ..comment.clone() };
    view.comments.list = Comments::from_events(&[
        comments::Event::of(comments::Kind::Add, &comment, String::new(), String::new()),
        comments::Event::of(comments::Kind::Add, &markerless, String::new(), String::new()),
    ]);
    view.select_comment(1);
    assert_eq!(view.primary, Some(2), "comment selection retains its established primary");
    assert_eq!(view.ordered_selection(), vec![0, 1, 2]);
    view.select(2, true);
    assert_eq!(view.primary, Some(1));
    view.select(0, false);
    view.select(2, true);
    view.select(1, true);
    view.select_comment(2);
    assert_eq!(view.ordered_selection(), vec![0, 2, 1]);
}

#[test]
fn editable_document_does_not_prevent_late_analog_attachment() {
    use tak_core::tak::{AnalogChannel, AnalogDevice};
    let mut data = sample_data("a.tak", &["M"]);
    let target = data.analog_target();
    data.analog_pending = true;
    let (tx, rx) = channel();
    let mut view = View::default();
    view.show(data, rx, 7, 1.0, 0.0);
    assert_eq!(Arc::strong_count(view.data.as_ref().unwrap()), 1);
    assert!(view.edit_document.is_some());
    let analog = vec![AnalogDevice { channels: vec![AnalogChannel { name: "AnalogChannel0".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![42.0].into() }] }];
    tx.send(LoadMsg::Analog(Ok(AnalogPart::prepare(analog, None, &target)), 1.0)).unwrap();
    view.poll_analog();
    assert!(!view.data.as_ref().unwrap().analog_pending);
    assert_eq!(view.data.as_ref().unwrap().take.analog[0].channels[0].values, vec![42.0]);
}

#[test]
fn shared_display_does_not_drop_a_late_analog_result_or_overwrite_newer_markers() {
    use tak_core::tak::{AnalogChannel, AnalogDevice};
    let mut data = sample_data("shared.tak", &["M"]);
    data.analog_pending = true;
    let target = data.analog_target();
    let (_tx, rx) = channel();
    let mut view = View::default();
    view.show(data, rx, 77, 1.0, 0.0);
    let shared = view.data.as_ref().unwrap().clone();
    view.analog_rx = None;
    let analog = vec![AnalogDevice { channels: vec![AnalogChannel { name: "AnalogChannel0".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![42.0].into() }] }];
    view.queue_analog(AnalogPart::prepare(analog, None, &target));
    assert!(view.analog_merge.is_some(), "shared data must be merged on a worker");
    // Simulate a marker view finishing while that worker owns the previous Arc.
    let mut newer = sample_data("shared.tak", &["NEWER"]);
    newer.analog_pending = true;
    drop_later(view.data.replace(Arc::new(newer)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while view.analog_work_pending() {
        view.poll_analog();
        assert!(Instant::now() < deadline, "late result must be retried against the new view");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(view.data.as_ref().unwrap().markers[0].name, "NEWER");
    assert!(!view.data.as_ref().unwrap().analog_pending);
    assert_eq!(view.data.as_ref().unwrap().take.analog[0].channels[0].values, vec![42.0]);
    assert!(shared.analog_pending && shared.take.analog.is_empty(), "other readers retain their immutable snapshot");
}

#[test]
fn marker_rebuild_started_before_emg_cannot_revert_the_completed_load() {
    use tak_core::tak::{AnalogChannel, AnalogDevice};
    let mut data = sample_data("edited.tak", &["M"]);
    data.emg_pending = true;
    let mut stale = data.clone();
    let (_tx, rx) = channel();
    let mut view = View::default();
    view.show(data, rx, 3, 1.0, 0.0);
    let revision = view.edit_document.as_ref().unwrap().lock().unwrap().revision();
    view.edit_refresh = Some(revision);
    stale.edit_revision = Some(revision);
    let analog = vec![AnalogDevice { channels: vec![AnalogChannel { name: "AnalogChannel0".into(), kind: "Analog".into(), dim: 1, frames: vec![0].into(), values: vec![42.0].into() }] }];
    let part = AnalogPart::prepare(analog, None, &view.data.as_ref().unwrap().analog_target());
    view.queue_analog(part);
    assert!(matches!(view.publish_edited_view(stale), Err(EditError::StaleRevision)));
    assert_eq!(view.edit_refresh, Some(revision), "normal refresh must retry from the completed analog stage");
    assert!(!view.data.as_ref().unwrap().emg_pending);
    assert_eq!(view.data.as_ref().unwrap().take.analog[0].channels[0].values, vec![42.0]);
    let mut fresh = view.data.as_ref().unwrap().as_ref().clone();
    fresh.edit_revision = Some(revision);
    view.publish_edited_view(fresh).unwrap();
    assert!(view.edit_refresh.is_none());
    assert_eq!(view.data.as_ref().unwrap().take.analog[0].channels[0].values, vec![42.0]);
}

#[test]
fn local_initial_analog_waits_for_its_marker_paint_and_can_be_cancelled() {
    let dir = tak_core::test_support::TempDir::new("forceplate_first_paint");
    let path = dir.join("devices.tak");
    std::fs::write(&path, tak_core::sample_tak::sample_tak()).unwrap();
    let ctx = egui::Context::default();
    for close in [false, true] {
        let mut view = View::default();
        view.start_load(&ctx, path.clone(), None);
        let deadline = Instant::now() + Duration::from_secs(5);
        let loaded = loop {
            if let Some(loaded) = view.poll_markers() { break loaded; }
            assert!(Instant::now() < deadline, "marker reader timed out");
            std::thread::sleep(Duration::from_millis(1));
        };
        let (data, _) = loaded.result.unwrap();
        assert!(data.analog_pending, "fixture must use a separate analog stage");
        drop_later(view.show(data, loaded.rx, 1, 1.0, 0.0));
        let (_, rx) = view.analog_rx.take().unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_millis(20)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)));
        let paint = view.pending_first_paint().unwrap();
        if close {
            view.cancel_load();
            assert!(paint.pending());
            drop(paint);
            drop(view);
            assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)));
        } else {
            paint.finish();
            assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(LoadMsg::Analog(Ok(_), _))));
        }
    }
}

#[test]
fn actual_local_emg_is_requested_once_and_cancellation_reopen_rebuilds_deferred_job() {
    let Some(path) = tak_core::test_support::chosen_recording() else { return };
    let ctx = egui::Context::default();
    let mut view = View::default();
    let load = |view: &mut View, id| {
        view.start_load(&ctx, path.clone(), None);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(loaded) = view.poll_markers() {
                let (data, _) = loaded.result.unwrap();
                drop_later(view.show(data, loaded.rx, id, 1.0, 0.0));
                break;
            }
            assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(paint) = view.pending_first_paint() { paint.finish(); }
        while view.analog_work_pending() {
            view.poll_analog();
            assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(1));
        }
        view.request_emg(&ctx); // collect the owned deferred job without requesting samples
    };
    load(&mut view, 1);
    let nonplate = view.data.as_ref().unwrap().devices.iter().position(|d| d.plate.is_none()).unwrap();
    assert!(view.data.as_ref().unwrap().emg_pending);
    assert!(view.data.as_ref().unwrap().take.analog[nonplate].channels.iter().all(|c| c.values.is_empty()));
    assert!(!view.emg_requested && view.lazy_job.is_some());
    // Closing before access discards the old job. A reopen creates a new owned lazy job.
    drop_later(view.clear());
    load(&mut view, 2);
    assert!(view.lazy_job.is_some() && !view.emg_requested);
    view.graph.request_emg = true;
    view.request_emg(&ctx);
    assert!(view.emg_requested && view.emg_rx.is_some() && view.lazy_job.is_none());
    for _ in 0..20 { view.graph.request_emg = true; view.request_emg(&ctx); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while view.analog_work_pending() {
        view.poll_analog();
        assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!view.data.as_ref().unwrap().emg_pending);
    assert!(view.data.as_ref().unwrap().take.analog[nonplate].channels.iter().any(|c| !c.values.is_empty()));
    assert_eq!(view.load_steps.iter().filter(|(name, _)| *name == "emg").count(), 1);
    for _ in 0..10 { view.graph.request_emg = true; view.request_emg(&ctx); view.poll_analog(); }
    assert_eq!(view.load_steps.iter().filter(|(name, _)| *name == "emg").count(), 1);
    // Closing during a fresh request cannot let its late result change the next file.
    drop_later(view.clear()); load(&mut view, 3);
    view.graph.request_emg = true; view.request_emg(&ctx);
    assert!(view.emg_rx.is_some());
    drop_later(view.clear()); load(&mut view, 4);
    assert!(view.data.as_ref().unwrap().emg_pending && !view.emg_requested && view.lazy_job.is_some());
}

#[test]
fn cancelling_a_reopen_does_not_apply_its_edit_selection_to_another_file() {
    let mut view = View::default();
    let (_tx, rx) = channel();
    view.show(sample_data("a.tak", &["M"]), rx, 1, 1.0, 0.0);
    view.select(0, false);
    view.restore.edit_document = view.edit_document.clone();
    view.restore.edit_selection = Some(view.edit_selection_state());
    view.hold_load("b.tak".into(), None);
    assert!(view.restore.edit_document.is_none());
    assert!(view.restore.edit_selection.is_none());
    let (_tx, rx) = channel();
    view.show(sample_data("b.tak", &["M"]), rx, 2, 1.0, 0.0);
    assert!(view.selected.is_empty());
}

#[test]
fn the_range_is_ordered_kept_inside_the_file_and_cleared_by_a_new_file() {
    let mut v = View::default();
    let (_tx, rx) = channel();
    v.show(sample_data("a.tak", &["M"]), rx, 7, 1.0, 0.0);
    v.set_range(8, 3);
    assert_eq!(v.range, Some((3, 8)), "start <= end");
    v.set_range(-4, 20);
    assert_eq!(v.range, Some((0, 9)), "inside frames 0–9");
    v.pb.set_frame(5, 0.0);
    v.range = None;
    v.range_end_here();
    assert_eq!(v.range, Some((5, 5)));
    // Another file in this view: no range (the new file has its own frames).
    let (_tx, rx) = channel();
    v.show(sample_data("b.tak", &["M"]), rx, 8, 1.0, 0.0);
    assert_eq!(v.range, None);
    // The same file read again (a remembered spot) also starts without a range.
    v.set_range(1, 2);
    let (_tx, rx) = channel();
    v.restore.spot = Some(spot("b.tak", 6));
    v.show(sample_data("b.tak", &["M"]), rx, 9, 1.0, 0.0);
    assert_eq!(v.range, None);
    assert_eq!(v.pb.frame, 6);
}

#[test]
fn the_comment_file_arrives_after_the_markers_and_belongs_to_the_shown_file() {
    use tak_core::comments::{Event, Kind};
    let ev = |id| Event {
        time: "t".into(),
        kind: Kind::Add,
        id,
        markers: vec!["M".into()],
        start: 1,
        end: 2,
        comment_type: String::new(),
        text: String::new(),
        shown_a: "1".into(),
        shown_b: String::new(),
        file_a: String::new(),
        file_b: String::new(),
        shown_c: String::new(),
        file_c: String::new(),
        operation: None,
        expected: None,
    };
    let mut v = View::default();
    let (tx, rx) = channel();
    let (_mtx, mrx) = channel();
    // The file is still being read: the comment file waits for its markers.
    v.loading = Some((PathBuf::from("a.tak"), mrx));
    v.comments_rx = Some(rx);
    let parsed = tak_core::comments::Parsed { events: vec![ev(1), ev(2)], skipped: 1, cut: true };
    tx.send(CommentsLoad { target: Ok(PathBuf::from("a.comments.csv")), parsed: Some(parsed), label: None }).unwrap();
    v.poll_comments();
    assert!(v.comments.target.is_none() && v.busy(), "not before the markers are shown");
    v.loading = None;
    let (_tx, arx) = channel();
    v.show(sample_data("a.tak", &["M"]), arx, 7, 1.0, 0.0);
    assert!(v.comments.target.is_none(), "a new file starts without comments until its file is read");
    v.poll_comments();
    assert_eq!(v.comments.list.len(), 2);
    assert_eq!((v.comments.skipped, v.comments.target.clone()), (2, Some(Ok(PathBuf::from("a.comments.csv")))), "the cut-off line counts as not read");
    assert!(v.comments_rx.is_none() && !v.busy());
    // Another file in this view: its comments go.
    let (_tx, arx) = channel();
    v.show(sample_data("b.tak", &["M"]), arx, 8, 1.0, 0.0);
    assert!(v.comments.list.is_empty() && v.comments.target.is_none());
    // A TAKM reads its own Comment journal. The sibling CSV is ignored.
    let dir = tak_core::test_support::TempDir::new("tak_viewer_comment_load");
    std::fs::write(dir.join("x.tak"), tak_core::sample_tak::sample_tak()).unwrap();
    let made = tak_core::takm::convert(&dir.join("x.tak"), None).unwrap();
    std::fs::write(dir.join("x.comments.csv"), "time,kind\r\n2026-11-14T10:00:00+09:00,add,1,M,1,2,,,1,,x.tak|1,\r\n").unwrap();
    let load = CommentsLoad::read(&dir.join("x.tak"));
    assert_eq!((load.target, load.parsed, load.label), (Err(TAK_NO_COMMENTS.to_owned()), None, None));
    let load = CommentsLoad::read(&made.out);
    let fixed = tak_core::takm::fixed_len(&made.out).unwrap();
    assert_eq!((load.target, load.label), (Ok(made.out.clone()), Some(format!("x.takm|{fixed}"))));
    assert!(load.parsed.unwrap().events.is_empty(), "the CSV next to it is not read");
}

#[test]
fn a_file_read_again_comes_back_to_its_spot() {
    let mut v = View::default();
    let mut s = spot("a.tak", 6);
    s.selected = vec!["LKNE".into(), "GONE".into()];
    s.primary = Some("LKNE".into());
    v.restore.spot = Some(s);
    let (_tx, rx) = channel();
    let old = v.show(sample_data("a.tak", &["RKNE", "LKNE"]), rx, 7, 1.0, 0.0);
    assert!(old.is_none());
    assert_eq!(v.pb.frame, 6);
    assert_eq!(v.cam.distance, 4.0);
    assert_eq!(v.selected, BTreeSet::from([1]), "found by name, missing names skipped");
    assert_eq!(v.primary, Some(1));
    assert_eq!(v.labels.scroll_to, Some(1), "Labels scrolls to it");
    assert!(!v.fit_pending);
    assert!(v.restore.spot.is_none());
    // Without a remembered spot a new file is framed.
    let (_tx, rx) = channel();
    let old = v.show(sample_data("b.tak", &["X"]), rx, 8, 1.0, 0.0);
    assert_eq!(old.map(|d| d.file_name()), Some("a.tak".into()));
    assert!(v.fit_pending && v.selected.is_empty() && v.pb.frame == 0);
    assert_eq!(v.spot().map(|s| s.path), Some("b.tak".into()));
}

fn spot(path: &str, frame: i64) -> Spot {
    Spot {
        path: path.into(),
        frame,
        pivot: [0.1, 0.9, -0.2],
        yaw: 0.5,
        pitch: 0.3,
        distance: 4.0,
        fov_y: 0.8,
        camera_mode: Default::default(),
        selected: vec!["LKNE".into(), "RKNE".into()],
        identities: vec![],
        primary: Some("RKNE".into()),
        plate: None,
    }
}

#[test]
fn the_chosen_plate_is_remembered_by_name_and_old_spots_without_it_still_read() {
    let mut v = View::default();
    let (_tx, rx) = channel();
    v.show(sample_with_plates("a.tak", &["LKNE"]), rx, 7, 1.0, 0.0);
    v.select(0, false);
    v.toggle_plate(1);
    let s = v.spot().unwrap();
    assert_eq!(s.plate.as_deref(), Some("P2"));
    // The file again: the plate comes back with the markers.
    v.restore.spot = Some(s.clone());
    let (_tx, rx) = channel();
    v.show(sample_with_plates("a.tak", &["LKNE"]), rx, 8, 1.0, 0.0);
    assert_eq!((v.plate, v.primary), (Some(1), Some(0)));
    v.toggle_plate(1);
    assert_eq!(v.plate, None, "choosing the chosen plate again un-chooses it");
    // A file without that plate: nothing is chosen.
    v.restore.spot = Some(s.clone());
    let (_tx, rx) = channel();
    v.show(sample_data("a.tak", &["LKNE"]), rx, 9, 1.0, 0.0);
    assert_eq!(v.plate, None);
    // Settings text from before v0.11.0 (no plate) still reads.
    let text = ron::to_string(&s).unwrap();
    assert!(text.contains(",plate:Some(\"P2\")"), "{text}");
    let old = text.replace(",plate:Some(\"P2\")", "");
    let back: Spot = ron::from_str(&old).expect("a spot without the plate still reads");
    assert_eq!(back, Spot { plate: None, ..s });
}

#[test]
fn remembers_newest_first_one_per_file_at_most_fifty() {
    let mut list = Vec::new();
    for k in 0..60 {
        remember(&mut list, spot(&format!("f{k}.tak"), k));
    }
    assert_eq!(list.len(), MAX_SPOTS);
    assert_eq!(list[0].path, "f59.tak");
    assert!(recall(&list, Path::new("f5.tak")).is_none(), "oldest ones are dropped");
    remember(&mut list, spot("f30.tak", 7));
    assert_eq!(list.len(), MAX_SPOTS);
    assert_eq!(list[0], spot("f30.tak", 7));
    assert_eq!(list.iter().filter(|s| s.path == "f30.tak").count(), 1);
    assert_eq!(recall(&list, Path::new("f30.tak")).map(|s| s.frame), Some(7));
}

#[test]
fn spot_survives_settings_text() {
    let s = spot(r"C:\data\a.tak", 120);
    let back: Spot = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
}

#[test]
fn a_remembered_camera_cancels_the_fit_of_an_undrawn_file() {
    let mut view = selection_view();
    assert!(view.fit_pending);
    let mut owner = reader(&["A", "B"], false);
    let saved = spot("new.tak", 6);
    view.wait_for_shared("new.tak".into(), Some(saved.clone()));
    view.show_shared_file(owner.shared_file().unwrap(), 4, 1.0, 0.0);
    assert_eq!(view.cam.distance, saved.distance);
    assert!(!view.fit_pending, "the next draw must keep the restored camera");
    assert_eq!(view.spot().unwrap().distance, saved.distance);
}

#[test]
fn bad_camera_in_a_spot_is_replaced_by_framing() {
    let mut v = View::default();
    let mut s = spot("a.tak", 0);
    s.distance = f32::NAN;
    v.apply_spot(&s, 0.0);
    assert!(v.fit_pending);
    assert_eq!(v.cam, Camera::default());
    let mut v = View::default();
    v.apply_spot(&spot("a.tak", 0), 0.0);
    assert!(!v.fit_pending);
    assert_eq!(v.cam.distance, 4.0);
}

#[test]
fn files_lie_over_each_other_when_their_rates_differ_by_a_millionth_at_most() {
    let at = |rate: f64| {
        let mut take = sample_take("a.tak", &["M"]);
        take.frame_rate = rate;
        ViewData::build(take)
    };
    for (rate, fits) in [(100.0, true), (100.0000005, true), (99.9999995, true), (100.00001, false), (0.0, false)] {
        assert_eq!(overlay_mismatch(&at(100.0), &at(rate)).is_none(), fits, "{rate}");
    }
    assert!(overlay_mismatch(&at(f64::NAN), &at(f64::NAN)).is_none(), "two unknown rates are not compared");
}

#[test]
fn a_view_that_joins_an_open_file_without_a_rate_keeps_the_100_hz_clock() {
    for (rate, clock) in [(0.0, 100.0), (f64::NAN, 100.0), (f64::INFINITY, 100.0), (120.0, 120.0)] {
        let shown = || {
            let mut take = sample_take("rate.tak", &["A"]);
            take.frame_rate = rate;
            let mut view = View::default();
            let (_tx, rx) = channel();
            view.show(ViewData::build(take), rx, 1, 1.0, 0.0);
            view
        };
        let (mut closed, mut open) = (shown(), shown());
        assert_eq!(closed.pb.rate, clock, "{rate}");
        assert!(closed.adopt_shared_preserving_state(open.shared_file().unwrap(), 0.0));
        assert_eq!((closed.pb.rate, open.pb.rate), (clock, clock), "{rate}");
        closed.pb.play(0.0);
        assert!(closed.pb.tick(0.05), "{rate}: the view plays");
        assert_eq!((closed.pb.frame, closed.pb.time_of(9)), (if clock == 120.0 { 6 } else { 5 }, 9.0 / clock));
    }
}
