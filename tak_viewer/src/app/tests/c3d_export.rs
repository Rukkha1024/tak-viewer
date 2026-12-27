use crate::app::*;
use super::support::*;

// `Export to C3D…`: the window with its folders, unsaved edits, several files (user: menu bar and
// Explorer right click only).

use super::close_wait_until as wait;
use tak_core::c3d::{NameSyntax, Options, Units, MOTION_BUILDER, VISUAL_3D};
use tak_core::edit::{DefinitionEdit, LabelKey};
use tak_core::test_support::TempDir;

fn opened(ctx: &egui::Context) -> (TempDir, PathBuf, TakViewerApp) {
    let dir = TempDir::new("tak_viewer_c3d");
    let path = dir.join("walk.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), &tak_core::sample_tak::sample_tak_for_definitions(), "walk.tak", "").unwrap();
    let mut app = TakViewerApp::build(ctx, None, vec![path.clone()], None, None);
    wait(ctx, &mut app, |app| app.views[0].path() == Some(path.as_path()) && !app.views[0].busy());
    (dir, path, app)
}

fn view(app: &mut TakViewerApp) -> &mut crate::ui::c3d_export::Window { &mut app.c3d_window.as_mut().expect("the window").view }

/// The window at `folder`, once the folder has said that it takes files.
fn window_at(ctx: &egui::Context, app: &mut TakViewerApp, files: Vec<PathBuf>, folder: &Path) {
    app.open_c3d_export(ctx, files);
    view(app).browser.go(None, folder.to_path_buf());
    wait(ctx, app, |app| { let view = &app.c3d_window.as_ref().unwrap().view; view.can_export() && !view.browser.is_waiting() });
}

fn press(ctx: &egui::Context, app: &mut TakViewerApp, word: &str) {
    let at = text_rects(&frame_with(ctx, app, vec![]), word)[0].center();
    click_at(ctx, app, at);
}

/// Export through the window's button and return the app's note.
fn export(ctx: &egui::Context, app: &mut TakViewerApp, files: Vec<PathBuf>, folder: &Path) -> String {
    window_at(ctx, app, files, folder);
    press(ctx, app, "Export");
    assert!(app.c3d_window.is_none(), "the window closes at once");
    wait(ctx, app, |app| app.c3d_job.is_none());
    app.takm_note.as_ref().unwrap().0.clone()
}

#[test]
#[cfg(unix)]
fn explorer_refuses_the_real_path_of_an_open_link() {
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let (dir, seed, mut app) = opened(&ctx);
    let real = dir.join("real.c3d");
    let link = dir.join("link.c3d");
    tak_core::c3d::Source::read(&seed).unwrap().save(&Options::default(), &real, tak_core::c3d::Taken::Refuse).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    app.open_in(&ctx, 0, link.clone());
    wait(&ctx, &mut app, |a| a.views[0].path() == Some(link.as_path()) && !a.views[0].busy());
    let dest = dir.join("dest");
    std::fs::create_dir(&dest).unwrap();
    for op in [Op::Rename { from: real.clone(), name: "new".into() },
               Op::Paste { sources: vec![real.clone()], dest, cut: true },
               Op::Trash { paths: vec![real.clone()] }] {
        assert!(!app.file_op(&ctx, op));
        assert!(link.is_file() && real.is_file());
    }
}

#[test]
fn save_as_exports_the_old_file_without_shared_tab_edits() {
    for ext in ["c3d", "takm"] {
        let ctx = egui::Context::default();
        let (dir, seed, mut app) = opened(&ctx);
        let old = if ext == "c3d" {
            let file = dir.join("original.c3d");
            tak_core::c3d::Source::read(&seed).unwrap().save(&Options::default(), &file, tak_core::c3d::Taken::Refuse).unwrap();
            app.open_in(&ctx, 0, file.clone());
            wait(&ctx, &mut app, |a| a.views[0].path() == Some(file.as_path()) && !a.views[0].busy());
            file
        } else { seed };
        let id = app.views[0].document_id();
        assert!(id.is_some());
        let new = dir.join(format!("saved.{ext}"));
        let output = dir.join("exports");
        std::fs::create_dir(&output).unwrap();
        app.new_layout_tab();
        app.open(&ctx, old.clone());
        wait(&ctx, &mut app, |a| a.views[0].document_id() == id && !a.views[0].busy());
        let (i, frame) = app.views[0].data.as_ref().unwrap().markers.iter().enumerate()
            .find_map(|(i, m)| m.segments.first().map(|s| (i, s.0))).unwrap();
        app.views[0].select(i, false);
        app.views[0].pb.frame = frame;
        app.views[0].range = Some((frame, frame));
        // A shared open can finish without a frame. Send the first edit through
        // the normal input frame so the new slot is bound before Delete runs.
        key_focus::give(&ctx, key_focus::Target::Scene(0));
        key_down(&ctx, &mut app, Key::Delete);
        key_up(&ctx, &mut app, Key::Delete);
        assert!(app.marker_job_running(0) || app.views[0].marker_dirty(), "{ext}: {:?}", app.takm_note);
        wait(&ctx, &mut app, |a| a.views[0].marker_dirty() && !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(new.clone())), false);
        wait(&ctx, &mut app, |a| !a.marker_saving(0));
        // A saved TAKM keeps the resolved path, on Windows with `\\?\` in front.
        let resolved = |path: &Path| tak_core::takm::canonical_target(path).unwrap();
        assert_eq!(app.views[0].path().map(resolved), Some(resolved(&new)));
        let note = export(&ctx, &mut app, vec![old.clone()], &output);
        let result = output.join(old.file_name().unwrap()).with_extension("c3d");
        let count = |path: &Path| tak_core::c3d::Source::read(path).unwrap().take().trajectories.iter()
            .map(|t| t.frames.len()).sum::<usize>();
        assert!(result.exists(), "{note}");
        assert_eq!(count(&result), count(&old));
        assert_eq!(count(&new) + 1, count(&old));
    }
}

#[test]
fn unsaved_edits_are_exported_as_they_would_be_after_saving() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    let before = export(&ctx, &mut app, vec![path.clone()], &dir);
    assert!(before.starts_with("Exported walk.c3d · "), "{before}");
    app.change_definition(&ctx, 0, LabelKey { parent: [90; 16], slot: 1 }, DefinitionEdit::Rename("Left".into()));
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    export(&ctx, &mut app, vec![path.clone()], &dir);
    assert!(app.views[0].marker_dirty(), "an export saves nothing");
    app.save_markers(&ctx, 0, false, false);
    wait(&ctx, &mut app, |a| !a.views[0].marker_dirty());
    export(&ctx, &mut app, vec![path], &dir);
    let bytes = |name: &str| std::fs::read(dir.join(name)).unwrap();
    assert_eq!(bytes("walk (1).c3d"), bytes("walk (2).c3d"));
    assert_ne!(bytes("walk.c3d"), bytes("walk (2).c3d"));
    assert!(bytes("walk (2).c3d").windows(6).any(|w| w == b"Left  "));
}

#[test]
fn the_window_shows_folder_name_and_settings_together() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    app.views[0].pb.set_working_range(3, 7, 0.0);
    app.settings.c3d_export = Some(Options { units: Units::Millimeters, axes: MOTION_BUILDER, ..Options::default() });
    window_at(&ctx, &mut app, vec![path.clone()], &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    for word in ["Export to C3D", "New Folder", "WORKSPACE (0/10)", "Recent Folders", "This PC", "Name", "Date modified", "Size", "File name", "walk.c3d", "Export", "Cancel",
        "Start Frame", "Start of Working Range", "3", "End Frame", "End of Working Range", "7", "Frame Rate", "Zero Based", "Units", "Millimeters", "Scale", "X · Y · Z Axis",
        "Negative X", "Positive Z", "Positive Y"] {
        assert!(!text_rects(&out, word).is_empty(), "{word}");
    }
    for gone in ["Export Unlabeled Markers", "Axis Convention", "Marker Name Syntax", "Export…"] { assert!(text_rects(&out, gone).is_empty(), "{gone}"); }
    press(&ctx, &mut app, "Export");
    wait(&ctx, &mut app, |app| app.c3d_job.is_none());
    assert!(app.takm_note.as_ref().unwrap().0.contains(" 5 frames "));
    assert!(std::fs::read(dir.join("walk.c3d")).unwrap().windows(4).any(|w| w == b"mm  "));
    // What an export used counts as chosen after a restart, also the first axes of old versions.
    app.settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    app.open_c3d_export(&ctx, vec![path]);
    let kept = &view(&mut app).options;
    assert_eq!((kept.units, kept.axes), (Units::Millimeters, MOTION_BUILDER));
}

#[test]
fn escape_leaves_the_field_first_and_then_closes_the_window() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    window_at(&ctx, &mut app, vec![path], &dir);
    // With the release: without it the next press counts as the same one held down.
    let escape = || [true, false].map(|pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }).to_vec();
    press(&ctx, &mut app, "New Folder");
    assert!(view(&mut app).browser.draft.is_some());
    frame_with(&ctx, &mut app, escape());
    assert!(view(&mut app).browser.draft.is_none(), "Esc makes no folder and keeps the window");
    press(&ctx, &mut app, "Start of Working Range");
    assert_eq!(text_rects(&frame_with(&ctx, &mut app, vec![]), "Take First Frame").len(), 1);
    frame_with(&ctx, &mut app, escape());
    assert!(app.c3d_window.is_some(), "Esc closes the list only");
    assert!(text_rects(&frame_with(&ctx, &mut app, vec![]), "Take First Frame").is_empty());
    frame_with(&ctx, &mut app, escape());
    assert!(app.c3d_window.is_none());
}

#[test]
fn the_title_stays_below_the_tab_row_in_a_low_viewer() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    window_at(&ctx, &mut app, vec![path], &dir);
    let mut last = None;
    for _ in 0..3 {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 480.0))), focused: true, ..Default::default() };
        last = Some(ctx.run(raw, |ctx| app.frame(ctx)));
    }
    let out = last.unwrap();
    let strip = ctx.memory(|m| m.area_rect(egui::Id::new("whole_layout_strip"))).expect("the tab row");
    let window = ctx.memory(|m| m.area_rect(egui::Id::new("c3d export"))).expect("the window");
    assert_window_above_strip(&ctx, "c3d export");
    assert!(window.top() >= strip.top() + layout_tabs::TAB_STRIP_HEIGHT && window.bottom() <= 480.0, "{window:?} {strip:?}");
    assert!(text_rects(&out, "Export")[0].bottom() < window.bottom());
}

#[test]
fn a_new_folder_opens_and_ctrl_z_takes_it_back() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    window_at(&ctx, &mut app, vec![path], &dir);
    press(&ctx, &mut app, "New Folder");
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Exports".into())]);
    frame_with(&ctx, &mut app, vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    wait(&ctx, &mut app, |app| app.c3d_window.as_ref().unwrap().view.browser.here().ends_with("Exports"));
    assert!(dir.join("Exports").is_dir());
    app.close_c3d_export();
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| !app.file_working());
    assert!(!dir.join("Exports").exists());
}

#[test]
fn the_folder_of_the_last_export_opens_next_also_after_a_restart() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    let here = |app: &mut TakViewerApp, files: Vec<PathBuf>| { app.open_c3d_export(&ctx, files); view(app).browser.here().to_path_buf() };
    assert_eq!(here(&mut app, vec![path.clone()]), *dir, "at first the folder of the take");
    std::fs::create_dir(dir.join("C3D")).unwrap();
    export(&ctx, &mut app, vec![path.clone()], &dir.join("C3D"));
    export(&ctx, &mut app, vec![path.clone()], &dir);
    export(&ctx, &mut app, vec![path.clone()], &dir.join("C3D"));
    assert_eq!(app.settings.c3d_folders, [dir.join("C3D"), dir.to_path_buf()].map(|path| path.to_string_lossy().into_owned()));
    app.settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert_eq!(here(&mut app, vec![path.clone()]), dir.join("C3D"));
    assert_eq!(view(&mut app).browser.tree().iter().filter(|row| row.group == crate::model::folder_browser::Group::Recent && row.path.is_some()).count(), 2);
    // The folder is gone: back to the one of the take, without a word.
    std::fs::remove_dir_all(dir.join("C3D")).unwrap();
    app.open_c3d_export(&ctx, vec![path]);
    wait(&ctx, &mut app, |app| app.c3d_window.as_ref().unwrap().view.can_export());
    assert_eq!(view(&mut app).browser.here(), &*dir);
}

#[test]
fn settings_of_v0_111_keep_the_choices_and_not_the_old_standard() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    // As v0.111.0 saved it: a text in the text of the settings, and no export folders.
    let old = "(c3d_export:\"(scale:1.0,zero_based:false,unlabeled:false,rename_unlabeled:true,units:Centimeters,axes:((from:0,negative:true),(from:2,negative:false),(from:1,negative:false)),names:Marker)\",speed:0.5)";
    app.settings = ron::from_str(old).unwrap();
    assert_eq!(app.settings.speed, 0.5, "the other settings are read too");
    assert!(app.settings.c3d_folders.is_empty());
    let standard = |options: &Options| (options.unlabeled, options.rename_unlabeled, options.names) == (true, false, NameSyntax::Unique);
    let window = |app: &mut TakViewerApp| { app.open_c3d_export(&ctx, vec![path.clone()]); view(app).options.clone() };
    let options = window(&mut app);
    assert!(standard(&options), "{options:?}");
    assert_eq!((options.units, options.axes, options.zero_based), (Units::Centimeters, VISUAL_3D, false), "nobody chose the old first axes");
    // What one export used is not carried to the next, in this run or a later one.
    app.settings.c3d_export = Some(Options { unlabeled: false, rename_unlabeled: true, names: NameSyntax::AssetColonMarker, axes: MOTION_BUILDER, ..options });
    assert!(standard(&window(&mut app)));
    app.settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    let options = window(&mut app);
    assert!(standard(&options));
    assert_eq!((options.units, options.axes), (Units::Centimeters, MOTION_BUILDER), "chosen in this version");
    drop(dir);
}

#[test]
fn several_files_go_to_one_folder_and_a_taken_name_gets_a_number() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    let copy = |name: &str| { let to = dir.join(name); std::fs::copy(&path, &to).unwrap(); to };
    std::fs::create_dir(dir.join("other")).unwrap();
    // `second.c3d` is an old file. `walk` comes twice in one batch.
    let files = vec![path.clone(), copy("second.takm"), copy("other/walk.takm")];
    std::fs::write(dir.join("second.c3d"), b"mine").unwrap();
    window_at(&ctx, &mut app, files.clone(), &dir);
    assert_eq!(view(&mut app).browser.names(), ["walk.c3d", "second (1).c3d", "walk (1).c3d"], "the final names stand there before");
    assert_eq!(view(&mut app).chosen().frames, None, "several files give all their frames");
    let out = frame_with(&ctx, &mut app, vec![]);
    for word in ["3 files", "second (1).c3d", "Take First Frame", "Take Last Frame", "Current Frame Rate"] { assert_eq!(text_rects(&out, word).len(), 1, "{word}"); }
    let note = export(&ctx, &mut app, files.clone(), &dir);
    assert_eq!(note, "Exported 3 C3D files");
    assert_eq!(std::fs::read(dir.join("second.c3d")).unwrap(), b"mine");
    let bytes = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let made = bytes("walk.c3d");
    assert!(["walk (1).c3d", "second (1).c3d"].iter().all(|name| bytes(name) == made));
    // Another program takes the name after the window has shown it.
    window_at(&ctx, &mut app, files[..1].to_vec(), &dir);
    assert_eq!(view(&mut app).browser.names(), ["walk (2).c3d"]);
    std::fs::write(dir.join("walk (2).c3d"), b"theirs").unwrap();
    press(&ctx, &mut app, "Export");
    wait(&ctx, &mut app, |app| app.c3d_job.is_none());
    assert_eq!(app.takm_note.as_ref().unwrap().0.split(" · ").next(), Some("Exported walk (3).c3d"));
    assert_eq!(bytes("walk (2).c3d"), b"theirs");
    // A server file has no such window.
    app.open_c3d_export(&ctx, vec![dir.join("notes.txt")]);
    assert!(app.c3d_window.is_none());
}

#[test]
fn unreadable_files_are_all_named_and_a_second_export_waits() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    let broken = ["one.takm", "two.tak"].map(|name| { std::fs::write(dir.join(name), b"not a take").unwrap(); dir.join(name) });
    // The second export starts while the first runs. One note tells about both.
    for files in [vec![path.clone(), broken[0].clone()], vec![broken[1].clone()]] {
        app.open_c3d_export(&ctx, files);
        let window = app.c3d_window.take().unwrap();
        let chosen = window.view.chosen();
        app.export_c3d(&ctx, window, chosen);
    }
    assert!(app.c3d_window.is_none() && app.c3d_job.is_some());
    wait(&ctx, &mut app, |app| app.c3d_job.is_none());
    let note = app.takm_note.as_ref().unwrap().0.clone();
    assert!(note.starts_with("C3D 파일 1개를 만들었고 2개는 못 만들었어요. one.takm: "), "{note}");
    assert!(note.contains(" · two.tak: ") && !note.contains("Exported"), "{note}");
    assert!(dir.join("walk.c3d").is_file() && !dir.join("two.c3d").exists());
}

/// Run by hand: `cargo test --release -p tak_viewer frame_cost_of_the_export_window -- --ignored --nocapture`.
#[test]
#[ignore = "prints times"]
fn frame_cost_of_the_export_window() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = opened(&ctx);
    for k in 1..=40 { std::fs::write(dir.join(format!("overground_walk_self_paced_speed_trial_{k:02}.c3d")), b"x").unwrap(); }
    window_at(&ctx, &mut app, vec![path], &dir);
    // Layout and triangles, all that the drawing thread does for a frame, closed and open in turn.
    let mut times = [vec![], vec![]];
    let mut kept = app.c3d_window.take();
    for k in 0..4000 {
        if k % 2 == 1 { app.c3d_window = kept.take(); }
        let begin = std::time::Instant::now();
        let out = frame_with(&ctx, &mut app, vec![]);
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        if k >= 200 { times[k % 2].push(begin.elapsed().as_secs_f64() * 1000.0); }
        if k % 2 == 1 { kept = app.c3d_window.take(); }
    }
    let at = |times: &mut Vec<f64>, part: f64| { times.sort_by(f64::total_cmp); times[(times.len() as f64 * part) as usize] };
    let [closed, open] = &mut times;
    println!("closed median {:.3} ms, p95 {:.3} | open median {:.3} ms, p95 {:.3}", at(closed, 0.5), at(closed, 0.95), at(open, 0.5), at(open, 0.95));
}

#[test]
fn shortcut_export_from_name_or_button_keeps_the_route_through_completion() {
    for (by, via) in [("keyboard", "text_field"), ("mouse", "button")] {
        let ctx = egui::Context::default();
        let (dir, path, mut app) = opened(&ctx);
        let _log = super::shortcut_routes::record(&ctx, &mut app, "export_routes");
        window_at(&ctx, &mut app, vec![path], &dir);
        if by == "keyboard" {
            press(&ctx, &mut app, "walk.c3d");
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        } else {
            press(&ctx, &mut app, "Export");
        }
        assert!(app.c3d_window.is_none());
        wait(&ctx, &mut app, |app| app.c3d_job.is_none());
        let rows = super::shortcut_routes::finish(&mut app, false);
        for kind in ["export_c3d", "export_c3d_done"] {
            let row = rows.iter().find(|r| r["kind"] == kind).unwrap();
            assert_eq!(row["source"]["by"], by);
            assert_eq!(row["source"]["via"], via);
            assert!(row["source"]["shortcut"].is_null());
        }
    }
}
