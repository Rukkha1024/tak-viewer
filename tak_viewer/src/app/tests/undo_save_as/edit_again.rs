//! Fresh opens read the screen again but can keep an edit document with the old spelling.
use super::*;
use std::fs;
use tak_core::edit::LabelKey;

fn paths(dir: &Path) -> [PathBuf; 2] {
    let plain = recording(dir, "a.takm");
    #[cfg(unix)]
    let other = {
        std::os::unix::fs::symlink(dir, dir.join("link")).unwrap();
        dir.join("link/a.takm")
    };
    #[cfg(windows)]
    let other = fs::canonicalize(&plain).unwrap();
    assert_ne!(plain, other);
    assert_eq!(real(&plain), real(&other));
    [plain, other]
}

fn reopen(ctx: &egui::Context, first: &Path, second: &Path, saved: bool, comment: bool) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    open_at(ctx, &mut app, 0, first);
    let id = app.views[0].document_id().unwrap();
    if comment {
        app.add_comment(ctx, 0, vec!["A".into()], 2, 3);
        settle(ctx, &mut app);
    }
    if saved {
        cut(ctx, &mut app, 0, 10);
        settle(ctx, &mut app);
        assert!(app.views[0].marker_dirty());
        app.save_markers(ctx, 0, false, false);
        settle(ctx, &mut app);
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
    }
    let before = content(&app, 0);
    app.close_view(0);
    frame_with(ctx, &mut app, vec![]);
    if !app.open_views().contains(&0) {
        dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    }
    open_at(ctx, &mut app, 0, second);
    settle(ctx, &mut app);
    assert_eq!(app.views[0].document_id(), Some(id));
    assert_eq!(app.views[0].comments.list.list().len(), usize::from(comment));
    assert_eq!(content(&app, 0), before);
    app
}

// Each command must be the first edit. A successful edit would prepare the others.
fn first_edit(edit: fn(&egui::Context, &mut TakViewerApp)) {
    let mut refused = vec![];
    for (first, second) in [(0, 0), (0, 1), (1, 0)] {
        for (saved, comment) in [(false, false), (false, true), (true, false), (true, true)] {
            let dir = TempDir::new("edit_again");
            let names = paths(&dir);
            let ctx = egui::Context::default();
            let mut app = reopen(&ctx, &names[first], &names[second], saved, comment);
            let before = content(&app, 0);
            app.views[0].select(0, false);
            app.views[0].pb.set_frame(3, 0.0);
            app.views[0].set_range(1, 8);
            app.observe(true);
            app.takm_note = None;
            edit(&ctx, &mut app);
            settle(&ctx, &mut app);
            if !app.views[0].marker_dirty() {
                refused.push((first, second, saved, comment, app.takm_note.clone()));
                continue;
            }
            assert_ne!(content(&app, 0), before);
            assert_eq!(app.views[0].path(), Some(names[second].as_path()));
            undo(&ctx, &mut app, false);
            assert_eq!(content(&app, 0), before, "one undo restores markers and Comments");
            assert!(!app.views[0].marker_dirty());
        }
    }
    assert!(refused.is_empty(), "first, second, saved, comment, reason: {refused:?}");
}

#[test]
fn label() {
    first_edit(|ctx, app| {
        app.assign_label_to_point(ctx, 0, [1; 16], LabelKey { parent: [90; 16], slot: 2 });
    });
}

#[test]
fn unlabel() {
    first_edit(|ctx, app| app.unlabel_selected(ctx, 0));
}

#[test]
fn delete() {
    first_edit(|ctx, app| app.delete_selected(ctx, 0));
}

#[test]
fn fill() {
    first_edit(|ctx, app| {
        key_down(ctx, app, Key::C);
        key_up(ctx, app, Key::C);
    });
}

#[test]
fn smooth() {
    first_edit(|ctx, app| {
        key_down(ctx, app, Key::X);
        key_up(ctx, app, Key::X);
    });
}

#[test]
fn save_once_to_shown_file() {
    for (first, second) in [(0, 1), (1, 0)] {
        let dir = TempDir::new("edit_again_save");
        let names = paths(&dir);
        let other = recording(&dir, "b.takm");
        let untouched = fs::read(&other).unwrap();
        let ctx = egui::Context::default();
        let mut app = reopen(&ctx, &names[first], &names[second], false, true);
        cut(&ctx, &mut app, 0, 3);
        settle(&ctx, &mut app);
        assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
        let expected = content(&app, 0);
        let target = real(&names[second]);
        assert_eq!(shown(&app, 0), target);
        app.start_test_action_log(&ctx, dir.join("record"));
        app.save_markers(&ctx, 0, false, false);
        settle(&ctx, &mut app);
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
        assert_eq!(shown(&app, 0), target);
        let log = fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
        let destinations: Vec<_> = log.lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|line| line["kind"] == "save_complete")
            .map(|line| PathBuf::from(line["details"]["data"]["destination"].as_str().unwrap()))
            .collect();
        assert_eq!(destinations, [target]);
        assert_eq!(fs::read(&other).unwrap(), untouched);
        let files: BTreeSet<_> = fs::read_dir(&*dir).unwrap().map(|entry| entry.unwrap().path())
            .filter(|path| tak_core::takm::is_takm_path(path)).collect();
        assert_eq!(files, BTreeSet::from([names[0].clone(), other]));
        drop(app);
        let mut fresh = TakViewerApp::build(&ctx, None, vec![], None, None);
        open_at(&ctx, &mut fresh, 0, &names[second]);
        assert_eq!(content(&fresh, 0), expected);
    }
}

fn refused(ctx: &egui::Context, app: &mut TakViewerApp, source: &Path) {
    let before = content(app, 0);
    let disk = fs::read(source).unwrap();
    let shown = app.views[0].path().unwrap().to_owned();
    let other = fs::read(&shown).ok();
    let history = steps_left(app);
    app.takm_note = None;
    cut(ctx, app, 0, 3);
    assert!(app.marker_job_running(0));
    settle(ctx, app);
    assert!(app.takm_note.is_some());
    assert!(!app.views[0].marker_dirty(), "{shown:?} accepted");
    assert!(!app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().is_loaded());
    assert_eq!(steps_left(app), history);
    assert_eq!(content(app, 0), before);
    assert_eq!(fs::read(source).unwrap(), disk);
    assert_eq!(fs::read(shown).ok(), other);
}

#[test]
fn refuses_other_shown_paths_even_with_a_valid_source_stamp() {
    let dir = TempDir::new("edit_again_wrong_file");
    let [plain, alias] = paths(&dir);
    let copy = dir.join("copy.takm");
    let hard = dir.join("hard.takm");
    fs::copy(&plain, &copy).unwrap();
    fs::hard_link(&plain, &hard).unwrap();
    let different = dir.join("different.takm");
    tak_core::takm::write(&mut fs::File::create(&different).unwrap(),
        &tak_core::sample_tak::sample_tak_for_label_walk(), "synthetic.tak", "").unwrap();
    for shown in [different, copy, hard, dir.join("missing.takm")] {
        let ctx = egui::Context::default();
        let mut app = reopen(&ctx, &plain, &alias, false, false);
        // Isolate the path check: retain even the same displayed samples and original stamp.
        std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).take.path = shown;
        refused(&ctx, &mut app, &plain);
    }
}

fn change_point(path: &Path) {
    // Write a valid, newly sealed recording with one different coordinate.
    let mut bytes = tak_core::sample_tak::sample_tak_for_label_assignments();
    let at = bytes.windows(4).position(|word| word == 0.1_f32.to_le_bytes()).unwrap();
    bytes[at..at + 4].copy_from_slice(&0.5_f32.to_le_bytes());
    tak_core::takm::write(&mut fs::File::create(path).unwrap(), &bytes, "synthetic.tak", "").unwrap();
    let (_, changed) = tak_core::edit::PreparedInput::read_from_path(path).unwrap();
    assert_eq!(changed.trajectories[0].xyz[0][0], 0.5);
}

#[test]
fn refuses_size_time_and_marker_changes_independently() {
    use std::io::Write;
    for change in ["size", "time", "point"] {
        let dir = TempDir::new("edit_again_changed");
        let [plain, alias] = paths(&dir);
        let ctx = egui::Context::default();
        let mut app = reopen(&ctx, &plain, &alias, false, false);
        let (size, time) = tak_core::file_stamp::at(&plain).unwrap();
        let mut modified = time.unwrap();
        match change {
            "size" => fs::OpenOptions::new().append(true).open(&plain).unwrap().write_all(b"\n").unwrap(),
            "time" => modified -= std::time::Duration::from_secs(60),
            _ => change_point(&plain),
        }
        fs::OpenOptions::new().write(true).open(&plain).unwrap().set_modified(modified).unwrap();
        let (new_size, new_time) = tak_core::file_stamp::at(&plain).unwrap();
        assert_eq!(new_size != size, change == "size");
        assert_eq!(new_time != time, change == "time");
        refused(&ctx, &mut app, &plain);
    }
}
