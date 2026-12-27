//! Test-only scratch ownership. Declare guards before files, workers, and app fixtures.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Stop one save on its own worker. Other documents and parallel tests run freely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavePoint { Visible, Accepted, Synced, Unlocked, BeforeReply, Replied }

type SaveHook = (PathBuf, SavePoint, Box<dyn FnOnce(&Path) + Send>);
static SAVE_HOOKS: std::sync::Mutex<Vec<SaveHook>> = std::sync::Mutex::new(Vec::new());

pub fn at_save_point(path: &Path, point: SavePoint, action: impl FnOnce(&Path) + Send + 'static) {
    let key = crate::takm::canonical_target(path).unwrap();
    SAVE_HOOKS.lock().unwrap().push((key, point, Box::new(action)));
}

pub fn reach_save_point(path: &Path, point: SavePoint) {
    let action = {
        let mut hooks = SAVE_HOOKS.lock().unwrap();
        let Some(i) = hooks.iter().position(|(key, at, _)| *at == point && key == path) else { return };
        hooks.swap_remove(i).2
    };
    action(path);
}

/// An exclusively created scratch directory, removed on success and panic unwinding.
/// It deliberately is not Clone: cloning its dereferenced path does not transfer ownership.
#[derive(Debug)]
pub struct TempDir(PathBuf);

/// Stable libtest has no --shuffle. Print the dispatch order for each stress run.
pub fn shuffled_threads(cases: &mut [(&str, fn())]) {
    use std::hash::BuildHasher;
    let random = std::collections::hash_map::RandomState::new();
    cases.sort_by_key(|(name, _)| random.hash_one(name));
    println!("dispatch {:?}", cases.iter().map(|x| x.0).collect::<Vec<_>>());
    std::thread::scope(|scope| {
        for &(_, run) in cases.iter() { scope.spawn(run); }
    });
}

/// Run `lane(0..count)` side by side and return the results in order. For tests that wait for the disk
/// or read the same large file again and again. The messages of all failed lanes come again at the end:
/// the other lanes wrote after the first message.
pub fn lanes<T: Send>(count: usize, lane: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let ended: Vec<_> = std::thread::scope(|scope| {
        let lane = &lane;
        let running: Vec<_> = (0..count).map(|n| scope.spawn(move || lane(n))).collect();
        running.into_iter().map(|lane| lane.join()).collect()
    });
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    for part in ended {
        match part {
            Ok(part) => done.push(part),
            Err(panic) => failed.push(match panic.downcast::<String>() {
                Ok(text) => *text,
                Err(_) => "a lane failed, see its message above".into(),
            }),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    done
}

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let parent = std::env::var_os("TAK_TEST_SCRATCH_ROOT")
            .map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        Self::new_in(&parent, prefix)
    }

    pub fn new_in(parent: &Path, prefix: &str) -> Self {
        let prefix: String = prefix.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        for _ in 0..100 {
            let path = parent.join(format!("{prefix}_{}_{}_{}", std::process::id(), nonce, NEXT.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot create test scratch {}: {e}", path.display()),
            }
        }
        panic!("cannot allocate unique test scratch under {}", parent.display());
    }
}

impl std::ops::Deref for TempDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf { &self.0 }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path { &self.0 }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Background file handles can close just after a fixture is dropped on Windows.
        for attempt in 0..20 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) if attempt < 19 => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) if std::thread::panicking() => {
                    eprintln!("test scratch cleanup failed for {}: {e}", self.0.display());
                }
                Err(e) => panic!("test scratch cleanup failed for {}: {e}", self.0.display()),
            }
        }
    }
}

pub fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

/// A one-byte file.
pub fn touch(path: &Path) {
    std::fs::write(path, b"x").unwrap();
}

/// The recording for the opt-in tests, a TAK with EMG, named by `TAK_SELECTIVE_TEST_FILE`.
/// None when it is not set. Fails when the named file is missing.
pub fn chosen_recording() -> Option<PathBuf> {
    let path = std::env::var_os("TAK_SELECTIVE_TEST_FILE").map(PathBuf::from)?;
    assert!(path.is_file(), "TAK_SELECTIVE_TEST_FILE is missing: {}", path.display());
    Some(path)
}

/// The same for tests that run only on request: fails when none is chosen.
pub fn recording() -> PathBuf {
    chosen_recording().expect("set TAK_SELECTIVE_TEST_FILE to a TAK with EMG")
}

/// Libtest names omit the crate component of the caller's module path.
pub fn child_test(module: &str, function: &str) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    let name = match module.split_once("::") {
        Some((_, path)) => format!("{path}::{function}"),
        None => function.to_owned(),
    };
    command.arg("--exact").arg(name)
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    command
}

pub fn assert_one_passed(output: &std::process::Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && stdout.lines().any(|line|
        line.starts_with("test result: ok. 1 passed; 0 failed;")),
        "expected 1 passed, got {}\n{stdout}\n{}", output.status, String::from_utf8_lossy(&output.stderr));
}

/// Close subprocess handles before the directory guard runs, including after assertions fail.
pub struct ChildGuard(pub std::process::Child);
impl ChildGuard {
    pub fn assert_one_passed(&mut self) {
        use std::io::Read;
        let mut stdout = self.stdout.take().unwrap();
        let mut stderr = self.stderr.take().unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(|| stderr.read_to_end(&mut err).unwrap());
            stdout.read_to_end(&mut out).unwrap();
        });
        assert_one_passed(&std::process::Output {
            status: self.wait().unwrap(), stdout: out, stderr: err,
        });
    }
}
impl std::ops::Deref for ChildGuard {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl std::ops::DerefMut for ChildGuard {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// Supplied before a test process starts; never mutate environment in parallel tests.
pub(crate) fn coordination_root_override() -> Option<PathBuf> {
    std::env::var_os("TAK_TEST_COORDINATION_ROOT").map(PathBuf::from)
}

pub fn coordination_root() -> PathBuf { crate::takm::coordination_root() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "expected 1 passed")]
    fn child_rejects_zero_matches() {
        let output = child_test(module_path!(), "no_such_child_test").output().unwrap();
        assert!(output.status.success());
        assert_one_passed(&output);
    }

    #[test]
    fn scratch_cleanup_unwinds_after_open_file_handles() {
        let mut path = PathBuf::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let directory = TempDir::new("tak_test_guard_panic");
            path = directory.to_path_buf();
            let _file = std::fs::File::create(directory.join("open.bin")).unwrap();
            panic!("exercise fixture failure");
        }));
        assert!(result.is_err());
        assert!(!path.exists(), "scratch survived panic: {}", path.display());
    }
}
