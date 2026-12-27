use super::*;
use sha2::{Digest, Sha256};

mod cleanup;
mod swap;
#[cfg(test)]
mod tests;

use super::messages::*;

const ASSET: &str = "tak_viewer-windows-x64.zip";
const EXE: &str = "tak_viewer.exe";
const NOTICE: &str = "THIRD-PARTY-NOTICES.txt";
const BACKUP: &str = "previous.exe";
const RECOVERY_COPY: &str = "recovery.exe";
const PENDING: &str = "restore.pending";
const MAX_SIZE: u64 = 256 * 1024 * 1024;
#[cfg(windows)]
const LATEST: &str = "https://api.github.com/repos/Rukkha1024/tak-viewer/releases/latest";

pub(super) struct Release {
    pub(super) exe: PathBuf,
    pub(super) version: String,
    url: String,
    size: u64,
    hash: String,
}

fn system(name: &str) -> Result<Command, &'static str> {
    #[cfg(windows)]
    let path = PathBuf::from(std::env::var_os("SystemRoot").ok_or(LOCATION)?)
        .join("System32")
        .join(format!("{name}.exe"));
    #[cfg(not(windows))]
    let path = Path::new("/usr/bin").join(name);
    let mut cmd = Command::new(path);
    quiet(&mut cmd);
    Ok(cmd)
}

fn curl(url: &str, max: u64) -> Result<Command, &'static str> {
    let mut cmd = system("curl")?;
    cmd.args([
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--connect-timeout",
        "10",
        "--max-time",
        "120",
        "--max-filesize",
        &max.to_string(),
    ]);
    #[cfg(test)]
    if url.starts_with("http://127.0.0.1:") {
        cmd.args(["--noproxy", "*", url]);
        return Ok(cmd);
    }
    cmd.args([
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--location",
        url,
    ]);
    Ok(cmd)
}

#[cfg(windows)]
pub(super) fn check(newest: &mut String) -> Result<Option<Plan>, &'static str> {
    let running = std::env::current_exe().map_err(|_| LOCATION)?;
    check_at(&running, LATEST, crate::platform::version::VERSION, newest)
}

fn check_at(
    running: &Path,
    endpoint: &str,
    current: &str,
    newest: &mut String,
) -> Result<Option<Plan>, &'static str> {
    validate_target(running)?;
    latest(endpoint, running.to_owned(), current, newest)
}

pub(super) fn validate_target(running: &Path) -> Result<(), &'static str> {
    if running.file_name().and_then(|s| s.to_str()) != Some(EXE) {
        return Err(NAME);
    }
    if !running.is_absolute() || tak_core::takm::in_input(running) {
        return Err(LOCATION);
    }
    plain_file(running).map_err(|_| LOCATION)?;
    Ok(())
}

// Keep the archive open for reading only, including all tar invocations. On
// Windows this also excludes writers and renames between digest and extraction.
fn plain_file(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or_else(|| io::Error::other("missing folder"))?;
    plain_folder(parent)?;
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || !plain(&meta) {
        return Err(io::Error::other("expected an ordinary file"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options.share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let names = link_count(&file)?;
    if !plain(&file.metadata()?) || !(names == 1 || names == 2 && cargo_twin(path, &file)?) {
        return Err(io::Error::other("unexpected link to update file"));
    }
    Ok(file)
}

// The build script puts the viewer into one of these exact directories. Cargo
// also keeps the executable in deps. Both names must refer to this same open file.
// The swap replaces only the top-level name. Never open the twin for writing.
fn cargo_twin(path: &Path, file: &File) -> io::Result<bool> {
    if !["target", "target_public"].iter().any(|folder| {
        path.ends_with(Path::new("tak_viewer").join(folder).join("release").join(EXE))
    }) {
        return Ok(false);
    }
    let deps = path.with_file_name("deps");
    plain_folder(&deps)?;
    let twin = deps.join(EXE);
    let meta = twin.symlink_metadata()?;
    if !meta.is_file() || !plain(&meta) {
        return Ok(false);
    }
    let original = same_file::Handle::from_file(file.try_clone()?)?;
    Ok(original == same_file::Handle::from_path(twin)?)
}

fn vacant(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn latest(
    endpoint: &str,
    exe: PathBuf,
    running: &str,
    newest: &mut String,
) -> Result<Option<Plan>, &'static str> {
    let output = curl(endpoint, 4 * 1024 * 1024)?
        .output()
        .map_err(|_| NETWORK)?;
    if !output.status.success() {
        #[cfg(test)]
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        return Err(if output.status.code() == Some(22) {
            INVALID_RELEASE
        } else {
            NETWORK
        });
    }
    let data: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|_| INVALID_RELEASE)?;
    if data["draft"] != false || data["prerelease"] != false {
        return Err(INVALID_RELEASE);
    }
    let tag = data["tag_name"].as_str().ok_or(INVALID_RELEASE)?;
    let version = tag.strip_prefix('v').ok_or(INVALID_RELEASE)?;
    let numbers = channel::numbers(version).map_err(|_| INVALID_RELEASE)?;
    version.clone_into(newest);
    if numbers <= channel::numbers(running).map_err(|_| INVALID_RELEASE)? {
        return Ok(None);
    }
    let mut assets = data["assets"]
        .as_array()
        .ok_or(INVALID_RELEASE)?
        .iter()
        .filter(|a| a["name"] == ASSET);
    let asset = assets.next().ok_or(INVALID_RELEASE)?;
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX_SIZE).contains(n))
        .ok_or(INVALID_RELEASE)?;
    let hash = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(INVALID_RELEASE)?;
    if assets.next().is_some() {
        return Err(INVALID_RELEASE);
    }
    let url = format!("https://github.com/Rukkha1024/tak-viewer/releases/download/{tag}/{ASSET}");
    #[cfg(test)]
    let url = if endpoint.starts_with("http://127.0.0.1:") {
        format!("{endpoint}/{ASSET}")
    } else {
        url
    };
    Ok(Some(Plan::Release(Release {
        exe,
        version: version.into(),
        url,
        size,
        hash: hash.into(),
    })))
}

fn version_probe(path: &Path) -> Command {
    let mut probe = Command::new(path);
    // Old binaries initialize Mesa before parsing --version. A probe must
    // never populate the graphics cache, even in a CPU-rendered window.
    quiet(&mut probe).arg("--version").env_remove("TAK_VIEWER_GRAPHICS");
    probe
}

fn version(path: &Path) -> Result<String, &'static str> {
    let output = version_probe(path)
        .output()
        .map_err(|_| WRONG_VERSION)?;
    let value = std::str::from_utf8(&output.stdout)
        .map_err(|_| WRONG_VERSION)?
        .trim();
    if !output.status.success() || !valid_version(value) {
        return Err(WRONG_VERSION);
    }
    Ok(value.into())
}

#[cfg(all(test, target_os = "linux"))]
fn check_header(archive: &Path) -> Result<(), &'static str> {
    // GNU tar lacks ZIP support. The Linux test writer explicitly emits ustar.
    use std::io::Read;
    let mut header = [0; 263];
    File::open(archive)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| PACKAGE)?;
    (&header[257..] == b"ustar\0").then_some(()).ok_or(PACKAGE)
}

#[cfg(not(all(test, target_os = "linux")))]
fn check_header(zip: &Path) -> Result<(), &'static str> {
    use std::io::Read;
    let mut magic = [0; 4];
    File::open(zip)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|_| PACKAGE)?;
    if &magic != b"PK\x03\x04" {
        return Err(PACKAGE);
    }
    Ok(())
}

fn unpack(zip: &Path, dir: &Path, log: &mut File) -> Result<(), &'static str> {
    if plain_folder(dir).is_err() || ![EXE, NOTICE].iter().all(|name| vacant(&dir.join(name))) {
        return Err(PACKAGE);
    }
    check_header(zip)?;
    let listing = system("tar")?
        .arg("-tf")
        .arg(zip)
        .output()
        .map_err(|_| PACKAGE)?;
    let mut names: Vec<_> = std::str::from_utf8(&listing.stdout)
        .map_err(|_| PACKAGE)?
        .lines()
        .collect();
    names.sort_unstable();
    if !listing.status.success() || names != [NOTICE, EXE] {
        return Err(PACKAGE);
    }
    let modes = system("tar")?
        .arg("-tvf")
        .arg(zip)
        .output()
        .map_err(|_| PACKAGE)?;
    let entries = String::from_utf8_lossy(&modes.stdout);
    if !modes.status.success()
        || entries.lines().count() != 2
        || !entries.lines().all(|line| line.starts_with('-'))
    {
        return Err(PACKAGE);
    }
    // tar may only emit bytes. The installer chooses and exclusively creates
    // both output names, regardless of archive path or link semantics.
    for name in [EXE, NOTICE] {
        let target = dir.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if name == EXE {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o700);
        }
        let output = options.open(&target).map_err(|_| LOCATION)?;
        let status = system("tar")?
            .arg("-xOf")
            .arg(zip)
            .arg(name)
            .stdout(output)
            .stderr(log.try_clone().map_err(|_| LOG)?)
            .status()
            .map_err(|_| PACKAGE)?;
        if !status.success() || plain_file(&target).is_err() {
            return Err(PACKAGE);
        }
    }
    Ok(())
}

pub(super) fn install(
    release: &Release,
    step: impl FnMut(&'static str),
    log: &mut File,
    times: &mut Timings,
) -> Result<(String, RestartTarget), &'static str> {
    install_with_version(release, step, log, times, version)
}

fn install_with_version(
    release: &Release,
    mut step: impl FnMut(&'static str),
    log: &mut File,
    times: &mut Timings,
    version: impl Fn(&Path) -> Result<String, &'static str>,
) -> Result<(String, RestartTarget), &'static str> {
    step(STEP);
    let exe = &release.exe;
    validate_target(exe)?;
    let mut start = Instant::now();
    let mut mark = |name: &'static str, log: &mut File| {
        let elapsed = start.elapsed();
        times.push((name, elapsed));
        let _ = writeln!(log, "{name} {:.3} ms", elapsed.as_secs_f64() * 1000.);
        start = Instant::now();
    };
    let current = version(exe).map_err(|_| CURRENT)?;
    mark("installed-before", log);
    cleanup::previous(exe, log);
    let offered = channel::numbers(&release.version).map_err(|_| INVALID_RELEASE)?;
    if channel::numbers(&current).map_err(|_| CURRENT)? >= offered {
        return Ok((current, RestartTarget::Windows(exe.clone())));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = exe.with_file_name(format!("update-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).map_err(|_| LOCATION)?;
    let zip = dir.join(ASSET);
    let staged = dir.join(EXE);
    let backup = dir.join(BACKUP);
    let result = (|| {
        plain_folder(&dir).map_err(|_| LOCATION)?;
        let status = curl(&release.url, release.size)?
            .stdout(File::create_new(&zip).map_err(|_| LOCATION)?)
            .stderr(log.try_clone().map_err(|_| LOG)?)
            .status()
            .map_err(|_| NETWORK)?;
        if !status.success() {
            return Err(match status.code() {
                Some(22) => INVALID_RELEASE,
                Some(23) => LOCATION,
                Some(63) => PACKAGE,
                _ => NETWORK,
            });
        }
        mark("download", log);
        let mut input = plain_file(&zip).map_err(|_| PACKAGE)?;
        let mut hash = Sha256::new();
        if input.metadata().map_err(|_| PACKAGE)?.len() != release.size
            || io::copy(&mut input, &mut hash).map_err(|_| PACKAGE)? != release.size
            || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&release.hash)
        {
            return Err(PACKAGE);
        }
        mark("size-sha256", log);
        unpack(&zip, &dir, log)?;
        drop(input);
        mark("unpack", log);
        if version(&staged)? != release.version {
            return Err(WRONG_VERSION);
        }
        mark("staged-version", log);
        validate_target(exe)?;
        let installed = version(exe).map_err(|_| CURRENT)?;
        if channel::numbers(&installed).map_err(|_| CURRENT)? >= offered {
            return Ok((installed, RestartTarget::Windows(exe.clone())));
        }
        if installed != current {
            return Err(CURRENT);
        }
        swap::replace(exe, &staged, &backup, log, |log| {
            mark("swap", log);
            let verified = version(exe)? == release.version;
            mark("installed-version", log);
            verified.then_some(()).ok_or(WRONG_VERSION)
        })?;
        Ok((release.version.clone(), RestartTarget::Windows(exe.clone())))
    })();
    if plain_folder(&dir).is_ok() {
        for path in [zip, staged, dir.join(NOTICE)] {
            if plain_file(&path).is_ok() {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(&dir);
    }
    if !vacant(&dir) {
        let _ = writeln!(log, "Retained {}", dir.display());
    }
    result
}
