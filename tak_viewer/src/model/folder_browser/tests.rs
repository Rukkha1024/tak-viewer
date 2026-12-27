use super::*;
use crate::storage::folder_reader::tests::{write, Gate};
use crate::storage::folder_reader::{Disk, Folder};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tak_core::test_support::TempDir;

/// Saved folder `Gait` with `Walk/{Day 1, Day 2}`, `Static` and files in `Walk`, and a saved folder `Balance`.
fn gait(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    for folder in ["Gait/Walk/Day 1", "Gait/Walk/Day 2", "Gait/Static", "Balance/Old"] { std::fs::create_dir_all(dir.join(folder)).unwrap(); }
    for (file, bytes) in [("walk_01.c3d", 300_000), ("walk_02.c3d", 200), ("Day 1/walk_a.c3d", 5)] { write(&dir.join("Gait/Walk"), file, bytes); }
    dir
}

fn start(dir: &Path, here: &str) -> Start {
    Start {
        workspace: vec![(dir.join("Gait"), "Gait".into()), (dir.join("Balance"), "Balance".into())],
        recent: vec![dir.join("Gait/Walk/Day 1")], here: dir.join(here), fallback: None, wanted: vec!["walk_01.c3d".into()],
    }
}

/// A slow folder: its first answer tells what was there when it was asked, and comes only after `release`.
struct Late { slow: &'static str, gate: Arc<Gate>, answered: AtomicBool, released: AtomicBool }

impl Late {
    fn new(slow: &'static str) -> Arc<Self> {
        Arc::new(Late { slow, gate: Gate::new(true), answered: AtomicBool::new(false), released: AtomicBool::new(false) })
    }

    fn until(flag: &AtomicBool) {
        let begin = Instant::now();
        while !flag.load(Ordering::SeqCst) {
            assert!(begin.elapsed() < Duration::from_secs(20), "the slow folder");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_for_its_answer(&self) { Self::until(&self.answered); }
    fn release(&self) { self.released.store(true, Ordering::SeqCst); }
}

impl Disk for Late {
    fn read(&self, dir: &Path, stop: &AtomicBool) -> Result<Folder, String> {
        let result = self.gate.read(dir, stop);
        if dir.ends_with(self.slow) && !self.answered.swap(true, Ordering::SeqCst) { Self::until(&self.released); }
        result
    }
    fn search(&self, dir: &Path, needle: &str, stop: &AtomicBool) -> Result<Folder, String> { self.gate.search(dir, needle, stop) }
    fn refuses(&self, dir: &Path) -> Option<String> { self.gate.refuses(dir) }
    fn free_names(&self, dir: &Path, wanted: &[String]) -> Vec<String> { self.gate.free_names(dir, wanted) }
    fn this_pc(&self) -> Vec<(PathBuf, String)> { self.gate.this_pc() }
}

fn open(gate: &Arc<Gate>, start: Start) -> Browser { Browser::new(gate.clone(), egui::Context::default(), start) }

pub(crate) fn wait(browser: &mut Browser, what: &str, ready: impl Fn(&Browser) -> bool) {
    let begin = Instant::now();
    loop {
        browser.poll();
        if ready(browser) { return; }
        assert!(begin.elapsed() < Duration::from_secs(20), "{what}: {:?} {:?}", browser.here(), browser.problem());
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn shown(browser: &Browser) -> Vec<String> {
    let (folder, rows) = browser.rows().expect("a list");
    rows.iter().map(|&row| folder.entries[row as usize].name.clone()).collect()
}

fn listed(browser: &Browser) -> bool { browser.ready() && browser.rows().is_some() }

fn tree(browser: &Browser) -> Vec<String> {
    browser.tree().iter().map(|row| format!("{}{}{}{}{}", "  ".repeat(row.depth), match row.fold { Some(true) => "v ", Some(false) => "> ", None => "" },
        row.name, if row.hint.is_empty() { String::new() } else { format!(" ({})", row.hint) }, if row.here { " <" } else { "" })).collect()
}

fn path(browser: &Browser) -> String { browser.steps().iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(" > ") }

#[test]
fn the_folder_opens_with_its_tree_path_list_and_free_name() {
    let dir = gait("browser_open");
    let mut browser = open(&Gate::new(true), start(&dir, "Gait/Walk"));
    wait(&mut browser, "open", listed);
    wait(&mut browser, "tree", |b| !tree(b).iter().any(|row| row.contains("Loading")));
    assert_eq!(shown(&browser), ["Day 1", "Day 2", "walk_01.c3d", "walk_02.c3d"]);
    assert_eq!(browser.names(), ["walk_01 (1).c3d"]);
    assert_eq!(path(&browser), "Gait > Walk");
    assert_eq!(tree(&browser), ["v WORKSPACE (2/10)", "  v Gait", "    > Static", "    v Walk <", "      > Day 1", "      > Day 2", "  > Balance",
        "v Recent Folders", "  Day 1 (Gait › Walk)", "v This PC"]);
}

#[test]
fn back_forward_and_up_go_where_the_person_was() {
    let dir = gait("browser_history");
    let mut browser = open(&Gate::new(true), start(&dir, "Gait/Walk"));
    assert!(!browser.can_back() && !browser.can_forward());
    browser.go(None, dir.join("Gait/Walk/Day 1"));
    browser.go(Some(Group::Workspace), dir.join("Balance"));
    browser.go_back();
    assert_eq!((browser.here(), browser.can_forward()), (&*dir.join("Gait/Walk/Day 1"), true));
    let above = browser.above().unwrap().to_path_buf();
    browser.go(None, above);
    assert_eq!(browser.here(), dir.join("Gait/Walk"));
    assert!(!browser.can_forward(), "a new way forgets the old one");
    browser.go_back();
    browser.go_back();
    assert_eq!((browser.here(), browser.can_back()), (&*dir.join("Gait/Walk"), false));
    browser.go_forward();
    browser.go_forward();
    assert_eq!((browser.here(), browser.can_forward()), (&*dir.join("Gait/Walk"), false));
    // Above the saved folder the path goes on from the drive.
    browser.go(None, dir.to_path_buf());
    assert!(browser.steps().len() > 2 && browser.steps().last().unwrap().1 == *dir);
    let same = browser.here().to_path_buf();
    browser.go(None, same);
    browser.go_back();
    assert_eq!(browser.here(), dir.join("Gait/Walk"), "the same folder twice is one step");
}

#[test]
fn a_click_on_a_column_sorts_and_a_second_one_turns_it() {
    let dir = gait("browser_sort");
    let mut browser = open(&Gate::new(true), start(&dir, "Gait/Walk"));
    wait(&mut browser, "open", listed);
    browser.sort_by(Column::Size);
    assert_eq!(shown(&browser).len(), 4, "the old order stays until the new one is there");
    wait(&mut browser, "largest first", |b| shown(b) == ["Day 1", "Day 2", "walk_01.c3d", "walk_02.c3d"] && b.rows.as_ref().unwrap().1.column == Column::Size);
    browser.sort_by(Column::Size);
    wait(&mut browser, "smallest first", |b| shown(b)[2..] == ["walk_02.c3d", "walk_01.c3d"]);
    browser.sort_by(Column::Name);
    assert_eq!(shown(&browser)[2..], ["walk_01.c3d", "walk_02.c3d"]);
    // The order stays in the next folder.
    browser.sort_by(Column::Name);
    browser.go(None, dir.join("Gait"));
    wait(&mut browser, "next folder", listed);
    assert_eq!(shown(&browser), ["Walk", "Static"]);
}

#[test]
fn a_search_finds_files_in_subfolders_and_stops_with_the_text_or_the_folder() {
    let dir = gait("browser_search");
    let gate = Gate::new(true);
    let mut browser = open(&gate, start(&dir, "Gait"));
    wait(&mut browser, "open", listed);
    browser.search = "WALK_".into();
    wait(&mut browser, "hits", |b| b.progress().as_deref() == Some("3 found"));
    assert_eq!(shown(&browser), ["walk_01.c3d", "walk_02.c3d", "walk_a.c3d"]);
    let (hits, _) = browser.rows().unwrap();
    assert_eq!(hits.entries[2].inside, "Day 1");
    gate.close();
    for text in ["w", "wa", "wal"] { browser.search = text.into(); browser.poll(); }
    assert_eq!(browser.progress().as_deref(), Some("Searching…"));
    assert_eq!(shown(&browser).len(), 3, "the last hits stay until then");
    assert!(gate.count("search") <= 2, "one search at a time in a folder: {:?}", gate.asked.lock().unwrap());
    browser.go(None, dir.join("Balance"));
    assert_eq!((browser.search.as_str(), browser.progress().as_deref()), ("", Some("Loading…")));
    gate.open();
    wait(&mut browser, "Balance", listed);
    assert_eq!(shown(&browser), ["Old"]);
    browser.search = "nothing".into();
    wait(&mut browser, "no hit", |b| b.progress().as_deref() == Some("0 found"));
    assert!(shown(&browser).is_empty() && browser.problem().is_none(), "no words in the list");
    browser.search.clear();
    browser.poll();
    assert_eq!(shown(&browser), ["Old"]);
    // The folder went away after it was read.
    std::fs::remove_dir_all(dir.join("Balance")).unwrap();
    browser.search = "old".into();
    wait(&mut browser, "the folder is gone", |b| b.problem().is_some());
    assert_eq!(browser.problem(), Some("이 폴더를 찾을 수 없어요. 다른 폴더를 골라 주세요."));
    assert!(!browser.ready() && browser.progress().is_none() && !browser.is_waiting());
}

#[test]
fn a_slow_folder_shows_loading_and_the_person_can_go_on() {
    let dir = gait("browser_slow");
    let gate = Gate::new(false);
    let begin = Instant::now();
    let mut browser = open(&gate, start(&dir, "Gait/Walk"));
    for _ in 0..50 { browser.poll(); }
    assert_eq!((browser.progress().as_deref(), browser.problem(), browser.ready()), (Some("Loading…"), None, false));
    assert_eq!(browser.names(), ["walk_01.c3d"]);
    // Going away and back asks the slow folder once.
    for _ in 0..5 {
        browser.go(None, dir.join("Balance"));
        browser.poll();
        browser.go(None, dir.join("Gait/Walk"));
        browser.poll();
    }
    assert!(begin.elapsed() < Duration::from_secs(5), "nothing waits for the disk");
    assert!(gate.count("read Walk") <= 1);
    gate.open();
    wait(&mut browser, "the slow folder", listed);
    assert_eq!(shown(&browser), ["Day 1", "Day 2", "walk_01.c3d", "walk_02.c3d"]);
    assert_eq!(browser.names(), ["walk_01 (1).c3d"]);
}

#[test]
fn a_slow_folder_entered_again_shows_what_is_in_it_now() {
    let dir = gait("browser_again");
    let disk = Late::new("Balance");
    let mut browser = Browser::new(disk.clone(), egui::Context::default(), start(&dir, "Balance"));
    disk.wait_for_its_answer();
    browser.go(None, dir.join("Gait"));
    browser.poll();
    std::fs::create_dir(dir.join("Balance/Newer")).unwrap();
    browser.go_back();
    browser.poll();
    disk.release();
    wait(&mut browser, "the slow folder", listed);
    assert_eq!(shown(&browser), ["Newer", "Old"]);
    assert_eq!(disk.gate.count("read Balance"), 2, "once more, not more often");
}

#[test]
fn a_new_folder_is_in_the_tree_also_when_its_parent_was_still_being_read() {
    let dir = gait("browser_new_slow");
    let disk = Late::new("Balance");
    let mut browser = Browser::new(disk.clone(), egui::Context::default(), start(&dir, "Balance"));
    disk.wait_for_its_answer();
    wait(&mut browser, "takes files", Browser::can_name_folder);
    assert!(browser.rows().is_none(), "New Folder works before the list is there");
    browser.start_draft();
    browser.draft.as_mut().unwrap().name = "Exports".into();
    let op = browser.commit_draft().unwrap();
    assert!(crate::storage::file_ops::run(&op).done.is_some());
    browser.draft_done(Ok(dir.join("Balance/Exports")));
    browser.poll();
    disk.release();
    wait(&mut browser, "the new folder", |b| listed(b) && tree(b).contains(&"    Exports <".to_owned()));
    assert_eq!(disk.gate.count("read Balance"), 2, "once more, not more often");
}

#[test]
fn a_lost_folder_says_so_and_the_last_export_folder_gives_way_to_the_one_of_the_take() {
    let dir = gait("browser_lost");
    let gate = Gate::new(true);
    let lost = |fallback| Start { fallback, ..start(&dir, "Exports") };
    let mut browser = open(&gate, lost(None));
    wait(&mut browser, "lost", |b| b.problem().is_some());
    assert_eq!(browser.problem(), Some("이 폴더를 찾을 수 없어요. 다른 폴더를 골라 주세요."));
    assert!(!browser.ready() && !browser.can_name_folder());
    // It is there again.
    browser.go(None, dir.join("Balance"));
    std::fs::create_dir(dir.join("Exports")).unwrap();
    // The window draws at least one frame between two clicks.
    browser.poll();
    browser.go_back();
    wait(&mut browser, "back again", listed);
    assert!(shown(&browser).is_empty() && browser.problem().is_none() && browser.progress().is_none(), "an empty folder is just empty and takes files");
    std::fs::remove_dir(dir.join("Exports")).unwrap();
    let mut browser = open(&gate, lost(Some(dir.join("Gait/Walk"))));
    wait(&mut browser, "the folder of the take", |b| { assert!(b.problem().is_none()); listed(b) });
    assert_eq!((browser.here(), browser.can_back()), (&*dir.join("Gait/Walk"), false));
}

#[cfg(unix)]
#[test]
fn a_folder_that_takes_no_files_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let dir = gait("browser_closed");
    let walk = dir.join("Gait/Walk");
    std::fs::set_permissions(&walk, std::fs::Permissions::from_mode(0o555)).unwrap();
    let mut browser = open(&Gate::new(true), start(&dir, "Gait/Walk"));
    wait(&mut browser, "closed", |b| b.problem().is_some());
    assert_eq!(browser.problem(), Some("이 폴더에는 파일을 쓸 권한이 없어요. 다른 폴더를 골라 주세요."));
    assert!(!browser.ready());
    browser.go(None, dir.join("Balance"));
    wait(&mut browser, "another folder", listed);
    std::fs::set_permissions(&walk, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_new_folder_is_named_in_the_list_and_opens() {
    let dir = gait("browser_new_folder");
    std::fs::create_dir(dir.join("Balance/New Folder")).unwrap();
    let mut browser = open(&Gate::new(true), start(&dir, "Balance"));
    wait(&mut browser, "open", listed);
    browser.start_draft();
    let name = |browser: &mut Browser, text: &str| browser.draft.as_mut().unwrap().name = text.into();
    assert_eq!(browser.draft.as_ref().unwrap().name, "New Folder 2");
    name(&mut browser, "a/b");
    assert_eq!(browser.commit_draft(), None);
    assert_eq!(browser.problem(), Some("이름에 '/'는 쓸 수 없어요."));
    name(&mut browser, "Old");
    let op = browser.commit_draft().unwrap();
    assert_eq!(browser.commit_draft(), None, "asked once");
    let outcome = crate::storage::file_ops::run(&op);
    browser.draft_done(Err(outcome.skipped[0].clone()));
    assert_eq!(browser.problem(), Some("같은 이름이 이미 있어요: Old"));
    name(&mut browser, "Exports");
    let Some(op) = browser.commit_draft() else { panic!("a good name") };
    assert!(crate::storage::file_ops::run(&op).done.is_some());
    browser.draft_done(Ok(dir.join("Balance/Exports")));
    wait(&mut browser, "the new folder", |b| listed(b) && tree(b).contains(&"    Exports <".to_owned()));
    assert_eq!((path(&browser), browser.draft.is_none()), ("Balance > Exports".into(), true));
    assert_eq!(browser.names(), ["walk_01.c3d"]);
}

#[test]
fn new_wanted_names_are_checked_without_closing_the_folder() {
    let dir = gait("browser_names");
    let mut browser = open(&Gate::new(true), start(&dir, "Gait/Walk"));
    wait(&mut browser, "open", listed);
    browser.want(vec!["walk_02.c3d".into(), "run.c3d".into(), "run.c3d".into()]);
    assert!(browser.ready(), "Export stays on while a name is typed");
    wait(&mut browser, "names", |b| b.names() == ["walk_02 (1).c3d", "run.c3d", "run (1).c3d"]);
}
