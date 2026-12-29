//! One writer per replay window. Close drains both in-flight and final snapshots.
use super::*;
use tak_core::takm::actions::{self, EditBlock};

pub(super) const LOCKED: &str = "이 파일에는 편집을 저장할 수 없어요. 다른 폴더에 복사해서 열어 주세요.";

/// Notice and whether a real change may be written. Never write over a newer block.
/// Looks at the disk, so off the drawing thread.
pub(super) fn load_edits(studio: &mut Studio, block: EditBlock, path: &Path) -> (String, bool) {
    let (notice, writable) = read_edits(studio, block);
    if writable && !actions::can_write_edits(path) { return (LOCKED.into(), false); }
    (notice, writable)
}
fn read_edits(studio: &mut Studio, block: EditBlock) -> (String, bool) {
    match block {
        EditBlock::None => (String::new(), true),
        EditBlock::Readable { bytes, .. } => restore_block(studio, &bytes),
        EditBlock::Newer { .. } => ("편집을 불러오거나 저장할 수 없어요. 뷰어를 업데이트해 주세요.".into(), false),
        EditBlock::Damaged => ("저장한 편집이 손상됐어요. 원래 녹화에서 다시 편집해 주세요.".into(), true),
    }
}

pub(super) fn save_edits(path: &Path, id: &str, bytes: &[u8], revision: &mut u64, token: &mut String) -> String {
    let reason = match actions::write_edits_checked(path, id, 1, bytes, Some(*revision), Some(token)) {
        Ok(next) => { *revision = next; return String::new(); }
        Err(e) => e.to_string(),
    };
    if matches!(reason.as_str(), actions::OTHER_WINDOW | actions::RECORDING_CHANGED | actions::RECORDING_RUNNING | actions::RECORDING_RECENT | actions::RECORDING_UNKNOWN) {
        return reason;
    }
    if reason == "다른 창에서 저장 중이에요." { return format!("편집 저장 실패. {reason}"); }
    let what = if reason == actions::FULL { "녹화 공간이 꽉 찼어요. 새 파일에 녹화해 주세요." }
        else if reason.contains("너무 커") { "편집한 양을 줄여 주세요." }
        else if reason.contains("찾을 수") { "녹화가 없어요. 녹화한 파일을 열어 주세요." }
        else if reason.contains("바뀌") { "파일이 바뀌었어요. 다시 열어 주세요." }
        else if reason.contains("newer viewer") { "뷰어를 업데이트해 주세요." }
        else if reason.contains("읽기 전용") || reason.contains("Permission denied") { "읽기 전용이에요. 쓰기 권한을 확인해 주세요." }
        else if reason.contains("열 수") { "파일을 열 수 없어요. 위치를 확인해 주세요." }
        else { "쓰기 권한과 남은 공간을 확인해 주세요." };
    format!("편집 저장 실패. {what}")
}

pub(super) struct Writer {
    send: std::sync::mpsc::Sender<Snapshot>,
    result: Receiver<String>,
    thread: std::thread::JoinHandle<()>,
    pending: usize,
    pub attempted: bool,
    warned_on_close: Option<&'static str>,
}

impl Writer {
    pub fn new(path: PathBuf, id: String, mut revision: u64, mut token: String) -> Self {
        let (send, jobs) = channel::<Snapshot>();
        let (reply, result) = channel();
        let thread = std::thread::spawn(move || {
            for edit in jobs {
                let message = match edit.encode() {
                    Ok(bytes) => save_edits(&path, &id, &bytes, &mut revision, &mut token),
                    Err(_) => "편집을 저장할 수 없어요. 편집한 양을 줄여 주세요.".into(),
                };
                if reply.send(message).is_err() { break; }
            }
        });
        Self { send, result, thread, pending: 0, attempted: false, warned_on_close: None }
    }

    /// Hand over a snapshot. The writer's thread turns it into bytes.
    pub fn queue(&mut self, edit: Snapshot) -> String {
        self.attempted = true;
        self.warned_on_close = None;
        if self.send.send(edit).is_err() { return "저장이 멈췄어요. 녹화를 다시 열어 주세요.".into(); }
        self.pending += 1;
        "Saving edits…".into()
    }

    pub fn poll(&mut self, ctx: &egui::Context, notice: &mut String) {
        while let Ok(msg) = self.result.try_recv() {
            self.pending -= 1;
            if self.pending == 0 { *notice = msg; }
        }
        if self.pending > 0 { ctx.request_repaint_after(Duration::from_millis(100)); }
    }

    /// Retry a refused autosave on close. Keep the original token for a later close
    /// unless the person already saw the warning and chose to close again.
    pub fn keep_open(&mut self, edit: Snapshot, notice: &mut String) -> Option<bool> {
        let warned = self.warned_on_close;
        let retry = [actions::RECORDING_RUNNING, actions::RECORDING_RECENT, actions::RECORDING_UNKNOWN];
        if retry.iter().any(|reason| notice.starts_with(*reason)) {
            *notice = self.queue(edit);
        }
        self.drain(notice);
        let reason = retry.into_iter().chain([actions::RECORDING_CHANGED]).find(|reason| notice.starts_with(reason))?;
        if warned == Some(reason) { return Some(false); }
        notice.push_str(" 다시 닫으면 저장하지 못한 편집이 사라져요.");
        self.warned_on_close = Some(reason);
        Some(true)
    }

    fn drain(&mut self, notice: &mut String) {
        let deadline = std::time::Instant::now() + action_log_writer::CLOSE_WAIT;
        for _ in 0..std::mem::take(&mut self.pending) {
            match self.result.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(last) => *notice = last,
                Err(_) => {
                    *notice = "편집 저장을 확인하지 못했어요. 다시 닫으면 종료돼요.".into();
                    return;
                }
            }
        }
    }

    pub fn finish(mut self, notice: &mut String) {
        self.drain(notice);
        drop(self.send);
        if self.thread.is_finished() && self.thread.join().is_err() {
            *notice = "저장이 멈췄어요. 녹화를 다시 열어 주세요.".into();
        }
    }
}
