//! Live file actions use the same transitions and shared-document guards as keys.
use crate::app::{egui, remote_ui, views, TakViewerApp, MAX_VIEWS};
use crate::platform::control::{Request, Ticket};
use std::sync::mpsc;
use serde_json::{json, Value};
use std::path::PathBuf;
use tak_core::{tak, takm};
mod standing;

use crate::platform::desktop_drop::supported as recording;

enum Source {
    Open(mpsc::Receiver<Result<PathBuf, String>>, Option<std::sync::Arc<crate::storage::file_ops::MoveGuard>>),
    Static(Box<standing::Check>),
}

#[cfg(test)]
impl TakViewerApp {
    pub(in crate::app) fn review_start(&mut self, req: &Request, ticket: Ticket, ctx: &egui::Context) -> Result<(),String> {
        self.start_live_open(req, ticket, ctx)
    }
}

pub(in crate::app) struct LiveOpen {
    origin: crate::model::action_source::Request,
    ticket: Ticket,
    request: Request,
    tab: Option<u64>,
    slot: usize,
    file: usize,
    source: Option<PathBuf>,
    listed: PathBuf,
    pending: Source,
}

impl TakViewerApp {

    fn live_destination(&mut self, request: &Request) -> Result<PathBuf, String> {
        if let Some(path) = &request.open {
            if remote_ui::is_remote_key(path) || !recording(path) {
                return Err(format!("로컬 TAK, TAKM 또는 C3D 파일을 골라 주세요. {}", path.display()));
            }
            return Ok(path.clone());
        }
        if self.view().remote.is_some() {
            return Err("원격 파일은 SSH 목록에서 골라 주세요.".into());
        }
        let current = self.current_path().ok_or("열린 파일이 없어요.")?;
        if self.workspace.siblings(current).is_none() {
            let parent = current.parent().ok_or("파일이 있는 폴더를 찾을 수 없어요.")?.to_path_buf();
            self.workspace.request(&parent);
            return Err("폴더 목록을 아직 읽지 못했어요. 다시 시도해 주세요.".into());
        }
        self.adjacent_take(if request.next { 1 } else { -1 })
            .ok_or_else(|| "이 방향에 더 열 파일이 없어요.".into())
    }

    pub(super) fn start_live_open(
        &mut self, request: &Request, ticket: Ticket, ctx: &egui::Context,
    ) -> Result<(), String> {
        self.check_live_removal(request)?;
        let listed = self.live_destination(request)?;
        let pending = self.resolve_live_path(ctx, listed.clone())?;
        self.window.live_open = Some(LiveOpen {
            origin: self.live_command_origin(),
            ticket, request: request.clone(), pending, tab: self.layout_tabs.active_id(), listed,
            slot: self.active, file: self.view().live_file_id(), source: self.view().target().map(PathBuf::from),
        });
        Ok(())
    }

    fn resolve_live_path(&self, ctx: &egui::Context, listed: PathBuf) -> Result<Source, String> {
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let batch = self.moving_batch().cloned();
        let reader = batch.clone();
        std::thread::Builder::new().name("resolve-take".into()).spawn(move || {
            if reader.is_some_and(|guard| guard.admit(&listed).is_none()) {
                let _ = tx.send(Err(crate::app::file_ops_app::MOVING.into()));
                wake.request_repaint();
                return;
            }
            let result = listed.canonicalize()
                .map_err(|e| format!("파일 경로를 확인할 수 없어요. {} {e}", listed.display()))
                .and_then(|path| {
                    if listed.to_str().is_none() || path.to_str().is_none() {
                        Err(format!("파일 이름을 글자로 표시할 수 없어요. {}", listed.display()))
                    } else if path.is_file() && recording(&path) {
                        Ok(path)
                    } else {
                        Err(format!("TAK, TAKM 또는 C3D 파일을 골라 주세요. {}", path.display()))
                    }
                });
            let _ = tx.send(result);
            wake.request_repaint();
        }).map_err(|e| e.to_string())?;
        Ok(Source::Open(rx, batch))
    }

    pub(in crate::app) fn poll_live_open(&mut self, ctx: &egui::Context) {
        self.poll_save_previews();
        let Some(job) = self.window.live_open.take() else { return };
        self.with_live_command(job.origin.clone(), |app| app.advance_live_open(job, ctx));
    }

    fn advance_live_open(&mut self, mut job: LiveOpen, ctx: &egui::Context) {
        if let Source::Static(check) = &mut job.pending {
            let result = (|| {
                job.request.check_deadline()?;
                if self.exit_approved || self.layout_tabs.active_id() != job.tab || self.active != job.slot
                    || self.view().live_file_id() != job.file || self.view().target() != job.source.as_deref() {
                    return Err("정적 촬영을 확인하는 동안 대상 화면이 바뀌었어요.".into());
                }
                self.check_live_guards(&job.request)?;
                if !check.poll(self, ctx)? { return Ok(None); }
                if let Some(reason) = self.live_busy(ctx) { return Err(reason); }
                job.request.check_deadline()?;
                check.install(self, job.listed.clone());
                ctx.request_repaint();
                self.live_view(&Request::default(), ctx.input(|i| i.time), ctx).map(Some)
            })();
            match result {
                Ok(None) => self.window.live_open = Some(job),
                done => {
                    crate::platform::work_queue::drop_later(Some(job.pending));
                    self.live_navigation_finished(&job.origin, "static", done.is_ok());
                    job.ticket.finish(done.map(Option::unwrap).map_err(|e| format!("{} {e}", job.listed.display())));
                }
            }
            return;
        }
        let Source::Open(rx, batch) = &job.pending else { unreachable!() };
        if self.moving_batch().is_some_and(|active| !batch.as_ref().is_some_and(|b| std::sync::Arc::ptr_eq(b, active))) {
            match job.request.check_deadline().and_then(|_| self.resolve_live_path(ctx, job.listed.clone())) {
                Ok(pending) => { job.pending = pending; self.window.live_open = Some(job); }
                Err(e) => { self.live_navigation_finished(&job.origin, "open", false); job.ticket.finish(Err(e)); }
            }
            return;
        }
        let resolved = match rx.try_recv() {
            Ok(path) => path,
            Err(mpsc::TryRecvError::Empty) => { self.window.live_open = Some(job); return; }
            Err(mpsc::TryRecvError::Disconnected) => Err("파일 경로 확인이 중단됐어요.".into()),
        };
        let result = resolved.and_then(|path| {
            job.request.check_deadline()?;
            if self.exit_approved || self.layout_tabs.active_id() != job.tab || self.active != job.slot
                || self.view().live_file_id() != job.file || self.view().target() != job.source.as_deref() {
                return Err("파일을 여는 동안 대상 화면이 바뀌었어요.".into());
            }
            if let Some(reason) = self.live_busy(ctx) { return Err(reason); }
            self.with_checked_open(job.listed.clone(), path.clone(), |app| {
                app.live_navigation(&job.request, Some((job.listed.clone(), path)), ctx)
            })
        });
        self.live_navigation_finished(&job.origin, "open", result.is_ok());
        job.ticket.finish(result);
    }

    pub(super) fn live_navigation(
        &mut self, request: &Request, resolved: Option<(PathBuf, PathBuf)>, ctx: &egui::Context,
    ) -> Result<Value, String> {
        let slot = self.active;
        let tab = self.layout_tabs.active_id();
        if request.close && !self.open_views().contains(&slot) {
            return Err("닫을 화면이 없어요.".into());
        }
        if request.exit && self.progress_job.is_some() {
            return Err("진행 상태를 저장하고 있어요.".into());
        }
        if request.exit && self.recording_job() { return Err(crate::app::history::watch::delete::BUSY.into()); }
        self.check_live_removal(request)?;
        request.check_deadline()?;
        if let Some((path, identity)) = &resolved {
            // The worker resolved direct and adjacent paths before any discard.
            *self.identity_candidate.borrow_mut() = Some((path.clone(), identity.clone()));
            self.open(ctx, path.clone());
        } else if request.close {
            self.close_view(slot);
        } else if request.exit {
            self.request_exit(ctx);
        } else {
            return Err("열 파일을 지정해 주세요.".into());
        }
        self.finish_live_discard(request, resolved.as_ref(), ctx)?;
        self.navigation_result(request, resolved, tab, slot)
    }

    pub(super) fn finish_live_discard(&mut self, request: &Request,
        resolved: Option<&(PathBuf, PathBuf)>, ctx: &egui::Context) -> Result<(), String> {
        // Each normal Discard continues the transition, which can encounter a
        // second unsaved document (overlay or another tab). Never leave a dialog.
        let limit = self.layout_tabs.tabs().len().max(1) * MAX_VIEWS * (1 + views::OVERLAY_LIMIT);
        for _ in 0..limit {
            if self.dirty_prompt.is_none() || request.discard.is_none() { break; }
            if let Some(pair) = resolved {
                *self.identity_candidate.borrow_mut() = Some(pair.clone());
            }
            self.discard_pending_transition(ctx);
        }
        self.discard_identity_candidate();
        if self.dirty_prompt.is_some() {
            self.cancel_dirty_transition(ctx);
            return Err("저장하지 않은 마커 편집이나 Comment가 남아 있어요.".into());
        }
        if let Some(reason) = self.notice.take() { return Err(reason); }
        Ok(())
    }

    fn navigation_result(&mut self, request: &Request, resolved: Option<(PathBuf, PathBuf)>,
        tab: Option<u64>, slot: usize) -> Result<Value, String> {
        if let Some((path, identity)) = resolved {
            let shown = self.view().target();
            if shown.and_then(|p| self.view().bound_identity(p)).as_ref() != Some(&identity) {
                return Err(format!("파일을 열 수 없어요. {}", path.display()));
            }
            let file = shown.and_then(|p| p.to_str()).ok_or("파일 이름을 글자로 표시할 수 없어요.")?.to_owned();
            if let Some(parent) = shown.and_then(|p| p.parent()).map(PathBuf::from) { self.workspace.request(&parent); }
            let view = self.view();
            let loading = view.loading.is_some() || view.waiting_shared_path().is_some();
            Ok(json!({"file":file, "loading":loading}))
        } else if request.close {
            if self.layout_tabs.active_id() == tab && self.open_views().contains(&slot) {
                return Err("화면을 닫지 못했어요.".into());
            }
            Ok(json!({"closed":true, "tab_id":tab, "view":slot + 1}))
        } else if self.exit_approved {
            Ok(json!({"exiting":true}))
        } else {
            Err("창을 닫지 못했어요.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{dock, workspace, Workspace};

    fn setup(ctx: &egui::Context) -> TakViewerApp {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        app.window.settings_read_only = true;
        app.hold_loads = true;
        app.dock = dock::default_layout_for(&[0]);
        let (_, rx) = std::sync::mpsc::channel();
        app.views[0].show(views::sample_data("takes/b.takm", &["A"]), rx, 1, 1., 0.);
        let dir = PathBuf::from("takes");
        let entries = ["c.takm", "a.takm", "b.takm"].map(|name| workspace::RawEntry {
            name: name.into(), is_dir: false, size: 0, modified: None,
        });
        let (dirs, files) = workspace::split_entries(&dir, entries.into());
        app.workspace = Workspace::from_listings(vec![], [(dir, workspace::Listing::Ready { dirs, files })].into());
        app
    }

    #[test]
    fn d9_broken_static_keeps_working_model_and_reports_worker_error() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let dir = tak_core::test_support::TempDir::new("d9_broken_static");
        let broken = dir.join("broken.takm");
        std::fs::write(&broken, []).unwrap();
        let old = dir.join("standing.takm");
        app.choose_body_static(0, old.clone());
        app.settings.scene.anatomy = true;
        app.anatomy.driver = Some(Default::default());
        app.window.control = Some(crate::platform::control::Inbox::isolated_for_static_test());
        let mut req = Request { set: Some(format!("static={}", broken.display())), ..Default::default() };
        req.prepare();
        let id = req.id.as_deref().unwrap();
        let result = app.agent_request(id, req.kind(), &req, 0., &ctx).unwrap();
        assert!(app.anatomy.driver.is_some(), "the working driver was dropped before validation");
        // A late device publication preserves the view identity and revision.
        app.views[0].data = Some(std::sync::Arc::new(views::sample_data("takes/b.takm", &["A"])));
        assert_eq!(result["pending"], true);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.window.live_open.is_some() {
            app.poll_live_open(&ctx);
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let error = app.window.control.as_ref().unwrap().static_test_result(id).unwrap().unwrap_err();
        assert!(error.contains("broken.takm"), "{error}");
        assert!(!error.contains("바뀌었어요"), "{error}");
        assert!(app.anatomy.driver.is_some());
        let target = &app.view().data.as_ref().unwrap().take.path;
        assert_eq!(app.angles.picked_static(target).as_deref(), Some(&old));
    }

    #[test]
    fn live_controls_reject_bad_values_and_report_playback_and_camera() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let mut set = |value: &str| {
            let mut req = Request { set: Some(value.into()), ..Default::default() };
            req.prepare();
            app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx)
        };
        assert!(set("typo=on").unwrap_err().contains("working-range"));
        for bad in ["speed=NaN", "speed=0", "working-range=-1,4", "orbit=1,inf",
                    "names=maybe", "tab=unknown", "shape=0,5", "cell=1,missing"] {
            assert!(set(bad).is_err(), "{bad}");
        }
        assert_eq!(set("working-range=2,7").unwrap()["working_range"], json!([2,7]));
        assert_eq!(set("speed=2").unwrap()["speed"], 2.0);
        assert_eq!(set("preset=front").unwrap()["camera"]["preset"], "Front");
        assert_eq!(set("names=on").unwrap()["display"]["scene"]["names"], true);
        assert_eq!(set("playing=on").unwrap()["playing"], true);
        assert_eq!(set("playing=off").unwrap()["playing"], false);
    }

    #[test]
    fn live_static_auto_clears_the_pick_and_answers_like_a_control() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let walk = PathBuf::from("takes/b.takm");
        let still = PathBuf::from("/s/remembered.takm");
        let key = crate::model::body::angles::person_key(&walk);
        app.angles.set_static_picks([(key.clone(), still.to_string_lossy().into_owned())]);
        app.settings.static_picks.insert(key, still.to_string_lossy().into_owned());
        app.settings.scene.anatomy = true;
        app.anatomy.driver = Some(Default::default());
        assert_eq!(app.angles.picked_static(&walk).as_deref(), Some(&still));
        let mut req = Request { set: Some("static=auto".into()), ..Default::default() };
        req.prepare();
        let state = app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).unwrap();
        assert!(app.angles.picked_static(&walk).is_none());
        assert!(app.settings.static_picks.is_empty());
        assert!(app.anatomy.driver.is_none(), "the body model restarts");
        assert!(state["display"]["static"].is_null());
        app.views[0].data = None;
        let mut req = Request { set: Some("static=auto".into()), ..Default::default() };
        req.prepare();
        let error = app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).unwrap_err();
        assert_eq!(error, "로컬 촬영 파일을 먼저 열어 주세요.");
    }

    #[test]
    fn live_controls_guard_public_file_after_save_as() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].live_binding = Some((1, 42));
        for setting in ["tab=close", "overlay=all", "static=/old.takm"] {
            let mut req = Request { set: Some(setting.into()), if_file: Some(1), ..Default::default() };
            req.prepare();
            let error = app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).unwrap_err();
            assert!(error.contains("대상 파일이 바뀌었어요"), "{setting}: {error}");
        }
        let mut req = Request { set: Some("speed=2".into()), if_file: Some(42), ..Default::default() };
        req.prepare();
        let state = app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).unwrap();
        assert_eq!(state["file_id"], 42);
        assert_eq!(state["tabs"][0]["views"][0]["file_id"], 42);
    }

    #[test]
    fn close_tab_refuses_view_exit_and_stale_tokens() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.pending = 1;
        let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
        app.views[0].comments.pending = 2;
        for field in ["discard_token", "exit_discard_token", "tab_discard_token"] {
            let mut req = Request { set: Some("tab=close".into()),
                discard: Some(state[field].as_str().unwrap().into()), ..Default::default() };
            req.prepare();
            assert!(app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).is_err());
            assert_eq!(app.views[0].comments.pending, 2);
            assert!(app.dirty_prompt.is_none());
        }
    }

    #[test]
    fn d7b_same_spelling_new_identity_starts_a_new_load() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let alias = PathBuf::from("takes/b.takm");
        let changed = PathBuf::from("takes/new.takm");
        app.views[0].source_stamp = Some(std::sync::Arc::new(std::sync::Mutex::new(Some((
            PathBuf::from("takes/old.takm"), 42, None,
        )))));
        let request = Request { open: Some(alias.clone()), ..Default::default() };
        let answer = app.live_navigation(&request, Some((alias.clone(), changed.clone())), &ctx).unwrap();
        assert_eq!(answer["loading"], true);
        assert_eq!(app.view().bound_identity(&alias), Some(changed));
    }

    #[test]
    fn d7b_retargeted_alias_joins_other_open_document() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.dock = dock::default_layout_for(&[0, 1]);
        let alias = PathBuf::from("takes/b.takm");
        let changed = PathBuf::from("takes/new.takm");
        app.views[1].show(views::sample_data("takes/new.takm", &["A"]), mpsc::channel().1, 2, 1., 0.);
        for (slot, path) in [PathBuf::from("takes/old.takm"), changed.clone()].into_iter().enumerate() {
            app.views[slot].source_stamp = Some(std::sync::Arc::new(std::sync::Mutex::new(Some((path, 42, None)))));
        }
        app.next_file_id = 2;
        let request = Request { open: Some(alias.clone()), ..Default::default() };
        let result = app.live_navigation(&request, Some((alias, changed)), &ctx).unwrap();
        assert_eq!(result["loading"], false);
        assert!(app.views[0].shares_document(&app.views[1]));
        assert_eq!(app.views[0].file_id, 3);
    }

    #[cfg(unix)]
    #[test]
    fn d7b_non_unicode_resolved_open_refuses_before_replacement() {
        use std::os::unix::ffi::OsStrExt;
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let temp = tak_core::test_support::TempDir::new("d7b_invalid_open");
        let bad = temp.join(std::ffi::OsStr::from_bytes(b"bad\xff.takm"));
        match std::fs::File::create(&bad) {
            Ok(_) => (),
            #[cfg(target_os = "macos")]
            Err(e) if e.raw_os_error() == Some(92) => return,
            Err(e) => panic!("{e}"),
        }
        let alias = temp.join("alias.takm");
        std::os::unix::fs::symlink(&bad, &alias).unwrap();
        let request = Request { open: Some(alias), ..Default::default() };
        let (ticket, rx) = Ticket::test_pair();
        app.start_live_open(&request, ticket, &ctx).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.window.live_open.is_some() {
            assert!(std::time::Instant::now() < until);
            app.poll_live_open(&ctx);
            std::thread::yield_now();
        }
        assert!(rx.try_recv().unwrap().is_err());
        assert_eq!(app.view().target(), Some(std::path::Path::new("takes/b.takm")));
    }

    #[cfg(unix)]
    #[test]
    fn d7_alias_navigation_shares_the_document_for_open_next_and_previous() {
        let ctx = egui::Context::default();
        let temp = tak_core::test_support::TempDir::new("d7_alias");
        let dir = temp.canonicalize().unwrap();
        let real = dir.join("c.takm");
        let alias = dir.join("b.takm");
        let first = dir.join("a.takm");
        let after = dir.join("ba.takm");
        tak_core::test_support::touch(&after);
        tak_core::test_support::touch(&real);
        tak_core::test_support::touch(&first);
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        for req in [
            Request { next: true, ..Default::default() },
            Request { previous: true, ..Default::default() },
            Request { open: Some(alias.clone()), ..Default::default() },
        ] {
            let mut app = setup(&ctx);
            app.dock = dock::default_layout_for(&[0, 1]);
            let current = if req.previous { &after } else { &first };
            for (slot, path) in [current, &real].into_iter().enumerate() {
                let (_, rx) = std::sync::mpsc::channel();
                app.views[slot].show(views::sample_data(path.to_str().unwrap(), &["A"]), rx, slot + 1, 1., 0.);
                app.views[slot].source_stamp = Some(std::sync::Arc::new(std::sync::Mutex::new(Some((path.clone(), 0, None)))));
            }
            app.workspace = Workspace::from_listings(vec![], [(dir.clone(), workspace::list_dir(&dir))].into());
            let (ticket, rx) = Ticket::test_pair();
            app.start_live_open(&req, ticket, &ctx).unwrap();
            assert!(app.live_busy(&ctx).is_some());
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.window.live_open.is_some() {
                assert!(std::time::Instant::now() < until);
                app.poll_live_open(&ctx);
                std::thread::yield_now();
            }
            let result = rx.try_recv().unwrap().unwrap();
            assert!(app.views[0].shares_document(&app.views[1]), "{req:?} {result}");
            assert_eq!(result["loading"], false);
        }
    }

    #[test]
    fn v2a_01_live_open_next_and_previous_replace_at_the_cap() {
        use crate::app::MAX_OPEN_FILES;
        let ctx = egui::Context::default();
        let others: Vec<_> = (1..MAX_OPEN_FILES)
            .map(|i| PathBuf::from(format!("other_{i}.tak"))).collect();
        for req in [
            Request { next: true, ..Default::default() },
            Request { previous: true, ..Default::default() },
            Request { open: Some("takes/new.c3d".into()), ..Default::default() },
        ] {
            let mut app = setup(&ctx);
            let first = app.layout_tabs.active_id().unwrap();
            app.new_layout_tab();
            app.open_shot_tabs(&ctx, &others);
            app.switch_layout_tab_internal(first);
            assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
            let path = app.live_destination(&req).unwrap();
            let resolved = tak_core::take_paths::resolved(&path);
            let result = app.live_navigation(&req, Some((path.clone(), resolved)), &ctx).unwrap();
            assert_eq!(result["loading"], true);
            assert_eq!(app.view().target(), Some(path.as_path()));
        }
    }

    #[test]
    fn folder_navigation_uses_explorer_order_and_the_window_reader() {
        let ctx = egui::Context::default();
        for (next, expected) in [(true, "takes/c.takm"), (false, "takes/a.takm")] {
            let mut app = setup(&ctx);
            let req = Request { next, previous: !next, ..Default::default() };
            let path = app.live_destination(&req).unwrap();
            let result = app.live_navigation(&req, Some((path.clone(), path)), &ctx).unwrap();
            assert_eq!(result["loading"], true);
            assert_eq!(app.view().target(), Some(std::path::Path::new(expected)));
        }
    }

    #[test]
    fn d7b_discard_rechecks_revision_when_delayed_open_finishes() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].fresh = false;
        app.views[0].fit_pending = false;
        app.observe(false);
        let session = app.views[0].edit_document.clone().unwrap();
        let mut doc = session.lock().unwrap();
        let input = views::sample_document(&app.views[0].data.as_ref().unwrap().take);
        let revision = doc.revision();
        doc.install_input(revision, input).unwrap();
        let streams = tak_core::edit::label::CreationStreams::from_streams(vec![], vec![]);
        let (patch, _) = tak_core::edit::batch::prepare_rows(&doc,
            br#"[{"op":"delete","tracks":["A"],"range":[1,2]}]"#, &streams, 1., Default::default()).unwrap();
        drop(doc);
        let dir = tak_core::test_support::TempDir::new("d7b_late");
        let path = dir.join("next.takm");
        tak_core::test_support::touch(&path);
        let (ticket, rx) = Ticket::test_pair();
        app.views[0].comments.pending = 1;
        let token = app.live_view(&Request::default(), 0., &ctx).unwrap()["discard_token"].as_str().unwrap().to_owned();
        let req = Request { open: Some(path), discard: Some(token), ..Default::default() };
        app.start_live_open(&req, ticket, &ctx).unwrap();
        app.commit_marker_edit(0, std::sync::Arc::new(patch.unwrap())).unwrap();
        let snapshot = app.views[0].edit_refresh_snapshot().unwrap();
        let refreshed = app.views[0].data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
        app.views[0].publish_edited_view(refreshed).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.window.live_open.is_some() {
            assert!(std::time::Instant::now() < until);
            app.poll_live_open(&ctx);
        }
        assert!(rx.recv().unwrap().unwrap_err().contains("마커"));
        assert!(app.views[0].marker_dirty());
        assert!(app.views[0].loading.is_none());
    }

    #[test]
    fn d7b_bare_discard_never_loses_a_comment() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.pending = 1;
        let req = Request { close: true, discard: Some(String::new()), ..Default::default() };
        let reason = app.live_navigation(&req, None, &ctx).unwrap_err();
        let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
        let token = state["discard_token"].as_str().unwrap();
        assert!(reason.contains("Comment") && reason.contains(token));
        assert_eq!(state["tabs"][0]["views"][0]["discard_token"], token);
        assert_eq!(app.views[0].comments.pending, 1);
    }

    #[test]
    fn pending_comments_block_replace_close_and_exit_without_leaving_dialogs() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.pending = 1;
        for req in [
            Request { open: Some("takes/a.takm".into()), ..Default::default() },
            Request { next: true, ..Default::default() },
            Request { previous: true, ..Default::default() },
            Request { close: true, ..Default::default() },
            Request { exit: true, ..Default::default() },
        ] {
            assert!(app.live_navigation(&req, None, &ctx).unwrap_err().contains("Comment"));
            assert!(app.dirty_prompt.is_none() && !app.exit_approved);
            assert_eq!(app.views[0].comments.pending, 1);
        }
        let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
        let req = Request { close: true, discard: Some(state["discard_token"].as_str().unwrap().to_owned()), ..Default::default() };
        assert_eq!(app.live_navigation(&req, None, &ctx).unwrap()["closed"], true);
        assert!(app.open_views().is_empty());
        assert!(!app.exit_approved);
    }

    #[test]
    fn d7b_exit_covers_all_tabs_and_rejects_view_tokens_and_new_failed_comments() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.failed = Some("first".into());
        app.new_layout_tab();
        let (_, rx) = mpsc::channel();
        app.dock = dock::default_layout_for(&[0]);
        app.views[0].show(views::sample_data("other.takm", &["A"]), rx, 2, 1., 0.);
        app.views[0].comments.failed = Some("second".into());
        let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
        let old = state["exit_discard_token"].as_str().unwrap().to_owned();
        let view = state["discard_token"].as_str().unwrap().to_owned();
        let hidden = state["tabs"][0]["views"][0]["discard_token"].as_str().unwrap();
        assert_ne!(view, hidden);
        assert_ne!(view, old);
        let request = Request { exit: true, discard: Some(old.clone()), ..Default::default() };
        app.check_live_removal(&request).unwrap();
        let hidden_tab = crate::app::layout::view_walk::hidden_mut(&mut app.layout_tabs).next().unwrap().1;
        hidden_tab.views[0].comments.failed = Some("changed".into());
        for invalid in [old, view.clone()] {
            let req = Request { exit: true, discard: Some(invalid), ..Default::default() };
            assert!(app.live_navigation(&req, None, &ctx).unwrap_err().contains("Comment"));
            assert!(!app.exit_approved);
        }
        let after = app.live_view(&Request::default(), 0., &ctx).unwrap();
        assert_eq!(after["discard_token"], view);
        assert_ne!(after["exit_discard_token"], state["exit_discard_token"]);
    }

    #[test]
    fn exit_protects_inactive_tabs_and_does_not_steal_focus() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.failed = Some("unsaved".into());
        let active = app.new_layout_tab();
        let req = Request { exit: true, ..Default::default() };
        assert!(app.live_navigation(&req, None, &ctx).unwrap_err().contains("Comment"));
        assert_eq!(app.layout_tabs.active_id(), Some(active));
        assert!(!app.exit_approved);
    }
}
