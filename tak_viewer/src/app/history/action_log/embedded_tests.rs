use super::*;
use std::time::{Instant, Duration};
use tak_core::{takm, test_support::TempDir};

fn record(path: &Path, seconds: u64) -> PathBuf {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![path.to_owned()], None, None);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400., 900.));
    let start = Instant::now();
    let frame = |app: &mut TakViewerApp| {
        let _ = ctx.run(crate::headless::frame_input(rect, start, vec![]), |c| app.frame(c));
        std::thread::sleep(Duration::from_millis(5));
    };
    while app.view().data.is_none() || app.view().busy() {
        assert!(start.elapsed().as_secs() < 30);
        frame(&mut app);
    }
    let original = crate::model::action_replay::take_digest(&app.view().data.as_ref().unwrap().take);
    app.toggle_action_log(&ctx);
    while app.action_log.converting.is_some() {
        assert!(start.elapsed().as_secs() < 45);
        frame(&mut app);
    }
    assert!(app.action_log.on(), "{:?} {:?}", app.action_log.note, app.takm_note);
    let recorded = Instant::now();
    loop {
        app.view_mut().cam.orbit(1., 0.5);
        frame(&mut app);
        if recorded.elapsed().as_secs() >= seconds { break; }
        std::thread::sleep(Duration::from_millis(28));
    }
    assert!(!app.view().marker_dirty());
    app.toggle_action_log(&ctx);
    let output = app.finish_action_log().unwrap().unwrap();
    assert!(takm::is_takm_path(&output));
    let info = takm::actions::list(&output).unwrap().remove(0);
    assert!(info.complete);
    let bytes = takm::actions::read(&output, &info.id).unwrap();
    let first: Value = serde_json::from_slice(bytes.split(|b| *b == b'\n').next().unwrap()).unwrap();
    assert_eq!(first["details"]["marker_digest"], original);
    assert!(!String::from_utf8_lossy(&bytes).contains("secret_folder"));
    let (ms, warning) = crate::app::history::watch::check_embedded_load(&output);
    assert!(warning.is_empty(), "{warning}");
    assert!(ms >= seconds * 1000);
    println!("recorded {:?} · {} ms · {} parts · {} bytes · watched", path.extension(), ms, info.parts, bytes.len());
    output
}

#[test]
fn action_recording_start_to_watch() {
    use tak_core::c3d::{Options, Source, Taken};
    let dir = TempDir::new("secret_folder");
    let source = dir.join("walk.tak");
    let c3d = dir.join("other.c3d");
    let bytes = tak_core::sample_tak::sample_tak_for_label_walk();
    std::fs::write(&source, &bytes).unwrap();
    Source::read(&source).unwrap().save(&Options::default(), &c3d, Taken::Refuse).unwrap();
    let archive = record(&source, 0);
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    let id = takm::actions::list(&archive).unwrap().remove(0).id;
    takm::actions::write_edits(&archive, &id, 1, b"revision").unwrap();
    takm::append_events(&archive, &[tak_core::comments::Event {
        time: "2026-12-27T10:00:00+09:00".into(), kind: tak_core::comments::Kind::Add, id: 66,
        markers: vec![], start: 1, end: 2, comment_type: "Review".into(), text: "check".into(),
        shown_a: "1".into(), shown_b: String::new(), file_a: "walk.takm|1".into(),
        file_b: String::new(), shown_c: String::new(), file_c: String::new(),
        operation: None, expected: None,
    }]).unwrap();
    assert!(crate::app::history::watch::check_embedded_load(&archive).1.is_empty());
    record(&archive, 0);
    record(&source, 0);
    record(&c3d, 0);
    assert_eq!(takm::actions::list(&archive).unwrap().len(), 3);
    // Without a number the newest. A number always means the same recording.
    use crate::storage::recordings::open;
    let picked = |choice| open(&archive, choice).unwrap().1.unwrap();
    assert_eq!(picked(Some("1")), id);
    assert_eq!(takm::actions::list(&archive).unwrap()[0].number, 3);
    assert_eq!(picked(None), picked(Some("3")));
    assert_ne!(picked(None), id);
    let reason = open(&archive, Some("0")).err().unwrap();
    assert!(reason.ends_with("녹화 번호는 1, 2, 3이에요."), "{reason}");
    for n in [1, 2, 3] {
        let mut output = Vec::new();
        assert_eq!(crate::command::read_actions::run_to(&[archive.to_string_lossy().into_owned(),
            "--recording".into(), n.to_string(), "--counts".into()], &mut output), 0);
    }
}

#[test]
#[ignore = "pass a large writable TAKM copy as an extra test filter"]
fn action_recording_minute() {
    let path = std::env::args_os().map(PathBuf::from).find(|p| takm::is_takm_path(p)).unwrap();
    let dir = TempDir::new("secret_folder");
    let copy = dir.join("long.takm");
    std::fs::copy(path, &copy).unwrap();
    record(&copy, 60);
}

#[test]
fn action_recording_retries_final_part() {
    let dir = TempDir::new("action_retry");
    let source = dir.join("walk.tak");
    std::fs::write(&source, tak_core::sample_tak::sample_tak()).unwrap();
    let path = takm::convert(&source, None).unwrap().out;
    let ctx = egui::Context::default();
    let mut writer = Writer::start(&ctx, ActionSource::program(), Some(path.clone()), || json!({})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while writer.elapsed().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let moved = dir.join("moved.takm");
    std::fs::rename(&path, &moved).unwrap();
    writer.stop();
    while writer.trouble().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::rename(&moved, &path).unwrap();
    assert!(matches!(writer.finish(deadline), ResultMessage::Saved(_)));
    let info = takm::actions::list(&path).unwrap().remove(0);
    assert_eq!((info.complete, info.parts), (true, 1));
}
