//! EXPLORER file operations inside the app: run
//! [`crate::storage::file_ops`] on a worker thread, refuse files that are open or busy, re-read the changed
//! folders, and make each change one undo step (Ctrl+Z / Ctrl+Y run the inverse on the worker).

use crate::app::*;
use crate::app::history::undo::Part;
use crate::storage::file_ops::{Done, MoveGuard, Op, Outcome};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use tak_core::take_paths;

pub(in crate::app) struct Job {
    request: crate::model::action_source::Request,
    rx: Receiver<Outcome>,
    /// None = a new change; Some(redo) = an undo (false) or redo (true) of `record`.
    replay: Option<bool>,
    record: Option<Arc<Change>>,
    pub(in crate::app) name_edit: bool,
    /// A new folder of the export window: that window shows the result.
    pub(in crate::app) for_export: bool,
    moves: Option<Arc<MoveGuard>>,
    cut_clipboard: Option<explorer::Clipboard>,
}

pub(in crate::app) const MOVING: &str = "파일 작업이 끝난 뒤 다시 해 주세요.";
type CheckedPaths = Vec<(PathBuf, PathBuf, bool)>;

struct PendingOpen {
    source: crate::model::action_source::ActionSource,
    tab: Option<layout_tabs::TabId>,
    batch: Arc<MoveGuard>,
    rx: Receiver<Option<CheckedPaths>>,
    resume: Box<dyn FnOnce(&mut TakViewerApp, &egui::Context, Vec<PathBuf>) + Send>,
}

#[derive(Default)]
pub(in crate::app) struct OpenChecks {
    pending: VecDeque<PendingOpen>,
    // Valid only while dispatching one checked gesture, including its nested opens.
    checked: CheckedPaths,
}

impl TakViewerApp {
    pub(in crate::app) fn moving_batch(&self) -> Option<&Arc<MoveGuard>> {
        self.file_job.as_ref()?.moves.as_ref()
    }

    pub(in crate::app) fn checked_identity(&self, path: &Path) -> Option<PathBuf> {
        self.open_checks.checked.iter().find(|(p, ..)| p == path).map(|(_, id, _)| id.clone())
    }

    pub(in crate::app) fn checked_file_exists(&self, path: &Path) -> bool {
        self.open_checks.checked.iter().find(|(p, ..)| p == path).map_or_else(|| path.is_file(), |(_, _, file)| *file)
    }

    pub(in crate::app) fn with_checked_open<T>(&mut self, listed: PathBuf, id: PathBuf, run: impl FnOnce(&mut Self) -> T) -> T {
        self.open_checks.checked.push((listed, id, true));
        let result = run(self);
        self.open_checks.checked.pop();
        result
    }

    pub(in crate::app) fn defer_open(&mut self, ctx: &egui::Context, path: &PathBuf,
        resume: impl FnOnce(&mut Self, &egui::Context, PathBuf) + Send + 'static) -> bool {
        self.defer_opens(ctx, std::slice::from_ref(path), move |app, ctx, mut paths| resume(app, ctx, paths.remove(0)))
    }

    /// Keep the outgoing view and all its edits until the incoming names pass.
    pub(in crate::app) fn defer_opens(&mut self, ctx: &egui::Context, paths: &[PathBuf],
        resume: impl FnOnce(&mut Self, &egui::Context, Vec<PathBuf>) + Send + 'static) -> bool {
        let Some(batch) = self.moving_batch() else { return false };
        if paths.iter().all(|p| remote_ui::is_remote_key(p) || self.checked_identity(p).is_some()) { return false; }
        if paths.iter().any(|p| batch.listed(p)) {
            self.discard_identity_candidate();
            self.notice = Some(MOVING.into());
            return true;
        }
        let batch = batch.clone();
        let reader = batch.clone();
        let paths = paths.to_vec();
        let Ok(rx) = work_queue::try_spawn("check-open", ctx, move || paths.into_iter().map(|p| {
            if remote_ui::is_remote_key(&p) { return Some((p.clone(), p, true)); }
            let id = reader.admit(&p)?;
            let file = id.is_file();
            Some((p, id, file))
        }).collect()) else {
            self.notice = Some("파일 경로 확인이 중단됐어요.".into());
            return true;
        };
        self.open_checks.pending.push_back(PendingOpen {
            source: self.action_source(), tab: self.layout_tabs.active_id(), batch, rx, resume: Box::new(resume),
        });
        true
    }

    pub(in crate::app) fn poll_file_opens(&mut self, ctx: &egui::Context) {
        while let Some(front) = self.open_checks.pending.front() {
            let answer = front.rx.try_recv();
            if matches!(answer, Err(TryRecvError::Empty)) { break; }
            let open = self.open_checks.pending.pop_front().unwrap();
            if open.tab != self.layout_tabs.active_id() || self.exit_approved { continue; }
            let paths = match answer {
                Ok(Some(paths)) => paths,
                Ok(None) => { self.notice = Some(MOVING.into()); continue; }
                Err(_) => { self.notice = Some("파일 경로 확인이 중단됐어요.".into()); continue; }
            };
            let listed = paths.iter().map(|(p, ..)| p.clone()).collect();
            // A newer batch must check the same gesture again.
            if self.moving_batch().is_none_or(|batch| Arc::ptr_eq(batch, &open.batch)) {
                self.open_checks.checked = paths;
            }
            self.with_source(open.source, |app| (open.resume)(app, ctx, listed));
            self.open_checks.checked.clear();
            self.discard_identity_candidate();
        }
    }
}

pub(in crate::app) struct Change {
    done: Done,
    cut_clipboard: Option<explorer::Clipboard>,
}

impl Change {
    pub(in crate::app) fn log_label(&self) -> String { self.done.label() }

    pub(in crate::app) fn log_details(&self) -> serde_json::Value {
        use crate::ui::action_queue::path_text;
        use serde_json::json;
        match &self.done {
            Done::Folder(path) | Done::FolderGone(path) => json!({"folder": path_text(path)}),
            Done::Moved(m) => json!({"moves": m.pairs.iter().map(|(a, b)| (path_text(a), path_text(b))).collect::<Vec<_>>()}),
            Done::Present(paths) => json!({"files": paths.iter().map(|p| path_text(&p.path)).collect::<Vec<_>>()}),
            Done::Trashed(files) => json!({"files": files.iter().map(|f| path_text(&f.original)).collect::<Vec<_>>()}),
        }
    }
}

enum Work {
    Run(Op),
    Undo(Arc<Change>),
}

fn open_file_reason(path: &Path) -> String {
    format!("열려 있는 파일은 닫은 뒤 해 주세요: {}", crate::storage::file_ops::name_of(path))
}

impl TakViewerApp {
    /// Start a file change (new folder, rename, paste, trash). The result, or why not, goes to
    /// the status bar.
    pub(in crate::app) fn file_op(&mut self, ctx: &egui::Context, op: Op) -> bool {
        let cut = matches!(&op, Op::Paste { sources, cut: true, .. }
            if self.explorer.clipboard.as_ref().is_some_and(|clip| clip.cut && &clip.paths == sources));
        let files = op.files();
        let started = self.start_file_work(ctx, files, Work::Run(op), None);
        if started && cut {
            self.file_job.as_mut().unwrap().cut_clipboard = self.explorer.clipboard.clone();
        }
        started
    }

    pub(in crate::app) fn file_working(&self) -> bool {
        self.file_job.is_some()
    }

    /// Include both the displayed path and its admission-time identity. No disk I/O.
    pub(in crate::app) fn open_file_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for view in self.live_views()
            .flat_map(|v| std::iter::once(v).chain(v.overlay_owners())).filter(|v| v.remote.is_none()) {
            for p in view.overlay_paths() {
                paths.push(p.to_owned());
                paths.extend(view.overlay_bound_identity(p));
            }
            for p in view.target().into_iter().chain(view.path()) {
                paths.push(p.to_owned());
                paths.extend(view.bound_identity(p));
            }
        }
        paths.sort_unstable();
        paths.dedup();
        paths
    }

    /// Keep immediate refusals, then hand the worker only identities already known to live views.
    fn check_file_work(&self, files: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        if self.no_persist {
            return Err("명령 실행은 파일을 바꾸지 않아요.".into());
        }
        if self.file_job.is_some() || self.takm_job.is_some() || self.progress_job.is_some() || self.recording_job() || self.dirty_prompt.is_some() {
            return Err("진행 중인 작업이 끝난 뒤 다시 해 주세요.".into());
        }
        if files.is_empty() { return Ok(Vec::new()); }
        let mut open = self.open_file_paths();
        open.extend(self.action_log.finishing_paths().cloned());
        open.extend(self.reserved_save_paths().map(Path::to_owned));
        let names: HashSet<_> = open.iter().map(|path| take_paths::letters_key(path)).collect();
        if let Some(file) = files.iter().find(|f| names.contains(&take_paths::letters_key(f))) {
            return Err(open_file_reason(file));
        }
        Ok(open)
    }

    fn start_file_work(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, work: Work, replay: Option<bool>) -> bool {
        let now = ctx.input(|i| i.time);
        let open = match self.check_file_work(&files) {
            Ok(open) => open,
            Err(why) => {
                if replay.is_some() { self.history.note = Some((why, now)); } else { self.takm_note = Some((why, now)); }
                return false;
            }
        };
        let record = match &work { Work::Undo(done) => Some(done.clone()), Work::Run(_) => None };
        let request = self.action_request("file_request", "Change files", || serde_json::json!({
            "files":files.iter().map(|path| action_queue::path_text(path)).collect::<Vec<_>>(), "redo": replay,
        }));
        let guard = Arc::new(MoveGuard::new(&files));
        let moves = (!files.is_empty()).then(|| guard.clone());
        let started = work_queue::try_spawn("explorer-files", ctx, move || {
            // Check the entire batch before its first write. Path components include the file
            // itself and its ancestors, never a sibling with the same name prefix.
            if !open.is_empty() {
                for path in &open { guard.protect_open(path); }
                for file in files {
                    let target = take_paths::resolved(&file);
                    if let Some(path) = open.iter().find(|path| path.starts_with(&target)
                        || take_paths::same_target(path, &file) || same_file::is_same_file(path, &file).unwrap_or(false)) {
                        return Outcome::refused(open_file_reason(if *path == target { &file } else { path }));
                    }
                }
            }
            match work {
                Work::Run(op) => crate::storage::file_ops::run_guarded(&op, &guard),
                Work::Undo(change) => crate::storage::file_ops::undo_guarded(&change.done, &guard),
            }
        });
        let Ok(rx) = started else {
            self.action_log.result(&request, "file_result", "File operation could not start", ||
                serde_json::json!({"failed":true}));
            self.takm_note = Some(("파일 작업을 시작할 수 없어요.".into(), now));
            return false;
        };
        if replay.is_none() {
            self.observe(true);
        }
        self.file_job = Some(Job { request, rx, replay, record, moves, name_edit: false, for_export: false, cut_clipboard: None });
        true
    }

    /// Ctrl+Z / Ctrl+Y on a file change: run its inverse (`file_ops::undo`) on the worker.
    pub(in crate::app) fn replay_file_change(&mut self, ctx: &egui::Context, change: Arc<Change>, redo: bool) {
        let files = change.done.files();
        self.start_file_work(ctx, files, Work::Undo(change), Some(redo));
    }

    pub(in crate::app) fn poll_file_job(&mut self, ctx: &egui::Context) {
        let Some(job) = self.file_job.take() else { return };
        let out = match job.rx.try_recv() {
            Ok(out) => out,
            Err(TryRecvError::Empty) => {
                self.file_job = Some(job);
                return;
            }
            Err(TryRecvError::Disconnected) => Outcome::refused("파일 작업이 끝나지 않았어요. 폴더를 확인해 주세요."),
        };
        let request = job.request.clone();
        self.with_result(&request, |app| app.finish_file_job(ctx, job, out));
    }

    fn finish_file_job(&mut self, ctx: &egui::Context, job: Job, out: Outcome) {
        drop_later(job.moves);
        self.log_action("file_result", "Finished file operation", || serde_json::json!({
            "done": out.done.as_ref().map(Done::label), "skipped": out.skipped,
        }));
        if job.for_export {
            self.c3d_folder_made(&out);
            if out.done.is_none() { return; }
        }
        let now = ctx.input(|i| i.time);
        if let Some(done) = &out.done {
            if let Done::Moved(m) = done {
                self.explorer.selection.moved_files(&m.pairs);
            }
            for dir in done.folders() {
                self.workspace.relist(&dir);
            }
        }
        let skipped = match out.skipped.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [first, rest @ ..] => Some(format!("{first} (외 {}개)", rest.len())),
        };
        if job.name_edit {
            self.explorer.disk_edit_result(skipped.clone());
        }
        match (job.replay, job.record) {
            (Some(redo), Some(record)) => {
                let (from, to) = if redo { (&mut self.history.redo, &mut self.history.undo) } else { (&mut self.history.undo, &mut self.history.redo) };
                if let Some(done) = out.done {
                    if let Some(k) = from.iter().rposition(|action| matches!(action.as_slice(), [Part::Files(d)] if Arc::ptr_eq(d, &record))) {
                        if out.retry.is_empty() {
                            from.remove(k);
                        } else {
                            // Only the restored files cross to the other stack.
                            let pending = Change { done: Done::Trashed(out.retry), cut_clipboard: None };
                            from[k] = vec![Part::Files(Arc::new(pending))];
                        }
                    }
                    let label = done.label();
                    let cut_clipboard = record.cut_clipboard.clone();
                    if let Some(clipboard) = &cut_clipboard {
                        if redo && self.explorer.clipboard.as_ref() == Some(clipboard) {
                            self.explorer.clipboard = None;
                        } else if !redo && self.explorer.clipboard.is_none() {
                            self.explorer.clipboard = Some(clipboard.clone());
                        }
                    }
                    to.push(vec![Part::Files(Arc::new(Change { done, cut_clipboard }))]);
                    let word = if redo { "Redo" } else { "Undo" };
                    let more = self.history.skipped_words();
                    self.history.note = Some((skipped.map_or_else(|| format!("{word} · {label}{more}"), |s| format!("{word} · {label} · {s}{more}")), now));
                } else {
                    // Nothing went back: the step stays where it is, the reason is shown.
                    self.history.note = Some((skipped.unwrap_or_else(|| "되돌릴 것이 없어요.".into()), now));
                }
                self.history.merge_open = false;
            }
            _ => {
                if let Some(done) = out.done {
                    let label = done.label();
                    let cut_clipboard = job.cut_clipboard.filter(|clip| self.explorer.clipboard.as_ref() == Some(clip));
                    if cut_clipboard.is_some() { self.explorer.clipboard = None; }
                    self.push_history(vec![Part::Files(Arc::new(Change { done, cut_clipboard }))]);
                    self.history.merge_open = false;
                    let key = command_key!();
                    self.takm_note = Some((skipped.map_or_else(|| format!("{label} · {key}+Z"), |s| format!("{label} · {key}+Z · {s}")), now));
                } else if let Some(s) = skipped {
                    self.takm_note = Some((s, now));
                }
            }
        }
    }
}

/// `Find in Folder…`: every subfolder of `dir`, on a worker; the screen reads `found`.
pub(in crate::app) struct FolderFind {
    request: crate::model::action_source::Request,
    pub(in crate::app) dir: PathBuf,
    pub(in crate::app) needle: String,
    rx: Option<Receiver<(Vec<workspace::WsFile>, bool)>>,
    /// Matching recordings in path order. Stop at the cap.
    pub(in crate::app) found: Vec<workspace::WsFile>,
    pub(in crate::app) cut: bool,
}

/// Most results one search keeps.
pub(in crate::app) const FIND_CAP: usize = 2000;

impl TakViewerApp {
    pub(in crate::app) fn find_in_folder(&mut self, ctx: &egui::Context, dir: PathBuf, needle: String) {
        let (d, n) = (dir.clone(), needle.clone());
        let rx = work_queue::spawn(ctx, move || {
            let (paths, cut) = crate::storage::file_ops::find_in_folder(&d, &n, FIND_CAP);
            let files = paths.into_iter().map(|path| {
                let name = take_paths::file_name_or_path(&path);
                let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
                // A scoped search has no live Progress reader.
                workspace::WsFile { path, name, size, modified: None }
            }).collect();
            (files, cut)
        });
        // A new search replaces the old one (its worker's answer is dropped).
        let request = self.action_request("folder_find", "Search folder", || serde_json::json!({"folder":action_queue::path_text(&dir)}));
        self.folder_find = Some(FolderFind { request, dir, needle, rx: Some(rx), found: vec![], cut: false });
    }

    pub(in crate::app) fn poll_folder_find(&mut self) {
        let Some(find) = &mut self.folder_find else { return };
        let Some(rx) = &find.rx else { return };
        match rx.try_recv() {
            Ok((found, cut)) => { find.found = found; find.cut = cut; find.rx = None; self.explorer.invalidate_rows(); }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => { find.rx = None; self.explorer.invalidate_rows(); }
        }
        self.action_log.result(&find.request, "folder_found", "Finished folder search", ||
            serde_json::json!({"files":find.found.len(), "cut":find.cut}));
    }

    pub(in crate::app) fn folder_find_running(&self) -> bool {
        self.folder_find.as_ref().is_some_and(|f| f.rx.is_some())
    }
}
