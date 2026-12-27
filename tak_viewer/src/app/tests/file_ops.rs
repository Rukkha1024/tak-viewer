use crate::app::*;
use super::support::*;

mod open_file;
mod progress_target;

/// Only the named test is run by the PowerShell recipe. Use the same worker and history
/// as Explorer. No window, shell command, persistent settings or directory enumeration.
#[cfg(windows)]
#[test]
#[ignore = "Pass an absolute scratch parent after the test filter on the Windows host"]
fn s6_probe_wsl_folder() {
    use crate::storage::file_ops::{trash, Op};
    use std::io::Write;
    let parent = std::env::args_os().skip(1).map(PathBuf::from).find(|p| p.is_absolute()).unwrap();
    assert!(parent.is_dir());
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let name = format!("s6-{}-{nonce}", std::process::id());
    let dir = parent.join(&name);
    std::fs::create_dir(&dir).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    let before = steps(&app, 0);
    for (kind, folder) in [("plain", dir.clone()), ("canonical", dir.canonicalize().unwrap())] {
        let file = folder.join(format!("{name}-{kind}.takm"));
        let original = format!("S6 synthetic {name} {kind}");
        std::fs::File::create_new(&file).unwrap().write_all(original.as_bytes()).unwrap();
        let home = trash::home_of(&file).map(|(p, _)| p);
        eprintln!("S6_BEGIN kind={kind} file={file:?} home={home:?} viewer_prompt=none");
        let prior = steps(&app, 0);
        assert!(app.file_op(&ctx, Op::Trash { paths: vec![file.clone()] }));
        until_files_done(&ctx, &mut app);
        let reply = takm_note(&app);
        eprintln!("S6_DELETE {kind} {reply} history={:?}", steps(&app, 0));
        if file.try_exists().unwrap() {
            assert_eq!(steps(&app, 0), prior);
            assert!(!reply.contains("+Z") && !reply.is_empty());
            assert_eq!(std::fs::read(&file).unwrap(), original.as_bytes());
            eprintln!("S6_REFUSED {kind} original_intact=true undo_added=false");
        } else {
            assert!(reply.starts_with("Moved 1 to trash") && steps(&app, 0).0 == before.0 + 1,
                "S6_LOST missing source without receipt: {reply}");
            std::fs::create_dir(&file).unwrap();
            undo_key(&ctx, &mut app);
            until_files_done(&ctx, &mut app);
            eprintln!("S6_OCCUPIED {kind} {} history={:?}", note(&app), steps(&app, 0));
            assert!(file.is_dir() && steps(&app, 0).0 == before.0 + 1);
            std::fs::remove_dir(&file).unwrap();
            undo_key(&ctx, &mut app);
            until_files_done(&ctx, &mut app);
            eprintln!("S6_UNDO {kind} {} history={:?}", note(&app), steps(&app, 0));
            assert_eq!(note(&app), "Undo · Added 1 file");
            assert_eq!(std::fs::read(&file).unwrap(), original.as_bytes());
            assert_eq!(steps(&app, 0), (before.0, 1));
            eprintln!("S6_RESTORED {kind} identical=true retry=true");
        }
        std::fs::remove_file(&file).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
    eprintln!("S6_DONE");
}

#[cfg(windows)]
#[test]
#[ignore = "Return the console test program through viewer_run --out"]
fn s6_export_probe() {
    let out = std::env::args_os().skip(1).map(PathBuf::from)
        .find(|p| p.file_name().is_some_and(|s| s == "undo_probe.exe")).unwrap();
    let mut file = std::fs::File::create_new(out).unwrap();
    let mut exe = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(std::io::copy(&mut exe, &mut file).unwrap(), exe.metadata().unwrap().len());
}

// EXPLORER file changes in the whole app (backend; no menu yet): background work, one undo step
// each, Ctrl+Z / Ctrl+Y run the inverse, open files are refused.

/// A test folder where a trash exists (Linux home / Windows temp drive), removed after.
pub(super) struct HomeDir(pub(super) PathBuf);
impl HomeDir {
    pub(super) fn new(name: &str) -> Self {
        let p = crate::storage::file_ops::tests::test_base().join("tak_viewer_app_file_ops").join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        HomeDir(p)
    }
}
impl Drop for HomeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn until_files_done(ctx: &egui::Context, app: &mut TakViewerApp) {
    let deadline = Instant::now() + Duration::from_secs(20);
    frame_with(ctx, app, vec![]);
    while app.file_working() {
        assert!(Instant::now() < deadline, "file change did not finish");
        frame_with(ctx, app, vec![]);
    }
}

#[test]
fn file_changes_run_in_the_background_one_undo_step_each_and_ctrl_z_ctrl_y_replay_them() {
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let d = HomeDir::new("replay");
    let (a, b) = (d.0.join("a.takm"), d.0.join("b.takm"));
    std::fs::write(&a, b"takm bytes").unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    let before = app.history.kinds().len();
    // Rename, then a new folder, then trash: three steps.
    app.file_op(&ctx, Op::Rename { from: a.clone(), name: "b".into() });
    assert!(app.file_working(), "runs on a worker");
    until_files_done(&ctx, &mut app);
    assert!(b.is_file() && !a.exists());
    assert_eq!(takm_note(&app), concat!("Renamed a.takm to b.takm · ", command_key!(), "+Z"));
    app.file_op(&ctx, Op::NewFolder { parent: d.0.clone(), name: "sub".into() });
    until_files_done(&ctx, &mut app);
    app.file_op(&ctx, Op::Trash { paths: vec![b.clone()] });
    until_files_done(&ctx, &mut app);
    assert!(!b.exists() && d.0.join("sub").is_dir());
    assert_eq!(takm_note(&app), concat!("Moved 1 to trash · ", command_key!(), "+Z"));
    let kinds = app.history.kinds();
    assert_eq!(kinds[before..], ["Files", "Files", "Files"]);
    // Ctrl+Z three times: back from the trash, folder gone, old name.
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert_eq!((b.is_file(), note(&app).as_str()), (true, "Undo · Added 1 file"));
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert!(!d.0.join("sub").exists());
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert!(a.is_file() && !b.exists());
    assert_eq!(std::fs::read(&a).unwrap(), b"takm bytes");
    assert_eq!(app.history.kinds().len(), before, "all three undone");
    // Ctrl+Y three times: the same again, in order.
    for _ in 0..3 {
        redo_key(&ctx, &mut app);
        until_files_done(&ctx, &mut app);
    }
    assert!(!a.exists() && !b.exists() && d.0.join("sub").is_dir(), "renamed, folder made, trashed again");
    assert_eq!(app.history.kinds()[before..], ["Files", "Files", "Files"]);
    // Clean the home trash entry this test left.
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert!(b.is_file());
}

#[test]
fn undo_delete_two_viewers_take_their_own_files_after_a_collision() {
    use crate::storage::file_ops::Op;
    let d = HomeDir::new("two_viewers");
    let path = d.0.join("same.TAKM");
    let ctx = egui::Context::default();
    let mut viewers = [b"first", b"other"].map(|bytes| {
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        frame_with(&ctx, &mut app, vec![]);
        std::fs::write(&path, bytes).unwrap();
        assert!(app.file_op(&ctx, Op::Trash { paths: vec![path.clone()] }));
        until_files_done(&ctx, &mut app);
        assert!(!path.exists());
        app
    });
    let [a, b] = &mut viewers;
    undo_key(&ctx, a);
    until_files_done(&ctx, a);
    undo_key(&ctx, b);
    until_files_done(&ctx, b);
    assert_eq!(steps(b, 0), (1, 0));
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    std::fs::remove_file(&path).unwrap();
    undo_key(&ctx, b);
    until_files_done(&ctx, b);
    assert_eq!(std::fs::read(&path).unwrap(), b"other");
    assert_eq!(steps(b, 0), (0, 1));
}

#[test]
#[cfg(windows)]
fn undo_delete_leaves_a_file_that_denies_delete_sharing() {
    use crate::storage::file_ops::{run, Op};
    use std::os::windows::fs::OpenOptionsExt;
    let d = HomeDir::new("locked_delete");
    let path = d.0.join("held.c3d");
    std::fs::write(&path, b"held").unwrap();
    let locked = std::fs::File::options().read(true).share_mode(0).open(&path).unwrap();
    let out = run(&Op::Trash { paths: vec![path.clone()] });
    drop(locked);
    assert!(out.done.is_none() && out.skipped.len() == 1);
    assert_eq!(std::fs::read(path).unwrap(), b"held");
}

#[test]
fn undo_delete_batch_of_500_and_one_external_reader() {
    use crate::storage::file_ops::{run, undo, Done, Op};
    let d = HomeDir::new("batch_500");
    let paths: Vec<_> = (0u32..500).map(|i| {
        let path = d.0.join(format!("s6-{}-{i}.takm", std::process::id()));
        std::fs::write(&path, i.to_le_bytes()).unwrap();
        path
    }).collect();
    let mut reader = std::fs::File::open(&paths[0]).unwrap();
    let removed = run(&Op::Trash { paths: paths.clone() });
    assert!(removed.skipped.is_empty(), "{:?}", removed.skipped);
    assert!(paths.iter().all(|p| !p.try_exists().unwrap()));
    let back = undo(removed.done.as_ref().unwrap());
    assert!(back.retry.is_empty() && back.skipped.is_empty(), "{:?}", back.skipped);
    for (path, i) in paths.iter().zip(0u32..) {
        assert_eq!(std::fs::read(path).unwrap(), i.to_le_bytes());
    }
    assert_eq!(back.done, Some(Done::Present(paths)));
    let mut bytes = [1; 4];
    std::io::Read::read_exact(&mut reader, &mut bytes).unwrap();
    assert_eq!(bytes, [0; 4]);
}

#[test]
fn undo_delete_keeps_the_record_of_each_file_that_could_not_return() {
    partial_restore("retry_trash");
}

pub(super) fn partial_restore(case: &str) {
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let d = HomeDir::new(case);
    let (a, b) = (d.0.join("first.takm"), d.0.join("second.takm"));
    std::fs::write(&a, b"first").unwrap();
    std::fs::write(&b, b"second").unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.file_op(&ctx, Op::Trash { paths: vec![a.clone(), b.clone()] }));
    until_files_done(&ctx, &mut app);
    assert!(!a.try_exists().unwrap() && !b.try_exists().unwrap(), "{}", takm_note(&app));
    let [crate::app::history::undo::Part::Files(change)] = app.history.undo.last().unwrap().as_slice() else { panic!() };
    let cleanup = change.clone();
    std::fs::write(&b, b"occupied").unwrap();
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    let partial = note(&app);
    let retained = steps(&app, 0);
    assert_eq!(std::fs::read(&a).unwrap(), b"first");
    assert_eq!(std::fs::read(&b).unwrap(), b"occupied");
    std::fs::remove_file(&b).unwrap();
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    eprintln!("partial {partial:?} history={retained:?} retry={:?} disk={:?}", note(&app), std::fs::read(&b));
    if !b.try_exists().unwrap() {
        app.replay_file_change(&ctx, cleanup, false);
        until_files_done(&ctx, &mut app);
        assert!(b.is_file(), "cleanup failed: {}", note(&app));
        panic!("retry lost the second file, history={retained:?}, cleanup succeeded");
    }
    assert!(partial.contains("second.takm") && partial.contains("같은 이름"), "{partial}");
    assert_eq!(retained, (1, 1));
    assert_eq!(std::fs::read(&b).unwrap(), b"second");
    assert_eq!(note(&app), "Undo · Added 1 file");
    assert_eq!(steps(&app, 0), (0, 2));
}

#[test]
fn open_files_and_tak_files_are_refused_with_the_reason_and_nothing_changes() {
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let _dir = comment_dir("file_ops_open");
    let dir = _dir.to_path_buf();
    let takm = dir.join("a.takm");
    make_takm(&takm);
    let tak = dir.join("t.tak");
    std::fs::write(&tak, b"tak").unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.open(&ctx, takm.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    let before = app.history.actions.clone();
    app.file_op(&ctx, Op::Rename { from: takm.clone(), name: "b".into() });
    assert!(!app.file_working());
    assert_eq!(takm_note(&app), "열려 있는 파일은 닫은 뒤 해 주세요: a.takm");
    app.file_op(&ctx, Op::Trash { paths: vec![tak.clone()] });
    until_files_done(&ctx, &mut app);
    assert_eq!(takm_note(&app), "t.tak: TAK 파일은 옮기거나 이름을 바꾸거나 지울 수 없어요. 복사는 돼요.");
    assert!(takm.is_file() && tak.is_file());
    assert_eq!(app.history.actions, before, "nothing changed: no action");
    // Copying an open file only reads it: allowed.
    std::fs::create_dir(dir.join("out")).unwrap();
    app.file_op(&ctx, Op::Paste { sources: vec![takm.clone(), tak.clone()], dest: dir.join("out"), cut: false });
    until_files_done(&ctx, &mut app);
    assert!(dir.join("out").join("a.takm").is_file() && dir.join("out").join("t.tak").is_file());
    assert_eq!(takm_note(&app), concat!("Added 2 files · ", command_key!(), "+Z"));
}

pub(super) fn until_batch_done(ctx: &egui::Context, app: &mut TakViewerApp) {
    let deadline = Instant::now() + Duration::from_secs(60);
    frame_with(ctx, app, vec![]);
    while app.takm_batch.is_some() || app.takm_job.is_some() {
        assert!(Instant::now() < deadline, "batch did not finish: {:?}", app.takm_working());
        frame_with(ctx, app, vec![]);
    }
}

#[test]
fn many_tak_files_are_saved_as_takm_one_after_another_skipping_ones_that_have_a_takm() {
    let ctx = egui::Context::default();
    let _dir = comment_dir("takm_batch");
    let dir = _dir.to_path_buf();
    for name in ["a.tak", "b.tak", "c.tak"] {
        std::fs::write(dir.join(name), tak_core::sample_tak::sample_tak()).unwrap();
    }
    make_takm(&dir.join("b.takm"));
    let b_before = std::fs::read(dir.join("b.takm")).unwrap();
    make_takm(&dir.join("x.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.save_takm_many(&ctx, vec![dir.join("a.tak"), dir.join("b.tak"), dir.join("c.tak"), dir.join("x.takm")]);
    assert_eq!(app.takm_working().as_deref(), Some("Saving 1/3 as .takm… a.tak"));
    until_batch_done(&ctx, &mut app);
    assert_eq!(takm_note(&app), "Saved 2 · Skipped 2 (already .takm)");
    assert!(dir.join("a.takm").is_file() && dir.join("c.takm").is_file());
    assert_eq!(std::fs::read(dir.join("b.takm")).unwrap(), b_before, "never overwritten");
    assert!(app.views.iter().all(|v| v.target().is_none()), "nothing opened");
    // The folder command: the remaining TAK files directly in it (all have .takm now).
    std::fs::write(dir.join("d.tak"), tak_core::sample_tak::sample_tak()).unwrap();
    app.save_folder_takm(&ctx, dir.clone());
    until_batch_done(&ctx, &mut app);
    assert_eq!(takm_note(&app), "Saved 1 · Skipped 3 (already .takm)");
    assert!(dir.join("d.takm").is_file());
}

#[test]
fn open_editors_close_others_saved_and_all_are_one_action_each_and_show_in_workspace_reveals() {
    let ctx = egui::Context::default();
    let _d = comment_dir("editors_close_backend");
    let dir = _d.to_path_buf();
    let (mut app, f) = editors_app(&ctx, &dir);
    let names = |app: &TakViewerApp| app.editor_rows().into_iter().map(|r| crate::storage::file_ops::name_of(&r.path)).collect::<Vec<_>>();
    assert_eq!(names(&app), ["a.tak", "b.tak", "c.tak"]);
    let before = app.history.actions.len();
    // Close Others on c.tak's view: a.tak's view (with b.tak laid over it) goes.
    let c = app.editor_rows().into_iter().find(|r| r.path == f[2]).unwrap();
    app.close_other_editors(&ctx, c.tab_id, c.slot);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(names(&app), ["c.tak"]);
    assert_eq!(app.history.actions[before..], ["Layout", "EditorBatch"]);
    reopen_key(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(names(&app), ["a.tak", "b.tak", "c.tak"], "one Ctrl+Shift+T brings both back");
    // Nothing unsaved: Close Saved closes all; Close All too.
    app.close_saved_editors(&ctx);
    frame_with(&ctx, &mut app, vec![]);
    assert!(names(&app).is_empty());
    reopen_key(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(names(&app).len(), 3);
    app.close_all_editors(&ctx);
    frame_with(&ctx, &mut app, vec![]);
    assert!(names(&app).is_empty());
    // Show in WORKSPACE asks the tree to open down to the file.
    app.show_in_workspace(f[0].clone());
    assert_eq!(app.explorer.reveal.as_deref(), Some(f[0].as_path()));
    // Add to WORKSPACE for a folder.
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    app.add_folder_to_workspace(&ctx, sub.clone());
    assert!(app.workspace.roots().contains(&sub));
}

#[test]
fn progress_on_many_takm_files_is_one_undo_step_and_tak_files_are_left_out() {
    use crate::storage::take_progress::{Pick, State, Target};
    let ctx = egui::Context::default();
    let _d = comment_dir("progress_many");
    let dir = _d.to_path_buf();
    let files: Vec<PathBuf> = ["a.takm", "b.takm", "c.takm"].iter().map(|n| dir.join(n)).collect();
    for f in &files { make_takm(f); }
    let tak = dir.join("t.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak()).unwrap();
    let progress = |p: &Path| tak_core::tak::read_take(p).unwrap().meta("Progress").map(str::to_owned);
    let start: Vec<_> = files.iter().map(|f| progress(f)).collect();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    let before = app.history.kinds().len();
    let picks = files.iter().chain([&tak]).map(|p| Pick { target: Target::Local(p.clone()), before: State(None), after: State(Some(4)), stamp: None }).collect();
    app.set_progress_many(&ctx, picks);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.progress_batch.is_some() || app.progress_job.is_some() {
        assert!(Instant::now() < deadline);
        frame_with(&ctx, &mut app, vec![]);
    }
    assert!(files.iter().all(|f| progress(f).as_deref() == Some("4")), "{:?}", app.takm_note);
    assert_eq!(takm_note(&app), "Labeled · 3 files");
    assert_eq!(app.history.kinds()[before..], ["Progress+Progress+Progress"], "one step");
    let wait = |app: &mut TakViewerApp| {
        let deadline = Instant::now() + Duration::from_secs(30);
        frame_with(&ctx, app, vec![]);
        while app.progress_batch.is_some() || app.progress_job.is_some() {
            assert!(Instant::now() < deadline);
            frame_with(&ctx, app, vec![]);
        }
    };
    undo_key(&ctx, &mut app);
    wait(&mut app);
    assert_eq!(files.iter().map(|f| progress(f)).collect::<Vec<_>>(), start, "one Ctrl+Z: every file back");
    assert_eq!(note(&app), "Undo · Empty · 3 files");
    redo_key(&ctx, &mut app);
    wait(&mut app);
    assert!(files.iter().all(|f| progress(f).as_deref() == Some("4")));
    assert_eq!(app.history.kinds()[before..], ["Progress+Progress+Progress"]);
}

#[test]
fn an_unopened_server_tak_needs_a_connection_and_a_takm_is_not_converted_again() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    let at = |path: &str| crate::storage::ssh::RemoteLocation { host: "lab".into(), path: path.into() };
    app.save_remote_takm(&ctx, at("/data/a.takm"));
    assert_eq!(takm_note(&app), "이미 .takm 파일이에요.");
    app.save_remote_takm(&ctx, at("/data/a.tak"));
    assert_eq!(takm_note(&app), "SSH를 다시 연결한 뒤 .takm으로 저장해 주세요.");
    assert!(app.remote_convert.is_none());
}

#[test]
fn find_in_folder_searches_every_subfolder_in_the_background() {
    let ctx = egui::Context::default();
    let _d = comment_dir("find_in_folder");
    let dir = _d.to_path_buf();
    std::fs::create_dir_all(dir.join("s").join("deep")).unwrap();
    for p in ["walk1.tak", "s/walk2.takm", "s/deep/Walk3.tak", "s/run.tak"] {
        std::fs::write(dir.join(p), b"x").unwrap();
    }
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.find_in_folder(&ctx, dir.clone(), "WALK".into());
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.folder_find_running() {
        assert!(Instant::now() < deadline);
        frame_with(&ctx, &mut app, vec![]);
    }
    let find = app.folder_find.as_ref().unwrap();
    let paths: Vec<_> = find.found.iter().map(|file| file.path.clone()).collect();
    assert_eq!(paths, vec![dir.join("s/deep/Walk3.tak"), dir.join("s/walk2.takm"), dir.join("walk1.tak")]);
    assert!(find.found.iter().all(|file| file.size == 1));
    assert!(!find.cut);
}
