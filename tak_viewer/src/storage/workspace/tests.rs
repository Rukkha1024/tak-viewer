use super::*;
use tak_core::test_support::touch;

#[test]
fn convert_path_cases() {
    for (input, distro, want) in [
        ("/home/user/workspace/tak-viewer", "Ubuntu", r"\\wsl.localhost\Ubuntu\home\user\workspace\tak-viewer"),
        ("/mnt/c/Users/User/Desktop", "Ubuntu", r"C:\Users\User\Desktop"),
        ("/mnt/l/data", "Ubuntu", r"L:\data"),
        ("/mnt/d", "Ubuntu", r"D:\"),
        ("//wsl.localhost/Ubuntu/home/a", "X", r"\\wsl.localhost\Ubuntu\home\a"),
        (r#"  "\\wsl$\Ubuntu\home\a"  "#, "X", r"\\wsl$\Ubuntu\home\a"),
        (r"C:\Users\User", "X", r"C:\Users\User"),
    ] {
        assert_eq!(convert_path(input, distro), want, "{input:?} ({distro})");
    }
}

#[test]
fn to_wsl_roundtrip() {
    assert_eq!(
        to_wsl_path(Path::new(r"\\wsl.localhost\Ubuntu\home\user\x.tak")).as_deref(),
        Some("/home/user/x.tak")
    );
    assert_eq!(to_wsl_path(Path::new(r"\\wsl$\Ubuntu\home\a")).as_deref(), Some("/home/a"));
    assert_eq!(to_wsl_path(Path::new(r"C:\Users\User\a.tak")).as_deref(), Some("/mnt/c/Users/User/a.tak"));
    assert_eq!(to_wsl_path(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu\home\a")).as_deref(), Some("/home/a"));
    assert_eq!(to_wsl_path(Path::new("relative")), None);
}

#[test]
fn a_linux_path_is_read_from_every_spelling_of_the_wsl_share() {
    for (path, want) in [
        (r"\\WSL.LocalHost\Ubuntu\home\a\x.takm", Some("/home/a/x.takm")),
        (r"\\WSL$\Ubuntu\home\a", Some("/home/a")),
        ("//wsl.localhost/Ubuntu/home/a", Some("/home/a")),
        (r"\\?\UNC\wsl$\Ubuntu\home\a", Some("/home/a")),
        ("//?/UNC/wsl.localhost/Ubuntu/home/a", Some("/home/a")),
        (r"\\wsl.localhost\Ubuntu\mnt\c\a.takm", Some("/mnt/c/a.takm")),
        (r"\\wsl.localhost\Ubuntu\home\..\etc\a.takm", Some("/home/../etc/a.takm")),
        (r"\\wsl.localhost\Ubuntu\", Some("/")),
        (r"\\wsl.localhost\Ubuntu", Some("/")),
        (r"\\wsl.localhost\", Some("/")),
        (r"\\?\D:\a\x.takm", Some("/mnt/d/a/x.takm")),
        (r"\\?\unc\wsl.localhost\Ubuntu\home\a", None),
        (r"\\wsl.localhost.example\Ubuntu\home\a", None),
        (r"\\server\share\home\a", None),
        (r"\\?\UNC\server\share\home\a", None),
        ("", None),
    ] {
        assert_eq!(to_wsl_path(Path::new(path)).as_deref(), want, "{path}");
    }
}

fn raw(name: &str, is_dir: bool) -> RawEntry {
    RawEntry { name: name.into(), is_dir, size: 7, modified: None }
}

#[test]
fn listing_keeps_folders_and_tak_and_takm_only_sorted() {
    // Since the `.takm` work (sub-task 2): `.takm` files are listed next to the TAKs, full
    // names with the ending; other endings (`.takm.bak`, `.tak.json`, `.md`) still not.
    let root = PathBuf::from("/r");
    let (dirs, files) = split_entries(
        &root,
        vec![
            raw("raw", true),
            raw(".git", true),
            raw("Copy", true),
            raw("b.TAK", false),
            raw("a.tak", false),
            raw("notes.md", false),
            raw("a.takm", false),
            raw("a.takm.bak", false),
            raw("C.TAKM", false),
            raw("c.tak.json", false),
        ],
    );
    assert_eq!(dirs, vec![root.join("Copy"), root.join("raw")]);
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["a.tak", "a.takm", "b.TAK", "C.TAKM"]);
    assert_eq!(files[0].size, 7);
    assert!(is_take_file("x.TaKm") && is_take_file("y.tak") && !is_take_file("z.takmm") && !is_take_file("takm"));
}

#[test]
fn s7_check_workspace_hides_disk_trash_from_folders_search_and_counts() {
    let dir = tak_core::test_support::TempDir::new("s7_workspace");
    let keep = [".Trash-other", ".Trashcan", "x.Trash-1000"].map(|name| dir.join(name));
    for folder in &keep { std::fs::create_dir(folder).unwrap(); }
    touch(&dir.join("walk.c3d"));
    let mut listings = HashMap::new();
    for tree in [".Trash-1000/files", ".Trash/1001/files", ".Trash-0/files"] {
        let trash = dir.join(tree);
        std::fs::create_dir_all(&trash).unwrap();
        touch(&trash.join("walk.takm"));
        listings.insert(trash.clone(), list_dir(&trash));
    }
    let listing = list_dir(&dir);
    let Listing::Ready { dirs, files } = &listing else { panic!("listed") };
    assert_eq!(dirs, &keep);
    assert_eq!(files.len(), 1);
    listings.insert(dir.to_path_buf(), listing);
    let ws = Workspace::from_listings(vec![dir.to_path_buf()], listings);
    let found = ws.loaded_files();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, dir.join("walk.c3d"));
}

#[test]
fn s7_trash_cannot_be_a_saved_root_or_return_with_undo() {
    let root = PathBuf::from("/research");
    let hidden = root.join(".Trash-1000/files");
    let mut ws = Workspace::from_listings(vec![], HashMap::new());
    ws.add_root(hidden.clone());
    assert!(ws.roots().is_empty());
    ws.restore(vec![root.clone(), hidden.clone()], HashMap::from([(hidden, "old".into())]));
    assert_eq!(ws.roots(), &[root]);
    assert_eq!(ws.names().count(), 0);
}

#[test]
fn s7_find_in_folder_and_export_skip_explicit_trash_paths() {
    use crate::storage::{file_ops, folder_reader::{Disk, LocalDisk}};
    let dir = tak_core::test_support::TempDir::new("s7_find");
    touch(&dir.join("walk.takm"));
    let disk = LocalDisk { utc_offset_minutes: 0 };
    let stop = std::sync::atomic::AtomicBool::new(false);
    for tree in [".Trash-1000/files", ".Trash/1001/files"] {
        let trash = dir.join(tree);
        std::fs::create_dir_all(&trash).unwrap();
        touch(&trash.join("walk.c3d"));
        assert_eq!(file_ops::find_in_folder(&trash, "walk", 1), (vec![], false));
        assert!(disk.search(&trash, "walk", &stop).unwrap().entries.is_empty());
        assert_eq!(list_dir_with_names(&trash, true), Listing::Ready { dirs: vec![], files: vec![] });
    }
    assert_eq!(file_ops::find_in_folder(&dir, "walk", 2), (vec![dir.join("walk.takm")], false));
}

#[cfg(unix)]
#[test]
fn s7_check_links_to_similar_folders_still_work() {
    use std::os::unix::fs::symlink;
    let dir = tak_core::test_support::TempDir::new("s7_check_links");
    let folder = dir.join(".Trash-notes");
    std::fs::create_dir(&folder).unwrap();
    touch(&folder.join("walk.takm"));
    symlink(&folder, dir.join("alias")).unwrap();
    symlink("alias/walk.takm", dir.join("walk.takm")).unwrap();
    symlink("missing", dir.join("broken.takm")).unwrap();
    for root in [dir.to_path_buf(), dir.join("alias")] {
        let Listing::Ready { files, .. } = list_dir(&root) else { panic!("listed") };
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["walk.takm"]);
    }
}

#[cfg(unix)]
#[test]
fn s7_links_into_trash_are_invisible_but_other_file_links_still_work() {
    use crate::storage::file_ops;
    use std::os::unix::fs::symlink;

    let dir = tak_core::test_support::TempDir::new("s7_links");
    let trash = dir.join(".Trash-1000/files");
    std::fs::create_dir_all(&trash).unwrap();
    touch(&trash.join("walk.c3d"));
    symlink(&trash, dir.join("alias")).unwrap();
    symlink("alias/walk.c3d", dir.join("walk.c3d")).unwrap();
    touch(&dir.join("data.bin"));
    symlink("data.bin", dir.join("walk.takm")).unwrap();
    assert_eq!(file_ops::find_in_folder(&dir, "walk", 2), (vec![dir.join("walk.takm")], false));
    assert_eq!(file_ops::find_in_folder(&dir.join("alias"), "walk", 2), (vec![], false));
    assert_eq!(list_dir(&dir.join("alias")), Listing::Ready { dirs: vec![], files: vec![] });
    let Listing::Ready { files, .. } = list_dir(&dir) else { panic!("listed") };
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["walk.takm"]);
}

#[test]
fn a_folder_on_disk_lists_tak_and_takm_side_by_side_with_their_sizes() {
    let _temp = tak_core::test_support::TempDir::new("tak_viewer_ws_takm");
    let dir = _temp.join(format!("tak_viewer_ws_takm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for (name, len) in [("a.tak", 3), ("a.takm", 5), ("B.TAKM", 2), ("notes.txt", 1), ("a.takm.part", 1)] {
        std::fs::write(dir.join(name), vec![0u8; len]).unwrap();
    }
    let Listing::Ready { dirs, files } = list_dir(&dir) else { panic!("listed") };
    assert_eq!(dirs, vec![dir.join("sub")]);
    let got: Vec<(&str, u64)> = files.iter().map(|f| (f.name.as_str(), f.size)).collect();
    assert_eq!(got, vec![("a.tak", 3), ("a.takm", 5), ("B.TAKM", 2)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_link_to_a_take_uses_the_target_metadata() {
    use std::os::unix::fs::symlink;

    let temp = tak_core::test_support::TempDir::new("tak_viewer_ws_take_link");
    let dir = temp.join("workspace");
    std::fs::create_dir(&dir).unwrap();
    let target = temp.join("original.tak");
    std::fs::write(&target, b"take data").unwrap();
    std::fs::write(dir.join("copy.takm"), b"copy").unwrap();
    let link = dir.join("original.TAK");
    symlink(&target, &link).unwrap();
    symlink(temp.join("missing.tak"), dir.join("broken.tak")).unwrap();
    symlink(&dir, dir.join("folder.tak")).unwrap();
    symlink(&target, dir.join("notes.txt")).unwrap();

    let Listing::Ready { dirs, files } = list_dir(&dir) else { panic!("listed") };
    assert!(dirs.is_empty());
    assert_eq!(files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["copy.takm", "original.TAK"]);
    let target_metadata = std::fs::metadata(&target).unwrap();
    assert_eq!(files[1].path, link);
    assert_eq!(files[1].size, target_metadata.len());
    assert_eq!(files[1].modified, target_metadata.modified().ok());
}

#[test]
fn ancestors_for_reveal() {
    let root = PathBuf::from("/r");
    let file = root.join("input").join("raw").join("x.tak");
    assert_eq!(ancestors_between(&root, &file), Some(vec![root.clone(), root.join("input"), root.join("input").join("raw")]));
    assert_eq!(ancestors_between(&root, &root.join("y.tak")), Some(vec![root.clone()]));
    assert_eq!(ancestors_between(&root, Path::new("/elsewhere/z.tak")), None);
}

#[test]
fn request_marks_loading_and_poll_fills() {
    let root = PathBuf::from("/r");
    let mut ws = Workspace::from_listings(vec![root.clone()], HashMap::new());
    ws.request(&root);
    assert!(ws.is_loading());
    ws.tx.send((root.clone(), Listing::Ready { dirs: vec![], files: vec![] })).unwrap();
    assert!(ws.poll());
    assert!(!ws.is_loading());
}

#[test]
fn add_root_reads_nothing_and_stops_at_ten() {
    let mut ws = Workspace::from_listings(vec![], HashMap::new());
    for k in 0..MAX_ROOTS {
        assert_eq!(ws.add_root(PathBuf::from(format!("/d{k}"))), AddRoot::Added);
    }
    assert!(ws.is_full());
    assert_eq!(ws.add_root(PathBuf::from("/d3")), AddRoot::AlreadyThere);
    assert_eq!(ws.add_root(PathBuf::from("/eleventh")), AddRoot::Full);
    assert_eq!(ws.roots().len(), MAX_ROOTS);
    assert_eq!(ws.roots()[0], PathBuf::from("/d0"));
    assert!(ws.listing(Path::new("/d0")).is_none(), "saving a folder must not read it");
    assert!(!ws.is_loading());
}

#[test]
fn same_folder_twice_is_kept_once() {
    let mut ws = Workspace::from_listings(vec![], HashMap::new());
    assert_eq!(ws.add_root(PathBuf::from("/a")), AddRoot::Added);
    assert_eq!(ws.add_root(PathBuf::from("/a/")), AddRoot::AlreadyThere);
    assert_eq!(ws.roots().len(), 1);
}

#[test]
fn remove_root_forgets_only_its_listings() {
    let (a, b) = (PathBuf::from("/a"), PathBuf::from("/b"));
    let empty = || Listing::Ready { dirs: vec![], files: vec![] };
    let mut m = HashMap::new();
    m.insert(a.clone(), empty());
    m.insert(a.join("sub"), empty());
    m.insert(b.clone(), empty());
    let mut ws = Workspace::from_listings(vec![a.clone(), b.clone()], m);
    assert!(ws.remove_root(&a));
    assert!(!ws.remove_root(&a));
    assert_eq!(ws.roots(), &[b.clone()]);
    assert!(ws.listing(&a).is_none() && ws.listing(&a.join("sub")).is_none());
    assert!(ws.listing(&b).is_some());
}

#[test]
fn remove_root_keeps_listings_covered_by_another_root() {
    let (a, inner) = (PathBuf::from("/a"), PathBuf::from("/a/in"));
    let mut m = HashMap::new();
    m.insert(inner.clone(), Listing::Ready { dirs: vec![], files: vec![] });
    let mut ws = Workspace::from_listings(vec![a.clone(), inner.clone()], m);
    ws.remove_root(&a);
    assert!(ws.listing(&inner).is_some());
}

#[test]
fn root_of_picks_deepest_saved_folder() {
    let ws = Workspace::from_listings(vec![PathBuf::from("/a"), PathBuf::from("/a/in"), PathBuf::from("/b")], HashMap::new());
    assert_eq!(ws.root_of(Path::new("/a/in/x/y.tak")), Some(Path::new("/a/in")));
    assert_eq!(ws.root_of(Path::new("/a/z.tak")), Some(Path::new("/a")));
    assert_eq!(ws.root_of(Path::new("/c/z.tak")), None);
}

#[test]
fn display_name_set_reset_and_forgotten_on_remove() {
    let (a, b) = (PathBuf::from("/data/gait_2026"), PathBuf::from("/data/other"));
    let mut ws = Workspace::from_listings(vec![a.clone(), b.clone()], HashMap::new());
    assert_eq!(ws.name_of(&a), None);
    ws.set_name(&a, "  보행 10명  ");
    assert_eq!(ws.name_of(&a), Some("보행 10명"), "trimmed, kept as typed");
    ws.set_name(&a, "");
    assert_eq!(ws.name_of(&a), None, "empty = back to the folder's own name");
    ws.set_name(&a, "gait_2026");
    assert_eq!(ws.name_of(&a), None, "same as the folder's own name = no extra name");
    ws.set_name(Path::new("/not/saved"), "x");
    assert_eq!(ws.names().count(), 0, "only saved folders get names");
    ws.set_name(&a, "보행");
    ws.set_name(&b, "기타");
    ws.remove_root(&a);
    assert_eq!(ws.name_of(&a), None);
    assert_eq!(ws.name_of(&b), Some("기타"));
    assert_eq!(ws.roots(), &[b.clone()], "renaming never touches the folder list order");
}

#[test]
fn folder_name_of_drive_root_is_the_whole_path() {
    assert_eq!(folder_name(Path::new("/data/gait")), "gait");
    assert_eq!(folder_name(Path::new("/")), "/");
}

#[test]
fn refresh_rereads_only_given_folders() {
    let root = PathBuf::from("/r");
    let mut m = HashMap::new();
    m.insert(root.clone(), Listing::Ready { dirs: vec![], files: vec![] });
    m.insert(root.join("closed"), Listing::Ready { dirs: vec![], files: vec![] });
    let mut ws = Workspace::from_listings(vec![root.clone()], m);
    ws.refresh(&[root.clone()]);
    assert_eq!(ws.listing(&root), Some(&Listing::Loading));
    assert!(ws.listing(&root.join("closed")).is_none());
}

// ───────────── Folder watcher ─────────────

/// A fresh, empty temp folder for one test.
fn temp(name: &str) -> tak_core::test_support::TempDir {
    tak_core::test_support::TempDir::new(&format!("tak_viewer_watch_{name}"))
}

fn names(l: &Listing) -> (Vec<String>, Vec<String>) {
    match l {
        Listing::Ready { dirs, files } => (dirs.iter().map(|d| folder_name(d)).collect(), files.iter().map(|f| f.name.clone()).collect()),
        other => panic!("not ready: {other:?}"),
    }
}

/// A watcher that knows `dirs` as they read now (as the screen would after expanding).
fn watcher(dirs: &[PathBuf], roots: &[PathBuf]) -> Watcher {
    let mut w = Watcher::default();
    w.set(dirs.iter().map(|d| (d.clone(), Some(Arc::new(list_dir(d))))).collect(), roots.to_vec(), HashSet::new());
    w
}

fn round(w: &mut Watcher) -> Vec<Report> {
    w.round(&mut |d: &Path| list_dir(d), &mut |d: &Path| d.is_dir())
}

#[test]
fn watcher_follows_take_files_in_an_expanded_folder_and_ignores_other_files() {
    let _dir_guard = temp("files");
    let dir = _dir_guard.to_path_buf();
    touch(&dir.join("a.takm"));
    let mut w = watcher(&[dir.clone()], &[dir.clone()]);
    assert!(round(&mut w).is_empty(), "nothing changed = nothing sent");
    touch(&dir.join("b.takm"));
    let r = round(&mut w);
    assert_eq!(r.len(), 1);
    let Report::Listing { dir: d, listing, gone } = &r[0] else { panic!("{r:?}") };
    assert_eq!(d, &dir);
    assert_eq!(names(listing).1, vec!["a.takm", "b.takm"], "a new .takm appears after one round");
    assert!(gone.is_empty());
    std::fs::remove_file(dir.join("a.takm")).unwrap();
    let r = round(&mut w);
    let Report::Listing { listing, .. } = &r[0] else { panic!() };
    assert_eq!(names(listing).1, vec!["b.takm"], "a deleted one disappears");
    std::fs::rename(dir.join("b.takm"), dir.join("S01_b.takm")).unwrap();
    let r = round(&mut w);
    let Report::Listing { listing, .. } = &r[0] else { panic!() };
    assert_eq!(names(listing).1, vec!["S01_b.takm"], "a renamed one shows the new name");
    touch(&dir.join("notes.txt"));
    touch(&dir.join("x.takm.part"));
    assert!(round(&mut w).is_empty(), "files the tree does not show change nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn watcher_new_subfolder_appears_and_a_removed_expanded_one_is_reported_gone() {
    let _root_guard = temp("subdirs");
    let root = _root_guard.to_path_buf();
    let sub = root.join("old_place");
    std::fs::create_dir_all(&sub).unwrap();
    touch(&sub.join("s.takm"));
    let mut w = watcher(&[root.clone(), sub.clone()], &[root.clone()]);
    std::fs::create_dir_all(root.join("S01")).unwrap();
    let r = round(&mut w);
    assert_eq!(r.len(), 1);
    let Report::Listing { listing, gone, .. } = &r[0] else { panic!() };
    assert_eq!(names(listing).0, vec!["old_place", "S01"]);
    assert!(gone.is_empty());
    // The regrouping case: the expanded folder moves away into a subject folder.
    std::fs::rename(&sub, root.join("S01").join("old_place")).unwrap();
    let r = round(&mut w);
    assert_eq!(r.len(), 1, "only the parent is reported; the vanished folder gets no error row: {r:?}");
    let Report::Listing { dir, listing, gone } = &r[0] else { panic!() };
    assert_eq!(dir, &root);
    assert_eq!(names(listing).0, vec!["S01"]);
    assert_eq!(gone, &vec![sub.clone()]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn watcher_reads_only_the_folders_it_was_given_and_only_checks_saved_folders_exist() {
    let _root_guard = temp("reads");
    let root = _root_guard.to_path_buf();
    let closed = root.join("closed");
    std::fs::create_dir_all(&closed).unwrap();
    let _other_root_guard = temp("reads_other");
    let other_root = _other_root_guard.to_path_buf();
    let mut w = watcher(&[root.clone()], &[root.clone(), other_root.clone()]);
    let (mut read, mut checked) = (Vec::new(), Vec::new());
    for _ in 0..3 {
        touch(&closed.join(format!("{}.takm", read.len())));
        w.round(
            &mut |d: &Path| {
                read.push(d.to_path_buf());
                list_dir(d)
            },
            &mut |d: &Path| {
                checked.push(d.to_path_buf());
                d.is_dir()
            },
        );
    }
    assert_eq!(read, vec![root.clone(); 3], "the collapsed sub-folder and the collapsed saved folder are never listed");
    assert_eq!(checked, vec![root.clone(), other_root.clone(), root.clone(), other_root.clone(), root.clone(), other_root.clone()]);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&other_root);
}

#[test]
fn watcher_marks_a_removed_saved_folder_missing_and_normal_again_when_back() {
    let _root_guard = temp("missing_root");
    let root = _root_guard.to_path_buf();
    touch(&root.join("a.tak"));
    let mut w = watcher(&[root.clone()], &[root.clone()]);
    std::fs::remove_dir_all(&root).unwrap();
    let r = round(&mut w);
    assert!(matches!(&r[..], [Report::Root { root: r0, missing: true }] if r0 == &root), "{r:?}");
    let mut reads = 0;
    assert!(w.round(&mut |d: &Path| { reads += 1; list_dir(d) }, &mut |d: &Path| d.is_dir()).is_empty(), "said once");
    assert_eq!(reads, 0, "a missing saved folder is not listed");
    std::fs::create_dir_all(&root).unwrap();
    let r = round(&mut w);
    assert!(matches!(&r[0], Report::Root { missing: false, .. }), "{r:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// Wait (max 10 s) until `poll` takes something.
fn poll_until(ws: &mut Workspace) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        if ws.poll() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// A workspace whose saved folder `root` is listed (the listing came from a real read).
fn listed(root: &Path) -> Workspace {
    let mut ws = Workspace::new(eframe::egui::Context::default());
    ws.add_root(root.to_path_buf());
    ws.request(root);
    assert!(poll_until(&mut ws));
    ws
}

#[test]
fn a_crashed_folder_reader_finishes_loading_and_can_be_retried() {
    let root = temp("listing_crashed");
    let mut ws = Workspace::new(eframe::egui::Context::default());
    ws.add_root(root.to_path_buf());
    ws.request_with(&root, |_| panic!("folder worker stopped"));
    assert!(poll_until(&mut ws), "the worker left the folder loading");
    assert!(matches!(ws.listing(&root), Some(Listing::Failed(why)) if !why.is_empty()));
    assert!(!ws.is_loading());
    ws.relist(&root);
    assert!(poll_until(&mut ws));
    assert!(matches!(ws.listing(&root), Some(Listing::Ready { .. })));
}

#[test]
fn a_folder_is_listed_before_the_window_wakes() {
    let root = temp("listed_first");
    touch(&root.join("a.takm"));
    let (ctx, wakes) = crate::platform::work_queue::TestWakes::new();
    let mut ws = Workspace::new(ctx);
    ws.add_root(root.to_path_buf());
    ws.request(&root);
    assert!(ws.is_loading());
    assert_eq!(wakes.next(|| assert!(ws.poll())), None);
    assert_eq!(ws.loaded_files().len(), 1);
}

#[test]
fn running_watcher_sends_changes_by_itself_and_asks_for_a_repaint_only_then() {
    let _root_guard = temp("thread");
    let root = _root_guard.to_path_buf();
    let mut ws = listed(&root);
    ws.start_watch_every(Duration::from_millis(20));
    ws.watch(&[root.clone()]);
    // Let the idle watcher finish three real rounds before inspecting its output.
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let (rounds, wakes, _) = loop {
        let counts = ws.watch_counts();
        if counts.0 >= 3 { break counts; }
        watchdog.pause(|| format!("idle watcher for {root:?} has finished {} rounds", counts.0));
    };
    assert!(rounds >= 3, "rounds keep running ({rounds})");
    assert_eq!(wakes, 0, "an idle window is never woken by the watcher");
    assert!(!ws.poll());
    // A new file shows up without ↻.
    touch(&root.join("new.takm"));
    assert!(poll_until(&mut ws), "the change arrives by itself");
    assert_eq!(ws.siblings(&root.join("new.takm")).unwrap().len(), 1, "PageUp / PageDown see it");
    assert_eq!(ws.loaded_files().len(), 1, "the search box sees it");
    // The watcher sends the listing before it records the wake for that round.
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while ws.watch_counts().1 == 0 {
        watchdog.pause(|| format!("watcher published the listing for {root:?}, but no wake yet"));
    }
    assert_eq!(ws.watch_counts().1, 1, "one repaint for one change");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn minimized_window_stops_rounds_and_showing_it_runs_one_at_once() {
    let _root_guard = temp("minimized");
    let root = _root_guard.to_path_buf();
    let mut ws = listed(&root);
    ws.start_watch_every(Duration::from_millis(20));
    ws.watch(&[root.clone()]);
    ws.set_minimized(true);
    std::thread::sleep(Duration::from_millis(100));
    let rounds = ws.watch_counts().0;
    touch(&root.join("while_minimized.takm"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ws.watch_counts().0, rounds, "no rounds while minimized");
    assert!(!ws.poll());
    drop(ws);
    // Shown again: one round at once even with a long interval.
    let mut ws = listed(&root);
    ws.start_watch_every(Duration::from_secs(3600));
    ws.watch(&[root.clone()]);
    ws.set_minimized(true);
    touch(&root.join("second.takm"));
    let t0 = Instant::now();
    ws.set_minimized(false);
    assert!(poll_until(&mut ws), "shown again = a round at once");
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert_eq!(ws.watch_counts().0, 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn watcher_thread_ends_when_the_workspace_is_dropped() {
    let mut ws = Workspace::from_listings(vec![], HashMap::new());
    ws.start_watch_every(Duration::from_millis(10));
    let alive = ws.watch_alive();
    assert!(alive.upgrade().is_some());
    drop(ws);
    let t0 = Instant::now();
    while alive.upgrade().is_some() {
        assert!(t0.elapsed() < Duration::from_secs(5), "thread still running");
        std::thread::sleep(Duration::from_millis(2));
    }
    // Also while minimized (the thread waits without a timeout then).
    let mut ws = Workspace::from_listings(vec![], HashMap::new());
    ws.start_watch_every(Duration::from_millis(10));
    ws.set_minimized(true);
    let alive = ws.watch_alive();
    drop(ws);
    let t0 = Instant::now();
    while alive.upgrade().is_some() {
        assert!(t0.elapsed() < Duration::from_secs(5), "thread still running");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn command_runs_and_tests_never_start_the_watcher() {
    // `--headless`, `--screenshot`, `--capture`, `--bench` all build the app through
    // `TakViewerApp::build`; only `main.rs` starts the watcher, for the real window.
    let app = crate::app::TakViewerApp::build(&eframe::egui::Context::default(), None, vec![], None, None);
    assert!(!app.workspace_watching());
    assert!(!Workspace::new(eframe::egui::Context::default()).is_watching());
}
