//! One connection carries exactly one batch. No on-disk queue, reconnect or replay.
mod request;
mod jobs;
pub use jobs::Ticket;
pub use request::{Kind, Request};
#[cfg(test)]
mod tests;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{ours,private_file,copy_access};

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::fs::File;

use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(5);
const INPUT: usize = 1024 * 1024;
const OUTPUT: usize = 16 * INPUT;
const CLOSED: &str = "뷰어 창이 닫혔어요.";
const LATE: &str = "뷰어 창의 응답 시간이 지났어요.";
type Rows = Vec<Result<Value, String>>;
type Reply = Result<Rows, String>;

fn io_error(error: io::Error) -> String {
    #[cfg(windows)]
    if error.raw_os_error() == Some(995) {
        return LATE.into(); // ERROR_OPERATION_ABORTED from the pipe watchdog
    }
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => LATE.into(),
        _ => format!("{CLOSED} ({error})"),
    }
}

fn write_packet(stream: &mut impl Write, value: &impl Serialize, max: usize) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(format!("창에 주고받을 내용이 {max}바이트를 넘어요."));
    }
    write_bytes(stream, &bytes)
}

fn write_bytes(stream: &mut impl Write, bytes: &[u8]) -> Result<(), String> {
    stream
        .write_all(&(bytes.len() as u32).to_le_bytes())
        .map_err(io_error)?;
    stream.write_all(bytes).map_err(io_error)
}

fn omitted(state: &Value) -> Value {
    let mut summary = serde_json::json!({"state_omitted":true});
    if state.get("job").is_some() {
        for key in ["job", "pending", "window", "only"] {
            if let Some(value) = state.get(key) { summary[key] = value.clone(); }
        }
    }
    summary
}

fn write_reply(stream: &mut impl Write, mut reply: Reply) -> Result<(), String> {
    let bytes = serde_json::to_vec(&reply).map_err(|e| e.to_string())?;
    if bytes.len() <= OUTPUT {
        return write_bytes(stream, &bytes);
    }
    if let Ok(rows) = &mut reply {
        for state in rows.iter_mut().flatten() {
            *state = omitted(state);
        }
    }
    write_packet(stream, &reply, OUTPUT)
}

fn read_packet<T: DeserializeOwned>(stream: &mut impl Read, max: usize) -> Result<T, String> {
    let mut size = [0; 4];
    stream.read_exact(&mut size).map_err(io_error)?;
    let n = u32::from_le_bytes(size) as usize;
    if n > max {
        return Err(format!("창에 주고받을 내용이 {max}바이트를 넘어요."));
    }
    let mut bytes = vec![0; n];
    stream.read_exact(&mut bytes).map_err(io_error)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("창 명령 형식을 읽을 수 없어요. {e}"))
}

pub fn send(pid: u32, mut requests: Vec<Request>) -> Reply {
    for request in &mut requests {
        request.prepare();
    }
    #[cfg(windows)]
    let mut stream = windows::connect(pid)?;
    #[cfg(windows)]
    let _timer = windows::watchdog();
    #[cfg(unix)]
    let mut stream = unix::connect(pid)?;
    write_packet(&mut stream, &requests, INPUT)?;
    let rows = read_packet::<Reply>(&mut stream, OUTPUT)??;
    if rows.len() != requests.len() {
        return Err("창에서 받은 응답 수가 요청 수와 달라요.".into());
    }
    Ok(rows)
}

pub struct Batch {
    requests: Vec<Request>,
    expires: Instant,
    reply: mpsc::Sender<Reply>,
}

fn dispatch(tx: &mpsc::Sender<Batch>, wake: impl FnOnce(), requests: Vec<Request>, timeout: Duration) -> Reply {
    if requests.is_empty() || requests.len() > 128 {
        return Err("창 명령을 1개부터 128개까지 보내 주세요.".into());
    }
    let (reply, rx) = mpsc::channel();
    tx.send(Batch {
        requests,
        expires: Instant::now() + timeout,
        reply,
    })
    .map_err(|_| CLOSED.to_string())?;
    wake();
    rx.recv_timeout(timeout).map_err(|error| match error {
        mpsc::RecvTimeoutError::Timeout => LATE.to_string(),
        mpsc::RecvTimeoutError::Disconnected => CLOSED.to_string(),
    })?
}

pub struct Inbox {
    incoming: mpsc::Receiver<Batch>,
    session: Session,
}

impl Inbox {
    pub fn start(ctx: &eframe::egui::Context) -> Self {
        let pid = std::process::id();
        let window = format!(
            "{pid}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let (tx, incoming) = mpsc::channel();
        let ctx = ctx.clone();
        let start = thread::Builder::new().name("window-control".into()).spawn(move || {
            let active = Arc::new(());
            let accept = move |mut stream: Stream| {
                if Arc::strong_count(&active) > 16 {
                    return;
                }
                let guard = active.clone();
                let (tx, ctx) = (tx.clone(), ctx.clone());
                let _ = thread::Builder::new().spawn(move || {
                    let _guard = guard;
                    #[cfg(windows)]
                    let _timer = windows::watchdog();
                    serve(&mut stream, &tx, || ctx.request_repaint());
                    #[cfg(windows)]
                    let _ = stream.sync_all();
                });
            };
            #[cfg(windows)]
            let result = windows::listen(pid, accept);
            #[cfg(unix)]
            let result = unix::listen(pid, accept);
            if let Err(e) = result {
                eprintln!("창 명령을 받을 수 없어요. {e}");
            }
        });
        if let Err(e) = start {
            eprintln!("창 명령을 받을 수 없어요. {e}");
        }
        Self {
            incoming,
            session: Session::new(window),
        }
    }

    pub fn next(&self) -> Option<(Batch, Session)> {
        self.incoming.try_recv().ok().map(|batch| (batch, self.session.clone()))
    }
}

fn serve(stream: &mut (impl Read + Write), tx: &mpsc::Sender<Batch>, wake: impl FnOnce()) {
    let reply = read_packet::<Vec<Request>>(stream, INPUT).and_then(|requests| {
        if requests.iter().any(|r| r.list_settings) {
            return Err("설정 목록은 창에 보내지 않고 명령에서 바로 읽어요.".into());
        }
        if requests.iter().rev().skip(1).any(|request| request.exit) {
            return Err("창 닫기는 마지막에만 쓸 수 있어요.".into());
        }
        if requests.iter().any(|r| r.id.is_none() || r.deadline_ms.is_none()) {
            return Err("창 요청 번호와 만료 시각이 필요해요.".into());
        }
        dispatch(tx, wake, requests, TIMEOUT - Duration::from_secs(1))
    });
    let _ = write_reply(stream, reply);
}

type Row = Result<Value, String>;

// Only the drawing thread owns this history. Keep receipts even when their
// state bodies no longer fit. Count nested data without serializing on the UI.
#[derive(Clone)]
pub struct Session {
    window: String,
    jobs: Rc<RefCell<jobs::Jobs>>,
    history: Rc<RefCell<VecDeque<(String, Row, usize)>>>,
}

fn state_cost(value: &Value) -> usize {
    std::mem::size_of::<Value>()
        + match value {
            Value::String(text) => text.len(),
            Value::Array(items) => items.iter().map(state_cost).sum(),
            Value::Object(fields) => fields.iter().map(|(key, v)| key.len() + 64 + state_cost(v)).sum(),
            _ => 0,
        }
}

impl Session {
    fn new(window: String) -> Self {
        Self {
            window,
            jobs: Rc::default(),
            history: Rc::default(),
        }
    }

    fn remember(&self, id: &str, row: &Row) {
        let mut history = self.history.borrow_mut();
        if history.len() == 256 {
            history.pop_front();
        }
        history.push_back((id.into(), row.clone(), row.as_ref().map_or(0, state_cost)));
        let mut total: usize = history.iter().map(|(_, _, cost)| cost).sum();
        for (_, result, cost) in history.iter_mut() {
            if total <= OUTPUT {
                break;
            }
            if *cost > 0 {
                total -= *cost;
                if let Ok(state) = result { *state = omitted(state); }
                *cost = 0;
            }
        }
    }
}

fn short_error(mut error: String) -> String {
    if error.len() > 4096 {
        let mut end = 4093;
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        error.truncate(end);
        error.push_str("...");
    }
    error
}

impl Batch {
    pub fn apply(self, session: &Session, only: bool, mut apply: impl FnMut(&str, Kind, &Request) -> Row) {
        session.collect_jobs();
        // Classify before dispatch. A fresh prefix must not run before a cached suffix.
        let mut fresh = std::collections::HashSet::new();
        let mut cached = false;
        let mut duplicate = false;
        for id in self.requests.iter().filter_map(|r| r.id.as_deref()) {
            if session.history.borrow().iter().any(|(key, _, _)| key == id)
                || session.jobs.borrow().contains_key(id) {
                cached = true;
            } else if !fresh.insert(id) {
                duplicate = true;
            }
        }
        if duplicate || (cached && !fresh.is_empty()) {
            let error = "이전 요청과 새 요청을 섞거나 새 요청 번호를 반복할 수 없어요.";
            let _ = self.reply.send(Ok(vec![Err(error.into()); self.requests.len()]));
            return;
        }
        let expires = self.expires;
        let mut run = |request: Request| -> Row {
                request.validate().map_err(short_error)?;
                let id = request.id.as_deref().ok_or("창 요청 번호가 없어요.")?;
                if request.if_window.as_ref().is_some_and(|id| id != &session.window) {
                    return Err("같은 번호의 다른 창이 열렸어요.".into());
                }
                if cached && (request.if_file.is_some() || request.if_tab.is_some() || request.if_target.is_some()) {
                    let guard = Request { lookup: true, ..request.clone() };
                    apply(id, Kind::Read, &guard)?;
                }
                if let Some((_, row, _)) = session.history.borrow().iter().find(|(key, _, _)| key == id) {
                    return row.clone();
                }
                if session.jobs.borrow().contains_key(id) {
                    return Ok(serde_json::json!({"job":id,"pending":true,"window":session.window,"only":only}));
                }
                if request.lookup {
                    return Err("이 창에 남아 있는 요청 결과가 없어요.".into());
                }
                let row = (|| {
                    if !only && !request.is_state() {
                        return Err(
                            "일반 창은 상태만 확인할 수 있어요. 변경하려면 --only로 연 창을 골라 주세요.".into(),
                        );
                    }
                    if Instant::now() >= expires {
                        return Err(LATE.into());
                    }
                    request.check_deadline()?;
                    let mut state = apply(id, request.kind(), &request)?;
                    state["window"] = Value::String(session.window.clone());
                    state["only"] = Value::Bool(only);
                    Ok(state)
                })()
                .map_err(short_error);
                session.remember(id, &row);
                row
        };
        let mut results = Vec::with_capacity(self.requests.len());
        let mut failed = false;
        for request in self.requests {
            if failed {
                results.push(Err("앞선 요청이 실패해 실행하지 않았어요.".into()));
            } else {
                let row = run(request);
                failed = row.is_err();
                results.push(row);
            }
        }
        let _ = self.reply.send(Ok(results));
    }
}
