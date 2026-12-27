use super::*;

#[test]
fn check_rejects_renamed_and_linked_program_before_network() {
    let root = TempDir::new("program_links");
    let renamed = root.join("renamed.exe");
    fs::write(&renamed, b"program").unwrap();
    let check = |path: &Path| {
        check_at(path, "http://127.0.0.1:0", "1.0.0", &mut String::new()).err()
    };
    assert_eq!(check(&renamed), Some(NAME));
    let exe = root.join(EXE);
    fs::hard_link(&renamed, &exe).unwrap();
    assert_eq!(check(&exe), Some(LOCATION));
    #[cfg(unix)]
    {
        fs::remove_file(&exe).unwrap();
        std::os::unix::fs::symlink(&renamed, &exe).unwrap();
        assert_eq!(check(&exe), Some(LOCATION));
        let other = TempDir::new("linked_parent");
        fs::write(other.join(EXE), b"other").unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&other, &alias).unwrap();
        assert_eq!(check(&alias.join(EXE)), Some(LOCATION));
    }
}

#[test]
fn install_rechecks_links_after_approval() {
    let root = TempDir::new("changed_after_check");
    let exe = root.join(EXE);
    fs::write(&exe, b"original").unwrap();
    let endpoint = serve(vec![metadata("v2.0.0", json!([asset(b"unused")]))]);
    let plan = check_at(&exe, &endpoint, "1.0.0", &mut String::new())
        .unwrap()
        .unwrap();
    let other = TempDir::new("other_program");
    fs::hard_link(&exe, other.join("outside")).unwrap();
    let path = root.join("log");
    let mut log = File::create(&path).unwrap();
    assert_eq!(
        install_logged(&plan, |_| {}, &path, &mut log, &mut Vec::new()),
        Err(LOCATION)
    );
    assert!(!root.join("install.lock").exists());
    assert_eq!(fs::read(other.join("outside")).unwrap(), b"original");
}

#[test]
fn newer_program_arriving_during_download_is_not_replaced() {
    let root = TempDir::new("concurrent_change");
    let source = TempDir::new("payload");
    let exe = root.join(EXE);
    fs::write(&exe, b"1.0.0").unwrap();
    fs::write(source.join(EXE), b"2.0.0").unwrap();
    let bytes = archive(&source, false);
    let length = bytes.len();
    let endpoint = serve(vec![
        metadata("v2.0.0", json!([asset(&bytes)])),
        (bytes, length),
    ]);
    let Some(Plan::Release(release)) =
        check_at(&exe, &endpoint, "1.0.0", &mut String::new()).unwrap()
    else {
        panic!("missing release");
    };
    let _lock = install_lock(&exe).unwrap();
    let mut log = File::create(root.join("log")).unwrap();
    let mut times = Vec::new();
    let result = install_with_version(&release, |_| {}, &mut log, &mut times, |path| {
        if path != exe {
            // An external installer does not observe the viewer lock.
            fs::write(&exe, b"3.0.0").unwrap();
        }
        Ok(fs::read_to_string(path).unwrap())
    });
    assert_eq!(result.unwrap().0, "3.0.0");
    assert_eq!(fs::read(exe).unwrap(), b"3.0.0");
    assert!(!times.iter().any(|(name, _)| *name == "swap"));
}

fn attempt_with_blocked_lock(exe: &Path) -> Result<(String, RestartTarget), &'static str> {
    let settings = TempDir::new("install_log");
    let path = settings.join("log");
    let mut log = File::create(&path).unwrap();
    let plan = Plan::Release(Release {
        exe: exe.to_owned(),
        version: "2.0.0".into(),
        url: String::new(),
        hash: String::new(),
        size: 1,
    });
    install_logged(&plan, |_| panic!("started without lock"), &path, &mut log, &mut Vec::new())
}

#[test]
fn unwritable_lock_stops_before_download() {
    let root = TempDir::new("blocked_lock");
    let exe = root.join(EXE);
    fs::write(&exe, b"original").unwrap();
    let lock = root.join("install.lock");
    // A directory also prevents opening the lock on privileged test hosts.
    fs::create_dir(&lock).unwrap();
    assert_eq!(attempt_with_blocked_lock(&exe), Err(LOCATION));
    assert!(lock.is_dir());
    assert_eq!(fs::read(exe).unwrap(), b"original");
}

#[test]
fn read_only_installation_preserves_the_viewer() {
    let root = TempDir::new("read_only_install");
    let exe = root.join(EXE);
    fs::write(&exe, b"original").unwrap();
    #[cfg(unix)]
    let protected = root.as_path();
    #[cfg(windows)]
    let protected = &root.join("install.lock");
    #[cfg(windows)]
    fs::write(protected, b"").unwrap();
    let original = fs::metadata(protected).unwrap().permissions();
    let mut read_only = original.clone();
    read_only.set_readonly(true);
    fs::set_permissions(protected, read_only).unwrap();
    // Root may write through mode bits. The directory collision test above
    // exercises the refusal path independently of the test host's privileges.
    #[cfg(unix)]
    if File::create_new(root.join("probe")).is_ok() {
        fs::set_permissions(protected, original).unwrap();
        return;
    }
    let result = attempt_with_blocked_lock(&exe);
    fs::set_permissions(protected, original).unwrap();
    assert_eq!(result, Err(LOCATION));
    assert_eq!(fs::read(exe).unwrap(), b"original");
}

#[test]
fn cleanup_skips_directory_with_a_hard_link() {
    let root = TempDir::new("staging_links");
    let other = TempDir::new("foreign_file");
    let mut log = File::create(root.join("log")).unwrap();
    let dir = root.join("update-1-2");
    fs::create_dir(&dir).unwrap();
    fs::write(other.join("outside"), b"mine").unwrap();
    fs::hard_link(other.join("outside"), dir.join(EXE)).unwrap();
    fs::write(dir.join(BACKUP), b"old").unwrap();
    cleanup::previous(&root.join(EXE), &mut log);
    assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), b"old");
    assert_eq!(fs::read(dir.join(EXE)).unwrap(), b"mine");
    assert_eq!(fs::read(other.join("outside")).unwrap(), b"mine");
}

#[test]
fn interrupted_swap_preserves_an_independent_copy() {
    let root = TempDir::new("interrupted_swap");
    let exe = root.join(EXE);
    fs::write(&exe, b"original").unwrap();
    let dir = root.join("update-3-4");
    fs::create_dir(&dir).unwrap();
    let staged = dir.join(EXE);
    let backup = dir.join(BACKUP);
    fs::write(&staged, b"new").unwrap();
    let mut log = File::create(root.join("log")).unwrap();
    // Interrupt before installed verification finishes. Lose both names involved
    // in the OS replacement and leave the next cleanup to inspect the scratch.
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        swap::replace(&exe, &staged, &backup, &mut log, |_| {
            fs::remove_file(&exe).unwrap();
            fs::remove_file(&backup).unwrap();
            panic!("interrupted replacement");
        })
    }));
    assert!(stopped.is_err());
    assert!(!exe.exists() && !backup.exists());
    cleanup::previous(&exe, &mut log);
    assert_eq!(fs::read(dir.join(RECOVERY_COPY)).unwrap(), b"original");
    assert!(dir.join(PENDING).is_file());
    let log = fs::read_to_string(root.join("log")).unwrap();
    assert!(log.contains(RECOVERY_COPY));
    assert!(!log.contains(BACKUP));
}

#[test]
fn corrupt_backup_never_replaces_the_program() {
    let root = TempDir::new("corrupt_backup");
    let exe = root.join(EXE);
    let backup = root.join(BACKUP);
    let staged = root.join("staged.exe");
    fs::write(&exe, b"original").unwrap();
    fs::write(&staged, b"new").unwrap();
    let mut log = File::create(root.join("log")).unwrap();
    let result = swap::replace(&exe, &staged, &backup, &mut log, |_| {
        fs::write(&backup, b"damaged").unwrap();
        Err(WRONG_VERSION)
    });
    assert_eq!(fs::read(exe).unwrap(), b"original");
    assert_eq!(result, Err(WRONG_VERSION));
}

#[test]
fn rollback_keeps_evidence_when_neither_backup_matches() {
    let root = TempDir::new("rollback_evidence");
    let exe = root.join(EXE);
    let dir = root.join("update-3-4");
    fs::create_dir(&dir).unwrap();
    let staged = dir.join(EXE);
    let backup = dir.join(BACKUP);
    let recovery = dir.join(RECOVERY_COPY);
    fs::write(&exe, b"original").unwrap();
    fs::write(&staged, b"new").unwrap();
    let mut log = File::create(root.join("log")).unwrap();
    let result = swap::replace(&exe, &staged, &backup, &mut log, |_| {
        fs::write(&backup, b"damaged").unwrap();
        fs::write(&recovery, b"truncated").unwrap();
        Err(WRONG_VERSION)
    });
    assert_eq!(result, Err(RECOVERY));
    cleanup::previous(&exe, &mut log);
    assert_eq!(fs::read(exe).unwrap(), b"new");
    assert_eq!(fs::read(backup).unwrap(), b"damaged");
    assert_eq!(fs::read(recovery).unwrap(), b"truncated");
    assert!(dir.join(PENDING).is_file());
}

#[test]
fn cleanup_keeps_recovery_and_unrelated_entries() {
    let root = TempDir::new("leftovers");
    let path = root.join("log");
    let mut log = File::create(&path).unwrap();
    let make = |name: &str| {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(BACKUP), b"old").unwrap();
        dir
    };
    let pending = make("update-1-2");
    fs::write(pending.join(PENDING), b"").unwrap();
    let unknown = make("update-2-3");
    fs::write(unknown.join("mine"), b"user").unwrap();
    let nested = make("update-3-4");
    fs::create_dir(nested.join(EXE)).unwrap();
    let other = make("update-01-5");
    let suffix = make("update-1-2-x");
    let stale = make("update-6-7");
    for file in [ASSET, EXE, NOTICE] {
        fs::write(stale.join(file), b"").unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&other, root.join("update-8-9")).unwrap();
        std::os::unix::fs::symlink(&path, make("update-9-10").join(EXE)).unwrap();
    }
    cleanup::previous(&root.join(EXE), &mut log);
    assert!(!stale.exists());
    for dir in [pending, unknown, nested, other, suffix] {
        assert_eq!(fs::read(dir.join(BACKUP)).unwrap(), b"old");
    }
    #[cfg(unix)]
    assert!(root.join("update-9-10").join(BACKUP).exists());
    assert!(fs::read_to_string(path)
        .unwrap()
        .contains("Keeping recovery backup"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires four public binaries and a headless sample in isolated working folder"]
fn three_updates() {
    let root = std::env::current_dir().unwrap();
    let base = root.join("local");
    assert_eq!(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()),
        base
    );
    let dir = base.join("tak_viewer/target_public/release");
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(EXE);
    fs::copy(root.join("first.exe"), &exe).unwrap();
    let package = TempDir::new("zip");
    let path = package.join("log");
    let mut log = File::create(&path).unwrap();
    let mut viewers = Vec::new();
    let mut counts = Vec::new();
    for (i, name) in ["second.exe", "lower.exe", "higher.exe"].iter().enumerate() {
        if i < 2 {
            viewers.push(
                quiet(&mut Command::new(&exe))
                    .args(["--bench", "100000", "sample.takm"])
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            thread::sleep(Duration::from_millis(600));
        }
        fs::copy(root.join(name), package.join(EXE)).unwrap();
        let new = version(&package.join(EXE)).unwrap();
        let old = version(&exe).unwrap();
        let bytes = archive(&package, false);
        let size = bytes.len();
        let endpoint = serve(vec![
            metadata(&format!("v{new}"), json!([asset(&bytes)])),
            (bytes, size),
        ]);
        let plan = check_at(&exe, &endpoint, &old, &mut String::new())
            .unwrap()
            .unwrap();
        assert_eq!(
            install_logged(&plan, |_| {}, &path, &mut log, &mut Vec::new())
                .unwrap()
                .0,
            new
        );
        assert_eq!(version(&exe).unwrap(), new);
        let count = fs::read_dir(&dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_dir())
            .count();
        println!("{old} -> {new}, running {}, folders {count}", viewers.len());
        counts.push(count);
        for viewer in &mut viewers {
            assert!(viewer.try_wait().unwrap().is_none());
        }
        if i == 1 {
            for mut viewer in viewers.drain(..) {
                viewer.kill().unwrap();
                viewer.wait().unwrap();
            }
        }
    }
    assert_eq!(counts, [1, 2, 0]);
}

#[test]
fn first_source_build_accepts_only_its_exact_cargo_twin() {
    for folder in ["target", "target_public"] {
        check_cargo_twin(folder);
    }
    // Any other build folder with the same two names is refused.
    let root = TempDir::new("other_cargo_pair");
    let release = root.join("tak_viewer/target_feature/release");
    fs::create_dir_all(release.join("deps")).unwrap();
    fs::write(release.join(EXE), b"original").unwrap();
    fs::hard_link(release.join(EXE), release.join("deps").join(EXE)).unwrap();
    assert_eq!(validate_target(&release.join(EXE)), Err(LOCATION));
}

fn check_cargo_twin(folder: &str) {
    let root = TempDir::new("public_cargo_pair");
    let release = root.join(format!("tak_viewer/{folder}/release"));
    let deps = release.join("deps");
    fs::create_dir_all(&deps).unwrap();
    let exe = release.join(EXE);
    let twin = deps.join(EXE);
    fs::write(&exe, b"original").unwrap();
    fs::hard_link(&exe, &twin).unwrap();
    assert_eq!(validate_target(&exe), Ok(()));
    let third = root.join("other");
    fs::hard_link(&exe, &third).unwrap();
    assert_eq!(validate_target(&exe), Err(LOCATION));
    fs::remove_file(&twin).unwrap();
    fs::write(&twin, b"original").unwrap();
    assert_eq!(validate_target(&exe), Err(LOCATION));
    fs::remove_file(&third).unwrap();
    fs::remove_file(&twin).unwrap();
    fs::hard_link(&exe, &twin).unwrap();
    let dir = release.join("update-2-3");
    fs::create_dir(&dir).unwrap();
    let staged = dir.join(EXE);
    fs::write(&staged, b"updated").unwrap();
    let mut log = File::create(root.join("log")).unwrap();
    swap::replace(&exe, &staged, &dir.join(BACKUP), &mut log, |_| Ok(())).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"updated");
    assert_eq!(fs::read(&twin).unwrap(), b"original");
    assert_eq!(validate_target(&exe), Ok(()));
}

/// The desktop viewer is stored before its version is published. The published one must not
/// come back over it: neither the check nor an install approved earlier may change the file.
#[test]
fn the_desktop_viewer_never_goes_back_to_an_older_published_version() {
    let root = TempDir::new("desktop_viewer");
    let release = root.join("tak_viewer/target/release");
    fs::create_dir_all(release.join("deps")).unwrap();
    let exe = release.join(EXE);
    fs::write(&exe, b"2.1.0").unwrap();
    fs::hard_link(&exe, release.join("deps").join(EXE)).unwrap();
    for (tag, newest) in [("v2.0.9", "2.0.9"), ("v2.1.0", "2.1.0"), ("v1.99.99", "1.99.99")] {
        let endpoint = serve(vec![metadata(tag, json!([asset(b"older")]))]);
        let mut seen = String::new();
        assert!(check_at(&exe, &endpoint, "2.1.0", &mut seen).unwrap().is_none(), "{tag}");
        assert_eq!(seen, newest);
    }
    // An old window is still open, a newer viewer is already in place, and the published
    // version lies between them.
    let endpoint = serve(vec![metadata("v2.0.9", json!([asset(b"older")]))]);
    let Some(Plan::Release(plan)) = check_at(&exe, &endpoint, "2.0.0", &mut String::new()).unwrap()
    else {
        panic!("missing release");
    };
    let mut log = File::create(root.join("log")).unwrap();
    let mut times = Vec::new();
    let result = install_with_version(&plan, |_| {}, &mut log, &mut times, |path| {
        Ok(fs::read_to_string(path).unwrap())
    });
    assert_eq!(result.unwrap().0, "2.1.0");
    assert_eq!(fs::read(&exe).unwrap(), b"2.1.0");
    assert!(!times.iter().any(|(name, _)| matches!(*name, "download" | "swap")));
}
