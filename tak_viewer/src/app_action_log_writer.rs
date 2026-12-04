//! Window-local JSON Lines writer. Destination checks, serialization and disk writes run here.

use crate::capture;
use eframe::egui;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) const LABEL: &str = "Record my actions";
const FLUSH: Duration = Duration::from_secs(1);
const QUEUE_CAPACITY: usize = 1024;
pub(super) const CLOSE_WAIT: Duration = Duration::from_secs(2);
const INCOMPLETE: &str = "행동 기록을 끝까지 저장하지 못했어요.";

#[derive(Default)]
struct WriteState {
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

pub(super) enum ResultMessage {
    Saved(PathBuf),
    Failed(String),
}

pub(super) struct Writer {
    start: Instant,
    send: Option<SyncSender<Line>>,
    result: Receiver<ResultMessage>,
    state: Arc<WriteState>,
}

impl Writer {
    #[cfg(test)]
    pub(super) fn test_completed(message: ResultMessage) -> Self {
        let (reply, result) = mpsc::channel();
        reply.send(message).ok().unwrap();
        Self { start: Instant::now(), send: None, result, state: Arc::default() }
    }

    #[cfg(test)]
    pub(super) fn test_start(base: PathBuf) -> Self {
        Self::test_start_with_snapshot(base, json!({}))
    }

    #[cfg(test)]
    pub(super) fn test_start_with_snapshot(base: PathBuf, snapshot: Value) -> Self {
        Self::spawn(&egui::Context::default(), snapshot, || Ok(base)).unwrap()
    }

    pub(super) fn start(
        ctx: &egui::Context,
        first: Option<PathBuf>,
        local_takes: Vec<PathBuf>,
        snapshot: Value,
    ) -> std::io::Result<Self> {
        Self::spawn(ctx, snapshot, move || {
            output_dir(first.as_deref(), &local_takes, &capture::local_stamp())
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
                let msg = match output().and_then(|base| write_log(&base, receive, start, &worker_state)) {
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

    pub(super) fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    pub(super) fn emit(&self, kind: &'static str, text: impl Into<String>, details: Value) {
        self.send_line(kind, text, Details::Ready(details));
    }

    pub(super) fn emit_deferred(
        &self, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value + Send + 'static,
    ) {
        self.send_line(kind, text, Details::Deferred(Box::new(details)));
    }

    fn send_line(&self, kind: &'static str, text: impl Into<String>, details: Details) {
        if let Some(send) = &self.send {
            if let Err(TrySendError::Full(_)) = send.try_send(Line {
                time: SystemTime::now(),
                elapsed_ms: self.elapsed().as_millis(),
                kind,
                text: text.into(),
                details,
            }) {
                self.state.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(super) fn stop(&mut self) {
        self.send = None;
    }

    pub(super) fn result(&self) -> Option<ResultMessage> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(ResultMessage::Failed(
                "기록을 저장하던 작업이 끝났어요.".into(),
            )),
        }
    }

    pub(super) fn finish(&mut self, deadline: Instant) -> ResultMessage {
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

fn output_dir(first: Option<&Path>, local_takes: &[PathBuf], stamp: &str) -> Result<PathBuf, String> {
    use tak_core::tak::repo_root;
    let root = local_takes.iter().map(PathBuf::as_path)
        .filter(|path| !super::remote_ui::is_remote_key(path) && !crate::workspace::is_remote_root_key(path))
        .find_map(repo_root)
        .or_else(|| std::env::current_dir().ok().as_deref().and_then(repo_root))
        .or_else(|| std::env::current_exe().ok().as_deref().and_then(repo_root))
        .or_else(|| repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))));
    let base = match root {
        Some(root) => root.join("experiments").join("tak_action_logs"),
        None if cfg!(target_os = "macos") => std::env::temp_dir().join("tak_viewer").join("action_logs"),
        None => return Err("기록을 저장할 작업 폴더를 찾지 못했어요.".into()),
    };
    Ok(base.join(output_name(first, stamp)))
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

pub(super) fn io_reason(error: &io::Error) -> &'static str {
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

fn write_log(base: &Path, receive: Receiver<Line>, start: Instant, state: &WriteState) -> Result<PathBuf, String> {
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
    fn output_uses_ordered_local_repo_candidates_and_safe_names() {
        let temp = tak_core::test_support::TempDir::new("action_output");
        let root = |name: &str| {
            let dir = temp.join(name);
            std::fs::create_dir_all(dir.join("apps")).unwrap();
            std::fs::write(dir.join("AGENTS.md"), "").unwrap();
            std::fs::write(dir.join("apps/AGENTS.md"), "").unwrap();
            dir
        };
        let first = root("active");
        let second = root("other");
        let take = first.join("walk.tak.takm");
        let paths = [temp.join("external.tak"), take.clone(), second.join("second.tak")];
        let out = output_dir(Some(&take), &paths, "stamp").unwrap();
        assert_eq!(out, first.join("experiments/tak_action_logs/stamp_walk.tak_log"));
        assert!(checked_destination(&out).is_ok());
        assert_eq!(output_name(Some(Path::new("run.TAKM.tak")), "stamp"), "stamp_run.TAKM_log");
        assert_eq!(output_name(Some(Path::new("run?.tak")), "stamp"), "stamp_run_");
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
