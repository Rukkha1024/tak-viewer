//! Window-local JSON Lines writer. Destination checks, serialization and disk writes run here.

use crate::pictures::capture;
use eframe::egui;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(in crate::app) const LABEL: &str = "Record my actions";
const FLUSH: Duration = Duration::from_secs(1);
const QUEUE_CAPACITY: usize = 1024;
pub(in crate::app) const CLOSE_WAIT: Duration = Duration::from_secs(2);
const INCOMPLETE: &str = "행동 기록을 끝까지 저장하지 못했어요.";
const DOWNLOADS_MISSING: &str = "다운로드 폴더를 찾을 수 없어요.";

#[derive(Default)]
struct WriteState {
    ready: AtomicBool,
    dropped: AtomicUsize,
    timed_out: AtomicBool,
}

struct Line {
    time: SystemTime,
    elapsed_ms: u128,
    kind: &'static str,
    text: String,
    details: Details,
}

enum Details {
    Ready(Value),
    Deferred(Box<dyn FnOnce() -> Value + Send>),
}

pub(in crate::app) enum ResultMessage {
    Saved(PathBuf),
    Failed(String),
}

pub(in crate::app) struct Writer {
    start: Instant,
    send: Option<SyncSender<Line>>,
    result: Receiver<ResultMessage>,
    state: Arc<WriteState>,
}

impl Writer {
    #[cfg(test)]
    pub(in crate::app) fn test_completed(message: ResultMessage) -> Self {
        let (reply, result) = mpsc::channel();
        reply.send(message).ok().unwrap();
        Self { start: Instant::now(), send: None, result, state: Arc::default() }
    }

    #[cfg(test)]
    pub(in crate::app) fn test_start(base: PathBuf) -> Self {
        Self::test_start_with_snapshot(base, json!({}))
    }

    #[cfg(test)]
    pub(in crate::app) fn test_start_with_snapshot(base: PathBuf, snapshot: Value) -> Self {
        Self::spawn(&egui::Context::default(), snapshot, || Ok(base)).unwrap()
    }

    pub(in crate::app) fn start(
        ctx: &egui::Context,
        first: Option<PathBuf>,
        snapshot: Value,
    ) -> std::io::Result<Self> {
        Self::spawn(ctx, snapshot, move || {
            let downloads = downloads_root(std::env::consts::OS, known_downloads(), |name| {
                std::env::var_os(name)
            });
            output_dir(downloads, first.as_deref(), &capture::local_stamp())
        })
    }

    fn spawn(
        ctx: &egui::Context,
        snapshot: Value,
        output: impl FnOnce() -> Result<PathBuf, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        let start = Instant::now();
        let (send, receive) = mpsc::sync_channel(QUEUE_CAPACITY);
        let (reply, result) = mpsc::channel();
        let state = Arc::new(WriteState::default());
        let worker_state = Arc::clone(&state);
        // Queue start before the worker can see any later action.
        let _ = send.try_send(Line {
            time: SystemTime::now(),
            elapsed_ms: 0,
            kind: "start",
            text: "Started recording".into(),
            details: Details::Ready(snapshot),
        });
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("tak-action-log".into())
            .spawn(move || {
                let msg = match output().and_then(|base| write_log(&base, receive, start, &worker_state, &ctx)) {
                    Ok(path) => ResultMessage::Saved(path),
                    Err(reason) => ResultMessage::Failed(reason),
                };
                let _ = reply.send(msg);
                ctx.request_repaint();
            })?;
        Ok(Self {
            start,
            send: Some(send),
            result,
            state,
        })
    }

    pub(in crate::app) fn elapsed(&self) -> Option<Duration> {
        self.state.ready.load(Ordering::Acquire).then(|| self.start.elapsed())
    }

    pub(in crate::app) fn emit(&self, kind: &'static str, text: impl Into<String>, details: Value) {
        self.send_line(kind, text, Details::Ready(details));
    }

    pub(in crate::app) fn emit_deferred(
        &self, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value + Send + 'static,
    ) {
        self.send_line(kind, text, Details::Deferred(Box::new(details)));
    }

    fn send_line(&self, kind: &'static str, text: impl Into<String>, details: Details) {
        if let Some(send) = &self.send {
            if let Err(TrySendError::Full(_)) = send.try_send(Line {
                time: SystemTime::now(),
                elapsed_ms: self.start.elapsed().as_millis(),
                kind,
                text: text.into(),
                details,
            }) {
                self.state.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(in crate::app) fn stop(&mut self) {
        self.send = None;
    }

    pub(in crate::app) fn result(&self) -> Option<ResultMessage> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(ResultMessage::Failed(
                "기록을 저장하던 작업이 끝났어요.".into(),
            )),
        }
    }

    pub(in crate::app) fn finish(&mut self, deadline: Instant) -> ResultMessage {
        self.stop();
        match self.result.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                self.state.timed_out.store(true, Ordering::Release);
                ResultMessage::Failed(INCOMPLETE.into())
            }
            Err(RecvTimeoutError::Disconnected) => ResultMessage::Failed(
                "기록을 저장하던 작업이 끝났어요.".into(),
            ),
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn downloads_root(
    platform: &str,
    known: Option<PathBuf>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let home_downloads = |name| absolute(name).map(|path| path.join("Downloads"));
    match platform {
        "windows" => known.filter(|path| path.is_absolute())
            .or_else(|| home_downloads("USERPROFILE")),
        "linux" => absolute("XDG_DOWNLOAD_DIR").or_else(|| home_downloads("HOME")),
        _ => home_downloads("HOME"),
    }
}

#[cfg(windows)]
fn known_downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};

    let mut raw = std::ptr::null_mut();
    // The shell returns an allocated, NUL-terminated path. Free it even on failure.
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DONT_VERIFY as u32, 0, &mut raw);
        let path = if hr >= 0 && !raw.is_null() {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len))))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        path
    }
}

#[cfg(not(windows))]
fn known_downloads() -> Option<PathBuf> {
    None
}

fn output_dir(downloads: Option<PathBuf>, first: Option<&Path>, stamp: &str) -> Result<PathBuf, String> {
    let downloads = downloads.ok_or(DOWNLOADS_MISSING)?;
    Ok(downloads.join("motive_tak_viewer").join(output_name(first, stamp)))
}

fn output_name(first: Option<&Path>, stamp: &str) -> String {
    let stem = first.and_then(Path::file_stem).map_or_else(|| "no_file".into(), |s| s.to_string_lossy());
    let stem: String = stem.chars().map(|c| {
        if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c }
    }).collect();
    let stem = stem.trim_end_matches(['.', ' ']);
    let name = format!("{stamp}_{stem}");
    if tak_core::tak::is_take_path(Path::new(&name)) || tak_core::takm::is_takm_path(Path::new(&name)) {
        format!("{name}_log")
    } else {
        name
    }
}

pub(in crate::app) fn io_reason(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::StorageFull => "저장 공간이 부족해요.",
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => "저장할 권한이 없어요.",
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => "저장할 경로를 찾을 수 없어요.",
        _ if cfg!(windows) && matches!(error.raw_os_error(), Some(39 | 112)) => "저장 공간이 부족해요.",
        _ => "파일에 기록하는 중 문제가 생겼어요.",
    }
}

fn checked_destination(path: &Path) -> Result<(), String> {
    let canonical = tak_core::takm::canonical_target(path).map_err(|e| io_reason(&e))?;
    for path in [path, canonical.as_path()] {
        if path
            .ancestors()
            .any(|p| tak_core::tak::is_take_path(p) || tak_core::takm::is_takm_path(p))
        {
            return Err("TAK나 TAKM 경로에는 저장하지 않아요.".into());
        }
        capture::check_out_dir(path, path)?;
    }
    Ok(())
}

fn write_log(
    base: &Path, receive: Receiver<Line>, start: Instant, state: &WriteState, ctx: &egui::Context,
) -> Result<PathBuf, String> {
    checked_destination(base)?;
    let dir = capture::new_dir_with(base, |_, e| io_reason(&e).to_owned(),
        || "같은 이름의 기록 폴더가 너무 많아요.".into())?;
    let path = dir.join("actions.jsonl");
    let incomplete = dir.join("incomplete");
    checked_destination(&path)?;
    checked_destination(&incomplete)?;
    let io_error = |error: io::Error| io_reason(&error).to_owned();
    OpenOptions::new().write(true).create_new(true).open(&incomplete).map_err(io_error)?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io_error)?;
    state.ready.store(true, Ordering::Release);
    ctx.request_repaint();
    let mut out = BufWriter::new(file);
    let mut count = 0;
    let mut next_flush = Instant::now() + FLUSH;
    let (_, offset) = capture::local_clock();
    let offset = offset.unwrap_or(0);
    loop {
        match receive.recv_timeout(next_flush.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                write_line(&mut out, line, offset).map_err(io_error)?;
                count += 1;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if Instant::now() >= next_flush {
            out.flush().map_err(io_error)?;
            next_flush = Instant::now() + FLUSH;
        }
    }
    write_line(
        &mut out,
        Line {
            time: SystemTime::now(),
            elapsed_ms: start.elapsed().as_millis(),
            kind: "stop",
            text: "Stopped recording".into(),
            details: Details::Ready(json!({
                "line_count": count + 1, "dropped": state.dropped.load(Ordering::Relaxed),
            })),
        },
        offset,
    )
    .map_err(io_error)?;
    out.flush().map_err(io_error)?;
    out.get_ref().sync_data().map_err(io_error)?;
    if state.timed_out.load(Ordering::Acquire) {
        return Err(INCOMPLETE.into());
    }
    std::fs::remove_file(incomplete).map_err(io_error)?;
    Ok(path)
}

fn write_line(out: &mut impl Write, line: Line, offset: i32) -> std::io::Result<()> {
    let seconds = line
        .time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let local = tak_core::comments::civil_from_unix(seconds + i64::from(offset) * 60);
    let details = match line.details {
        Details::Ready(value) => value,
        Details::Deferred(build) => build(),
    };
    serde_json::to_writer(
        &mut *out,
        &json!({
            "local_time": tak_core::comments::iso_time(local, offset), "elapsed_ms": line.elapsed_ms,
            "kind": line.kind, "text": line.text, "details": details, "window": std::process::id(),
        }),
    )?;
    out.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_queue_reports_dropped_lines() {
        let temp = tak_core::test_support::TempDir::new("action_writer_full");
        let base = temp.join("record");
        let (release, blocked) = mpsc::channel();
        let mut writer = Writer::spawn(&egui::Context::default(), json!({}), move || {
            blocked.recv().unwrap();
            Ok(base)
        }).unwrap();
        for _ in 0..QUEUE_CAPACITY + 4 {
            writer.emit("event", "Test event", Value::Null);
        }
        release.send(()).unwrap();
        let ResultMessage::Saved(path) = writer.finish(Instant::now() + CLOSE_WAIT) else {
            panic!("writer did not drain");
        };
        let contents = std::fs::read_to_string(&path).unwrap();
        let stop: Value = serde_json::from_str(contents.lines().last().unwrap()).unwrap();
        assert_eq!(contents.lines().count(), QUEUE_CAPACITY + 1);
        assert_eq!(stop["details"]["dropped"], 5);
        assert!(!path.with_file_name("incomplete").exists());
    }

    #[test]
    fn stalled_writer_close_returns_and_leaves_incomplete_marker() {
        let temp = tak_core::test_support::TempDir::new("action_writer_stall");
        let base = temp.join("record");
        let (started, ready) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let mut writer = Writer::test_start(base.clone());
        let caller = thread::current().id();
        writer.emit_deferred("stall", "Test stall", move || {
            assert_ne!(thread::current().id(), caller);
            started.send(()).unwrap();
            blocked.recv().unwrap();
            Value::Null
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let start = Instant::now();
        assert!(matches!(writer.finish(start + Duration::from_millis(35)),
            ResultMessage::Failed(reason) if reason == INCOMPLETE));
        assert!(start.elapsed() < CLOSE_WAIT);
        assert!(base.join("incomplete").is_file());
        release.send(()).unwrap();
        assert!(matches!(writer.finish(Instant::now() + CLOSE_WAIT),
            ResultMessage::Failed(reason) if reason == INCOMPLETE));
        assert!(base.join("incomplete").is_file());
    }

    #[test]
    fn downloads_root_uses_injected_platform_folders() {
        let temp = tak_core::test_support::TempDir::new("action_downloads");
        let known = temp.join("RedirectedDownloads");
        let xdg = temp.join("XdgDownloads");
        let profile = temp.join("Profile");
        let home = temp.join("Home");
        let env = |name: &str| match name {
            "XDG_DOWNLOAD_DIR" => Some(xdg.clone().into_os_string()),
            "USERPROFILE" => Some(profile.clone().into_os_string()),
            "HOME" => Some(home.clone().into_os_string()),
            _ => None,
        };
        assert_eq!(downloads_root("windows", Some(known.clone()), env), Some(known));
        assert_eq!(downloads_root("windows", None, env), Some(profile.join("Downloads")));
        assert_eq!(downloads_root("macos", None, env), Some(home.join("Downloads")));
        assert_eq!(downloads_root("linux", None, env), Some(xdg.clone()));
        assert_eq!(downloads_root("linux", None, |name| match name {
            "XDG_DOWNLOAD_DIR" => Some(OsString::from("relative")),
            _ => env(name),
        }), Some(home.join("Downloads")));
        for platform in ["windows", "macos", "linux"] {
            assert_eq!(downloads_root(platform, None, |_| None), None);
        }
    }

    #[test]
    fn output_keeps_safe_names() {
        assert_eq!(output_name(Some(Path::new("run.TAKM.tak")), "stamp"), "stamp_run.TAKM_log");
        assert_eq!(output_name(Some(Path::new("run?.tak")), "stamp"), "stamp_run_");
    }

    #[test]
    fn creates_downloads_log_for_external_take_ssh_take_and_empty_window() {
        let temp = tak_core::test_support::TempDir::new("action_downloads_recording");
        let downloads = temp.join("Downloads");
        let external = temp.join("external").join("walk.tak");
        let ssh = crate::storage::ssh::RemoteLocation {
            host: "lab".into(),
            path: "/recordings/remote_walk.tak".into(),
        }.memory_key();
        assert!(!downloads.exists());
        for (take, name) in [
            (Some(external), "stamp_walk"),
            (Some(ssh), "stamp_remote_walk"),
            (None, "stamp_no_file"),
        ] {
            let root = downloads.clone();
            let mut writer = Writer::spawn(&egui::Context::default(), json!({}), move || {
                output_dir(Some(root), take.as_deref(), "stamp")
            }).unwrap();
            let ResultMessage::Saved(path) = writer.finish(Instant::now() + CLOSE_WAIT) else {
                panic!("writer failed for {name}");
            };
            assert_eq!(path, downloads.join("motive_tak_viewer").join(name).join("actions.jsonl"));
            assert!(path.is_file());
            assert!(!path.with_file_name("incomplete").exists());
        }
    }

    #[test]
    fn missing_or_unusable_downloads_do_not_start_recording() {
        let temp = tak_core::test_support::TempDir::new("action_downloads_blocked");
        let downloads = temp.join("Downloads");
        std::fs::write(&downloads, "occupied").unwrap();
        for root in [None, Some(downloads.clone())] {
            let missing = root.is_none();
            let mut writer = Writer::spawn(&egui::Context::default(), json!({}), move || {
                output_dir(root, None, "stamp")
            }).unwrap();
            let ResultMessage::Failed(reason) = writer.finish(Instant::now() + CLOSE_WAIT) else {
                panic!("writer accepted an unusable root");
            };
            if missing {
                assert_eq!(reason, DOWNLOADS_MISSING);
            } else {
                assert_ne!(reason, DOWNLOADS_MISSING);
                assert_ne!(reason, INCOMPLETE);
            }
            assert!(writer.elapsed().is_none());
        }
        assert_eq!(std::fs::read_to_string(&downloads).unwrap(), "occupied");
    }

    #[test]
    fn common_io_errors_use_korean_categories() {
        for (kind, expected) in [
            (io::ErrorKind::StorageFull, "저장 공간이 부족해요."),
            (io::ErrorKind::PermissionDenied, "저장할 권한이 없어요."),
            (io::ErrorKind::NotFound, "저장할 경로를 찾을 수 없어요."),
        ] {
            assert_eq!(io_reason(&io::Error::new(kind, "private")), expected);
        }
    }

    #[test]
    fn writes_on_worker_flushes_and_claims_unique_folders() {
        let temp = tak_core::test_support::TempDir::new("action_writer");
        let base = temp.join("same");
        let caller = thread::current().id();
        let start = || {
            let path = base.clone();
            Writer::spawn(&egui::Context::default(), json!({"frame": 12}), move || {
                assert_ne!(thread::current().id(), caller);
                Ok(path)
            })
            .unwrap()
        };
        let mut first = start();
        let mut second = start();
        first.emit("test", "A 한글 line", json!({"notice": "a\nb"}));
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let count = std::fs::read_dir(temp.as_ref())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|p| {
                    std::fs::read_to_string(p.path().join("actions.jsonl"))
                        .is_ok_and(|contents| !contents.is_empty())
                })
                .count();
            if count == 2 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "periodic flush did not publish both files"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let saved = |writer: &mut Writer| {
            match writer.finish(Instant::now() + CLOSE_WAIT) {
                ResultMessage::Saved(path) => path,
                _ => panic!("writer did not finish"),
            }
        };
        let a = saved(&mut first);
        let b = saved(&mut second);
        assert_ne!(a, b);
        let lines: Vec<Value> = std::fs::read_to_string(a)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines[0]["kind"], "start");
        assert_eq!(lines[1]["details"]["notice"], "a\nb");
        assert_eq!(lines[2]["kind"], "stop");
        assert_eq!(lines[2]["details"]["line_count"], lines.len());
    }

    #[test]
    fn refuses_take_paths_and_repo_input_including_a_link_to_input() {
        let temp = tak_core::test_support::TempDir::new("action_guard");
        std::fs::create_dir(temp.join("apps")).unwrap();
        std::fs::create_dir(temp.join("input")).unwrap();
        std::fs::write(temp.join("AGENTS.md"), "").unwrap();
        std::fs::write(temp.join("apps/AGENTS.md"), "").unwrap();
        for name in [
            "some.TAK",
            "some.takm",
            "old.TAK/actions",
            "input/some/actions",
        ] {
            assert!(checked_destination(&temp.join(name)).is_err(), "{name}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(temp.join("input"), temp.join("link")).unwrap();
            assert!(checked_destination(&temp.join("link/nested/actions")).is_err());
        }
        assert!(checked_destination(&temp.join("experiments/safe")).is_ok());
    }
}
