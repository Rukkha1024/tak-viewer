//! FreeDesktop trash selection on the file worker. One mount table per batch and distro.
//! The move itself still refuses cross-device and occupied destinations.
#[cfg(any(target_os = "linux", windows, test))]
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", windows))]
use std::collections::HashMap;
#[cfg(any(windows, test))]
use std::{sync::mpsc, time::Duration};

#[derive(Default)]
pub(super) struct Batch {
    #[cfg(any(target_os = "linux", windows))]
    systems: HashMap<String, Option<System>>,
}

#[cfg(any(target_os = "linux", windows, test))]
pub(super) fn matches_receipt(info: &Path, receipt: &str) -> bool {
    info.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == receipt.len() as u64)
        && std::fs::read(info).as_deref().ok() == Some(receipt.as_bytes())
}

/// A link substituted after Delete must not redirect the restore, even to the right file.
#[cfg(any(target_os = "linux", windows, test))]
pub(super) fn plain_dirs(dir: &Path) -> bool {
    dir.ancestors().take_while(|d| d.file_name().is_some()).all(|d| {
        let Ok(m) = d.symlink_metadata() else { return false };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return false;
            }
        }
        m.is_dir()
    })
}

#[cfg(any(windows, test))]
pub(super) fn wsl_path(p: &Path) -> Option<(String, String)> {
    use crate::storage::workspace::{plain_unc, wsl_parts};
    let s = plain_unc(p.to_str()?.replace('/', "\\"));
    let (host, rest) = wsl_parts(&s)?;
    let (distro, tail) = rest.split_once('\\')?;
    if distro.starts_with('-') || rest.split('\\').any(|part| matches!(part, "" | "." | "..") || part.contains(':')) {
        return None;
    }
    Some((format!("{host}{distro}"), format!("/{}", tail.replace('\\', "/"))))
}

#[cfg(any(target_os = "linux", windows))]
impl Batch {
    fn system(&mut self, share: &str) -> Option<&mut System> {
        // Both WSL share aliases refer to the same distribution.
        let distro = share.rsplit('\\').next()?;
        self.systems.entry(distro.to_ascii_lowercase()).or_insert_with(|| System::open(share)).as_mut()
    }

    /// Test an unavailable mount root without mounting or altering a real volume.
    #[cfg(test)]
    pub(super) fn fixture(top: &Path) -> (Self, u32) {
        let top = top.canonicalize().unwrap();
        #[cfg(windows)]
        let (share, mount) = wsl_path(&top).unwrap();
        #[cfg(target_os = "linux")]
        let (share, mount) = (String::new(), top.to_str().unwrap().to_owned());
        let mut batch = Self::default();
        let system = batch.system(&share).unwrap();
        system.mounts.push(mount);
        let uid = system.uid;
        (batch, uid)
    }

    pub(super) fn location(&mut self, file: &Path) -> Option<(PathBuf, String)> {
        #[cfg(all(test, target_os = "linux"))]
        if file.file_name()?.to_str()?.starts_with("s7-check-delay-") {
            std::thread::sleep(std::time::Duration::from_millis(800));
        }
        // Resolve the containing folder only. Rename always acts on the original entry.
        let parent = file.parent()?.canonicalize().ok()?;
        let absolute = parent.join(file.file_name()?);
        #[cfg(windows)]
        let (share, linux) = wsl_path(&absolute)?;
        #[cfg(target_os = "linux")]
        let (share, linux) = (String::new(), absolute.to_str()?.to_owned());
        if crate::storage::workspace::in_trash(&parent) { return None; }
        let system = self.system(&share)?;
        let top = system.top(&linux)?.to_owned();
        let root = system.root(&top)?;
        let record = if root == format!("{}/.local/share/Trash", system.home) {
            linux
        } else {
            linux.strip_prefix(&top)?.trim_start_matches('/').to_owned()
        };
        #[cfg(windows)]
        let root = format!("{share}{}", root.replace('/', "\\"));
        Some((root.into(), record))
    }
}

#[cfg(any(target_os = "linux", windows))]
struct System {
    home: String,
    uid: u32,
    mounts: Vec<String>,
    prepared: HashMap<String, Option<String>>,
    #[cfg(windows)]
    wsl: Wsl,
}

#[cfg(any(target_os = "linux", windows))]
impl System {
    fn open(_share: &str) -> Option<Self> {
        #[cfg(target_os = "linux")]
        let (home, uid, table) = (
            std::env::var("HOME").unwrap_or_default(),
            // SAFETY: geteuid has no preconditions.
            unsafe { libc::geteuid() },
            std::fs::read_to_string("/proc/self/mountinfo").ok()?,
        );
        #[cfg(windows)]
        let (wsl, home, uid, table) = {
            // Check the helper against the requested share, not the owner of the selected file.
            let distro = _share.rsplit('\\').next()?;
            let etc = Path::new(_share).join("etc");
            let passwd = std::fs::read_to_string(etc.join("passwd")).ok()?;
            let config = match std::fs::read_to_string(etc.join("wsl.conf")) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(_) => return None,
            };
            let mut wsl = Wsl::start(distro)?;
            let (home, uid, table) = wsl.profile(distro, &config, &passwd)?;
            (wsl, home, uid, table)
        };
        let mounts = table.lines().filter_map(|line| line.split(' ').nth(4))
            .map(|s| s.replace(r"\040", " ").replace(r"\011", "\t").replace(r"\012", "\n").replace(r"\134", "\\"))
            .collect();
        Some(Self {
            home: home.trim_end_matches('/').to_owned(), uid, mounts, prepared: HashMap::new(),
            #[cfg(windows)]
            wsl,
        })
    }

    /// Longest full component prefix also distinguishes bind mounts on the same device.
    fn top(&self, path: &str) -> Option<&str> {
        self.mounts.iter().filter(|m| *m == "/" || path == **m
            || path.strip_prefix(m.as_str()).is_some_and(|s| s.starts_with('/')))
            .max_by_key(|m| m.len()).map(String::as_str)
    }

    fn root(&mut self, top: &str) -> Option<String> {
        if let Some(root) = self.prepared.get(top) { return root.clone(); }
        let root = self.prepare(top);
        self.prepared.insert(top.to_owned(), root.clone());
        root
    }

    fn prepare(&mut self, top: &str) -> Option<String> {
        if self.home.starts_with('/') && self.top(&self.home) == Some(top) {
            let root = format!("{}/.local/share/Trash", self.home);
            if self.top(&root) == Some(top) && self.ensure(&format!("{}/.local", self.home), "home")
                && self.ensure(&format!("{}/.local/share", self.home), "home") && self.pair(&root, "home", top) {
                return Some(root);
            }
        }
        let base = top.trim_end_matches('/');
        let shared = format!("{base}/.Trash");
        let user = format!("{shared}/{}", self.uid);
        if self.top(&shared) == Some(top) && self.ensure(&shared, "sticky") && self.pair(&user, "private", top) {
            return Some(user);
        }
        let root = format!("{base}/.Trash-{}", self.uid);
        self.pair(&root, "private", top).then_some(root)
    }

    fn pair(&mut self, root: &str, kind: &str, top: &str) -> bool {
        [root.to_owned(), format!("{root}/files"), format!("{root}/info")].iter()
            .all(|dir| self.top(dir) == Some(top) && self.ensure(dir, kind))
    }

    fn ensure(&mut self, path: &str, kind: &str) -> bool {
        #[cfg(target_os = "linux")]
        { ensure_dir(Path::new(path), kind) }
        #[cfg(windows)]
        { self.wsl.ensure(path, kind) }
    }
}

#[cfg(any(target_os = "linux", test))]
fn ensure_dir(dir: &Path, kind: &str) -> bool {
    if !dir.parent().is_some_and(plain_dirs) { return false; }
    if kind != "sticky" {
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(dir)
        };
        #[cfg(windows)]
        let created = std::fs::create_dir(dir);
        if let Err(e) = created {
            if e.kind() != std::io::ErrorKind::AlreadyExists { return false; }
        }
    }
    let Ok(m) = dir.symlink_metadata() else { return false };
    if !m.is_dir() { return false; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if kind == "sticky" { return m.mode() & 0o1000 != 0; }
        // SAFETY: geteuid has no preconditions.
        m.uid() == unsafe { libc::geteuid() } && (kind == "home" || m.mode() & 0o777 == 0o700)
    }
    #[cfg(windows)]
    { plain_dirs(dir) }
}

#[cfg(test)]
pub(super) fn test_home(home: &Path) -> Option<PathBuf> {
    let home = home.canonicalize().ok()?;
    let root = home.join(".local/share/Trash");
    [home.join(".local"), home.join(".local/share"), root.clone(), root.join("files"), root.join("info")]
        .iter().all(|p| ensure_dir(p, "home")).then_some(root)
}

/// The UNC redirector cannot set POSIX modes or reliably read /proc/self. Keep one hidden
/// process per distro for this worker job. No filenames in commands. No moves in the helper.
#[cfg(any(windows, test))]
struct Wsl {
    child: std::process::Child,
    requests: Option<mpsc::Sender<String>>,
    replies: mpsc::Receiver<String>,
    timeout: Duration,
}

#[cfg(any(windows, test))]
impl Wsl {
    #[cfg(windows)]
    fn start(distro: &str) -> Option<Self> {
        use std::process::Command;
        const CHECK: &str = r#"
umask 077
printf '%s\0%s\0' "$HOME" "$EUID"
/bin/cat /proc/self/mountinfo || exit 1
printf '\0%s\0' "$WSL_DISTRO_NAME"
ensure() {
    [[ $dir == /* && ! -L $dir && $(/usr/bin/realpath -m -- "$dir") == "$dir" ]] || return 1
    if [[ $kind == sticky ]]; then [[ -d $dir && -k $dir ]]; return; fi
    [[ -d $dir ]] || /bin/mkdir -m 700 -- "$dir" || return 1
    [[ ! -L $dir && -d $dir && -O $dir ]] || return 1
    [[ $kind == home || $(/usr/bin/stat -c %a -- "$dir") == 700 ]]
}
while IFS= read -r -d '' kind && IFS= read -r -d '' dir; do
    if ensure; then printf '1\0'; else printf '0\0'; fi
done
"#;
        let exe = PathBuf::from(std::env::var_os("SystemRoot")?).join("System32/wsl.exe");
        let mut command = Command::new(exe);
        tak_core::remote::hide_console(&mut command);
        #[cfg(test)]
        let delayed = format!("/bin/sleep 0.8\n{CHECK}");
        let script = CHECK;
        #[cfg(test)]
        let script = if std::env::var("S7_CHECK_WSL_DELAY").as_deref() == Ok("1") { delayed.as_str() } else { script };
        command.args(["--distribution", distro, "--cd", "/", "--exec", "/bin/bash",
            "--noprofile", "--norc", "-c", script]);
        Self::spawn(command)
    }

    fn spawn(mut command: std::process::Command) -> Option<Self> {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::process::Stdio;
        let child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (send, requests) = mpsc::channel::<String>();
        let (replies, receive) = mpsc::channel();
        let mut wsl = Self { child, requests: Some(send), replies: receive, timeout: Duration::from_secs(5) };
        let mut input = wsl.child.stdin.take()?;
        let mut output = BufReader::new(wsl.child.stdout.take()?);
        // Either pipe can block. Keep both off the file worker, which owns the child and deadline.
        std::thread::Builder::new().name("wsl-trash".into()).spawn(move || {
            for request in requests {
                if input.write_all(request.as_bytes()).is_err() { break; }
                let mut bytes = Vec::new();
                if output.by_ref().take(4 * 1024 * 1024).read_until(0, &mut bytes).is_err()
                    || bytes.pop() != Some(0) { break; }
                let Ok(value) = String::from_utf8(bytes) else { break };
                if replies.send(value).is_err() { break; }
            }
        }).ok()?;
        Some(wsl)
    }

    fn profile(&mut self, distro: &str, config: &str, passwd: &str) -> Option<(String, u32, String)> {
        let home = self.read()?;
        let uid = self.read()?.parse().ok()?;
        let table = self.read()?;
        if !self.read()?.eq_ignore_ascii_case(distro) || !home.starts_with('/') { return None; }
        let mut user = false;
        let default = config.lines().find_map(|line| {
            let line = line.split(['#', ';']).next()?.trim();
            if line.starts_with('[') { user = line.eq_ignore_ascii_case("[user]"); }
            let (key, value) = line.split_once('=')?;
            (user && key.trim().eq_ignore_ascii_case("default")).then(|| value.trim().trim_matches('"'))
        });
        let valid = passwd.lines().any(|line| {
            let mut fields = line.split(':');
            let name = fields.next().unwrap_or_default();
            default.is_none_or(|user| user == name)
                && fields.nth(1).and_then(|s| s.parse::<u32>().ok()) == Some(uid)
                && fields.nth(2) == Some(home.as_str())
        });
        valid.then_some((home, uid, table))
    }

    fn read(&mut self) -> Option<String> {
        self.exchange(String::new())
    }

    fn exchange(&mut self, request: String) -> Option<String> {
        self.requests.as_ref()?.send(request).ok()?;
        let reply = self.replies.recv_timeout(self.timeout).ok();
        if reply.is_none() {
            // A late reply must never authorize a different directory or a retry.
            self.requests.take();
            let _ = self.child.kill();
        }
        reply
    }

    fn ensure(&mut self, path: &str, kind: &str) -> bool {
        self.exchange(format!("{kind}\0{path}\0")).as_deref() == Some("1")
    }
}

#[cfg(any(windows, test))]
impl Drop for Wsl {
    fn drop(&mut self) {
        // Let the helper see EOF. Never wait indefinitely for a stuck wsl.exe.
        self.requests.take();
        for attempt in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) { return; }
            if attempt == 10 { let _ = self.child.kill(); }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use std::time::{Duration, Instant};

    const CONFIG: &str = "[user]\ndefault=test\n";
    const PASSWD: &str = "test:x:1000:1000::/srv/test:/bin/sh\nother:x:1001:1001::/srv/other:/bin/sh\n";

    #[test]
    fn s7_check_fake_helper() {
        use std::io::Write;
        let Ok(case) = std::env::var("S7_CHECK_FAKE_HELPER") else { return };
        let mut out = std::io::stdout().lock();
        out.write_all(b"\0").unwrap(); // End of the test runner's banner.
        if !matches!(case.as_str(), "silent" | "exit") {
            let home = if case == "other" { "/srv/other" } else { "/srv/test" };
            let uid = if matches!(case.as_str(), "uid" | "other") { 1001 } else { 1000 };
            let distro = if case == "distro" { "Wrong" } else { "Ubuntu" };
            write!(out, "{home}\0{uid}\0a b c d /\0{distro}\0").unwrap();
        }
        out.flush().unwrap();
        if matches!(case.as_str(), "silent" | "drop") {
            std::thread::sleep(Duration::from_millis(1800));
        }
    }

    fn fake(case: &str) -> Wsl {
        let mut command = tak_core::test_support::child_test(module_path!(), "s7_check_fake_helper");
        command.arg("--nocapture").env("S7_CHECK_FAKE_HELPER", case);
        let mut wsl = Wsl::spawn(command).unwrap();
        wsl.read().expect("test child started");
        wsl.timeout = Duration::from_millis(150);
        wsl
    }

    #[test]
    fn s7_check_wsl_identity_and_aliases() {
        for p in [r"\\wsl$\Ubuntu\a.takm", r"\\?\UNC\WSL.localhost\ubuntu\a.takm"] {
            let (share, path) = wsl_path(Path::new(p)).unwrap();
            assert_eq!(path, "/a.takm");
            assert!(fake("good").profile(share.rsplit('\\').next().unwrap(), CONFIG, PASSWD).is_some());
        }
        let accepted: Vec<_> = ["uid", "other", "distro"].into_iter()
            .filter(|case| fake(case).profile("Ubuntu", CONFIG, PASSWD).is_some()).collect();
        assert!(accepted.is_empty(), "accepted wrong helper replies {accepted:?}");
    }

    #[test]
    fn s7_check_wsl_missing_or_stopped() {
        let dir = tak_core::test_support::TempDir::new("s7_missing");
        assert!(Wsl::spawn(std::process::Command::new(dir.join("wsl.exe"))).is_none());
        assert!(fake("exit").profile("Ubuntu", CONFIG, PASSWD).is_none());
    }

    #[test]
    fn s7_check_wsl_stalled_reply() {
        let mut wsl = fake("silent");
        let start = Instant::now();
        assert!(!wsl.ensure("/test", "home"));
        assert!(start.elapsed() < Duration::from_secs(1), "waited {:?}", start.elapsed());
    }

    #[test]
    fn s7_check_wsl_stalled_exit() {
        let wsl = fake("drop");
        let start = Instant::now();
        drop(wsl);
        assert!(start.elapsed() < Duration::from_secs(1), "waited {:?}", start.elapsed());
    }
}
