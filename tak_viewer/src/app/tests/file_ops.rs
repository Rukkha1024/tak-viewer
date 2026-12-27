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
#[ignore = "Pass synthetic parent and expected Linux trash root as UNC paths"]
fn s7_probe_wsl_batch() {
    use crate::storage::file_ops::Op;
    use std::fs;
    use std::io::Write;
    let mut args = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.is_absolute());
    let parent = args.next().unwrap();
    let bin = args.next().unwrap();
    let name = format!("s7-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let dir = parent.join(&name);
    fs::create_dir(&dir).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    let files = [dir.join(format!("{name}.takm")), dir.canonicalize().unwrap().join(format!("{name}.c3d"))];
    for path in &files {
        fs::File::create_new(path).unwrap().write_all(path.to_str().unwrap().as_bytes()).unwrap();
    }
    eprintln!("S7_BEGIN paths={files:?} expected={bin:?}");
    let before = steps(&app, 0);
    assert!(app.file_op(&ctx, Op::Trash { paths: files.to_vec() }));
    for round in 0..2 {
        if round == 1 { redo_key(&ctx, &mut app); }
        until_files_done(&ctx, &mut app);
        eprintln!("S7_DELETE round={round} history={:?} status={:?} note={:?}", steps(&app, 0), takm_note(&app), note(&app));
        let mut valid = true;
        for path in &files {
            let file = bin.join("files").join(path.file_name().unwrap());
            let info = bin.join("info").join(format!("{}.trashinfo", path.file_name().unwrap().to_str().unwrap()));
            let data = fs::read(&file);
            let record = fs::read_to_string(&info);
            eprintln!("S7_BIN file={file:?} bytes={:?} record={record:?}", data.as_ref().map(Vec::len));
            valid &= !path.exists() && data.as_deref().ok() == Some(path.to_str().unwrap().as_bytes()) && record.is_ok();
        }
        if steps(&app, 0).0 > before.0 {
            undo_key(&ctx, &mut app);
            until_files_done(&ctx, &mut app);
        }
        for path in &files {
            assert_eq!(fs::read(path).unwrap(), path.to_str().unwrap().as_bytes());
        }
        eprintln!("S7_BACK round={round} history={:?} note={:?} bytes_equal=true", steps(&app, 0), note(&app));
        if !valid || round == 1 {
            for path in &files { fs::remove_file(path).unwrap(); }
            fs::remove_dir(&dir).unwrap();
        }
        assert!(valid && steps(&app, 0) == (before.0, 1));
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Return the console test program through viewer_run --out"]
fn s6_export_probe() {
    let out = std::env::args_os().skip(1).map(PathBuf::from)
        .find(|p| p.file_name().is_some_and(|s| s == "undo_probe.exe" || s == "undo_probe.exe.zst")).unwrap();
    let mut file = std::fs::File::create_new(&out).unwrap();
    let mut exe = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    // The Windows runner can return up to 64 MiB. Keep the original raw option too.
    let bytes = if out.extension().is_some_and(|ext| ext == "zst") {
        let mut compressed = zstd::Encoder::new(file, 1).unwrap();
        let n = std::io::copy(&mut exe, &mut compressed).unwrap();
        compressed.finish().unwrap();
        n
    } else {
        std::io::copy(&mut exe, &mut file).unwrap()
    };
    assert_eq!(bytes, exe.metadata().unwrap().len());
    eprintln!("probe bytes={bytes}");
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

/// Only the freshly created child belongs to this test. The optional second UNC path
/// names a link to the scratch parent or the expected trash root, depending on the probe.
#[cfg(windows)]
fn s7_wsl_dir() -> (HomeDir, Option<PathBuf>) {
    let mut paths = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.is_absolute());
    let parent = paths.next().unwrap();
    assert!(workspace::wsl_parts(&workspace::plain_unc(parent.to_str().unwrap().to_owned())).is_some());
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = parent.join(format!("s7-check-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    eprintln!("S7_SCRATCH {dir:?}");
    (HomeDir(dir), paths.next())
}

#[cfg(any(target_os = "linux", windows))]
fn s7_delete_keys(dir: &Path, count: usize) {
    use std::fs;
    use std::sync::mpsc;
    let prefix = if count == 1 { "s7-check-delay" } else { "s7-check-batch" };
    let paths: Vec<_> = (0..count).map(|i| {
        let ext = if i % 2 == 0 { "takm" } else { "c3d" };
        let path = dir.join(format!("{prefix}-{}-{i:03}.{ext}", std::process::id()));
        fs::write(&path, i.to_le_bytes()).unwrap();
        path
    }).collect();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    assert!(app.open_workspace(dir.to_path_buf()));
    super::close_wait_until(&ctx, &mut app, |app| !app.workspace.is_loading());
    frame_with(&ctx, &mut app, vec![]);
    key_focus::give(&ctx, key_focus::Target::Workspace);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    assert_eq!(app.explorer.selection.selected.len(), count);
    let before = steps(&app, 0);
    // Observe the first rename independently. No disk polling in the measured UI frames.
    let first = app.explorer.picked_paths()[0].clone();
    let (finished, stop) = mpsc::channel();
    let observer = std::thread::spawn(move || {
        while first.try_exists().unwrap() {
            if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
                return (!first.try_exists().unwrap()).then(Instant::now);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Some(Instant::now())
    });
    let start = Instant::now();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    let key_frame = start.elapsed();
    let mut pending = Vec::new();
    while app.file_working() {
        assert!(start.elapsed() < Duration::from_secs(300), "Delete timed out");
        let frame = Instant::now();
        frame_with(&ctx, &mut app, vec![]);
        pending.push((start.elapsed(), frame.elapsed()));
        if app.file_working() { std::thread::sleep(Duration::from_millis(4)); }
    }
    let completed = start.elapsed();
    let _ = finished.send(());
    let moved = observer.join().unwrap().map(|t| t.duration_since(start));
    let delay = Duration::from_millis(800);
    let during_delay = pending.iter().filter(|(at, _)| *at < delay).count();
    let longest = pending.iter().map(|(_, frame)| frame).max();
    eprintln!("S7_DELETE count={count} key_frame={key_frame:?} frames={} during_800ms={during_delay} max_frame={longest:?} first_missing={moved:?} complete={completed:?} status={:?}",
        pending.len(), takm_note(&app));
    let removed = paths.iter().filter(|p| !p.try_exists().unwrap()).count();
    let deleted = steps(&app, 0);
    if deleted.0 > before.0 {
        undo_key(&ctx, &mut app);
        let undo_start = Instant::now();
        while app.file_working() {
            assert!(undo_start.elapsed() < Duration::from_secs(300), "Undo timed out");
            frame_with(&ctx, &mut app, vec![]);
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(fs::read(path).unwrap(), i.to_le_bytes(), "{path:?}");
    }
    eprintln!("S7_UNDO removed={removed} restored={count} exact=true history={:?}", steps(&app, 0));
    assert_eq!(removed, count);
    assert_eq!(deleted, (before.0 + 1, 0));
    assert_eq!(steps(&app, 0), (before.0, 1));
    if count == 1 {
        assert!(moved.unwrap() >= delay, "delay missing");
        assert!(during_delay > 0, "the screen did not draw again during the wait");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn s7_check_worker_sleep() { s7_delete_keys(&HomeDir::new("s7_sleep").0, 1); }

#[cfg(target_os = "linux")]
#[test]
fn s7_check_linux_500() { s7_delete_keys(&HomeDir::new("s7_batch").0, 500); }

#[cfg(windows)]
#[test]
#[ignore = "Pass a WSL UNC scratch parent and set S7_CHECK_WSL_DELAY=1 for this process"]
fn s7_check_wsl_sleep() {
    assert_eq!(std::env::var("S7_CHECK_WSL_DELAY").as_deref(), Ok("1"));
    s7_delete_keys(&s7_wsl_dir().0.0, 1);
}

#[cfg(windows)]
#[test]
#[ignore = "Pass a WSL UNC scratch parent"]
fn s7_check_wsl_500() { s7_delete_keys(&s7_wsl_dir().0.0, 500); }

/// The initial open-file check and the actual rename can be many frames apart.
#[cfg(any(target_os = "linux", windows))]
fn s7_open_while_pending(dir: &Path) {
    use crate::storage::file_ops::Op;
    let file = dir.join(format!("s7-check-delay-open-{}.takm", std::process::id()));
    make_v1_takm(&file);
    let bytes = std::fs::read(&file).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.file_op(&ctx, Op::Trash { paths: vec![file.clone()] }));
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.file_working() && file.is_file());
    app.open(&ctx, file.clone());
    let opened = app.views[0].target().is_some();
    until_files_done(&ctx, &mut app);
    let moved = !file.try_exists().unwrap();
    eprintln!("S7_OPEN_DURING_DELETE opened={opened} moved={moved} status={:?}", takm_note(&app));
    if opened { app.close_view(0); }
    if moved {
        undo_key(&ctx, &mut app);
        until_files_done(&ctx, &mut app);
    }
    assert!(std::fs::read(&file).unwrap() == bytes);
    assert_ne!(opened, moved, "one of Open and Delete must yield");
}

#[cfg(target_os = "linux")]
#[test]
fn s7_check_open_while_pending() { s7_open_while_pending(&HomeDir::new("s7_race").0); }

#[cfg(windows)]
#[test]
#[ignore = "Pass a WSL UNC scratch parent and set S7_CHECK_WSL_DELAY=1 for this process"]
fn s7_check_wsl_open_while_pending() {
    assert_eq!(std::env::var("S7_CHECK_WSL_DELAY").as_deref(), Ok("1"));
    s7_open_while_pending(&s7_wsl_dir().0.0);
}

fn s7_add_links(dir: &Path, aliases: &mut Vec<PathBuf>) {
    let file = dir.join("open.takm");
    let hard = dir.join("other.takm");
    match std::fs::hard_link(&file, &hard) {
        Ok(()) => aliases.push(hard),
        #[cfg(windows)]
        Err(error) if workspace::wsl_parts(&dir.to_string_lossy()).is_some() => {
            eprintln!("S7_HARDLINK unavailable on UNC: {error}");
        }
        Err(error) => panic!("hard link: {error}"),
    }
    #[cfg(unix)]
    {
        let link = dir.join("link.takm");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        aliases.push(link);
    }
}

fn s7_open_aliases(dir: &Path, mut aliases: Vec<PathBuf>) {
    use crate::storage::file_ops::Op;
    use std::fs;
    let file = dir.join("open.takm");
    let first = dir.join("first.c3d");
    make_v1_takm(&file);
    let bytes = fs::read(&file).unwrap();
    fs::write(&first, b"untouched").unwrap();
    s7_add_links(dir, &mut aliases);
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.open(&ctx, file.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    let before = steps(&app, 0);
    for alias in aliases {
        assert!(fs::read(&alias).unwrap() == bytes);
        app.takm_note = None;
        app.file_op(&ctx, Op::Trash { paths: vec![first.clone(), alias.clone()] });
        until_files_done(&ctx, &mut app);
        let after = steps(&app, 0);
        let message = takm_note(&app);
        eprintln!("S7_OPEN alias={alias:?} history={after:?} result={message:?}");
        if after.0 > before.0 {
            undo_key(&ctx, &mut app);
            until_files_done(&ctx, &mut app);
        }
        assert_eq!(after, before);
        assert!(message.starts_with("열려 있는 파일"), "{message}");
        assert!(fs::read(&alias).unwrap() == bytes && fs::read(&file).unwrap() == bytes);
        assert_eq!(fs::read(&first).unwrap(), b"untouched");
    }
}

#[test]
fn s7_check_open_aliases() {
    let dir = HomeDir::new("s7_open");
    let real = dir.0.join("real");
    std::fs::create_dir(&real).unwrap();
    #[cfg(unix)]
    let alias = {
        let alias = dir.0.join("listed");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        alias
    };
    #[cfg(windows)]
    let alias = real.canonicalize().unwrap();
    s7_open_aliases(&real, vec![alias.join("open.takm"), dir.0.join("real/../real/open.takm")]);
}

#[cfg(windows)]
#[test]
#[ignore = "Pass plain UNC scratch parent and optionally a UNC directory link to that parent"]
fn s7_check_wsl_open_aliases() {
    let (dir, aliases) = s7_wsl_aliases();
    s7_open_aliases(&dir.0, aliases);
}

#[cfg(windows)]
fn s7_wsl_aliases() -> (HomeDir, Vec<PathBuf>) {
    let (dir, link) = s7_wsl_dir();
    let plain = workspace::plain_unc(dir.0.to_str().unwrap().to_owned());
    let (host, tail) = workspace::wsl_parts(&plain).unwrap();
    let other = if host.eq_ignore_ascii_case(r"\\wsl$\") { r"\\wsl.localhost\" } else { r"\\wsl$\" };
    let mut aliases = vec![
        PathBuf::from(format!(r"\\?\UNC\{}\open.takm", &plain[2..])),
        PathBuf::from(format!(r"{other}{tail}\open.takm")),
        PathBuf::from(format!(r"\\?\UNC\{}{tail}\open.takm", &other[2..])),
    ];
    if let Some(link) = link {
        aliases.push(link.join(dir.0.file_name().unwrap()).join("open.takm"));
    }
    (dir, aliases)
}

fn pending_app(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app
}

/// Keep the file job pending and stop at the point where a new reader would start.
fn pending_open_matches(ctx: &egui::Context, app: &mut TakViewerApp, path: &Path, allow: bool) -> bool {
    layout_controller::reset_identity_fallbacks();
    app.open(ctx, path.to_owned());
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.views[0].target().is_none() && app.notice.is_none() {
        app.poll_file_opens(ctx);
        watchdog.pause(|| format!("no answer opening {path:?}"));
    }
    let target = app.views[0].target();
    let notice = app.notice.take();
    let fallbacks = layout_controller::identity_fallbacks();
    eprintln!("S7_PENDING path={path:?} target={target:?} notice={notice:?} pending={} fallbacks={fallbacks}", app.file_working());
    let matched = if allow {
        target == Some(path) && app.views[0].loading.is_some() && notice.is_none()
    } else {
        target.is_none() && notice.as_deref() == Some("파일 작업이 끝난 뒤 다시 해 주세요.")
    };
    if !allow { app.views[0].cancel_load(); }
    matched && app.file_working() && fallbacks == 0
}

fn pending_rename(dir: &Path, mut aliases: Vec<PathBuf>) {
    use crate::platform::work_queue::TestWakes;
    use crate::storage::file_ops::Op;
    let source = dir.join("before.takm");
    let moved = dir.join("open.takm");
    let other = dir.join("another/open.takm");
    std::fs::create_dir(other.parent().unwrap()).unwrap();
    make_v1_takm(&source);
    make_v1_takm(&other);
    let ctx = egui::Context::default();
    let mut app = pending_app(&ctx);
    let (worker, wakes) = TestWakes::new();
    assert!(app.file_op(&worker, Op::Rename { from: source.clone(), name: "open".into() }));
    // Hold the worker at its wake-up. Both names stay reserved until the app takes the result.
    let thread = wakes.next(|| {
        assert!(moved.is_file() && !source.exists());
        s7_add_links(dir, &mut aliases);
        assert!(pending_open_matches(&ctx, &mut app, &source, false));
        for path in std::iter::once(&moved).chain(&aliases) {
            assert!(same_file::is_same_file(path, &moved).unwrap());
            assert!(pending_open_matches(&ctx, &mut app, path, false), "{path:?}");
        }
        assert!(pending_open_matches(&ctx, &mut app, &other, true));
    });
    assert_eq!(thread.as_deref(), Some("explorer-files"));
    app.views[0].cancel_load();
    until_files_done(&ctx, &mut app);
    app.open(&ctx, moved.clone());
    assert_eq!(app.views[0].target(), Some(moved.as_path()));
    assert!(app.notice.is_none());
}

#[test]
fn s7_open_pending_aliases() {
    let dir = HomeDir::new("s7_pending");
    let real = dir.0.join("real");
    let linked = dir.0.join("linked");
    std::fs::create_dir(&real).unwrap();
    super::file_identity::link_folder(&real, &linked);
    pending_rename(&real, vec![linked.join("open.takm")]);
}

#[cfg(windows)]
#[test]
#[ignore = "Pass plain UNC scratch parent and optionally a UNC directory link to that parent"]
fn s7_open_wsl_pending_aliases() {
    let (dir, aliases) = s7_wsl_aliases();
    pending_rename(&dir.0, aliases);
}

#[test]
fn s7_open_pending_overlay_reader() {
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let dir = HomeDir::new("s7_overlay_reader");
    let (mut app, files) = overlay_app(&ctx, &dir.0, &["base.takm", "layer.takm"]);
    lay_over(&ctx, &mut app, &files[1]);
    assert_eq!(app.views[0].overlay_reading_path(), Some(files[1].as_path()));
    app.file_op(&ctx, Op::Rename { from: files[1].clone(), name: "changed".into() });
    until_files_done(&ctx, &mut app);
    assert!(files[1].is_file() && !dir.0.join("changed.takm").exists());
    assert!(takm_note(&app).starts_with("열려 있는 파일"));
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!(app.views[0].overlay_path(), Some(files[1].as_path()));
}

#[test]
fn s7_open_pending_refusal_keeps_layout() {
    use crate::platform::work_queue::{TestWakes, TestWatchdog};
    use crate::storage::file_ops::Op;
    let ctx = egui::Context::default();
    let dir = HomeDir::new("s7_pending_layout");
    let (mut app, files) = overlay_app(&ctx, &dir.0, &["base.takm", "layer.takm", "current.takm"]);
    lay_over(&ctx, &mut app, &files[1]);
    overlay_arrive(&ctx, &mut app, 0);
    let closed = app.layout_tabs.active_id().unwrap();
    app.close_layout_tab(closed);
    app.open(&ctx, files[2].clone());
    arrive(&ctx, &mut app, 0);
    let active = app.layout_tabs.active_id().unwrap();
    let (worker, wakes) = TestWakes::new();
    assert!(app.file_op(&worker, Op::Rename { from: files[1].clone(), name: "moved".into() }));
    let thread = wakes.next(|| {
        let alias = dir.0.join("alias.takm");
        std::fs::hard_link(dir.0.join("moved.takm"), &alias).unwrap();
        for action in [Some(WsAction::OpenSide(alias.clone())), Some(WsAction::OpenNewTab(alias.clone())),
                       Some(WsAction::Overlay(alias)), None] {
            match action {
                Some(action) => app.explorer_action(&ctx, action),
                None => app.reopen_layout_item_with_context(&ctx),
            }
            let watchdog = TestWatchdog::new();
            loop {
                app.poll_file_opens(&ctx);
                assert_eq!(app.layout_tabs.active_id(), Some(active));
                assert_eq!(app.layout_tabs.tabs().len(), 1);
                assert_eq!(app.layout_tabs.closed_items().count(), 1);
                assert_eq!(app.open_views(), vec![0]);
                assert_eq!(app.views[0].target(), Some(files[2].as_path()));
                assert!(app.views[0].overlay_target().is_none());
                if app.notice.is_some() { break; }
                watchdog.pause(|| "waiting for the move notice".into());
            }
            assert_eq!(app.notice.take().as_deref(), Some(file_ops_app::MOVING));
        }
    });
    assert_eq!(thread.as_deref(), Some("explorer-files"));
    until_files_done(&ctx, &mut app);
}

#[test]
fn s7_open_pending_cut_and_replay() {
    use crate::app::history::undo::Part;
    use crate::platform::work_queue::TestWakes;
    use crate::storage::file_ops::Op;
    let dir = HomeDir::new("s7_pending_cut");
    let dest = dir.0.join("out");
    std::fs::create_dir(&dest).unwrap();
    let source = dir.0.join("open.takm");
    let taken = dest.join("open.takm");
    let picked = dest.join("open copy.takm");
    make_v1_takm(&source);
    make_v1_takm(&taken);
    let ctx = egui::Context::default();
    let mut app = pending_app(&ctx);
    for replay in [None, Some(false), Some(true)] {
        let (worker, wakes) = TestWakes::new();
        if let Some(redo) = replay {
            let stack = if redo { &app.history.redo } else { &app.history.undo };
            let [Part::Files(change)] = stack.last().unwrap().as_slice() else { panic!("cut") };
            app.replay_file_change(&worker, change.clone(), redo);
        } else {
            assert!(app.file_op(&worker, Op::Paste { sources: vec![source.clone()], dest: dest.clone(), cut: true }));
        }
        let thread = wakes.next(|| {
            assert_eq!(source.exists(), replay == Some(false));
            assert_eq!(picked.exists(), replay != Some(false));
            assert!(pending_open_matches(&ctx, &mut app, &source, false));
            assert!(pending_open_matches(&ctx, &mut app, &picked, false));
            assert!(pending_open_matches(&ctx, &mut app, &taken, true));
        });
        assert_eq!(thread.as_deref(), Some("explorer-files"));
        app.views[0].cancel_load();
        until_files_done(&ctx, &mut app);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn s7_open_pending_batch() { pending_delete(false); }

#[cfg(target_os = "linux")]
#[test]
fn s7_open_pending_redirected_parent() { pending_delete(true); }

#[cfg(target_os = "linux")]
fn pending_delete(redirect: bool) {
    use crate::storage::file_ops::Op;
    use std::fs;
    let dir = HomeDir::new(if redirect { "s7_redirect" } else { "s7_pending_batch" });
    let selected = dir.0.join("selected");
    let listed = dir.0.join("listed");
    let elsewhere = dir.0.join("elsewhere");
    fs::create_dir(&selected).unwrap();
    fs::create_dir(&elsewhere).unwrap();
    super::file_identity::link_folder(&selected, &listed);
    let name = format!("s7-last-{redirect}-{}.takm", std::process::id());
    let paths = [
        dir.0.join(format!("s7-first-{redirect}-{}.takm", std::process::id())),
        dir.0.join(format!("s7-check-delay-middle-{redirect}-{}.takm", std::process::id())),
        listed.join(&name),
    ];
    let other = elsewhere.join(&name);
    for path in paths.iter().chain([&other]) { make_v1_takm(path); }
    let ctx = egui::Context::default();
    let mut app = pending_app(&ctx);
    let before = steps(&app, 0);
    assert!(app.file_op(&ctx, Op::Trash { paths: paths.to_vec() }));
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while paths[0].exists() {
        watchdog.pause(|| "first file never moved".into());
    }
    let waiting = paths[1].is_file() && paths[2].is_file();
    let refused = paths.each_ref().map(|path| pending_open_matches(&ctx, &mut app, path, false));
    let alias = pending_open_matches(&ctx, &mut app, &selected.join(&name), false);
    let opened = pending_open_matches(&ctx, &mut app, &other, true);
    // The listed folder now leads to the file whose reader just started.
    if redirect {
        let replacement = dir.0.join("replacement");
        super::file_identity::link_folder(&elsewhere, &replacement);
        fs::rename(replacement, &listed).unwrap();
    }
    let in_time = paths[1].is_file();
    app.observe(false);
    until_files_done(&ctx, &mut app);
    let deleted = paths.each_ref().map(|path| !path.exists());
    let kept = other.is_file() && selected.join(&name).is_file() == redirect;
    app.views[0].cancel_load();
    app.observe(false);
    if steps(&app, 0).0 > before.0 {
        undo_key(&ctx, &mut app);
        until_files_done(&ctx, &mut app);
    }
    assert!(paths.iter().all(|path| path.is_file()) && other.is_file());
    assert_eq!(deleted, [true, true, !redirect]);
    assert!(kept && waiting && in_time);
    assert!(refused == [true; 3] && alias && opened, "refused={refused:?}, alias={alias}, opened={opened}");
}

/// Opening the file directly from trash must also block Undo, whose source is now there.
#[cfg(any(target_os = "linux", windows))]
fn s7_open_in_trash(dir: &Path, bin: &Path) {
    use crate::storage::file_ops::Op;
    use std::fs;
    let name = format!("s7-check-in-trash-{}.takm", std::process::id());
    let original = dir.join(&name);
    let moved = bin.join("files").join(&name);
    let info = bin.join("info").join(format!("{name}.trashinfo"));
    assert!(!moved.try_exists().unwrap() && !info.try_exists().unwrap());
    make_v1_takm(&original);
    let bytes = fs::read(&original).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.file_op(&ctx, Op::Trash { paths: vec![original.clone()] }));
    until_files_done(&ctx, &mut app);
    assert!(moved.is_file() && info.is_file(), "{}", takm_note(&app));
    app.open(&ctx, moved.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    let before = steps(&app, 0);
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    let kept = !original.try_exists().unwrap() && moved.is_file() && info.is_file();
    let message = note(&app);
    let after = steps(&app, 0);
    eprintln!("S7_UNDO_OPEN kept={kept} history={after:?} result={message:?}");
    if kept {
        app.close_view(0);
        frame_with(&ctx, &mut app, vec![]);
        undo_key(&ctx, &mut app);
        until_files_done(&ctx, &mut app);
    }
    assert!(fs::read(original).unwrap() == bytes);
    assert!(!moved.try_exists().unwrap() && !info.try_exists().unwrap());
    assert!(kept && before == after && message.starts_with("열려 있는 파일"), "{message}");
}

#[cfg(target_os = "linux")]
#[test]
fn s7_check_undo_open_in_trash() {
    let bin = PathBuf::from(std::env::var_os("HOME").unwrap()).join(".local/share/Trash");
    s7_open_in_trash(&HomeDir::new("s7_open_in_trash").0, &bin);
}

#[cfg(windows)]
#[test]
#[ignore = "Pass WSL UNC scratch parent followed by expected trash root"]
fn s7_check_wsl_undo_open_in_trash() {
    let (dir, bin) = s7_wsl_dir();
    s7_open_in_trash(&dir.0, &bin.unwrap());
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
    use crate::storage::file_ops::{run, undo, Op};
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
    assert_eq!(back.done.unwrap().files(), paths);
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
