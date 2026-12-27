use super::*;

// Exercise the real transfer, validation and swap on every host. Only the
// version probe is simulated, so no live viewer or second build is needed.
fn approved(exe: &Path, offer: serde_json::Value, replies: Vec<(Vec<u8>, usize)>) -> Release {
    fs::write(exe, b"old").unwrap();
    let mut responses = vec![metadata("v1.10.0", json!([offer]))];
    responses.extend(replies);
    let endpoint = serve(responses);
    let Some(Plan::Release(release)) =
        check_at(exe, &endpoint, "1.9.9", &mut String::new()).unwrap()
    else {
        panic!("missing release");
    };
    assert_eq!(release.url, format!("{endpoint}/{ASSET}"));
    release
}

fn attempt(
    release: &Release,
    installed: &str,
    staged: &str,
) -> (Result<String, &'static str>, &'static str) {
    let exe = &release.exe;
    let mut log = File::create(exe.with_file_name("log")).unwrap();
    let mut times = Vec::new();
    let _lock = install_lock(exe).unwrap();
    let result = install_with_version(
        release,
        |s| assert_eq!(s, STEP),
        &mut log,
        &mut times,
        |path| match fs::read(path).unwrap().as_slice() {
            b"old" => Ok(installed.into()),
            b"new" => Ok(staged.into()),
            _ => panic!("unexpected version probe"),
        },
    )
    .map(|(version, _)| version);
    let swapped = times.iter().any(|(name, _)| *name == "swap");
    let changed = result.as_deref() == Ok(release.version.as_str()) && installed != release.version;
    assert_eq!(swapped, changed);
    assert_eq!(fs::read(exe).unwrap(), if changed { b"new" } else { b"old" });
    assert!(!fs::read_dir(exe.parent().unwrap())
        .unwrap()
        .any(|entry| entry.unwrap().path().is_dir()));
    (result, times.last().unwrap().0)
}

#[test]
fn retry_rechecks_partial_and_same_size_foreign_downloads_before_unpacking() {
    let root = TempDir::new("retry");
    let source = TempDir::new("payload");
    fs::write(source.join(EXE), b"new").unwrap();
    let bytes = archive(&source, false);
    let len = bytes.len();
    let mut foreign = bytes.clone();
    foreign[0] ^= 1;
    let release = approved(
        &root.join(EXE),
        asset(&bytes),
        vec![
            (bytes[..len / 2].to_vec(), len),
            (foreign, len),
            (bytes, len),
        ],
    );
    let retry = || attempt(&release, "1.9.9", "1.10.0");
    assert_eq!(retry(), (Err(NETWORK), "installed-before"));
    assert_eq!(retry(), (Err(PACKAGE), "download"));
    assert_eq!(retry(), (Ok("1.10.0".into()), "installed-version"));
}

#[test]
fn valid_archive_still_needs_approved_size_digest_and_version() {
    let root = TempDir::new("approved");
    let source = TempDir::new("payload");
    fs::write(source.join(EXE), b"new").unwrap();
    let bytes = archive(&source, false);
    let run = |offer, staged: &str| {
        let release = approved(&root.join(EXE), offer, vec![(bytes.clone(), bytes.len())]);
        attempt(&release, "1.9.9", staged)
    };
    let mut wrong = asset(&bytes);
    wrong["size"] = json!(bytes.len() + 1);
    assert_eq!(run(wrong, "1.10.0"), (Err(PACKAGE), "download"));
    let mut wrong = asset(&bytes);
    wrong["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
    assert_eq!(run(wrong, "1.10.0"), (Err(PACKAGE), "download"));
    assert_eq!(run(asset(&bytes), "1.9.8"), (Err(WRONG_VERSION), "unpack"));
}

#[test]
fn stale_approval_cannot_downgrade_a_newer_installation() {
    let root = TempDir::new("stale");
    let release = approved(&root.join(EXE), asset(b"unused"), Vec::new());
    for installed in ["1.10.0", "1.11.0"] {
        assert_eq!(
            attempt(&release, installed, "1.10.0"),
            (Ok(installed.into()), "installed-before")
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires publisher zip and lower viewer in isolated working folder"]
fn publisher_zip() {
    let root = std::env::current_dir().unwrap();
    let local = root.join("local");
    assert_eq!(std::env::var_os("LOCALAPPDATA").unwrap(), local.as_os_str());
    let bytes = fs::read(root.join(ASSET)).unwrap();
    let old = version(&root.join("lower.exe")).unwrap();
    let new = crate::platform::version::VERSION;
    let install = local.join("tak_viewer/target_public/release");
    for dir in [install.clone(), root.join("Unpacked Viewer")] {
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(EXE);
        fs::copy(root.join("lower.exe"), &exe).unwrap();
        let mut running = quiet(&mut Command::new(&exe))
            .args(["--bench", "100000", "sample.takm"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_millis(700));
        let endpoint = serve(vec![
            metadata(&format!("v{new}"), json!([asset(&bytes)])),
            (bytes.clone(), bytes.len()),
        ]);
        let path = root.join("steps.log");
        let mut log = File::create(&path).unwrap();
        let start = Instant::now();
        let plan = check_at(&exe, &endpoint, &old, &mut String::new())
            .unwrap()
            .unwrap();
        let lookup = start.elapsed();
        let result = install_logged(
            &plan,
            |s| assert_eq!(s, STEP),
            &path,
            &mut log,
            &mut Vec::new(),
        );
        println!(
            "{} {old} -> {new}, lookup {:?}, total {:?}, {result:?}",
            dir.display(),
            lookup,
            start.elapsed()
        );
        println!("{}", fs::read_to_string(path).unwrap());
        assert!(running.try_wait().unwrap().is_none());
        running.kill().unwrap();
        running.wait().unwrap();
        assert_eq!(result.unwrap().1.binary(), exe);
        assert_eq!(version(&exe).unwrap(), new);
        assert_eq!(version(&install.join(EXE)).unwrap(), new);
    }
}
