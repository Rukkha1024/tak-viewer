use crate::app::*;
use super::hidden_work::hidden_work_write_emg;
use super::support::*;
use crate::platform::work_queue::TestWakes;

// Jobs of the app that run once on a thread of their own. Each test looks while the worker is still
// inside its wake-up: the one frame that the wake-up brings must find the answer.

#[test]
fn explorer_jobs_answer_before_they_wake_the_window() {
    use crate::storage::file_ops::Op;
    let ui = egui::Context::default();
    let dir = comment_dir("background_jobs");
    let mut app = TakViewerApp::build(&ui, None, vec![], None, None);

    let (ctx, wakes) = TestWakes::new();
    app.file_op(&ctx, Op::NewFolder { parent: dir.to_path_buf(), name: "sub".into() });
    let thread = wakes.next(|| app.poll_file_job(&ui));
    assert_eq!(thread.as_deref(), Some("explorer-files"));
    assert!(!app.file_working() && dir.join("sub").is_dir());

    std::fs::write(dir.join("sub/walk.tak"), b"x").unwrap();
    let (ctx, wakes) = TestWakes::new();
    app.find_in_folder(&ctx, dir.to_path_buf(), "walk".into());
    assert_eq!(wakes.next(|| app.poll_folder_find()), None);
    assert!(!app.folder_find_running());
    let found = &app.folder_find.as_ref().unwrap().found;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, dir.join("sub/walk.tak"));
    assert_eq!(found[0].size, 1);

    let (ctx, wakes) = TestWakes::new();
    app.save_folder_takm(&ctx, dir.to_path_buf());
    assert_eq!(wakes.next(|| app.advance_takm_batch(&ui, None)), None);
    assert!(app.takm_batch.is_none());
    assert_eq!(app.takm_note.as_ref().unwrap().0, "TAK 파일이 없어요.");

    let (ctx, wakes) = TestWakes::new();
    app.prepare_explorer_progress(&ctx, vec![dir.join("gone.takm")], vec![], 4);
    assert_eq!(wakes.next(|| app.poll_explorer_progress(&ui)), None);
    assert!(app.explorer_progress_read.is_none());
    assert_eq!(app.takm_note.as_ref().unwrap().0, "진행 상태를 읽지 못한 파일 1개가 있어요.");
}

#[test]
fn s7_check_save_folder_takm_keeps_similar_names() {
    let ctx = egui::Context::default();
    let dir = comment_dir("s7_check_save_folder");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    for (name, expected) in [(".Trash-1000", false), ("x.Trash-1000", true), (".Trash-notes", true)] {
        let folder = dir.join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("walk.tak"), tak_core::sample_tak::sample_tak()).unwrap();
        app.save_folder_takm(&ctx, folder.clone());
        super::file_ops::until_batch_done(&ctx, &mut app);
        assert_eq!(folder.join("walk.takm").is_file(), expected, "{name}");
    }
}

#[test]
fn comment_ids_are_there_before_the_window_wakes() {
    let ui = egui::Context::default();
    let dir = comment_dir("background_comment_ids");
    let mut app = comment_app(&ui, &dir, false);
    app.views[0].comments.id_pool = None;
    let (ctx, wakes) = TestWakes::new();
    app.poll_comment_ids(&ctx);
    assert_eq!(wakes.next(|| app.poll_comment_ids(&ui)), None);
    let comments = &app.views[0].comments;
    assert!(comments.id_rx.is_none() && comments.id_error.is_none());
    assert_eq!(comments.id_pool.as_ref().map(|ids| ids.end() - ids.start() + 1), Some(1024));
}

/// A shown file. A pane just asked for its EMG.
fn asking_for_emg(path: &Path) -> View {
    let fast = tak_core::tak::fast_read::read_take_fast(path, false).unwrap();
    let (_, emg) = fast.analog.expect("devices apart from the markers").split();
    let mut data = tak_core::view_data::ViewData::build(fast.take);
    data.emg_pending = true;
    let mut view = View::default();
    view.show(data, std::sync::mpsc::channel().1, 1, 1.0, 0.0);
    view.install_deferred_emg_reader(emg.expect("EMG apart from the force plates"));
    view.graph.request_emg = true;
    view
}

#[test]
fn emg_is_there_before_the_window_wakes_and_a_cancelled_read_sends_and_wakes_nothing() {
    use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
    let dir = comment_dir("background_emg");
    let path = dir.join("emg.takm");
    hidden_work_write_emg(&path, 0, &[1.0, 2.0, 3.0]);

    // Another file still reads its markers: the EMG waits for it.
    let mut view = asking_for_emg(&path);
    let (ctx, wakes) = TestWakes::new();
    let markers = views::HeldMarkers::new();
    view.request_emg(&ctx);
    std::thread::sleep(Duration::from_millis(30));
    assert!(matches!(view.emg_rx.as_ref().unwrap().1.try_recv(), Err(TryRecvError::Empty)) && wakes.none());
    drop(markers);
    assert_eq!(wakes.next(|| view.poll_analog()), None);
    assert!(view.emg_rx.is_none() && view.emg_failure.is_none(), "the answer was there");
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while view.analog_work_pending() {
        view.poll_analog();
        watchdog.pause(|| "the samples are not in the view yet".into());
    }
    let data = view.data.as_ref().unwrap();
    assert!(!data.emg_pending);
    assert_eq!(data.take.analog[0].channels[0].values, vec![1.0, 2.0, 3.0]);
    assert!(matches!(view.load_steps[..], [("emg", ms)] if ms > 0.0));

    // This one closes while it waits.
    let mut view = asking_for_emg(&path);
    let (ctx, wakes) = TestWakes::new();
    let _markers = views::HeldMarkers::new();
    view.request_emg(&ctx);
    let (_, answer) = view.emg_rx.take().unwrap();
    view.cancel_load();
    assert!(matches!(answer.recv_timeout(Duration::from_secs(60)), Err(RecvTimeoutError::Disconnected)));
    assert!(wakes.none());
}
