use crate::app::*;
use crate::storage::take_progress::{Pick, Stamp, State, Target};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use tak_core::edit::rescue::Rescue;
use tak_core::edit::save::{FileVersion, ProgressSaved, ProgressSource};
use tak_core::tak::fast_read::AnalogJob;

type LocalResult = Result<(ProgressSaved, Result<Option<AnalogJob>, String>, Option<Arc<Rescue>>), String>;
type RemoteResult = Result<tak_core::remote::RemoteWriteOutcome, String>;

enum Work {
    Resolve(Receiver<Result<ProgressSource, String>>),
    Local(Receiver<LocalResult>),
    Remote(Receiver<RemoteResult>),
}

pub(in crate::app) struct Job {
    request: history::action_log::Request,
    pick: Pick,
    identity: Option<Target>,
    replay: Option<bool>,
    work: Work,
}

#[cfg(test)]
impl Job {
    /// Pause after the actual worker has answered, before the UI starts the writer.
    pub(in crate::app) fn after_resolution(&mut self, expected: &Path, change: impl FnOnce()) {
        let Work::Resolve(rx) = &self.work else { panic!("expected resolution") };
        let result = rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap();
        assert_eq!(result.as_ref().unwrap().path(), std::fs::canonicalize(expected).unwrap());
        change();
        let (tx, rx) = mpsc::channel();
        tx.send(result).unwrap();
        self.work = Work::Resolve(rx);
    }
}

/// What all views of one file know, for a job that writes the file again.
#[derive(Default)]
pub(in crate::app) struct OpenFile {
    pub loaded: bool,
    pub busy: bool,
    pub stamp: Option<(u64, Option<std::time::SystemTime>)>,
    version: Option<FileVersion>,
    pub rescue: Option<Arc<Rescue>>,
    pub emg: bool,
    pub state: Option<State>,
}

const CHANGED: &str = "파일이 바뀌었어요. 다시 연 뒤 진행 상태를 바꿔 주세요.";
const CANNOT_SAVE: &str = "진행 상태를 저장할 수 없어요. 파일이 열리는지와 쓰기 권한을 확인해 주세요.";

fn matches(view: &View, target: &Target) -> bool {
    match target {
        Target::Remote(location) => {
            view.remote.as_ref() == Some(location)
                || view
                    .remote_loading
                    .as_ref()
                    .is_some_and(|(_, pending, _)| pending == location)
        }
        Target::Local(path) | Target::Row(path, _) => {
            view.remote.is_none() && [view.path(), view.target()].into_iter().flatten().any(|p| {
                view.bound_identity(p).as_deref().unwrap_or(p) == path
            })
        }
    }
}

impl TakViewerApp {
    pub(in crate::app) fn progress_open_file(&self, target: &Target) -> OpenFile {
        let mut result = OpenFile::default();
        let mut collect = |view: &View, pending: bool| {
            if !matches(view, target) {
                return;
            }
            let id = view.document_id();
            result.loaded |= view.data.is_some();
            result.busy |= pending
                || view.loading.is_some()
                || view.remote_loading.is_some()
                || view.is_ssh_preview()
                || view.waiting_shared_path().is_some()
                || view.analog_work_pending()
                || view.edit_refresh.is_some()
                || view.comments.pending != 0
                || id.is_some_and(|id| {
                    self.overlay_marker_ui
                        .get(&id)
                        .is_some_and(marker_edit::MarkerUi::has_pending_work)
                });
            if let Some(stamp) = view
                .source_stamp
                .as_ref()
                .and_then(|s| s.lock().ok()?.clone())
            {
                result.stamp = Some((stamp.1, stamp.2));
            }
            if let Some(session) = id.and_then(|id| self.marker_sessions.get(&id)) {
                if let Some(version) = &session.current_version { result.version = Some(version.clone()); }
                if let Some(rescue) = &session.rescue { result.rescue = Some(rescue.clone()); }
            }
            result.emg |= view.data.as_ref().is_some_and(|d| d.emg_pending);
            result.state = result.state.or_else(|| view.take_progress());
        };
        let mut layout = |views: &[View], ui: &[marker_edit::MarkerUi]| {
            for (view, ui) in views.iter().zip(ui) {
                collect(view, ui.has_pending_work());
                for owner in view.overlay_owners() {
                    collect(owner, false);
                }
                if let Target::Local(path) = target {
                    if view.overlay_loads.iter().flatten().any(|load| load.path == *path || load.identity.as_ref() == Some(path))
                    {
                        collect(view, true);
                        // A loading overlay need not have an owner yet.
                        return true;
                    }
                }
            }
            false
        };
        let mut overlay_loading = layout(&self.views, &self.marker_ui);
        for (_, hidden) in view_walk::hidden(&self.layout_tabs) {
            overlay_loading |= layout(&hidden.views, &hidden.marker_ui);
        }
        result.busy |= overlay_loading;
        result
    }

    /// A job writes this file again: Progress, or a recording that goes or comes back.
    pub(in crate::app) fn progress_writing(&self, path: &Path) -> bool {
        self.recording_file_busy(path) || self.progress_job_on(path)
    }

    /// For a save that already runs. A deletion that still waits comes after it, so it is no reason
    /// to refuse the save.
    pub(in crate::app) fn written_by_a_job(&self, path: &Path) -> bool {
        self.recording_job_runs(path) || self.progress_job_on(path)
    }

    fn progress_job_on(&self, path: &Path) -> bool {
        self.progress_job
            .as_ref()
            .is_some_and(|job| match &job.pick.target {
                Target::Local(target) | Target::Row(target, _) => target == path || job.identity.as_ref().is_some_and(|id| {
                    id.path() == path || self.bound_in_views(path).as_deref() == Some(id.path())
                }),
                Target::Remote(location) => location.memory_key() == path,
            })
    }

    pub(in crate::app) fn pick_progress(&mut self, ctx: &egui::Context, pick: Pick) {
        self.start_progress(ctx, pick, None);
    }

    pub(in crate::app) fn start_progress(&mut self, ctx: &egui::Context, pick: Pick, replay: Option<bool>) {
        self.start_progress_at(ctx, pick, replay, None);
    }

    fn start_progress_at(&mut self, ctx: &egui::Context, pick: Pick, replay: Option<bool>, resolved: Option<(ProgressSource, history::action_log::Request)>) {
        let resumed = resolved.is_some();
        let (resolved, ticket) = resolved.unzip();
        let source = resolved.or_else(|| match &pick.target {
            Target::Row(_, source) if pick.stamp.is_some() => Some(source.clone()),
            _ => None,
        });
        let identity = match &pick.target {
            Target::Remote(_) => None,
            Target::Row(_, row) => Some(Target::Local(row.path().to_owned())),
            Target::Local(path) => source.as_ref().map(|s| s.path().to_owned())
                .or_else(|| self.bound_in_views(path)).map(Target::Local),
        };
        let target = identity.as_ref().unwrap_or(&pick.target);
        let open = self.progress_open_file(target);
        let refused = if self.no_persist {
            Some("명령 실행에서는 진행 상태를 저장할 수 없어요.")
        } else if tak_core::c3d::command::is_c3d(pick.target.path()) {
            Some("C3D에는 진행 상태를 저장할 수 없어요.")
        } else if !tak_core::takm::is_takm_path(pick.target.path()) {
            Some("진행 상태는 TAKM에서만 바꿀 수 있어요.")
        } else if self.progress_job.is_some()
            // A deletion asked for after this change waits for it.
            || self.recording_job() && !resumed && self.progress_batch.is_none()
            || self.takm_job.is_some()
            || open.busy
            || self.dirty_prompt.is_some()
            || matches!(target, Target::Local(p) if self.reserved_save_paths().any(|dest| dest == p))
            || matches!(&pick.target, Target::Remote(l) if self.remote.reads.values().any(|r| &r.location == l))
        {
            Some("진행 중인 작업이 끝난 뒤 진행 상태를 바꿔 주세요.")
        } else {
            None
        };
        if let Some(message) = refused {
            if let Some(request) = ticket.as_ref() {
                self.action_log.result(request, "progress_failed", "Progress save refused", || serde_json::json!({"after":pick.after.0}));
            }
            if resumed { self.progress_batch_failed(&pick, message); }
            self.takm_note = Some((message.into(), ctx.input(|i| i.time)));
            return;
        }

        let before = pick.before.0;
        let after = pick.after.0;
        let work = match &pick.target {
            Target::Local(path) | Target::Row(path, _) => {
                let path = path.clone();
                let Some(source) = source else {
                    // A badge already names the recording it read. For an editor or replay,
                    // bind on a worker and refuse a different address than the known one.
                    let known = identity.as_ref().map(|target| target.path().to_owned());
                    let work = Work::Resolve(work_queue::spawn(ctx, move || {
                        let (source, _) = ProgressSource::open(&path)
                            .map_err(|_| (if known.is_some() { CHANGED } else { CANNOT_SAVE }).to_owned())?;
                        if known.as_deref().is_some_and(|p| p != source.path()) {
                            return Err(CHANGED.to_owned());
                        }
                        Ok(source)
                    }));
                    let request = self.action_request("progress_request", "Save Progress", || serde_json::json!({
                        "before":before, "after":after,
                    }));
                    self.progress_job = Some(Job { request, pick, identity, replay, work });
                    return;
                };
                let wake = ctx.clone();
                let (tx, rx) = mpsc::channel();
                let row_stamp = pick.stamp;
                let started = std::thread::Builder::new().name("save-progress".into()).spawn(move || {
                    let quiet = open.rescue.as_ref().map(|rescue| rescue.pause_fill());
                    let result = tak_core::edit::save::save_bound_progress(
                        &source, &path, before, after, row_stamp, open.stamp, open.version.as_ref(),
                    )
                        .map(|saved| {
                            let job = if open.emg {
                                tak_core::tak::fast_read::deferred_job_after_save(&saved.path)
                                    .map_err(|_| "파일을 다시 열어 근전도와 다른 장치 자료를 읽어 주세요.".into())
                            } else { Ok(None) };
                            drop(quiet);
                            let rescue = open.rescue.as_ref().and_then(|_| Rescue::read(&saved.path, saved.version.as_ref()?).ok()).map(Arc::new);
                            (saved, job, rescue)
                        }).map_err(|error| match error {
                            tak_core::edit::EditError::FileChangedOnDisk => CHANGED.into(),
                            _ => CANNOT_SAVE.into(),
                        });
                    let _ = tx.send(result);
                    wake.request_repaint();
                });
                if started.is_err() {
                    if let Some(request) = ticket.as_ref() {
                        self.action_log.result(request, "progress_failed", "Progress save could not start", || serde_json::json!({"after":after}));
                    }
                    self.takm_note = Some((
                        "저장 작업을 시작할 수 없어요.".into(),
                        ctx.input(|i| i.time),
                    ));
                    return;
                }
                Work::Local(rx)
            }
            Target::Remote(location) => {
                match self
                    .remote.manager
                    .write_progress(location.clone(), before, after, open.loaded)
                {
                    Ok(rx) => Work::Remote(rx),
                    Err(reason) => {
                        self.ssh_failure_note(&location.host, "Save Progress", &reason, reason.clone(), ctx.input(|i| i.time));
                        return;
                    }
                }
            }
        };
        if replay.is_none() {
            self.observe(true);
        }
        let request = ticket.unwrap_or_else(|| self.action_request("progress_request", "Save Progress", || serde_json::json!({
            "before":before, "after":after,
        })));
        self.progress_job = Some(Job { request, pick, identity, replay, work });
    }

    pub(in crate::app) fn poll_progress_write(&mut self, ctx: &egui::Context) {
        let Some(job) = self.progress_job.take() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let state = job.pick.after;
        let failure =
            || "진행 상태 저장이 끝나지 않았어요. 파일을 다시 열어 확인해 주세요.".to_owned();
        let result = match &job.work {
            Work::Resolve(rx) => match rx.try_recv() {
                Ok(Ok(source)) => {
                    self.start_progress_at(ctx, job.pick, job.replay, Some((source, job.request)));
                    return;
                }
                Ok(Err(reason)) => Err(reason),
                Err(TryRecvError::Empty) => {
                    self.progress_job = Some(job);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err(failure()),
            },
            Work::Local(rx) => match rx.try_recv() {
                Ok(result) => result
                    .map(|(saved, deferred, rescue)| self.apply_local_progress(saved, &job.pick, deferred, rescue)),
                Err(TryRecvError::Empty) => {
                    self.progress_job = Some(job);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err(failure()),
            },
            Work::Remote(rx) => match rx.try_recv() {
                Ok(result) => result.map(|saved| {
                    if let Target::Remote(location) = &job.pick.target {
                        self.remote.manager
                            .cache_progress_write(location, saved.source, state.0);
                        self.update_progress_views(
                            &job.pick.target,
                            state,
                            saved.fixed_len,
                            None,
                            None,
                            Ok(None),
                        );
                    }
                }),
                Err(TryRecvError::Empty) => {
                    self.progress_job = Some(job);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err(failure()),
            },
        };
        if let Err(reason) = result {
            self.action_log.result(&job.request, "progress_failed", "Progress save failed", || serde_json::json!({"after":state.0}));
            if let Target::Remote(location) = &job.pick.target {
                self.progress_batch_failed(&job.pick, Self::ssh_reason(&reason));
                self.ssh_failure_note(&location.host, "Save Progress", &reason, reason.clone(), now);
            } else {
                self.progress_batch_failed(&job.pick, &reason);
                self.takm_note = Some((reason, now));
            }
            return;
        }
        self.with_result(&job.request, |app| {
            app.log_action("progress_complete", "Saved Progress", || serde_json::json!({"after":state.0}));
            app.finish_progress_history(job.pick, job.replay, now);
        });
    }

    pub(in crate::app) fn apply_local_progress(
        &mut self,
        saved: ProgressSaved,
        pick: &Pick,
        deferred: Result<Option<AnalogJob>, String>,
        rescue: Option<Arc<Rescue>>,
    ) {
        let target = Target::Local(saved.path.clone());
        if let Some(stamp) = Stamp::known(saved.stamp) {
            let old = pick.stamp.or_else(|| {
                self.progress_open_file(&target)
                    .stamp
                    .and_then(Stamp::known)
            });
            self.explorer
                .progress
                .written(pick.target.path().to_owned(), stamp, pick.after, old, saved.source.clone());
        }
        self.update_progress_views(
            &target,
            pick.after,
            saved.fixed_len,
            Some(&saved),
            rescue,
            deferred,
        );
    }

    fn update_progress_views(
        &mut self,
        target: &Target,
        state: State,
        fixed_len: u64,
        local: Option<&ProgressSaved>,
        rescue: Option<Arc<Rescue>>,
        deferred: Result<Option<AnalogJob>, String>,
    ) {
        let (mut job, failure) = match deferred {
            Ok(job) => (job, None),
            Err(reason) => (None, Some(reason)),
        };
        let sessions = &mut self.marker_sessions;
        // Silent: only the graph of a view that still waits for EMG shows a failure.
        view_walk::visit_every(&mut self.views, &mut self.layout_tabs, |view| {
            if !matches(view, target) || view.data.is_none() {
                return;
            }
            if let Some(saved) = local {
                if let Some(session) = view.document_id().and_then(|id| sessions.get_mut(&id)) {
                    session.current_version = saved.version.clone();
                    session.rescue = rescue.clone();
                }
                view.set_progress_stamp(saved.path.clone(), saved.stamp);
                let waits = view.data.as_ref().is_some_and(|d| d.emg_pending);
                view.refresh_emg(if waits { job.take() } else { None }, failure.as_deref().filter(|_| waits));
            }
            view.set_take_progress(state, fixed_len);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saving Progress alone moves the EMG reader to the first view that still waits for it. A
    /// reader that could not be prepared marks only the waiting views and says nothing.
    #[test]
    fn progress_gives_the_first_waiting_view_the_emg_and_stays_silent() {
        let ctx = egui::Context::default();
        let dir = tak_core::test_support::TempDir::new("progress_emg");
        let path = dir.join("emg.takm");
        crate::app::tests::hidden_work_write_emg(&path, 0, &[1.0, 2.0]);
        let job = tak_core::tak::fast_read::read_take_fast(&path, false).unwrap().analog.unwrap().split().1;
        assert!(job.is_some());
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        // Three independent copies: its EMG is there, and twice it is still to come.
        let show = |view: &mut View, emg_pending| {
            let mut data = views::sample_data(path.to_str().unwrap(), &["M"]);
            data.emg_pending = emg_pending;
            view.show(data, mpsc::channel().1, 10, 1.0, 0.0);
            view.analog_rx = None;
        };
        let tab = app.layout_tabs.active_id().unwrap();
        show(&mut app.views[0], true);
        crate::app::tests::next_empty_tab(&mut app);
        show(&mut app.views[1], false);
        show(&mut app.views[2], true);
        let target = Target::Local(path.clone());
        let saved = ProgressSaved { path: path.clone(), source: ProgressSource::open(&path).unwrap().0, stamp: (0, None), fixed_len: 9, version: None };
        app.update_progress_views(&target, State(Some(4)), 9, Some(&saved), None, Ok(job));
        let all = |app: &TakViewerApp, wanted: &dyn Fn(&View) -> bool| [&app.views[1], &app.views[2],
            &app.layout_tabs.tab(tab).unwrap().layout.as_ref().unwrap().views[0]].map(wanted);
        assert_eq!(all(&app, &View::owns_shared_file_work), [false, true, false]);
        app.update_progress_views(&target, State(Some(4)), 9, Some(&saved), None, Err("why".into()));
        assert_eq!(all(&app, &|view| view.emg_requested && view.emg_failure.as_deref() == Some("why")), [false, true, true]);
        assert_eq!(all(&app, &View::owns_shared_file_work), [false; 3]);
        assert!(app.notice.is_none() && app.takm_note.is_none());
    }
}
