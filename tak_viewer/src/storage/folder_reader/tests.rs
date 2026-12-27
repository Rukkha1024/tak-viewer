use super::*;
use std::sync::{Condvar, Mutex};
use std::thread::ThreadId;
use tak_core::test_support::TempDir;

const DISK: LocalDisk = LocalDisk { utc_offset_minutes: 540 };

fn go() -> AtomicBool { AtomicBool::new(false) }

fn names(folder: &Folder) -> Vec<&str> { folder.entries.iter().map(|entry| entry.name.as_str()).collect() }

/// A real folder whose answers wait at a gate, as a slow network drive does. It fails the test
/// when anybody asks it on the thread that made it.
pub(crate) struct Gate {
    drawing: ThreadId,
    open: Mutex<bool>,
    opened: Condvar,
    pub asked: Mutex<Vec<String>>,
}

impl Gate {
    pub fn new(open: bool) -> Arc<Self> {
        Arc::new(Gate { drawing: std::thread::current().id(), open: Mutex::new(open), opened: Condvar::new(), asked: Mutex::default() })
    }

    pub fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }

    pub fn close(&self) { *self.open.lock().unwrap() = false; }

    pub fn count(&self, question: &str) -> usize { self.asked.lock().unwrap().iter().filter(|asked| asked.starts_with(question)).count() }

    fn pass(&self, question: String) {
        assert_ne!(std::thread::current().id(), self.drawing, "{question}: the drawing thread asked the disk");
        self.asked.lock().unwrap().push(question);
        let open = self.open.lock().unwrap();
        drop(self.opened.wait_while(open, |open| !*open).unwrap());
    }
}

impl Disk for Gate {
    fn read(&self, dir: &Path, stop: &AtomicBool) -> Result<Folder, String> {
        self.pass(format!("read {}", folder_name(dir)));
        DISK.read(dir, stop)
    }
    fn search(&self, dir: &Path, needle: &str, stop: &AtomicBool) -> Result<Folder, String> {
        self.pass(format!("search {} {needle}", folder_name(dir)));
        DISK.search(dir, needle, stop)
    }
    fn refuses(&self, dir: &Path) -> Option<String> {
        self.pass(format!("refuses {}", folder_name(dir)));
        DISK.refuses(dir)
    }
    fn free_names(&self, dir: &Path, wanted: &[String]) -> Vec<String> {
        self.pass(format!("names {}", folder_name(dir)));
        DISK.free_names(dir, wanted)
    }
    fn this_pc(&self) -> Vec<(PathBuf, String)> {
        self.pass("this pc".into());
        vec![]
    }
}

pub(crate) fn write(dir: &Path, name: &str, bytes: usize) { std::fs::write(dir.join(name), vec![0; bytes]).unwrap(); }

#[test]
fn a_folder_lists_folders_first_then_c3d_files_with_date_and_size() {
    let dir = TempDir::new("reader_list");
    for name in ["Zoo", "day 1", ".hidden", "$RECYCLE.BIN"] { std::fs::create_dir(dir.join(name)).unwrap(); }
    for (name, bytes) in [("walk_02.c3d", 1_468_006), ("Walk_01.C3D", 10), ("walk.tak", 9), ("note.txt", 9)] { write(&dir, name, bytes); }
    std::fs::File::options().write(true).open(dir.join("walk_02.c3d")).unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_798_157_520)).unwrap();
    let folder = DISK.read(&dir, &go()).unwrap();
    assert_eq!(names(&folder), ["day 1", "Zoo", "Walk_01.C3D", "walk_02.c3d"]);
    assert_eq!(folder.dirs().count(), 2);
    let last = &folder.entries[3];
    assert_eq!((last.date.as_str(), last.size_text.as_str()), ("2026-12-25 09:12", "1.4 MB"));
    assert_eq!((folder.entries[0].size_text.as_str(), folder.entries[2].size_text.as_str()), ("", "1 KB"));
    assert_eq!(folder.entries[0].date.len(), 16, "a folder has its date too");
}

#[test]
fn sorting_keeps_folders_above_files_in_every_column() {
    let entry = |name: &str, is_dir, size, second| Entry::new(Path::new("/d"),
        RawEntry { name: name.into(), is_dir, size, modified: Some(UNIX_EPOCH + Duration::from_secs(second)) }, String::new());
    let folder = Folder::new(vec![entry("b.c3d", false, 5, 1), entry("A.c3d", false, 5, 3), entry("c.c3d", false, 9, 2), entry("Day", true, 0, 9), entry("Art", true, 0, 1)], false);
    let order = |column, down| folder.order(Sort { column, down }).into_iter().map(|row| folder.entries[row as usize].name.as_str()).collect::<Vec<_>>();
    assert_eq!(order(Column::Name, false), ["Art", "Day", "A.c3d", "b.c3d", "c.c3d"]);
    assert_eq!(order(Column::Name, true), ["Day", "Art", "c.c3d", "b.c3d", "A.c3d"]);
    assert_eq!(order(Column::Date, true), ["Day", "Art", "A.c3d", "c.c3d", "b.c3d"]);
    assert_eq!(order(Column::Size, true), ["Art", "Day", "c.c3d", "A.c3d", "b.c3d"], "equal sizes in name order");
}

#[test]
fn taken_names_get_the_next_free_number_also_within_one_batch() {
    let dir = TempDir::new("reader_names");
    for name in ["walk.c3d", "walk (1).c3d", "run.c3d"] { write(&dir, name, 1); }
    std::fs::create_dir(dir.join("jump.c3d")).unwrap();
    let wanted = ["walk.c3d", "walk.c3d", "new.c3d", "NEW.c3d", "jump.c3d", "a.b.c3d"].map(String::from);
    assert_eq!(DISK.free_names(&dir, &wanted), ["walk (2).c3d", "walk (3).c3d", "new.c3d", "NEW (1).c3d", "jump (1).c3d", "a.b.c3d"]);
}

#[test]
fn a_lost_folder_and_one_without_the_right_to_write_say_so_and_make_nothing() {
    let dir = TempDir::new("reader_refuses");
    let lost = dir.join("gone");
    assert_eq!(DISK.read(&lost, &go()).unwrap_err(), "이 폴더를 찾을 수 없어요. 다른 폴더를 골라 주세요.");
    assert_eq!(DISK.refuses(&lost).unwrap(), "이 폴더를 찾을 수 없어요. 다른 폴더를 골라 주세요.");
    assert_eq!(DISK.refuses(&dir), None);
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0, "the question leaves no file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let closed = dir.join("closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(DISK.refuses(&closed).unwrap(), "이 폴더에는 파일을 쓸 권한이 없어요. 다른 폴더를 골라 주세요.");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(DISK.read(&closed, &go()).unwrap_err(), "이 폴더를 읽을 수 없어요. 다른 폴더를 골라 주세요.");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_search_goes_into_subfolders_and_ends_at_its_limits() {
    let dir = TempDir::new("reader_search");
    std::fs::create_dir_all(dir.join("Day 1/Walks")).unwrap();
    for name in ["walk_01.c3d", "run.c3d", "walk.tak", "Day 1/walk_a.c3d", "Day 1/Walks/WALK_b.c3d"] { write(&dir, name, 1); }
    let found = DISK.search(&dir, "walk", &go()).unwrap();
    let hits: Vec<(&str, String)> = found.entries.iter().map(|entry| (entry.name.as_str(), entry.inside.clone())).collect();
    assert_eq!(hits, [("Walks", "Day 1".into()), ("walk_01.c3d", folder_name(&dir)), ("walk_a.c3d", "Day 1".into()), ("WALK_b.c3d", "Walks".into())]);
    assert!(!found.cut);

    // A drive without an end: every folder holds another one.
    let endless = |reads: &std::cell::Cell<usize>, files: usize| {
        reads.set(reads.get() + 1);
        let raw = |name: String, is_dir| RawEntry { name, is_dir, size: 0, modified: None };
        let entries = (0..files).map(|k| raw(format!("walk{k}.c3d"), false)).chain([raw("more".into(), true)]);
        Ok(Folder::new(entries.map(|raw| Entry::new(Path::new("/n"), raw, String::new())).collect(), false))
    };
    let later = Instant::now() + Duration::from_secs(600);
    let reads = std::cell::Cell::new(0);
    assert!(search_below(Path::new("/n"), "walk", &go(), later, |_| endless(&reads, 0)).unwrap().cut);
    assert_eq!(reads.replace(0), SEARCH_FOLDERS);
    let many = search_below(Path::new("/n"), "walk", &go(), later, |_| endless(&reads, 700)).unwrap();
    assert_eq!((many.entries.len(), many.cut, reads.replace(0)), (SEARCH_HITS, true, 3));
    assert!(search_below(Path::new("/n"), "walk", &go(), Instant::now(), |_| endless(&reads, 1)).unwrap().cut);
    assert_eq!(reads.replace(0), 0, "no time left");
    let stop = go();
    search_below(Path::new("/n"), "walk", &stop, later, |_| { if reads.get() == 4 { stop.store(true, Ordering::Relaxed); } endless(&reads, 1) }).unwrap();
    assert_eq!(reads.get(), 5, "stopped at the next folder");
}

#[test]
fn a_read_nobody_needs_stops_and_starts_again_when_it_is_needed_again() {
    let dir = TempDir::new("reader_stop");
    write(&dir, "a.c3d", 1);
    let gate = Gate::new(false);
    let mut reader = Reader::new(gate.clone(), egui::Context::default());
    let wait = |ready: &mut dyn FnMut() -> bool| {
        let start = Instant::now();
        while !ready() { assert!(start.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(1)); }
    };
    reader.read(&dir);
    reader.read(&dir);
    wait(&mut || gate.count("read") == 1);
    reader.keep_only(|_| false);
    assert!(!reader.is_reading(&dir));
    reader.read(&dir);
    assert!(reader.is_reading(&dir));
    assert_eq!(gate.count("read"), 1, "one thread per folder, even for a lost drive");
    gate.open();
    let mut answer = None;
    wait(&mut || { answer = reader.poll(); answer.is_some() });
    assert!(matches!(answer, Some(Answer::Folder(_, Ok(folder))) if names(&folder) == ["a.c3d"]));
    assert_eq!(gate.count("read"), 2);
    assert!(!reader.is_reading(&dir));
}

/// The answer is in the queue, and nobody took it before the folder is asked again.
#[test]
fn an_answer_older_than_the_question_is_dropped_and_the_folder_read_once_more() {
    let dir = TempDir::new("reader_again");
    let gate = Gate::new(true);
    let mut reader = Reader::new(gate.clone(), egui::Context::default());
    reader.read(&dir);
    let older = reader.rx.recv().unwrap();
    reader.tx.send(older).unwrap();
    write(&dir, "new.c3d", 1);
    reader.read_again(&dir);
    assert_eq!(gate.count("read"), 1, "one thread per folder");
    let begin = Instant::now();
    let answer = loop {
        if let Some(answer) = reader.poll() { break answer; }
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(matches!(answer, Answer::Folder(_, Ok(folder)) if names(&folder) == ["new.c3d"]));
    assert_eq!(gate.count("read"), 2);
    assert!(!reader.is_reading(&dir) && reader.poll().is_none());
}
