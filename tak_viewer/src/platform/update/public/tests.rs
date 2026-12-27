use super::*;
mod leftovers;
mod portable;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use tak_core::test_support::TempDir;

fn serve(responses: Vec<(Vec<u8>, usize)>) -> String {
    serve_http("200 OK", responses)
}

fn serve_http(status: &'static str, responses: Vec<(Vec<u8>, usize)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(30);
        for (body, length) in responses {
            let mut stream = loop {
                if let Ok((s, _)) = listener.accept() {
                    // Windows inherits nonblocking mode from the listener.
                    s.set_nonblocking(false).unwrap();
                    break s;
                }
                if Instant::now() > end {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            for line in BufReader::new(&stream).lines() {
                if line.unwrap_or_default().is_empty() {
                    break;
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(&body);
        }
    });
    url
}

fn metadata(tag: &str, assets: serde_json::Value) -> (Vec<u8>, usize) {
    let bytes = json!({"tag_name":tag,"draft":false,"prerelease":false,"assets":assets})
        .to_string()
        .into_bytes();
    let len = bytes.len();
    (bytes, len)
}

fn asset(bytes: &[u8]) -> serde_json::Value {
    json!({"name":ASSET,"size":bytes.len(),"digest":format!("sha256:{:x}",Sha256::digest(bytes))})
}

#[test]
fn command_checks_without_installing_and_reports_older_release() {
    let tag = "v999.1.0";
    let url = serve(vec![metadata(tag, json!([asset(b"test")]))]);
    let ready = cli::inspect(|newest| latest(&url, EXE.into(), "1.0.0", newest));
    assert_eq!(ready.ready, Some(true));
    assert_eq!(ready.newest.as_deref(), Some("999.1.0"));
    assert!(ready.log.is_none() && ready.installed.is_none());
    let url = serve(vec![metadata("v0.0.1", json!([]))]);
    let current = cli::inspect(|newest| latest(&url, EXE.into(), "1.0.0", newest));
    assert_eq!(current.ready, Some(false));
    assert_eq!(current.newest.as_deref(), Some("0.0.1"));
    assert!(current.installed.is_none());
    assert!(current.log.is_none());
}

#[test]
fn version_probes_cannot_unpack_the_graphics_cache() {
    let probe = version_probe(Path::new(EXE));
    assert!(probe.get_args().eq(["--version"]));
    assert!(probe.get_envs().any(|(key, value)| key == "TAK_VIEWER_GRAPHICS" && value.is_none()));
}

#[test]
fn published_versions_only() {
    let read = |tag, assets| {
        latest(
            &serve(vec![metadata(tag, assets)]),
            EXE.into(),
            "1.9.9",
            &mut String::new(),
        )
    };
    let a = asset(b"data");
    assert!(read("v1.10.0", json!([a])).unwrap().is_some());
    assert!(read("v1.9.8", json!([])).unwrap().is_none());
    assert!(read("v1.9.9", json!([])).unwrap().is_none());
    for tag in [
        "1.10.0",
        "v1.010.0",
        "v1.10.0-beta",
        "v1.10.0/other",
        "v18446744073709551616.0.0",
    ] {
        assert!(read(tag, json!([a])).is_err());
    }
    for assets in [
        json!([]),
        json!([a, a]),
        json!([{"name":ASSET,"size":5}]),
        json!([{"name":"tak_viewer-windows-arm64.zip","size":5,"digest":a["digest"]}]),
        json!([{"name":ASSET,"size":0,"digest":a["digest"]}]),
        json!([{"name":ASSET,"size":MAX_SIZE+1,"digest":a["digest"]}]),
    ] {
        assert!(read("v2.0.0", assets).is_err());
    }
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    assert!(matches!(
        latest(&url, EXE.into(), "1.9.9", &mut String::new()),
        Err(NETWORK)
    ));
}

#[test]
fn draft_prerelease_and_malformed_digests_are_never_offered() {
    let (bytes, _) = metadata("v1.10.0", json!([asset(b"data")]));
    let valid: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let reject = |data: serde_json::Value| {
        let bytes = data.to_string().into_bytes();
        let len = bytes.len();
        let endpoint = serve(vec![(bytes, len)]);
        assert!(matches!(
            latest(&endpoint, EXE.into(), "1.9.9", &mut String::new()),
            Err(INVALID_RELEASE)
        ));
    };
    for flag in ["draft", "prerelease"] {
        let mut data = valid.clone();
        data[flag] = json!(true);
        reject(data);
    }
    for digest in [
        format!("sha512:{}", "a".repeat(64)),
        format!("sha256:{}", "a".repeat(63)),
        format!("sha256:{}", "g".repeat(64)),
    ] {
        let mut data = valid.clone();
        data["assets"][0]["digest"] = json!(digest);
        reject(data);
    }
}

#[test]
fn proxy_refusal_cannot_offer_an_update() {
    let endpoint = serve_http(
        "407 Proxy Authentication Required",
        vec![metadata("v1.10.0", json!([asset(b"data")]))],
    );
    assert!(matches!(
        latest(&endpoint, EXE.into(), "1.9.9", &mut String::new()),
        Err(INVALID_RELEASE | NETWORK)
    ));
}

#[test]
fn ignore_foreign_asset_urls_and_require_https_through_redirects() {
    let mut offered = asset(b"approved");
    offered["browser_download_url"] = json!("http://127.0.0.1:1/untrusted.zip");
    let endpoint = serve(vec![metadata("v1.10.0", json!([offered]))]);
    let Some(Plan::Release(release)) =
        latest(&endpoint, EXE.into(), "1.9.9", &mut String::new()).unwrap()
    else {
        panic!("missing release");
    };
    assert_eq!(release.url, format!("{endpoint}/{ASSET}"));
    // Inspect the production flags without starting a network request.
    let cmd = curl("https://127.0.0.1/", MAX_SIZE).unwrap();
    let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
    for option in ["--proto", "--proto-redir"] {
        assert!(args.windows(2).any(|pair| pair == [option, "=https"]));
    }
    assert!(!args.contains(&"--insecure"));
}

#[test]
fn simultaneous_windows_share_install_lock() {
    let root = TempDir::new("two_windows");
    let exe = root.join(EXE);
    tak_core::test_support::touch(&exe);
    let first = install_lock(&exe).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            let settings = TempDir::new("other_settings");
            let path = settings.join("log");
            let mut log = File::create(&path).unwrap();
            let plan = Plan::Release(Release {
                exe: exe.clone(),
                version: "1.0.0".into(),
                url: String::new(),
                hash: String::new(),
                size: 1,
            });
            assert_eq!(
                install_logged(&plan, |_| panic!(), &path, &mut log, &mut Vec::new()),
                Err(LOCKED)
            );
        });
    });
    // A child starting on another thread can keep this descriptor until exec.
    #[cfg(unix)]
    let _inherited = first.0.try_clone().unwrap();
    drop(first);
    install_lock(&exe).unwrap();
}

#[test]
fn failed_swap_and_failed_verification_preserve_old_bytes() {
    let dir = TempDir::new("restore");
    let exe = dir.join(EXE);
    let staged = dir.join("new.exe");
    let backup = dir.join("backup.exe");
    let mut log = File::create(dir.join("log")).unwrap();
    fs::write(&exe, b"old").unwrap();
    assert!(swap::replace(&exe, &staged, &backup, &mut log, |_| panic!()).is_err());
    assert_eq!(fs::read(&exe).unwrap(), b"old");
    fs::write(&staged, b"new").unwrap();
    assert_eq!(
        swap::replace(&exe, &staged, &backup, &mut log, |_| {
            assert_eq!(fs::read(&exe).unwrap(), b"new");
            Err(WRONG_VERSION)
        }),
        Err(WRONG_VERSION)
    );
    assert_eq!(fs::read(&exe).unwrap(), b"old");
}

fn archive(dir: &Path, extra: bool) -> Vec<u8> {
    fs::write(dir.join(NOTICE), "test notices").unwrap();
    fs::write(dir.join("extra"), "extra").unwrap();
    let mut entries = vec![EXE, NOTICE];
    if extra {
        entries.push("extra");
    }
    archive_entries(dir, &entries)
}

fn archive_entries(dir: &Path, entries: &[&str]) -> Vec<u8> {
    #[cfg(any(windows, target_os = "linux"))]
    let mut pack = system("tar").unwrap();
    #[cfg(windows)]
    pack.args(["-acf", "test.zip"]);
    #[cfg(target_os = "linux")]
    pack.args(["--format=ustar", "-cf", "test.zip"]);
    #[cfg(not(any(windows, target_os = "linux")))]
    let mut pack = system("zip").unwrap();
    #[cfg(not(any(windows, target_os = "linux")))]
    pack.args(["-qy", "test.zip"]);
    pack.current_dir(dir).args(entries);
    assert!(pack.status().unwrap().success());
    let bytes = fs::read(dir.join("test.zip")).unwrap();
    fs::remove_file(dir.join("test.zip")).unwrap();
    bytes
}

#[test]
fn unpack_rejects_broken_missing_nested_extra_and_linked_entries() {
    let source = TempDir::new("contents");
    fs::write(source.join(EXE), b"new").unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    fs::write(source.join("nested").join(EXE), b"new").unwrap();
    let reject = |bytes: Vec<u8>| {
        let stage = TempDir::new("rejected");
        let zip = source.join(ASSET);
        fs::write(&zip, bytes).unwrap();
        let mut log = File::create(source.join("log")).unwrap();
        assert_eq!(unpack(&zip, &stage, &mut log), Err(PACKAGE));
        assert!(fs::read_dir(&stage).unwrap().next().is_none());
    };
    reject(b"not an archive".to_vec());
    reject(archive(&source, true));
    reject(archive_entries(&source, &[EXE]));
    reject(archive_entries(&source, &["nested/tak_viewer.exe", NOTICE]));
    #[cfg(unix)]
    {
        fs::remove_file(source.join(EXE)).unwrap();
        std::os::unix::fs::symlink(NOTICE, source.join(EXE)).unwrap();
        reject(archive_entries(&source, &[EXE, NOTICE]));
    }
}

#[test]
fn unpack_refuses_existing_destinations() {
    let source = TempDir::new("package");
    fs::write(source.join(EXE), b"new").unwrap();
    let zip = source.join(ASSET);
    fs::write(&zip, archive(&source, false)).unwrap();
    let mut log = File::create(source.join("log")).unwrap();
    let sentinel = source.join("untouched");
    fs::write(&sentinel, b"keep").unwrap();
    for (occupied, other) in [(EXE, NOTICE), (NOTICE, EXE)] {
        let stage = TempDir::new("occupied");
        let target = stage.join(occupied);
        fs::hard_link(&sentinel, &target).unwrap();
        assert_eq!(unpack(&zip, &stage, &mut log), Err(PACKAGE));
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep");
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert!(!stage.join(other).exists());
        #[cfg(unix)]
        {
            fs::remove_file(&target).unwrap();
            std::os::unix::fs::symlink(&sentinel, &target).unwrap();
            assert_eq!(unpack(&zip, &stage, &mut log), Err(PACKAGE));
            assert!(target.is_symlink());
            assert_eq!(fs::read(&sentinel).unwrap(), b"keep");
            assert!(!stage.join(other).exists());
        }
    }
}

fn exercise(exe: PathBuf, new_dir: &Path, old: &str, new: &str) {
    assert!(matches!(
        check_at(&new_dir.join("renamed.exe"), "", old, &mut String::new()),
        Err(NAME)
    ));
    let bytes = archive(new_dir, false);
    let length = bytes.len();
    let original = fs::read(&exe).unwrap();
    let log_path = new_dir.join("steps.log");
    let mut log = File::create(&log_path).unwrap();
    let mut attempt = |tag: &str, data: Vec<u8>, advertised: usize, meta: serde_json::Value| {
        let endpoint = serve(vec![metadata(tag, json!([meta])), (data, advertised)]);
        let start = Instant::now();
        let plan = check_at(&exe, &endpoint, old, &mut String::new()).unwrap().unwrap();
        let mut times = vec![("check", start.elapsed())];
        let result = super::super::install(&plan, |_| {}, &mut times, || Ok((log_path.clone(), log.try_clone()?)))
            .map(|done| done.version)
            .map_err(|failure| failure.reason);
        writeln!(log, "{times:?} {result:?}").unwrap();
        if result.is_err() {
            assert_eq!(fs::read(&exe).unwrap(), original);
        }
        result
    };
    let tag = format!("v{new}");
    assert_eq!(
        attempt(&tag, bytes[..64].into(), length, asset(&bytes)),
        Err(NETWORK)
    );
    let mut bad = asset(&bytes);
    bad["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
    assert_eq!(attempt(&tag, bytes.clone(), length, bad), Err(PACKAGE));
    let mut size = asset(&bytes);
    size["size"] = json!(length + 1);
    assert_eq!(attempt(&tag, bytes.clone(), length, size), Err(PACKAGE));
    assert_eq!(
        attempt("v999.9.9", bytes.clone(), length, asset(&bytes)),
        Err(WRONG_VERSION)
    );
    let extra = archive(new_dir, true);
    assert_eq!(
        attempt(&tag, extra.clone(), extra.len(), asset(&extra)),
        Err(PACKAGE)
    );
    #[cfg(windows)]
    let mut running = quiet(&mut Command::new(&exe))
        .args(["--bench", "30000", "sample.takm"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    #[cfg(windows)]
    thread::sleep(Duration::from_millis(800));
    let result = attempt(&tag, bytes.clone(), length, asset(&bytes));
    println!(
        "zip bytes {length}\n{}",
        fs::read_to_string(&log_path).unwrap()
    );
    #[cfg(windows)]
    {
        assert!(running.try_wait().unwrap().is_none());
        running.kill().unwrap();
        running.wait().unwrap();
    }
    assert_eq!(result.unwrap(), new);
    assert_eq!(version(&exe).unwrap(), new);
    assert_eq!(
        attempt(&tag, bytes.clone(), length, asset(&bytes)).unwrap(),
        new
    );
}

#[cfg(unix)]
#[test]
fn loopback_update() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new("update");
    let new = TempDir::new("package");
    let installed = root.join("tak_viewer/target_public/release");
    fs::create_dir_all(&installed).unwrap();
    for (dir, v) in [(installed.as_path(), "1.9.9"), (new.as_ref(), "1.10.0")] {
        let path = dir.join(EXE);
        fs::write(&path, format!("#!/bin/sh\necho {v}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    exercise(installed.join(EXE), &new, "1.9.9", "1.10.0");
}

#[cfg(windows)]
#[test]
#[ignore = "requires two public test binaries and sample.takm in isolated working folder"]
fn loopback_update() {
    let root = std::env::current_dir().unwrap();
    let local = root.join("local");
    assert_eq!(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()),
        local
    );
    let exe = local.join("tak_viewer/target_public/release/tak_viewer.exe");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::copy(root.join("lower.exe"), &exe).unwrap();
    let new = TempDir::new("package");
    fs::copy(root.join("higher.exe"), new.join(EXE)).unwrap();
    let old = version(&exe).unwrap();
    let higher = version(&new.join(EXE)).unwrap();
    println!("public Windows {old} -> {higher}");
    exercise(exe, &new, &old, &higher);
}
