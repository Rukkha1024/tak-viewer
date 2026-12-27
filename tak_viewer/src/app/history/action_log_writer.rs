//! Window-local JSON Lines writer. Destination checks, serialization and disk writes run here.

use crate::model::action_source::ActionSource;
#[cfg(test)]
use crate::model::action_source::unknown_source;
pub(in crate::app) use crate::model::action_source::Request;
use crate::pictures::capture;
use eframe::egui;
use serde_json::{json, Value};
use std::ffi::OsString;
#[cfg(test)]
use std::fs::OpenOptions;
mod embedded;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::cell::Cell;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(in crate::app) const LABEL: &str = "Record my actions";
#[cfg(test)]
const FLUSH: Duration = Duration::from_secs(1);
const QUEUE_CAPACITY: usize = 1024;
const POINTER_CAPACITY: usize = 64;
pub(in crate::app) const CLOSE_WAIT: Duration = Duration::from_secs(10);
const INCOMPLETE: &str = "행동 기록을 끝까지 저장하지 못했어요.";
#[cfg(test)]
const DOWNLOADS_MISSING: &str = "다운로드 폴더를 찾을 수 없어요.";

#[derive(Default)]
struct WriteState {
    queued: [AtomicUsize; 2],
    recording: Arc<()>,
    stop: OnceLock<(Stamp, ActionSource)>,
    final_state: OnceLock<(Stamp, Box<dyn Fn() -> Value + Send + Sync>)>,
    id: OnceLock<String>,
    owner: OnceLock<PathBuf>,
    resolved: OnceLock<PathBuf>,
    limit: OnceLock<&'static str>,
    #[cfg(test)]
    test_limit: AtomicUsize,
    stamp: OnceLock<crate::model::views::SourceStamp>,
    trouble: std::sync::Mutex<Option<String>>,
    ready: AtomicBool,
    dropped: AtomicUsize,
    timed_out: AtomicBool,
}

#[derive(Clone, Copy)]
struct Stamp {
    seq: u64,
    time: SystemTime,
    elapsed_ms: u128,
}

/// Absolute numeric fields, with static names. No heap storage per path value.
#[derive(Clone, Copy)]
pub(in crate::app) struct PathSample {
    pub gesture: u64,
    pub view: usize,
    pub what: &'static str,
    pub fields: &'static [&'static str],
    pub values: [f64; 16],
    pub changed: u16,
}

struct Line {
    stamp: Stamp,
    source: ActionSource,
    kind: &'static str,
    text: String,
    details: Details,
}

enum Details {
    Path(PathSample),
    Ready(Value),
    Deferred(Box<dyn FnOnce() -> Value + Send>),
}

pub(in crate::app) enum ResultMessage {
    Saved(PathBuf),
    Failed(String),
}

pub(in crate::app) struct Writer {
    seq: Cell<u64>,
    needs_full: Cell<bool>,
    retry_at: Cell<Option<Instant>>,
    start: Instant,
    send: Option<SyncSender<Line>>,
    result: Receiver<ResultMessage>,
    state: Arc<WriteState>,
}

pub(in crate::app) fn same_take(owner: &Path, resolved: Option<&Path>, path: &Path) -> bool {
    owner == path || resolved == Some(path)
}

impl Writer {
    #[cfg(test)]
    pub(in crate::app) fn test_completed(message: ResultMessage) -> Self {
        let (reply, result) = mpsc::channel();
        reply.send(message).ok().unwrap();
        Self { seq: Cell::new(1), needs_full: Cell::new(false), retry_at: Cell::new(None), start: Instant::now(), send: None, result, state: Arc::default() }
    }

    #[cfg(test)]
    pub(in crate::app) fn test_start(base: PathBuf) -> Self {
        Self::test_start_with_snapshot(base, || json!({}))
    }

    #[cfg(test)]
    pub(in crate::app) fn test_start_with_snapshot(base: PathBuf, snapshot: impl FnOnce() -> Value + Send + 'static) -> Self {
        Self::test_start_from(base, ActionSource::program(), snapshot)
    }

    #[cfg(test)]
    pub(in crate::app) fn test_start_from(base: PathBuf, source: ActionSource, snapshot: impl FnOnce() -> Value + Send + 'static) -> Self {
        Self::spawn_with(&egui::Context::default(), source, snapshot, || Ok(base)).unwrap()
    }

    pub(in crate::app) fn start(
        ctx: &egui::Context,
        source: ActionSource,
        first: Option<PathBuf>,
        snapshot: impl FnOnce() -> Value + Send + 'static,
    ) -> std::io::Result<Self> {
        let owner = first.clone();
        let writer = Self::spawn_with(ctx, source, snapshot, move || first.ok_or_else(|| "파일을 먼저 열어 주세요.".into()))?;
        if let Some(path) = owner { writer.state.owner.set(path).ok(); }
        Ok(writer)
    }

    #[cfg(test)]
    pub(in crate::app) fn test_limit(&self, bytes: usize) { self.state.test_limit.store(bytes, Ordering::Release); }

    pub(in crate::app) fn limit_notice(&self) -> Option<&'static str> { self.state.limit.get().copied() }

    pub(in crate::app) fn owner(&self) -> Option<&PathBuf> {
        self.state.owner.get()
    }

    /// The same file as a marker save names it. None until the worker opened it.
    pub(in crate::app) fn resolved(&self) -> Option<&PathBuf> { self.state.resolved.get() }

    pub(in crate::app) fn track_source(&self, stamp: crate::model::views::SourceStamp) {
        self.state.stamp.set(stamp).ok();
    }

    pub(in crate::app) fn trouble(&self) -> Option<String> {
        self.state.trouble.try_lock().ok()?.clone().or_else(|| {
            (self.state.dropped.load(Ordering::Relaxed) > 0).then(|| "일부 동작을 기록하지 못했어요.".into())
        })
    }

    pub(in crate::app) fn id(&self) -> Option<String> { self.state.id.get().cloned() }

    #[cfg(test)]
    fn spawn(ctx: &egui::Context, snapshot: Value,
        output: impl FnOnce() -> Result<PathBuf, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_with(ctx, ActionSource::program(), move || snapshot, output)
    }

    fn spawn_with(
        ctx: &egui::Context,
        source: ActionSource,
        snapshot: impl FnOnce() -> Value + Send + 'static,
        output: impl FnOnce() -> Result<PathBuf, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (send, receive) = mpsc::sync_channel(QUEUE_CAPACITY + POINTER_CAPACITY);
        let (reply, result) = mpsc::channel();
        let state = Arc::new(WriteState::default());
        let worker_state = Arc::clone(&state);
        // Queue start before the worker can see any later action.
        state.queued[0].store(1, Ordering::Relaxed);
        let start = Instant::now();
        let _ = send.try_send(Line {
            stamp: Stamp { seq: 1, time: SystemTime::now(), elapsed_ms: 0 },
            source,
            kind: "start",
            text: "Started recording".into(),
            details: Details::Deferred(Box::new(move || {
                let mut value = state_object(snapshot());
                value["format"] = json!(2);
                value
            })),
        });
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("tak-action-log".into())
            .spawn(move || {
                let msg = match output().and_then(|base| write_log(&base, receive, &worker_state, &ctx)) {
                    Ok(path) => ResultMessage::Saved(path),
                    Err(reason) => ResultMessage::Failed(reason),
                };
                let _ = reply.send(msg);
                ctx.request_repaint();
            })?;
        Ok(Self {
            seq: Cell::new(1),
            needs_full: Cell::new(false),
            retry_at: Cell::new(None),
            start,
            send: Some(send),
            result,
            state,
        })
    }

    pub(in crate::app) fn elapsed(&self) -> Option<Duration> {
        self.state.ready.load(Ordering::Acquire).then(|| self.start.elapsed())
    }

    pub(in crate::app) fn emit(&self, source: ActionSource, kind: &'static str, text: impl Into<String>, details: Value) -> Option<u64> {
        self.send_line(source, kind, text.into(), Details::Ready(details))
    }

    pub(in crate::app) fn emit_deferred(
        &self, source: ActionSource, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value + Send + 'static,
    ) -> Option<u64> {
        self.send_line(source, kind, text.into(), Details::Deferred(Box::new(details)))
    }

    pub(in crate::app) fn request(&self, source: ActionSource, kind: &'static str, text: &'static str, details: Value) -> Option<Request> {
        self.request_deferred(source, kind, text, move || details)
    }

    pub(in crate::app) fn request_deferred(&self, source: ActionSource, kind: &'static str, text: &'static str,
        details: impl FnOnce() -> Value + Send + 'static) -> Option<Request> {
        let seq = self.emit_deferred(source, kind, text, details);
        Some(Request::recorded(source, &self.state.recording, seq))
    }

    pub(in crate::app) fn result_source(&self, request: &Request) -> ActionSource {
        request.in_recording(&self.state.recording)
    }

    pub(in crate::app) fn sample(&self, source: ActionSource, sample: PathSample) {
        self.try_sample(source, sample);
    }

    pub(in crate::app) fn try_sample(&self, source: ActionSource, sample: PathSample) -> bool {
        debug_assert!(sample.fields.len() <= sample.values.len());
        self.send_line(source, "path", String::new(), Details::Path(sample)).is_some()
    }

    pub(in crate::app) fn needs_full(&self) -> bool {
        self.needs_full.get()
    }

    pub(in crate::app) fn retry_delay(&self) -> Option<Duration> {
        self.retry_at.get()?.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())
    }

    /// Independent of the bounded channel. The writer serializes this after draining the queue.
    pub(in crate::app) fn final_state(&self, build: impl Fn() -> Value + Send + Sync + 'static) {
        if self.needs_full() && self.send.is_some() {
            self.state.final_state.set((self.stamp(), Box::new(build))).ok();
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn sequence(&self) -> u64 { self.seq.get() }

    pub(in crate::app) fn state_line(&self, source: ActionSource, full: bool, build: impl FnOnce() -> Value + Send + 'static) {
        if full && self.retry_delay().is_some() { return; }
        let sent = self.emit_deferred(source, "state", "Screen state", move || {
            let mut fields = state_object(build());
            fields["full"] = json!(full);
            fields
        });
        if full {
            self.retry_at.set(sent.is_none().then(|| Instant::now() + Duration::from_millis(250)));
            if sent.is_some() { self.needs_full.set(false); }
        }
    }

    fn stamp(&self) -> Stamp {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        Stamp { seq, time: SystemTime::now(), elapsed_ms: self.start.elapsed().as_millis() }
    }

    fn send_line(&self, source: ActionSource, kind: &'static str, text: String, details: Details) -> Option<u64> {
        let send = self.send.as_ref()?;
        // One producer. Keep FIFO order but never borrow an action slot for the pointer.
        let pointer = matches!(&details, Details::Path(p) if p.what == "pointer");
        let queued = &self.state.queued[pointer as usize];
        let n = queued.load(Ordering::Acquire);
        if pointer && n >= POINTER_CAPACITY { return None; }
        let stamp = self.stamp();
        let line = Line { stamp, source, kind, text, details };
        let result = if !pointer && n >= QUEUE_CAPACITY { Err(TrySendError::Full(line)) } else {
            queued.fetch_add(1, Ordering::Relaxed);
            send.try_send(line).inspect_err(|_| { queued.fetch_sub(1, Ordering::Relaxed); })
        };
        match result {
            Ok(()) => Some(stamp.seq),
            Err(TrySendError::Full(_)) => {
                self.state.dropped.fetch_add(1, Ordering::Relaxed);
                self.needs_full.set(true);
                None
            }
            Err(TrySendError::Disconnected(_)) => None,
        }
    }

    pub(in crate::app) fn stop(&mut self) {
        self.stop_from(ActionSource::program());
    }

    pub(in crate::app) fn stop_from(&mut self, source: ActionSource) {
        if self.send.is_some() {
            self.state.stop.set((self.stamp(), source)).ok();
            self.send = None;
        }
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
    crate::platform::places::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Downloads)
}

#[cfg(not(windows))]
fn known_downloads() -> Option<PathBuf> {
    None
}

pub(in crate::app) fn recordings_dir() -> Option<PathBuf> {
    downloads_root(std::env::consts::OS, known_downloads(), |key| std::env::var_os(key))
        .map(|dir| dir.join("motive_tak_viewer"))
}

#[cfg(test)]
fn output_dir(downloads: Option<PathBuf>, first: Option<&Path>, stamp: &str) -> Result<PathBuf, String> {
    let downloads = downloads.ok_or(DOWNLOADS_MISSING)?;
    Ok(downloads.join("motive_tak_viewer").join(output_name(first, stamp)))
}

#[cfg(test)]
fn output_name(first: Option<&Path>, stamp: &str) -> String {
    let stem = first.and_then(Path::file_stem).map_or_else(|| "no_file".into(), |s| s.to_string_lossy());
    let stem: String = stem.chars().map(|c| {
        if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c }
    }).collect();
    let stem = stem.trim_end_matches(['.', ' ']);
    let name = format!("{stamp}_{stem}");
    if tak_core::tak::is_take_path(Path::new(&name)) || tak_core::takm::is_takm_path(Path::new(&name))
        || tak_core::c3d::command::is_c3d(Path::new(&name)) {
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

#[cfg(test)]
fn checked_destination(path: &Path) -> Result<(), String> {
    let canonical = tak_core::takm::canonical_target(path).map_err(|e| io_reason(&e))?;
    for path in [path, canonical.as_path()] {
        if path
            .ancestors()
            .any(|p| tak_core::tak::is_take_path(p) || tak_core::takm::is_takm_path(p) || tak_core::c3d::command::is_c3d(p))
        {
            return Err("TAK, TAKM, C3D 경로에는 저장하지 않아요.".into());
        }
        capture::check_out_dir(path, path)?;
    }
    Ok(())
}

fn state_object(value: Value) -> Value {
    if value.is_object() { value } else { json!({"state": value}) }
}

fn write_log(
    base: &Path, receive: Receiver<Line>, state: &WriteState, ctx: &egui::Context,
) -> Result<PathBuf, String> {
    #[cfg(test)]
    if !tak_core::takm::is_takm_path(base) {
        return test_log(base, receive, state, ctx);
    }
    let mut journal = embedded::Journal::open(base, state, ctx)?;
    let result = collect(receive, state, ctx, Duration::from_secs(5), |raw, ms, end| journal.save(raw, ms, end));
    if state.limit.get().is_none() { result?; }
    Ok(base.to_owned())
}

#[cfg(test)]
fn test_log(base: &Path, receive: Receiver<Line>, state: &WriteState, ctx: &egui::Context) -> Result<PathBuf, String> {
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
    let mut file = file;
    collect(receive, state, ctx, FLUSH, |raw, _, _| file.write_all(raw).map_err(io_error))?;
    file.sync_data().map_err(io_error)?;
    if state.timed_out.load(Ordering::Acquire) { return Err(INCOMPLETE.into()); }
    std::fs::remove_file(incomplete).map_err(io_error)?;
    Ok(path)
}

fn collect(receive: Receiver<Line>, state: &WriteState, ctx: &egui::Context, interval: Duration,
    mut save: impl FnMut(&[u8], u64, bool) -> Result<(), String>) -> Result<(), String> {
    let io_error = |error: io::Error| io_reason(&error).to_owned();
    let began = Instant::now();
    state.ready.store(true, Ordering::Release);
    ctx.request_repaint();
    let mut out = Vec::new();
    let mut count = 0;
    let mut paths = Paths::default();
    let mut next_flush = Instant::now() + interval;
    let (_, offset) = capture::local_clock();
    let offset = offset.unwrap_or(0);
    loop {
        match receive.recv_timeout(next_flush.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                let pointer = matches!(&line.details, Details::Path(p) if p.what == "pointer");
                state.queued[pointer as usize].fetch_sub(1, Ordering::Release);
                if matches!(line.details, Details::Path(_)) {
                    count += paths.push(&mut out, line, offset).map_err(io_error)?;
                } else {
                    count += paths.flush(&mut out, offset).map_err(io_error)?;
                    write_line(&mut out, line, offset).map_err(io_error)?;
                    count += 1;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if Instant::now() >= next_flush || out.len() >= 512 * 1024 {
            count += paths.flush(&mut out, offset).map_err(io_error)?;
            let elapsed = state.stop.get().map_or_else(|| began.elapsed().as_millis(), |s| s.0.elapsed_ms);
            save(&out, elapsed as u64, false)?;
            out.clear();
            next_flush = Instant::now() + interval;
        }
    }
    count += paths.flush(&mut out, offset).map_err(io_error)?;
    if let Some((stamp, build)) = state.final_state.get() {
        let mut fields = state_object(build());
        fields["full"] = json!(true);
        write_line(&mut out, Line {
            stamp: *stamp, source: ActionSource::program(), kind: "state",
            text: "Screen state".into(), details: Details::Ready(fields),
        }, offset).map_err(io_error)?;
        count += 1;
    }
    let &(stamp, source) = state.stop.get().ok_or(INCOMPLETE)?;
    write_line(
        &mut out,
        Line {
            stamp,
            source,
            kind: "stop",
            text: "Stopped recording".into(),
            details: Details::Ready(json!({
                "line_count": count + 1, "dropped": state.dropped.load(Ordering::Relaxed),
            })),
        },
        offset,
    )
    .map_err(io_error)?;
    save(&out, stamp.elapsed_ms as u64, true)
}

// Insertion order is first-sample order. A gap ends the entire batch, even
// when the first sample after it belongs to a different view.
#[derive(Default)]
struct Paths {
    groups: Vec<Vec<Line>>,
    last: u64,
}

impl Paths {
    fn push(&mut self, out: &mut impl Write, line: Line, offset: i32) -> io::Result<usize> {
        let mut written = 0;
        if self.last + 1 != line.stamp.seq {
            written += self.flush(out, offset)?;
        }
        self.last = line.stamp.seq;
        let existing = self.groups.iter().position(|group| same_path(&group[0], &line));
        if existing.is_none() && self.groups.iter().any(|group| path_key(&group[0]) == path_key(&line)) {
            // Same gesture, new actor or field list. Keep only one open group per key.
            written += self.flush(out, offset)?;
        }
        let index = existing.unwrap_or_else(|| {
            self.groups.push(Vec::with_capacity(15));
            self.groups.len() - 1
        });
        self.groups[index].push(line);
        if self.groups[index].len() == 15 {
            written += self.flush(out, offset)?;
        }
        Ok(written)
    }

    fn flush(&mut self, out: &mut impl Write, offset: i32) -> io::Result<usize> {
        let count = self.groups.len();
        for mut group in self.groups.drain(..) {
            write_group(out, &mut group, offset)?;
        }
        Ok(count)
    }
}

fn path_key(line: &Line) -> (u64, usize, &'static str) {
    let Details::Path(path) = line.details else { unreachable!() };
    (path.gesture, path.view, path.what)
}

fn same_path(last: &Line, next: &Line) -> bool {
    match (&last.details, &next.details) {
        (Details::Path(a), Details::Path(b)) => a.fields == b.fields
            && last.source == next.source && last.source.same_target(next.source) && path_key(last) == path_key(next),
        _ => false,
    }
}

fn write_group(out: &mut impl Write, group: &mut Vec<Line>, offset: i32) -> io::Result<()> {
    let first = &group[0];
    let Details::Path(path) = first.details else { unreachable!() };
    let mut mask = 0;
    for line in group.iter() {
        let Details::Path(sample) = line.details else { unreachable!() };
        mask |= sample.changed;
    }
    let columns: Vec<_> = (0..path.fields.len()).filter(|i| mask & (1u16 << i) != 0).collect();
    let mut fields = vec!["seq", "ms"];
    fields.extend(columns.iter().map(|&i| path.fields[i]));
    let mut samples = Vec::with_capacity(group.len());
    for line in group.iter() {
        let Details::Path(sample) = line.details else { unreachable!() };
        let mut row = vec![json!(line.stamp.seq), json!(line.stamp.elapsed_ms)];
        for &i in &columns {
            let value = sample.values[i];
            let number = if value.fract() == 0. && value.abs() < (1u64 << 53) as f64 {
                json!(value as i64)
            } else if sample.what == "camera" {
                // Value normally widens f32 to f64 before formatting.
                json!((value as f32).to_string().parse::<f64>().unwrap_or(value))
            } else {
                json!(value)
            };
            row.push(number);
        }
        samples.push(row);
    }
    write_line(out, Line {
        stamp: first.stamp, source: first.source.clone(), kind: "path", text: path.what.into(),
        details: Details::Ready(json!({"gesture":path.gesture, "view":path.view, "what":path.what, "fields":fields, "samples":samples})),
    }, offset)?;
    group.clear();
    Ok(())
}

fn write_line(out: &mut impl Write, line: Line, offset: i32) -> std::io::Result<()> {
    let seconds = line.stamp
        .time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let local = tak_core::comments::civil_from_unix(seconds + i64::from(offset) * 60);
    let details = match line.details {
        Details::Path(_) => unreachable!("path samples must be grouped"),
        Details::Ready(value) => value,
        Details::Deferred(build) => build(),
    };
    serde_json::to_writer(
        &mut *out,
        &json!({
            "local_time": tak_core::comments::iso_time(local, offset), "elapsed_ms": line.stamp.elapsed_ms,
            "seq": line.stamp.seq, "source": line.source,
            "kind": line.kind, "text": format!("{} {}", line.text, line.source.tag()),
            "details": details, "window": std::process::id(),
        }),
    )?;
    out.write_all(b"\n")
}

#[cfg(test)]
mod path_tests;

#[cfg(test)]
pub(in crate::app) fn embed_test_session(path: &Path, raw: &[u8]) {
    let state = WriteState::default();
    let ctx = egui::Context::default();
    embedded::Journal::open(path,&state,&ctx).unwrap().save(raw,60000,true).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepted_full_state_clears_drop() {
        let mut writer = Writer::test_completed(ResultMessage::Failed(String::new()));
        let (send, receive) = mpsc::sync_channel(1);
        writer.send = Some(send);
        writer.emit(unknown_source(), "event", "Event", Value::Null);
        writer.state_line(ActionSource::program(), true, || json!({}));
        assert!(writer.needs_full());
        assert_eq!(receive.recv().unwrap().stamp.seq, 2);
        writer.state_line(ActionSource::program(), false, || json!({}));
        assert!(writer.needs_full());
        assert_eq!(receive.recv().unwrap().stamp.seq, 4);
        writer.retry_at.set(Some(Instant::now()));
        writer.state_line(ActionSource::program(), true, || json!({}));
        assert!(!writer.needs_full());
        assert_eq!(receive.recv().unwrap().stamp.seq, 5);
    }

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
            writer.emit(unknown_source(), "event", "Test event", Value::Null);
        }
        assert!(writer.needs_full());
        writer.stop();
        let stopped = writer.state.stop.get().unwrap().0.elapsed_ms;
        release.send(()).unwrap();
        let ResultMessage::Saved(path) = writer.finish(Instant::now() + CLOSE_WAIT) else {
            panic!("writer did not drain");
        };
        let contents = std::fs::read_to_string(&path).unwrap();
        let stop: Value = serde_json::from_str(contents.lines().last().unwrap()).unwrap();
        assert_eq!(contents.lines().count(), QUEUE_CAPACITY + 1);
        for (index, line) in contents.lines().take(QUEUE_CAPACITY).enumerate() {
            assert_eq!(serde_json::from_str::<Value>(line).unwrap()["seq"], index + 1);
        }
        assert_eq!(stop["details"]["dropped"], 5);
        assert_eq!(stop["seq"], QUEUE_CAPACITY + 6);
        assert_eq!(stop["elapsed_ms"], json!(stopped));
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
        writer.emit_deferred(unknown_source(), "stall", "Test stall", move || {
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
        assert_eq!(output_name(Some(Path::new("run.C3D.tak")), "stamp"), "stamp_run.C3D_log");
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
        first.emit(unknown_source(), "test", "A 한글 line", json!({"notice": "a\nb"}));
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
            "some.C3D",
            "old.c3d/actions",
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
