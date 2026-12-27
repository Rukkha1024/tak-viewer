use super::*;

impl Updater {
    pub(crate) fn offer_for_test(dir: &Path) -> Self {
        let plan = SourcePlan {
            source: dir.to_owned(),
            available: Available { old_head: String::new(), upstream: String::new(),
                version: crate::platform::version::VERSION.into() },
            target: RestartTarget::Windows(dir.join("absent.exe")),
        };
        Self { state: State::Ready(Plan::Source(plan)), open: true, ..Default::default() }
    }

    // Enter the real dialog before or just after Restart without starting an installer.
    pub(crate) fn installed_for_test(dir: &Path, requested: bool) -> Self {
        let path = dir.join("update.log");
        Self {
            state: State::Installed(Installed {
                version: crate::platform::version::VERSION.into(),
                target: RestartTarget::Windows(dir.join("absent.exe")),
                log_file: std::sync::Arc::new(File::create_new(&path).unwrap()),
                log: Some(path),
            }),
            open: !requested,
            restart_requested: requested,
            ..Default::default()
        }
    }
}

const MANIFEST: &str = "[workspace.package]\nversion = \"0.76.0\"";

#[test]
fn only_reads_workspace_package_version() {
    assert_eq!(
        workspace_version(include_str!("../../../../Cargo.toml")).as_deref(),
        Some(crate::platform::version::VERSION)
    );
    assert_eq!(
        workspace_version("[package]\nversion = \"0.1.0\"\n[workspace.package] # release\n version = '12.4.0' # shared\n[profile.dev]\nversion = '6.0.0'").as_deref(),
        Some("12.4.0")
    );
    for bad in [
        "[package]\nversion = \"1.2.3\"",
        "[workspace.package]\n[profile.dev]\nversion = \"1.2.3\"",
        "[workspace.package]\nversion = \"01.2.3\"",
        "[workspace.package]\nversion = \"1.2\"",
        "[workspace.package]\nversion = \"1.2.3-bad\"",
    ] {
        assert_eq!(workspace_version(bad), None, "{bad}");
    }
}

#[derive(Default)]
struct GitFixture {
    dirty: bool,
    no_upstream: bool,
    no_git: bool,
    no_network: bool,
    counts: Option<&'static str>,
    fetches: usize,
    pulled: bool,
}

impl GitFixture {
    fn run(&mut self, args: &[&str]) -> GitResult {
        if self.no_git {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let result = match args {
            ["rev-parse", "--show-prefix"] => "",
            ["status", "--porcelain", "--untracked-files=normal"] if self.dirty => "?? notes",
            ["status", "--porcelain", "--untracked-files=normal"] => "",
            ["rev-parse", "--symbolic-full-name", "@{u}"] if self.no_upstream => return Ok(None),
            ["rev-parse", "--symbolic-full-name", "@{u}"] => "refs/remotes/origin/main",
            ["fetch", "--no-recurse-submodules"] => {
                self.fetches += 1;
                if self.no_network {
                    return Ok(None);
                }
                ""
            }
            ["rev-parse", "HEAD", "@{u}"] if self.counts.is_none() => "one\none",
            ["rev-parse", "HEAD", "@{u}"] => "one\ntwo",
            ["rev-list", "--left-right", "--count", "one...two"] => self.counts.unwrap(),
            ["show", "one:Cargo.toml" | "two:Cargo.toml"] if self.pulled => "[workspace.package]\nversion = \"999.0.0\"",
            ["show", "one:Cargo.toml" | "two:Cargo.toml"] => MANIFEST,
            _ => panic!("unexpected Git command {args:?}"),
        };
        Ok(Some(result.to_owned()))
    }
}

#[test]
fn check_reports_latest_and_fast_forward_after_fetch() {
    let mut latest = GitFixture::default();
    let mut newest = String::new();
    assert_eq!(check_git(|args| latest.run(args), &mut newest), Ok(None));
    assert_eq!(newest, "0.76.0");
    assert_eq!(latest.fetches, 1);
    latest.pulled = true;
    assert_eq!(check_git(|args| latest.run(args), &mut String::new()).unwrap().unwrap().version, "999.0.0");
    let mut newer = GitFixture {
        counts: Some("0\t3"),
        ..Default::default()
    };
    newer.pulled = true;
    assert_eq!(
        check_git(|args| newer.run(args), &mut String::new()),
        Ok(Some(Available {
            old_head: "one".into(),
            upstream: "two".into(),
            version: "999.0.0".into(),
        }))
    );
    assert_eq!(newer.fetches, 1);
    newer.pulled = false;
    assert_eq!(check_git(|args| newer.run(args), &mut newest), Ok(None));
    assert_eq!(newest, "0.76.0");
}

#[test]
fn local_changes_missing_upstream_and_missing_git_stop_before_fetch() {
    for (mut fixture, expected) in [
        (
            GitFixture {
                dirty: true,
                ..Default::default()
            },
            DIRTY,
        ),
        (
            GitFixture {
                no_upstream: true,
                ..Default::default()
            },
            NO_UPSTREAM,
        ),
        (
            GitFixture {
                no_git: true,
                ..Default::default()
            },
            GIT_MISSING,
        ),
    ] {
        assert_eq!(check_git(|args| fixture.run(args), &mut String::new()), Err(expected));
        assert_eq!(fixture.fetches, 0);
    }
}

#[test]
fn ahead_diverged_and_fetch_failure_are_distinct() {
    for (mut fixture, expected) in [
        (
            GitFixture {
                counts: Some("2\t0"),
                ..Default::default()
            },
            AHEAD,
        ),
        (
            GitFixture {
                counts: Some("2\t3"),
                ..Default::default()
            },
            DIVERGED,
        ),
        (
            GitFixture {
                no_network: true,
                ..Default::default()
            },
            FETCH_FAILED,
        ),
    ] {
        assert_eq!(check_git(|args| fixture.run(args), &mut String::new()), Err(expected));
        assert_eq!(fixture.fetches, 1);
    }
}

#[test]
fn every_failure_reason_is_an_independent_korean_message() {
    let reasons = [
        SOURCE_MISSING,
        NOT_A_CHECKOUT,
        GIT_MISSING,
        NO_UPSTREAM,
        DIRTY,
        AHEAD,
        DIVERGED,
        FETCH_FAILED,
        READ_FAILED,
        BAD_VERSION,
        CHANGED,
        MAC_BUNDLE,
        NO_INSTALL_PATH,
        UNSUPPORTED,
        LOG_FAILED,
        BUSY,
        PULL_FAILED,
        BUILD_FAILED,
        VERIFY_FAILED,
        SESSION_FAILED,
        RESTART_FAILED,
        WORKER_FAILED,
    ];
    assert_eq!(
        reasons
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        reasons.len()
    );
    for reason in reasons {
        assert!(
            reason.chars().any(|c| ('가'..='힣').contains(&c)),
            "{reason}"
        );
        assert!(reason.ends_with('.'), "{reason}");
    }
}

#[test]
fn restart_targets_use_installed_paths() {
    let bundle = std::env::temp_dir().join("Applications/TAK Viewer.app");
    let binary = bundle.join("Contents/MacOS/tak_viewer");
    assert_eq!(mac_bundle(&binary), Some(bundle.clone()));
    assert_eq!(mac_bundle(Path::new("/usr/local/bin/tak_viewer")), None);
    assert_eq!(
        mac_bundle(Path::new(
            "/Applications/TAK Viewer.app/Contents/MacOS/another"
        )),
        None
    );
    assert_eq!(
        mac_bundle(Path::new("TAK Viewer.app/Contents/MacOS/tak_viewer")),
        None
    );

    let mac = RestartTarget::Mac(bundle.clone());
    assert_eq!(mac.binary(), binary);
    assert_eq!(mac.command().get_program(), "/usr/bin/open");
    assert_eq!(
        mac.command().get_args().collect::<Vec<_>>(),
        ["-n".as_ref(), bundle.as_os_str()]
    );

    let base = std::env::temp_dir();
    let batch = |folder: &str| {
        format!("@echo off\r\nset \"CARGO_TARGET_DIR=%LOCALAPPDATA%\\{folder}\"\r\nset \"REL=%CARGO_TARGET_DIR%\\release\"\r\n")
    };
    for folder in ["target", "target_public"] {
        let installed = base.join(format!("tak_viewer/{folder}/release/tak_viewer.exe"));
        let script = batch(&format!("tak_viewer\\{folder}"));
        let windows = RestartTarget::Windows(windows_install_path(Some(&base), &script).unwrap());
        assert_eq!(windows.binary(), installed);
        assert_eq!(Path::new(windows.command().get_program()), installed);
        assert_eq!(windows_install_path(None, &script), None);
        assert_eq!(windows_install_path(Some(Path::new("relative")), &script), None);
    }
    for bad in ["", "..\\target", "tak_viewer\\%NAME%", "tak_viewer/target", "C:\\target"] {
        assert_eq!(windows_install_path(Some(&base), &batch(bad)), None, "{bad}");
    }
    assert_eq!(windows_install_path(Some(&base), "@echo off\r\n"), None);
}

#[test]
fn install_path_follows_the_build_script_in_this_checkout() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let script = fs::read_to_string(source.join(WINDOWS_BATCH)).unwrap();
    let folder = script
        .lines()
        .find_map(|line| line.trim().split_once("tak_viewer\\target"))
        .map(|(_, rest)| format!("target{}", rest.trim_end_matches('"')))
        .unwrap();
    let base = std::env::temp_dir();
    assert_eq!(
        windows_install_path(Some(&base), &script),
        Some(base.join("tak_viewer").join(folder).join("release/tak_viewer.exe"))
    );
}

#[test]
fn an_old_viewer_does_not_pass_as_the_new_one() {
    let manifest = "[workspace.package]\nversion = \"0.108.2\"\n";
    assert!(built_version("0.108.2", manifest));
    assert!(!built_version("0.104.1", manifest));
    assert!(!built_version("", manifest));
    assert!(!built_version("", "[workspace.package]\n"));
}

#[test]
fn native_help_click_starts_a_check_on_another_thread() {
    use egui::{pos2, vec2, Event, Modifiers, PointerButton, RawInput, Rect, Shape};

    let ctx = egui::Context::default();
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let mut check = Some(move || {
        started_tx.send(thread::current().id()).unwrap();
        release_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        Ok(None)
    });
    let mut updater = Updater::default();
    let mut time = 0.0;
    let mut draw = |events| {
        time += 0.1;
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::TopBottomPanel::top("test-menu").show(ctx, |ui| {
                    egui::menu::bar(ui, |ui| {
                        if help_menu(ui, true, None).check {
                            updater.open_with(ctx, check.take().expect("one check per click"));
                        }
                    });
                });
            },
        )
    };
    let point = |output: &egui::FullOutput, text: &str| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.pos + shape.galley.size() / 2.0)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing drawn text: {text}"))
    };
    let click = |pos: egui::Pos2| {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]
    };

    let help = point(&draw(vec![]), "Help");
    draw(click(help));
    let menu = draw(vec![]);
    point(&menu, "Controls");
    point(&menu, &format!("TAK Viewer v{}", crate::platform::version::VERSION));
    let check_pos = point(&menu, MENU_ITEM);
    assert!(matches!(started.try_recv(), Err(TryRecvError::Empty)));
    draw(click(check_pos));
    let worker_id = started
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("click starts check");
    assert_ne!(worker_id, thread::current().id());
    assert!(matches!(updater.state, State::Checking));
    updater.open_with(&ctx, || panic!("second open must reuse the running check"));
    release.send(()).unwrap();
    let event = updater
        .worker
        .as_ref()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(matches!(event, super::Event::Checked(Ok(None))));
}

#[cfg(windows)]
#[test]
fn windows_build_runs_the_quoted_batch_with_nopause() {
    let temp = tak_core::test_support::TempDir::new("update_batch");
    let source = temp.join("한글 소스 & checkout");
    fs::create_dir(&source).unwrap();
    fs::write(source.join(WINDOWS_BATCH), b"@echo off\r\nif not defined TAK_VIEWER_BUILD_UPDATED exit /b 8\r\nif /I not \"%~1\"==\"/nopause\" exit /b 7\r\necho batch received nopause\r\n").unwrap();
    let exe = temp.join("tak_viewer/target/release/tak_viewer.exe");
    let output = windows_build(&source, &exe).output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("batch received nopause"));
}

#[test]
fn thirteen_approved_windows_match_every_drawn_word() {
    use egui::{pos2, vec2, RawInput, Rect, Shape};
    // Transcribed from update_window_texts.png. Only the running version varies.
    let offer = format!("v99.0.0 is ready. You have v{}. Update now?", crate::platform::version::VERSION);
    let retry = &["Update log", "updates/update-1.log", "Retry", "Check Again"][..];
    let cases: [(&str, &str, &[&str]); 13] = [
        ("ready", &offer, &["Update", "Not now"]),
        ("download", "Downloading…", &[]),
        ("restart", "v99.0.0 is installed. Restart now?", &["Restart", "Later"]),
        ("offline", "The download did not finish. Check the internet and try again.", &[]),
        ("missing", "The new version is not ready yet. Try again later.", &[]),
        ("damaged", "The downloaded file is damaged. Your viewer was not changed.", retry),
        ("swap", "The new viewer could not be put in place. Your viewer was not changed. See the update log.", retry),
        ("readonly", "This folder cannot be changed. Move the viewer to another folder.", retry),
        ("renamed", "Name this file tak_viewer.exe and try again.", &[]),
        ("recovery", "The update failed. Check the viewer and see the update log.", retry),
        ("busy", "Another viewer is updating. Try again later.", retry),
        ("current", "The viewer version could not be checked. See the update log.", retry),
        ("log", "The update log could not be saved.", &["Retry", "Check Again"]),
    ];
    for (name, body, controls) in cases {
        let ctx = egui::Context::default();
        let mut updater = Updater::default();
        let preview = Preview::parse(name).unwrap();
        let mut draw = || ctx.run(RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(900., 600.))),
            ..Default::default()
        }, |ctx| {
            assert!(updater.show(ctx, false, true, Some(preview)).is_none());
        });
        let _ = draw(); // egui measures the window on its first pass.
        let output = draw();
        let mut words = output.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        }).collect::<Vec<_>>();
        let mut expected = vec!["Updates", body];
        expected.extend_from_slice(controls);
        words.sort_unstable();
        expected.sort_unstable();
        assert_eq!(words, expected, "{name}");
        assert!(updater.worker.is_none());
    }
}

#[test]
fn release_logs_belong_to_exe_and_locks_refuse_hard_links() {
    let root = tak_core::test_support::TempDir::new("updates_local");
    let exe = root.join("tak_viewer.exe");
    fs::write(&exe, b"viewer").unwrap();
    let log_dir = root.join("updates");
    let (path, file) = new_log(&log_dir).unwrap();
    assert_eq!(path.parent(), Some(log_dir.as_path()));
    drop(file);
    let external = root.join("other");
    fs::write(&external, b"keep").unwrap();
    fs::hard_link(&external, root.join("install.lock")).unwrap();
    assert!(install_lock(&exe).is_err());
    assert_eq!(fs::read(&external).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn linked_log_folder_and_dangling_lock_never_write_outside() {
    use std::os::unix::fs::symlink;
    let root = tak_core::test_support::TempDir::new("updates_link");
    let other = tak_core::test_support::TempDir::new("outside");
    let dir = root.join("updates");
    symlink(other.as_ref(), &dir).unwrap();
    assert!(new_log(&dir).is_err());
    symlink(other.join("missing"), root.join("install.lock")).unwrap();
    assert!(install_lock(&root.join("tak_viewer.exe")).is_err());
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
}
