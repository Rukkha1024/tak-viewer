// Synthetic TAKM only. Stop a real save at a named boundary, then let a separate
// process finish one filesystem change before the first writer can continue.
use super::*;
use crate::test_support::{child_test, ChildGuard};
use std::fs;
use std::time::Instant;

pub(super) fn recording(f: &Fixture, path: &Path, layout: u8) {
    if layout == 1 {
        takm::write(
            &mut File::create(path).unwrap(),
            &fs::read(&f.tak).unwrap(),
            "test.tak",
            "test",
        )
        .unwrap();
    } else {
        TakmSave.save(f.request(&f.tak, path)).unwrap();
    }
}

pub(super) fn edited(source: &Path, destination: &Path, delta: f32) -> SaveRequest {
    let (input, _) = PreparedInput::read_from_path(source).unwrap();
    let mut doc = EditDocument::unloaded(source.into());
    doc.install_prepared(doc.revision(), input).unwrap();
    crate::edit::shift_first_sample(&mut doc, delta);
    SaveRequest {
        snapshot: doc.snapshot(),
        source: source.into(),
        destination: destination.into(),
        expected_source: FileVersion::capture(source).unwrap(),
        expected_destination: FileVersion::capture(destination).unwrap(),
    }
}

fn ids(path: &Path) -> Vec<u64> {
    takm::read_comments(path).unwrap().events.iter().map(|e| e.id).collect()
}

fn contents(path: &Path) -> Option<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    InPlace,
    Source,
    Target,
    Vacant,
    Temporary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Comment,
    SameSizeComment,
    Progress,
    Replace,
    Delete,
    MoveFolder,
    ReuseFolder,
}

fn moved(path: &Path) -> PathBuf {
    path.parent().unwrap().with_file_name("moved").join(path.file_name().unwrap())
}

fn other_writer(path: &Path, action: Change, before_lock: bool) {
    let before = contents(path);
    match action {
        Change::Comment => {
            let events = [event(22, "second writer".into())];
            if before_lock {
                takm::append_events(path, &events).unwrap();
            } else {
                // Simulate an unrelated program ignoring our advisory path lock.
                // Use the real journal encoder, including layout 2 member boundaries.
                let (conflict, _) = takm::append_events_locked(path, &events, None).unwrap();
                assert!(conflict.is_none());
            }
            assert_eq!(ids(path).last(), Some(&22));
        }
        Change::SameSizeComment => {
            // Layout 2 names each journal member by its hash. Encode both
            // histories independently from the same unmodified recording.
            let alternative = path.with_file_name("other.takm");
            let mut replacement = event(11, "original".into());
            replacement.text = "edited!!".into();
            takm::append_events(&alternative, &[replacement]).unwrap();
            let bytes = fs::read(alternative).unwrap();
            assert_eq!(bytes.len(), before.as_ref().unwrap().len());
            let version = FileVersion::capture(path).unwrap();
            fs::write(path, bytes).unwrap();
            assert_eq!(FileVersion::capture(path).unwrap(), version);
            assert_eq!(takm::read_comments(path).unwrap().events[0].text, "edited!!");
        }
        Change::Progress if before_lock => {
            save_progress(path, None, Some(4), None, None).unwrap();
        }
        Change::Progress | Change::Replace => {
            let other = path.with_file_name("other.takm");
            if before.is_some() {
                fs::copy(path, &other).unwrap();
            } else {
                // A late arrival at a previously vacant Save As name.
                let source = path.parent().unwrap().with_file_name("from").join("a.takm");
                fs::copy(source, &other).unwrap();
            }
            if action == Change::Progress {
                save_progress(&other, None, Some(4), None, None).unwrap();
            } else {
                let request = edited(&other, &other, 9.0);
                let snapshot = request.snapshot.clone();
                TakmSave.save(request).unwrap();
                assert_reopened_tracks(&other, &snapshot);
            }
            fs::rename(other, path).unwrap();
        }
        Change::Delete => fs::remove_file(path).unwrap(),
        Change::MoveFolder | Change::ReuseFolder => {
            let folder = path.parent().unwrap();
            fs::rename(folder, moved(path).parent().unwrap()).unwrap();
            assert!(contents(&moved(path)) == before);
            if action == Change::ReuseFolder {
                fs::create_dir(folder).unwrap();
                fs::copy(moved(path), path).unwrap();
                other_writer(path, Change::Comment, false);
            }
        }
    }
    if action == Change::Progress {
        let file = File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(tak::progress::read(&file, len, || true).unwrap().0, Some(4));
    }
    assert!(contents(path) != before, "second writer did not change the name or bytes");
}

fn writer_case(test: &str, role: Role, action: Change, stage: &str) {
    const TARGET: &str = "TAK_TEST_SECOND_WRITER_PATH";
    let before_lock = stage == "after_drain";
    if let Some(path) = std::env::var_os(TARGET) {
        other_writer(Path::new(&path), action, before_lock);
        return;
    }

    for layout in [1, 2] {
        let mut f = Fixture::new("two_writers");
        let from = f.dir.join("from");
        let to = f.dir.join("to");
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let src = from.join("a.takm");
        recording(&f, &src, layout);
        if action == Change::SameSizeComment {
            fs::copy(&src, from.join("other.takm")).unwrap();
        }
        takm::append_events(&src, &[event(11, "original".into())]).unwrap();
        let dst = if role == Role::InPlace { src.clone() } else { to.join("b.takm") };
        if !matches!(role, Role::InPlace | Role::Vacant) {
            fs::copy(&src, &dst).unwrap();
        }
        f.edit(2.0);
        let request = f.request(&src, &dst);
        let pending = [event(33, "waiting".into())];
        let mut evidence = None;
        let result = save_inner(request, &Records::File(&pending), |at| {
            if at == stage {
                assert!(evidence.is_none(), "stage fired twice");
                let path = match role {
                    Role::Source => src.clone(),
                    Role::Temporary => fs::read_dir(&to).unwrap()
                        .map(|e| e.unwrap().path())
                        .find(|p| p.to_string_lossy().ends_with(".tmp.takm")).unwrap(),
                    _ => dst.clone(),
                };
                let mut child = ChildGuard(child_test(module_path!(), test)
                    .env(TARGET, &path).spawn().unwrap());
                child.assert_one_passed();
                let paths = [src.clone(), dst.clone(), moved(&path)];
                evidence = Some(paths.map(|p| (contents(&p), p)));
            }
            Ok(())
        });
        let evidence = evidence.expect("save never reached second writer");
        if before_lock && action == Change::Comment {
            result.unwrap();
            assert_eq!(ids(&dst), [11, 22, 33]);
            assert_reopened_tracks(&dst, &f.doc.snapshot());
            continue;
        }
        for (bytes, path) in evidence {
            assert!(contents(&path) == bytes,
                "{stage} layout={layout} changed {} after second writer, saved={}",
                path.display(), result.is_ok());
        }
        assert!(result.is_err(), "{stage} layout={layout} accepted stale save");
        assert!(f.doc.is_dirty());
    }
}

macro_rules! second_writer {
    ($name:ident, $role:ident, $action:ident, $stage:literal) => {
        #[test]
        fn $name() {
            writer_case(stringify!($name), Role::$role, Change::$action, $stage);
        }
    };
}

second_writer!(save_comment_before_lock_merges, InPlace, Comment, "after_drain");
second_writer!(save_progress_before_lock, InPlace, Progress, "after_drain");
second_writer!(save_comment_at_temp_creation, InPlace, Comment, "after_create");
second_writer!(save_same_size_comment_after_write, InPlace, SameSizeComment, "after_write");
second_writer!(save_other_edit_after_validation, InPlace, Replace, "after_validate");
second_writer!(save_delete_after_backup, InPlace, Delete, "before_replace");
second_writer!(save_folder_moved, InPlace, MoveFolder, "after_validate");
second_writer!(save_folder_name_reused, InPlace, ReuseFolder, "after_validate");
second_writer!(save_as_late_source_comment, Source, Comment, "before_replace");
second_writer!(save_as_late_source_progress, Source, Progress, "before_replace");
second_writer!(save_as_late_source_edit, Source, Replace, "before_replace");
second_writer!(save_as_late_source_delete, Source, Delete, "before_replace");
second_writer!(save_as_late_source_folder_moved, Source, MoveFolder, "before_replace");
second_writer!(save_as_target_comment_during_write, Target, Comment, "during_write");
second_writer!(save_as_target_progress_before_sync, Target, Progress, "before_sync");
second_writer!(save_as_target_edit_after_backup, Target, Replace, "before_replace");
second_writer!(save_as_target_delete_after_backup, Target, Delete, "before_replace");
second_writer!(save_as_target_folder_moved, Target, MoveFolder, "after_validate");
second_writer!(save_as_new_name_claimed, Vacant, Replace, "after_create");
second_writer!(save_as_validated_temp_replaced, Temporary, Replace, "before_replace");
second_writer!(save_as_validated_temp_comment, Temporary, Comment, "before_replace");

// Only a child running this test arms the pause. In particular, archives made
// while preparing fixtures or running unrelated tests must never signal it.
thread_local! {
    static PAUSE: std::cell::RefCell<Option<(String, PathBuf)>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn archive_stage(stage: &str) {
    PAUSE.with_borrow(|pause| {
        if let Some((at, ready)) = pause {
            if at == stage {
                File::create(ready).unwrap();
                loop { std::thread::park(); }
            }
        }
    });
}

fn write_pending(request: SaveRequest) {
    let pending = [event(33, "pending at save".into())];
    save_inner(request, &Records::File(&pending), |at| {
        archive_stage(at);
        Ok(())
    }).unwrap();
    archive_stage("returned");
}

fn kill_at(src: &Path, dst: &Path, at: &str) {
    let ready = src.with_file_name("ready");
    let mut child = ChildGuard(child_test(module_path!(), "save_process_kill_keeps_whole_file")
        .env("TAK_TEST_KILL_SOURCE", src)
        .env("TAK_TEST_KILL_TARGET", dst)
        .env("TAK_TEST_KILL_STAGE", at)
        .spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready.is_file() {
        if let Some(status) = child.try_wait().unwrap() {
            let mut stderr = String::new();
            child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
            panic!("save child exited before {at}: {status} {stderr}");
        }
        assert!(Instant::now() < deadline, "child never signalled {at}");
        std::thread::sleep(Duration::from_millis(5));
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success(), "save returned before kill at {at}");
}

// One successful control supplies exact new bytes. The killed process cannot
// unwind Temp or use rollback. No comparison depends on a delay or a file size.
fn kill_matrix(layout: u8, role: Role) {
    let f = Fixture::new("kill_save");
    let template = f.dir.join("original.takm");
    recording(&f, &template, layout);
    takm::append_events(&template, &[event(11, "original".into())]).unwrap();
    let original = fs::read(&template).unwrap();
    let prepare = |name: &str| {
        let dir = f.dir.join(name);
        fs::create_dir(&dir).unwrap();
        let src = dir.join("a.takm");
        fs::write(&src, &original).unwrap();
        let dst = if role == Role::InPlace { src.clone() } else { dir.join("b.takm") };
        if role == Role::Target {
            fs::copy(&src, &dst).unwrap();
            takm::append_events(&dst, &[event(44, "old destination".into())]).unwrap();
        }
        (src, dst)
    };
    let (source, target) = prepare("control");
    let before = contents(&target);
    let request = edited(&source, &target, 2.0);
    let expected = request.snapshot.clone();
    write_pending(request);
    let after = fs::read(&target).unwrap();
    assert!(before.as_ref() != Some(&after));
    assert_eq!(ids(&target), [11, 33]);
    assert_reopened_tracks(&target, &expected);

    for stage in [
        "after_drain", "after_locks", "before_write", "after_create", "during_write",
        "archive_header", "archive_seal", "before_sync", "after_write", "after_validate",
        "before_replace", "after_replace", "returned",
    ] {
        if layout == 1 && role == Role::InPlace && stage.starts_with("archive_") {
            continue;
        }
        let (src, dst) = prepare(stage);
        kill_at(&src, &dst, stage);
        if src != dst {
            assert!(fs::read(&src).unwrap() == original, "Save As changed source at {stage}");
        }
        let published = matches!(stage, "after_replace" | "returned");
        let wanted = if published { Some(&after) } else { before.as_ref() };
        assert!(contents(&dst).as_ref() == wanted,
            "wrong file after process kill: layout={layout} stage={stage} path={}", dst.display());
        if wanted.is_some() {
            takm::verify_fixed(&dst).unwrap();
            if published {
                assert_eq!(ids(&dst), [11, 33]);
                assert_reopened_tracks(&dst, &expected);
            } else {
                assert_reopened_tracks(&dst, &f.doc.snapshot());
            }
        }
    }
}

#[test]
fn save_process_kill_keeps_whole_file() {
    if let Some(src) = std::env::var_os("TAK_TEST_KILL_SOURCE") {
        let src = PathBuf::from(src);
        let dst = PathBuf::from(std::env::var_os("TAK_TEST_KILL_TARGET").unwrap());
        let stage = std::env::var("TAK_TEST_KILL_STAGE").unwrap();
        let request = edited(&src, &dst, 2.0);
        PAUSE.set(Some((stage, src.with_file_name("ready"))));
        write_pending(request);
        panic!("missed requested save stage");
    }
    kill_matrix(1, Role::InPlace);
    kill_matrix(2, Role::InPlace);
    kill_matrix(1, Role::Vacant);
    kill_matrix(2, Role::Target);
}

#[test]
fn save_v3_lost_storage_and_clock_jump() {
    for layout in [1, 2] {
        let f = Fixture::new("storage_loss");
        let path = fixture_file(&f, "source.takm", layout);
        takm::append_events(&path, &[event(11, "original".into())]).unwrap();
        let before = fs::read(&path).unwrap();
        for (stage, kind) in [
            ("before_write", std::io::ErrorKind::ReadOnlyFilesystem),
            ("during_write", std::io::ErrorKind::StorageFull),
            ("before_sync", std::io::ErrorKind::NotConnected),
            ("after_replace", std::io::ErrorKind::StorageFull),
        ] {
            let mut fired = false;
            let request = edited(&path, &path, 2.);
            let result = save_inner(request, &Records::File(&[]), |at| {
                if at != stage { return Ok(()); }
                fired = true;
                #[cfg(target_os = "linux")]
                if kind == std::io::ErrorKind::StorageFull {
                    let full = OpenOptions::new().write(true).open("/dev/full").unwrap()
                        .write_all(&[1]).unwrap_err();
                    assert_eq!(full.kind(), kind);
                    return Err(error(full));
                }
                Err(error(std::io::Error::from(kind)))
            });
            assert!(fired && result.is_err(), "missed {stage}");
            assert!(fs::read(&path).unwrap() == before);
            assert_reopened_tracks(&path, &f.doc.snapshot());
            assert_eq!(ids(&path), [11]);
        }
        // A clock step changes no bytes. Never let an old timestamp hide a new Comment.
        let request = edited(&path, &path, 2.);
        let past = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let mut expected = vec![];
        let result = save_inner(request, &Records::File(&[]), |at| {
            if at == "before_replace" {
                other_writer(&path, Change::Comment, false);
                File::options().write(true).open(&path).unwrap().set_modified(past).unwrap();
                expected = fs::read(&path).unwrap();
            }
            Ok(())
        });
        assert!(result.is_err() && !expected.is_empty());
        assert!(fs::read(&path).unwrap() == expected);
        assert_eq!(ids(&path), [11, 22]);
    }
}

#[cfg(windows)]
#[test]
fn save_v3_windows_sharing_violation_preserves_old_file() {
    use std::os::windows::fs::OpenOptionsExt;
    for layout in [1, 2] {
        let f = Fixture::new("scanner");
        let path = fixture_file(&f, "source.takm", layout);
        let request = edited(&path, &path, 2.);
        let before = fs::read(&path).unwrap();
        let mut scanner = None;
        let result = save_inner(request.clone(), &Records::File(&[]), |at| {
            if at == "before_replace" {
                // Share read and write, deny delete as a scanner can do.
                scanner = Some(OpenOptions::new().read(true).share_mode(3).open(&path).unwrap());
            }
            Ok(())
        });
        assert!(scanner.is_some() && result.is_err(), "{result:?}");
        assert!(fs::read(&path).unwrap() == before);
        drop(scanner);
        TakmSave.save(request.clone()).unwrap();
        assert_reopened_tracks(&path, &request.snapshot);
    }
}

#[test]
fn save_v3_two_processes_one_winner() {
    const TARGET: &str = "TAK_TEST_TWO_SAVES";
    if let Some(path) = std::env::var_os(TARGET) {
        let path = PathBuf::from(path);
        let request = edited(&path, &path, 7.);
        fs::write(path.with_extension("ready"), []).unwrap();
        let started = Instant::now();
        while !path.with_extension("go").exists() {
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(2));
        }
        match TakmSave.save(request) {
            Err(error) => assert_eq!(error, conflict()),
            Ok(_) => fs::write(path.with_extension("child"), []).unwrap(),
        }
        return;
    }
    for layout in [1, 2] {
        let f = Fixture::new("save_race");
        let path = fixture_file(&f, "source.takm", layout);
        takm::append_events(&path, &[event(11, "original".into())]).unwrap();
        let first = edited(&path, &path, 3.);
        let second = edited(&path, &path, 7.);
        let mut child = ChildGuard(child_test(module_path!(), "save_v3_two_processes_one_winner")
            .env(TARGET, &path).spawn().unwrap());
        let started = Instant::now();
        while !path.with_extension("ready").exists() {
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(2));
        }
        fs::write(path.with_extension("go"), []).unwrap();
        let result = TakmSave.save(first.clone());
        child.assert_one_passed();
        let won = result.is_ok();
        assert_ne!(won, path.with_extension("child").exists());
        if !won { assert_eq!(result.unwrap_err(), conflict()); }
        assert_reopened_tracks(&path, if won { &first.snapshot } else { &second.snapshot });
        assert_eq!(ids(&path), [11]);
    }
}

#[test]
#[ignore = "500 MB synthetic layout 1, opt-in for the memory and disk cost"]
fn save_v3_large_500_mb() {
    let f = Fixture::new("large_save");
    let path = f.dir.join("large.takm");
    let mut input = source_data(&f.tak).unwrap();
    input.streams.push(SourceStream { name: "Extra.dat".into(), index: 100, bytes: vec![0x56; 500_000_000] });
    write_takm(&mut File::create(&path).unwrap(), &mut input, &mut |_| Ok(())).unwrap();
    drop(input);
    let request = edited(&path, &path, 2.);
    let expected = request.snapshot.clone();
    let outcome = TakmSave.save(request).unwrap();
    assert!(outcome.fixed_len >= 500_000_000);
    assert_reopened_tracks(&path, &expected);
    let image = source_data(&path).unwrap();
    let extra = &image.streams.last().unwrap().bytes;
    assert!(extra.len() == 500_000_000 && extra.iter().all(|&b| b == 0x56));
    println!("checked {} fixed bytes", outcome.fixed_len);
}
