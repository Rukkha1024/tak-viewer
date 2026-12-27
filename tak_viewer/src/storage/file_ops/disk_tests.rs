use super::*;
use std::fs;
use tak_core::test_support::TempDir;

thread_local! {
    static RECORD_FAILURE: std::cell::Cell<Option<std::io::ErrorKind>> = const { std::cell::Cell::new(None) };
}

pub(super) fn record_written(path: &Path) -> std::io::Result<()> {
    if let Some(error) = RECORD_FAILURE.take() { return Err(error.into()); }
    if let Some(parent) = std::env::var_os("S7_RECORD_CHILD") {
        if path.starts_with(parent) { std::process::exit(47); }
    }
    Ok(())
}

#[test]
fn s7_check_record_write_failures() {
    use std::io::ErrorKind::{NotConnected, ReadOnlyFilesystem, StorageFull};
    let dir = TempDir::new("record_failure");
    let p = dir.join("safe.c3d");
    fs::write(&p, b"original").unwrap();
    for error in [NotConnected, ReadOnlyFilesystem, StorageFull] {
        RECORD_FAILURE.set(Some(error));
        assert!(trash::put_home(&p, &dir, "/safe.c3d").is_err());
        assert_eq!(fs::read(&p).unwrap(), b"original");
        let root = dir.join(".local/share/Trash");
        for sub in ["files", "info"] { assert_eq!(fs::read_dir(root.join(sub)).unwrap().count(), 0); }
        eprintln!("S7_RECORD error={error:?} source_intact=true");
    }
}

#[test]
fn s7_check_exit_between_record_and_move() {
    if let Some(dir) = std::env::var_os("S7_RECORD_CHILD") {
        let dir = PathBuf::from(dir);
        let _ = trash::put_home(&dir.join("safe.c3d"), &dir, "/safe.c3d");
        panic!("did not reach receipt");
    }
    let dir = TempDir::new("record_interrupt");
    let p = dir.join("safe.c3d");
    fs::write(&p, b"original").unwrap();
    let child = tak_core::test_support::child_test(module_path!(), "s7_check_exit_between_record_and_move")
        .env("S7_RECORD_CHILD", dir.canonicalize().unwrap()).output().unwrap();
    assert_eq!(child.status.code(), Some(47), "{child:?}");
    assert_eq!(fs::read(&p).unwrap(), b"original");
    let root = dir.join(".local/share/Trash");
    assert!(root.join("info/safe.c3d.trashinfo").is_file());
    assert!(!root.join("files/safe.c3d").exists());
    let item = trash::put_home(&p, &dir, "/safe.c3d").unwrap();
    assert!(root.join("files/safe.2.c3d").is_file());
    trash::restore(&item).unwrap();
    assert_eq!(fs::read(p).unwrap(), b"original");
}

#[test]
fn s7_check_empty_or_edited_record_keeps_payload() {
    let dir = TempDir::new("record_cleanup");
    let p = dir.join("safe.takm");
    fs::write(&p, b"original").unwrap();
    let item = trash::put_home(&p, &dir, "/safe.takm").unwrap();
    let root = dir.join(".local/share/Trash");
    let info = root.join("info/safe.takm.trashinfo");
    let file = root.join("files/safe.takm");
    let record = fs::read_to_string(&info).unwrap();
    fs::write(&info, record.replace("safe", "else")).unwrap();
    assert!(trash::restore(&item).is_err() && !p.exists());
    fs::remove_file(info).unwrap();
    assert!(trash::restore(&item).is_err() && !p.exists());
    assert_eq!(fs::read(&file).unwrap(), b"original");
    fs::remove_file(file).unwrap();
    assert!(trash::restore(&item).is_err() && !p.exists());
}

#[test]
fn s7_check_undo_rename_leaves_a_newcomer() {
    let dir = TempDir::new("rename");
    let p = dir.join("start.c3d");
    fs::write(&p, b"original").unwrap();
    let done = run(&Op::Rename { from: p.clone(), name: "end".into() }).done.unwrap();
    let end = dir.join("end.c3d");
    fs::rename(&end, dir.join("saved")).unwrap();
    fs::write(&end, b"not mine").unwrap();
    assert!(undo(&done).done.is_none());
    assert!(!p.exists() && fs::read(end).unwrap() == b"not mine");
}

#[cfg(unix)]
#[test]
fn s7_check_undo_rename_keeps_dangling_link() {
    let dir = TempDir::new("rename_link");
    let p = dir.join("start.c3d");
    fs::write(&p, b"original").unwrap();
    let done = run(&Op::Rename { from: p.clone(), name: "end".into() }).done.unwrap();
    std::os::unix::fs::symlink("absent", &p).unwrap();
    assert!(undo(&done).done.is_none() && p.is_symlink());
    assert_eq!(fs::read(dir.join("end.c3d")).unwrap(), b"original");
}

#[test]
fn s7_check_changed_payload_stays_in_trash() {
    let dir = TempDir::new("changed");
    let original = dir.join("trial.takm");
    fs::write(&original, b"mine").unwrap();
    let item = trash::put_home(&original, &dir, "/trial.takm").unwrap();
    let file = match &item.place {
        trash::Place::Home { file, .. } => file,
        #[cfg(any(windows, target_os = "macos"))]
        _ => unreachable!(),
    };
    fs::write(file, b"changed in place").unwrap();
    assert!(trash::restore(&item).is_err() && !original.exists());
    assert_eq!(fs::read(file).unwrap(), b"changed in place");
}

#[test]
fn s7_check_redo_refuses_a_replacement() {
    let dir = TempDir::new("replaced");
    let p = dir.join("again.c3d");
    fs::write(&p, b"mine").unwrap();
    let item = trash::put_home(&p, &dir, "/again.c3d").unwrap();
    let restored = undo(&Done::Trashed(vec![item])).done.unwrap();
    fs::rename(&p, dir.join("saved")).unwrap();
    fs::write(&p, b"new!").unwrap();
    let result = undo(&restored);
    if let Some(done) = &result.done { undo(done); }
    assert!(result.done.is_none() && !result.skipped.is_empty(), "{result:?}");
    assert_eq!(fs::read(p).unwrap(), b"new!");
}

#[cfg(windows)]
#[test]
#[ignore = "Use the synthetic UNC tree built by the local WSL probe"]
fn s7_check_wsl_protected() {
    let dir = std::env::args_os().skip(1).map(PathBuf::from).find(|p| p.is_absolute()).unwrap();
    let paths = ["keep.TAK", r"input\keep.c3d", "hard.takm", r"alias\keep.c3d", "link.takm"]
        .map(|name| dir.join(name));
    let before = paths.each_ref().map(|p| fs::read(p).map_err(|e| e.kind()));
    for bytes in &before[..3] { assert_eq!(bytes.as_deref().unwrap(), b"S7 synthetic"); }
    eprintln!("S7_ALIAS_READ folder={:?} file={:?}", before[3], before[4]);
    let result = run(&Op::Trash { paths: paths.to_vec() });
    eprintln!("S7_PROTECTED {result:?}");
    if let Some(done) = &result.done { undo(done); }
    assert!(result.done.is_none() && result.skipped.len() == paths.len());
    assert_eq!(paths.each_ref().map(|p| fs::read(p).map_err(|e| e.kind())), before);
}

#[cfg(unix)]
#[test]
fn s7_check_undo_refuses_redirected_parent() {
    let dir = TempDir::new("changed_parent");
    let (folder, other) = (dir.join("before"), dir.join("after"));
    for p in [&folder, &other] { fs::create_dir(p).unwrap(); }
    let via = dir.join("alias");
    std::os::unix::fs::symlink(&folder, &via).unwrap();
    let p = via.join("trial.c3d");
    fs::write(&p, b"before").unwrap();
    let item = trash::put_home(&p, &dir, "/before/trial.c3d").unwrap();
    fs::remove_file(&via).unwrap();
    std::os::unix::fs::symlink(&other, &via).unwrap();
    assert!(trash::restore(&item).is_err() && !p.exists(), "restored into a different folder");
    fs::remove_file(&via).unwrap();
    std::os::unix::fs::symlink(&folder, &via).unwrap();
    trash::restore(&item).unwrap();
    assert_eq!(fs::read(p).unwrap(), b"before");
}

#[test]
fn s7_check_protected_aliases() {
    let dir = TempDir::new("protected_aliases");
    fs::create_dir(dir.join("apps")).unwrap();
    fs::create_dir(dir.join("input")).unwrap();
    for name in ["AGENTS.md", "apps/AGENTS.md", "input/data.c3d", "keep.TaK"] {
        fs::write(dir.join(name), b"protected").unwrap();
    }
    let mut paths = vec![dir.join("input/./data.c3d"), dir.join("keep.TaK")];
    for (source, name) in [("keep.TaK", "raw"), ("input/data.c3d", "input_file")] {
        let hard = dir.join(format!("{name}.takm"));
        fs::hard_link(dir.join(source), &hard).unwrap();
        paths.push(hard);
        #[cfg(unix)]
        {
            let link = dir.join(format!("{name}.c3d"));
            std::os::unix::fs::symlink(source, &link).unwrap();
            paths.push(link);
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("input", dir.join("alias")).unwrap();
        paths.push(dir.join("alias/data.c3d"));
    }
    let result = run(&Op::Trash { paths: paths.clone() });
    if let Some(done) = &result.done { undo(done); }
    assert!(result.done.is_none(), "{result:?}");
    for p in paths { assert_eq!(fs::read(p).unwrap(), b"protected"); }
}

#[test]
fn s7_check_long_and_escaped_names() {
    let dir = TempDir::new("names");
    let mut names = vec!["한 글 100%.c3d".to_owned(), format!("{}.takm", "a".repeat(250))];
    if cfg!(unix) { names.push("line\nbreak.takm".to_owned()); }
    for name in names {
        let p = dir.join(&name);
        fs::write(&p, name.as_bytes()).unwrap();
        let item = trash::put_home(&p, &dir, &name).unwrap();
        let receipt = match &item.place {
            trash::Place::Home { receipt, .. } => receipt,
            #[cfg(any(windows, target_os = "macos"))]
            _ => unreachable!(),
        };
        assert_eq!(receipt.lines().nth(1).unwrap(), format!("Path={}", trash::encode_for_test(&name)));
        assert!(!receipt.contains('한') && !receipt.contains("100%.") && !receipt.contains("line\nbreak"));
        trash::restore(&item).unwrap();
        assert_eq!(fs::read(p).unwrap(), name.as_bytes());
    }
}

#[test]
fn s7_check_concurrent_claims_and_abandoned_record() {
    let dir = TempDir::new("concurrent");
    let paths = ["a", "b"].map(|d| {
        fs::create_dir(dir.join(d)).unwrap();
        let p = dir.join(d).join("same.c3d");
        fs::write(&p, d).unwrap();
        p
    });
    // A closed worker wrote the receipt but never renamed its file.
    let info = freedesktop::test_home(&dir).unwrap().join("info/same.c3d.trashinfo");
    let old = b"[Trash Info]\nPath=a/same.c3d\nDeletionDate=2026-01-01T00:00:00\n";
    fs::write(&info, old).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let items = std::thread::scope(|s| {
        let handles = paths.each_ref().map(|p| s.spawn(|| {
            barrier.wait();
            trash::put_home(p, &dir, "same.c3d").unwrap()
        }));
        handles.map(|h| h.join().unwrap())
    });
    assert_eq!(fs::read(info).unwrap(), old);
    for (item, original) in items.iter().zip(["a", "b"]) {
        trash::restore(item).unwrap();
        assert_eq!(fs::read(&item.original).unwrap(), original.as_bytes());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn s7_check_link_across_mounts_and_second_mount_root() {
    let outer = TempDir::new("outside");
    let actual = TempDir::new_in(Path::new("/dev/shm"), "s7_bind");
    let second = actual.join("mount 2");
    fs::create_dir(&second).unwrap();
    std::os::unix::fs::symlink(&second, outer.join("alias")).unwrap();
    let via = outer.join("alias/data.c3d");
    fs::write(&via, b"other mount").unwrap();
    let (mut batch, uid) = freedesktop::Batch::fixture(&second);
    let item = trash::put_in(&via, &mut batch).unwrap();
    let trash::Place::Home { file, receipt, .. } = &item.place;
    assert_eq!(file, &second.join(format!(".Trash-{uid}/files/data.c3d")));
    assert_eq!(receipt.lines().nth(1), Some("Path=data.c3d"));
    trash::restore(&item).unwrap();
    assert_eq!(fs::read(&via).unwrap(), b"other mount");
}

#[cfg(any(windows, target_os = "linux"))]
fn unavailable(top: &Path) {
    let (mut batch, uid) = freedesktop::Batch::fixture(top);
    let path = top.join("refused.c3d");
    fs::write(&path, b"keep this file").unwrap();
    let blocked = top.join(format!(".Trash-{uid}"));
    fs::write(&blocked, b"occupied").unwrap();
    let error = trash::put_in(&path, &mut batch).unwrap_err();
    assert_eq!(error, trash::NO_TRASH);
    assert_eq!(fs::read(&path).unwrap(), b"keep this file");
    assert_eq!(fs::read(&blocked).unwrap(), b"occupied");
    eprintln!("S7_BLOCKED simulated_mount={top:?} no_move=true bytes_equal=true message={error}");
}

#[cfg(windows)]
#[test]
#[ignore = "Pass a synthetic WSL parent. Block the private trash name in a fresh child."]
fn s7_probe_no_trash() {
    let parent = std::env::args_os().skip(1).map(PathBuf::from).find(|p| p.is_absolute()).unwrap();
    unavailable(&TempDir::new_in(&parent, "s7_blocked"));
}

#[cfg(target_os = "linux")]
#[test]
fn s7_no_trash_keeps_the_file() {
    unavailable(&TempDir::new("s7_blocked"));
}

#[cfg(target_os = "linux")]
#[test]
fn s7_sticky_shared_or_safe_private_trash_only() {
    use std::os::unix::fs::{symlink, DirBuilderExt};
    for kind in ["sticky", "normal", "link", "private-link", "unsafe-mode"] {
        let dir = TempDir::new("s7_mount");
        let (mut batch, uid) = freedesktop::Batch::fixture(&dir);
        let shared = dir.join(".Trash");
        let private = dir.join(format!(".Trash-{uid}"));
        let other = dir.join("other");
        fs::create_dir(&other).unwrap();
        match kind {
            "sticky" => fs::DirBuilder::new().mode(0o1700).create(&shared).unwrap(),
            "normal" => fs::create_dir(&shared).unwrap(),
            "link" => symlink(&other, &shared).unwrap(),
            "private-link" => symlink(&other, &private).unwrap(),
            _ => fs::create_dir(&private).unwrap(),
        }
        let file = dir.join("a.takm");
        fs::write(&file, b"before").unwrap();
        let result = trash::put_in(&file, &mut batch);
        if kind == "private-link" || kind == "unsafe-mode" && {
            use std::os::unix::fs::MetadataExt;
            private.metadata().unwrap().mode() & 0o077 != 0
        } {
            assert_eq!(result.unwrap_err(), trash::NO_TRASH);
        } else {
            let root = if kind == "sticky" { shared.join(uid.to_string()) } else { private };
            let item = result.unwrap();
            assert_eq!(fs::read(root.join("files/a.takm")).unwrap(), b"before");
            trash::restore(&item).unwrap();
        }
        assert_eq!(fs::read(file).unwrap(), b"before");
        assert_eq!(fs::read_dir(other).unwrap().count(), 0);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn s7_reused_mount_slot_does_not_restore_a_different_file() {
    let dir = TempDir::new("s7_slot");
    let (mut batch, _) = freedesktop::Batch::fixture(&dir);
    let path = dir.join("same.takm");
    let mut put = |data: &[u8]| {
        fs::write(&path, data).unwrap();
        trash::put_in(&path, &mut batch).unwrap()
    };
    let first = put(b"one");
    let second = put(b"two");
    let trash::Place::Home { file, info, .. } = &first.place;
    fs::remove_file(file).unwrap();
    fs::remove_file(info).unwrap();
    assert!(trash::restore(&first).is_err());
    let third = put(b"three");
    assert_eq!(fs::read(file).unwrap(), b"three");
    assert!(trash::restore(&first).is_err() && !path.exists());
    trash::restore(&second).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"two");
    assert!(trash::restore(&third).is_err());
    fs::remove_file(&path).unwrap();
    trash::restore(&third).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"three");
}

#[cfg(target_os = "linux")]
#[test]
fn s7_disk_batch_retry_and_redo() {
    use std::os::unix::fs::MetadataExt;
    let top = Path::new("/dev/shm");
    let dir = TempDir::new_in(top, "S7_disk_trash");
    let sub = dir.join("한 글");
    fs::create_dir(&sub).unwrap();
    let a = sub.join(format!("{}-a.c3d", name_of(&dir)));
    let b = dir.join(format!("{}-b.takm", name_of(&dir)));
    fs::write(&a, b"original c3d").unwrap();
    fs::write(&b, b"original takm").unwrap();
    let deleted = run(&Op::Trash { paths: vec![a.clone(), b.clone(), dir.join("missing.c3d")] });
    assert_eq!(deleted.skipped.len(), 1, "{deleted:?}");
    let Some(Done::Trashed(items)) = &deleted.done else { panic!("{deleted:?}") };
    assert_eq!(items.len(), 2);
    let uid = dir.metadata().unwrap().uid();
    for item in items {
        let trash::Place::Home { file, info, .. } = &item.place;
        let root = file.parent().unwrap().parent().unwrap();
        assert!(root == top.join(format!(".Trash-{uid}")) || root == top.join(format!(".Trash/{uid}")));
        for folder in [root, file.parent().unwrap(), info.parent().unwrap()] {
            let meta = folder.symlink_metadata().unwrap();
            assert!(meta.is_dir() && meta.uid() == uid && meta.mode() & 0o777 == 0o700);
        }
        let relative = item.original.strip_prefix(top).unwrap().to_str().unwrap();
        let record = fs::read_to_string(info).unwrap();
        assert_eq!(record.lines().nth(1).unwrap(), format!("Path={}", trash::encode_for_test(relative)));
        assert!(!item.original.exists());
        eprintln!("S7_DISK file={file:?} path={relative} bytes={:?}", fs::read(file).unwrap());
    }
    fs::remove_dir(&sub).unwrap();
    let back = undo(deleted.done.as_ref().unwrap());
    assert_eq!(back.retry.len(), 1);
    assert_eq!(fs::read(&b).unwrap(), b"original takm");
    fs::create_dir(&sub).unwrap();
    fs::write(&a, b"occupied").unwrap();
    let retry = Done::Trashed(back.retry);
    assert_eq!(undo(&retry).retry.len(), 1);
    assert_eq!(fs::read(&a).unwrap(), b"occupied");
    fs::remove_file(&a).unwrap();
    let again = undo(&undo(&retry).done.unwrap());
    assert!(!a.exists());
    assert!(undo(&again.done.unwrap()).skipped.is_empty());
    assert_eq!(fs::read(&a).unwrap(), b"original c3d");
    eprintln!("S7_RESTORED both_equal=true occupied=true missing_parent=true redo=true");
}

#[cfg(unix)]
#[test]
fn s7_refuse_linked_trash_before_writing_or_restoring() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("s7_link");
    let path = dir.join("only.takm");
    fs::write(&path, b"intact").unwrap();
    let target = dir.join("other");
    fs::create_dir(&target).unwrap();
    let local = dir.join(".local");
    symlink(&target, &local).unwrap();
    let put = || trash::put_home(&path, &dir, "/home/user/only.takm");
    assert!(put().is_err() && path.exists() && !target.join("share").exists());
    fs::remove_file(&local).unwrap();
    let item = put().unwrap();
    let files = local.join("share/Trash/files");
    let swapped = dir.join("swapped");
    fs::rename(&files, &swapped).unwrap();
    symlink(&swapped, &files).unwrap();
    assert!(trash::restore(&item).is_err() && !path.exists());
    fs::remove_file(&files).unwrap();
    fs::rename(swapped, files).unwrap();
    trash::restore(&item).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"intact");
}

#[test]
fn s7_home_or_drive_round_trip() {
    fs::create_dir_all(tests::test_base()).unwrap();
    let dir = TempDir::new_in(&tests::test_base(), "s7_home");
    let path = dir.join(format!("{}.takm", name_of(&dir)));
    fs::write(&path, b"test bytes").unwrap();
    let item = trash::put(&path).unwrap();
    assert!(!path.exists());
    eprintln!("S7_NATIVE original={path:?} trash={:?}", item.place);
    #[cfg(windows)]
    assert!(matches!(&item.place, trash::Place::System { id, .. } if fs::read(id).unwrap() == b"test bytes"));
    #[cfg(target_os = "linux")]
    assert!(matches!(&item.place, trash::Place::Home { info, .. } if fs::read_to_string(info).unwrap().contains("Path=/")));
    trash::restore(&item).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"test bytes");
    eprintln!("S7_NATIVE restored=true bytes_equal=true");
}
