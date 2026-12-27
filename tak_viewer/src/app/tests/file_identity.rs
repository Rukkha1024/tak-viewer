use crate::app::*;
use super::support::*;
use tak_core::test_support::TempDir;

// Which spellings mean one file and what counts as "not changed", at the doors of the app.

/// A second name for a folder. On Windows a junction, which needs no extra right.
pub(super) fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// Two names that read the same once letters no text can hold are replaced.
fn unreadable_names() -> [std::ffi::OsString; 2] {
    #[cfg(unix)]
    return [b"\xff.takm", b"\xfe.takm"].map(|name| std::os::unix::ffi::OsStringExt::from_vec(name.to_vec()));
    #[cfg(windows)]
    return [0xd800, 0xd801].map(|half| std::os::windows::ffi::OsStringExt::from_wide(&[half, 0x2e, 0x74, 0x61, 0x6b, 0x6d]));
}

#[test]
fn a_file_is_found_under_its_other_spellings_and_two_files_never_count_as_one() {
    let dir = TempDir::new("file_identity");
    let (real, link) = (dir.join("real"), dir.join("link"));
    std::fs::create_dir_all(real.join("sub")).unwrap();
    link_folder(&real, &link);
    let take = real.join("take.takm");
    std::fs::write(&take, b"takm").unwrap();
    let other = real.join("other.takm");
    std::fs::write(&other, b"takm").unwrap();
    let time = std::fs::metadata(&take).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(time).unwrap();
    std::fs::hard_link(&take, real.join("hard.takm")).unwrap();
    let ignores_letters = real.join("TAKE.TAKM").exists();
    let unreadable = unreadable_names().map(|name| real.join(name));
    assert_eq!(unreadable[0].to_string_lossy(), unreadable[1].to_string_lossy());
    for path in &unreadable {
        // A Mac disk refuses such a name. Then both are files that are not there yet.
        let written = std::fs::write(path, b"takm");
        assert!(written.is_ok() || cfg!(target_os = "macos"), "{written:?}");
    }
    let mut slash = link.join("take.takm").into_os_string();
    slash.push("/");
    let (slash, below) = (PathBuf::from(slash), link.join("take.takm").join("x"));
    // Systems differ on these two. Without an answer from the disk they are compared as typed.
    let answered = |path: &Path| tak_core::takm::canonical_target(path).is_ok();
    let (slash_answered, below_answered) = (answered(&slash), answered(&below));
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

    let app = window_app();
    // (what, one, two, one file for saving, one file for opening)
    let rows: [(&str, PathBuf, PathBuf, bool, bool); 20] = [
        ("same text", take.clone(), take.clone(), true, true),
        ("a dot", real.join(".").join("take.takm"), take.clone(), true, true),
        ("down and up", real.join("sub").join("..").join("take.takm"), take.clone(), true, true),
        ("from the current folder", "Cargo.toml".into(), here, true, true),
        ("through a link", link.join("take.takm"), take.clone(), true, true),
        ("through a link, not there yet", link.join("new.takm"), real.join("new.takm"), true, true),
        ("folder not there yet", link.join("a").join("new.takm"), real.join("a").join("new.takm"), true, true),
        ("two names, not there yet", real.join("new.takm"), real.join("old.takm"), false, false),
        ("same bytes, size and time", take.clone(), other.clone(), false, false),
        ("hard link", take.clone(), real.join("hard.takm"), false, false),
        ("one there, one not", take.clone(), real.join("new.takm"), false, false),
        ("other letters", real.join("TAKE.TAKM"), take.clone(), ignores_letters, ignores_letters),
        ("other letters, not there yet", real.join("NEW.takm"), real.join("new.takm"), false, false),
        ("names that read the same", unreadable[0].clone(), unreadable[1].clone(), false, false),
        ("below a file", below, real.join("take.takm").join("x"), below_answered, below_answered),
        ("a slash after a file", slash, link.join("take.takm"), true, slash_answered),
        ("no possible name", real.join("a\0b"), real.join("a\0b"), true, true),
        ("two impossible names", real.join("a\0b"), real.join("a\0c"), false, false),
        ("one server file", "@ssh/61/62/x.takm".into(), "@ssh/61/62/x.takm".into(), true, true),
        ("server files of one name", "@ssh/61/62/x.takm".into(), "@ssh/61/63/x.takm".into(), false, false),
    ];
    for (what, one, two, saving, opening) in rows {
        for (a, b) in [(&one, &two), (&two, &one)] {
            assert_eq!(TakViewerApp::same_local_path(a, b), saving, "saving: {what}: {a:?} {b:?}");
            assert_eq!(app.admit_identity(a) == app.admit_identity(b), opening, "opening: {what}: {a:?} {b:?}");
        }
    }
}

#[test]
fn an_open_file_also_blocks_a_change_to_a_name_with_other_letters() {
    let ctx = egui::Context::default();
    let dir = comment_dir("file_identity_letters");
    let open = dir.join("Walk.takm");
    make_takm(&open);
    let twin = dir.join("WALK.takm");
    if !twin.exists() { std::fs::write(&twin, b"another file").unwrap(); }
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    app.open(&ctx, open.clone());
    arrive(&ctx, &mut app, 0);
    for from in [open.clone(), twin.clone()] {
        app.file_op(&ctx, crate::storage::file_ops::Op::Rename { from: from.clone(), name: "b".into() });
        assert!(!app.file_working(), "{from:?}");
        assert!(takm_note(&app).starts_with("열려 있는 파일은 닫은 뒤 해 주세요: "), "{from:?}");
        assert!(from.exists());
    }
}

#[test]
fn a_picture_run_calls_a_take_unchanged_by_size_and_time_only() {
    let dir = TempDir::new("file_identity_stamp");
    let path = dir.join("take.tak");
    assert_eq!(capture::stat_key(&path), None);
    std::fs::write(&path, b"1234").unwrap();
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let before = capture::stat_key(&path);
    assert!(before.is_some());
    let write = |bytes: &[u8], time| {
        std::fs::write(&path, bytes).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        capture::stat_key(&path)
    };
    assert_eq!(write(b"4321", time), before, "content is not looked at");
    assert_ne!(write(b"12345", time), before);
    for other in [time + Duration::from_secs(1), time - Duration::from_secs(1), std::time::UNIX_EPOCH - Duration::from_secs(5)] {
        assert_ne!(write(b"1234", other), before, "{other:?}");
    }
}

#[test]
fn names_and_endings_of_unusual_paths() {
    use crate::storage::file_ops::name_of;
    use crate::ui::explorer::open_editors::middle_cut;
    // A path without a name: empty in titles, the whole path in file messages.
    assert_eq!(name_of(Path::new("/data/a.takm/")), "a.takm");
    assert_eq!(name_of(Path::new("/")), "/");
    assert_eq!(name_of(Path::new("..")), "..");
    assert_eq!(views::sample_data("/data/a.takm", &["M"]).file_name(), "a.takm");
    assert_eq!(views::sample_data("/", &["M"]).file_name(), "");
    // A leading dot starts no ending.
    assert_eq!(middle_cut(".takm", 3), ".t…m");
    assert_eq!(middle_cut("a.b.takm", 2), "a.….takm");
    assert_eq!(middle_cut("abc.", 1), "a….");
}
