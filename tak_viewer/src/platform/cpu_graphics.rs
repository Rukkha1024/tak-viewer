//! Windows computers without a usable graphics driver: the processor draws instead, with Mesa's
//! llvmpipe (`assets/cpu_graphics.zst`, notes in `assets/CPU_GRAPHICS.md`).
//!
//! Windows then offers only OpenGL 1.1 and the window cannot open. The program starts itself once
//! more and loads Mesa's `opengl32.dll` before anything else asks for that name (`build.rs` delays
//! the normal one). Where the driver works, none of this runs and nothing is unpacked.
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::{env, fs, io};
use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};

/// `cpu` = draw with the processor. `none` = act like a computer without a driver, for checks.
const SWITCH: &str = "TAK_VIEWER_GRAPHICS";
const VERSION: &str = "mesa-26.3.2";
/// Both files one after the other, in one Zstandard frame.
const PACKED: &[u8] = include_bytes!("../../assets/cpu_graphics.zst");
const FILES: [(&str, usize); 2] = [("libgallium_wgl.dll", 61_729_280), ("opengl32.dll", 139_264)];

fn switch(value: &str) -> bool {
    env::var_os(SWITCH).is_some_and(|v| v == value)
}

pub fn chosen() -> bool {
    switch("cpu")
}

pub fn pretend_none() -> bool {
    switch("none")
}

fn complete(dir: &Path) -> bool {
    FILES.iter().all(|(name, size)| fs::metadata(dir.join(name)).is_ok_and(|m| m.len() == *size as u64))
}

/// Unpacks once per computer. Several windows may start together, so a finished folder is moved in.
fn unpack(home: &Path) -> io::Result<PathBuf> {
    let dir = home.join(VERSION);
    if complete(&dir) {
        return Ok(dir);
    }
    let data = zstd::decode_all(PACKED)?;
    if data.len() != FILES.iter().map(|(_, size)| size).sum::<usize>() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "size"));
    }
    let part = home.join(format!("{VERSION}.{}", std::process::id()));
    fs::create_dir_all(&part)?;
    let mut rest = &data[..];
    for (name, size) in FILES {
        let (file, next) = rest.split_at(size);
        fs::write(part.join(name), file)?;
        rest = next;
    }
    if fs::rename(&part, &dir).is_err() {
        let other_window_was_first = complete(&dir);
        if !other_window_was_first {
            // Left half-written by a stopped start.
            let _ = fs::remove_dir_all(&dir);
            return fs::rename(&part, &dir).map(|()| dir);
        }
        let _ = fs::remove_dir_all(&part);
    }
    Ok(dir)
}

/// Threads for drawing the window. More make it no faster and hold up the anatomy, which is drawn
/// and posed by threads of its own (100 ms late with 8, 30 ms with 4).
fn threads(processors: usize) -> usize {
    (processors / 2).clamp(1, 4)
}

/// Call before the first window. Later requests for `opengl32.dll` get the file loaded here.
pub fn load() -> Result<(), String> {
    let home = env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir)
        .join("tak_viewer").join("cpu_graphics");
    let dir = unpack(&home).map_err(|e| format!("CPU로 그리는 파일을 풀 수 없어요. {} ({e})", home.display()))?;
    env::set_var("GALLIUM_DRIVER", "llvmpipe");
    if env::var_os("LP_NUM_THREADS").is_none() {
        env::set_var("LP_NUM_THREADS", threads(std::thread::available_parallelism().map_or(1, |n| n.get())).to_string());
    }
    let path: Vec<u16> = OsStr::new(&dir.join("opengl32.dll")).encode_wide().chain([0]).collect();
    // The altered search path finds libgallium_wgl.dll beside it.
    // SAFETY: the path ends with 0. It names the file that `unpack` has just written or checked.
    if unsafe { LoadLibraryExW(path.as_ptr(), 0, LOAD_WITH_ALTERED_SEARCH_PATH) } == 0 {
        return Err(format!("CPU로 그리는 파일을 열 수 없어요. {} ({})", dir.display(), io::Error::last_os_error()));
    }
    Ok(())
}

/// The window could not open for want of OpenGL. Starts the same command with the processor drawing
/// and gives its exit code.
pub fn start_again() -> Result<i32, String> {
    let program = env::current_exe().map_err(|e| e.to_string())?;
    let status = std::process::Command::new(program)
        .args(env::args_os().skip(1))
        .env(SWITCH, "cpu")
        .status()
        .map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_processors_for_the_anatomy() {
        assert_eq!([1, 2, 4, 8, 16, 64].map(threads), [1, 1, 2, 4, 4, 4]);
    }

    #[test]
    fn unpacks_once_and_mends_a_half_written_folder() {
        let home = env::temp_dir().join(format!("tak_cpu_graphics_{}", std::process::id()));
        let dir = unpack(&home).unwrap();
        assert!(complete(&dir));
        let written = fs::metadata(dir.join("opengl32.dll")).unwrap().modified().unwrap();
        assert_eq!(unpack(&home).unwrap(), dir);
        assert_eq!(fs::metadata(dir.join("opengl32.dll")).unwrap().modified().unwrap(), written, "used as it is");
        fs::write(dir.join("libgallium_wgl.dll"), b"half").unwrap();
        assert!(!complete(&dir));
        assert!(complete(&unpack(&home).unwrap()));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1, "no part folder stays");
        fs::remove_dir_all(&home).unwrap();
    }
}
