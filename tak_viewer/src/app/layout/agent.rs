//! Single agent entry point. Guarded cache hits check the target without replaying the action.
use crate::app::TakViewerApp;
use crate::platform::control::{Kind, Request};
mod discard;
mod navigation;
pub(in crate::app) use navigation::LiveOpen;
mod save;
pub(crate) mod controls;

impl TakViewerApp {
    pub(in crate::app) fn agent_request(
        &mut self,
        id: &str,
        kind: Kind,
        request: &Request,
        now: f64,
        ctx: &eframe::egui::Context,
    ) -> Result<serde_json::Value, String> {
        debug_assert_eq!(request.id.as_deref(), Some(id));
        if request.lookup {
            self.check_live_guards(request)?;
            return Ok(serde_json::Value::Null);
        }
        if kind == Kind::Read {
            return self.live_view(request, now, ctx);
        }
        // Block later changes here, not in live_busy: an earlier open still needs to finish.
        if self.live_picture.is_some() { return Err("화면을 찍고 있어요.".into()); }
        if let Some(path) = request.picture_path() {
            request.validate()?;
            self.check_live_guards(request)?;
            request.check_deadline()?;
            if self.exit_approved || self.capture.is_some() {
                return Err("창을 닫거나 화면을 찍고 있어요.".into());
            }
            let session = self.window.control.as_ref().ok_or("창 명령을 받을 수 없어요.")?.session();
            return session.start_job(id, |ticket| self.start_live_picture(ctx, ticket,
                path.to_owned(), request));
        }
        let setting = request.set.as_deref().and_then(controls::setting_name);
        self.run_agent_change(request, setting, |app| app.dispatch_agent(id, kind, request, now, ctx))
    }

    fn dispatch_agent(
        &mut self,
        id: &str,
        kind: Kind,
        request: &Request,
        now: f64,
        ctx: &eframe::egui::Context,
    ) -> Result<serde_json::Value, String> {
        if self.exit_approved {
            return Err("창을 닫고 있어요.".into());
        }
        if let Some(setting) = request.set.as_deref() {
            request.validate()?;
            self.check_live_guards(request)?;
            request.check_deadline()?;
            if let Some(reason) = self.live_busy(ctx) { return Err(reason); }
            if let Some(path) = setting.strip_prefix("static=") {
                if path == "auto" {
                    let current = self.view();
                    if current.remote.is_some() || !crate::app::layout::live_view::ready(current) {
                        return Err("로컬 촬영 파일을 먼저 열어 주세요.".into());
                    }
                    let active = self.active;
                    self.clear_body_static(active);
                    if !self.settings.scene.anatomy { self.take_body_away(); }
                    ctx.request_repaint();
                    return self.live_view(&Request::default(), now, ctx);
                }
                let session = self.window.control.as_ref().ok_or("창 명령을 받을 수 없어요.")?.session();
                return session.start_job(id, |ticket| self.start_live_static(request, path, ticket, ctx));
            }
            self.apply_control(setting, request, now, ctx)?;
            // The answer comes before the next frame.
            if !self.settings.scene.anatomy { self.take_body_away(); }
            ctx.request_repaint();
            return self.live_view(&Request::default(), now, ctx);
        }
        if kind == Kind::View {
            return self.live_view(request, now, ctx);
        }
        request.validate()?;
        if let Some(reason) = self.live_busy(ctx) {
            return Err(reason);
        }
        self.check_live_guards(request)?;
        request.check_deadline()?;
        if kind == Kind::Close {
            return self.live_navigation(request, None, ctx);
        }
        if let Some(start) = request.record {
            if self.action_log.on() == start {
                return Err(if start { "이미 녹화 중이에요." } else { "녹화 중이 아니에요." }.into());
            }
            if start && (self.action_log.pending() || self.action_log.converting.is_some()) {
                return Err("이전 녹화 준비나 저장이 끝나면 다시 눌러 주세요.".into());
            }
            if !start && !self.action_log.command_started {
                return Err("사람이 시작한 녹화는 창에서 직접 멈춰 주세요.".into());
            }
            self.toggle_action_log(ctx);
            self.action_log.command_started = start && (self.action_log.on() || self.action_log.converting.is_some());
            if start && !self.action_log.on() && self.action_log.converting.is_none() {
                return Err(self.action_log.note.as_ref().map(|n| n.0.clone()).unwrap_or_else(|| "녹화를 시작할 수 없어요.".into()));
            }
            return self.live_view(&Request::default(), now, ctx);
        }
        if let Some(number) = request.restore_recording {
            self.request_restore(ctx, number, self.action_source())?;
            return self.live_view(&Request::default(), now, ctx);
        }
        if request.undo || request.redo {
            self.live_history(ctx, request.redo)?;
            return self.live_view(&Request::default(), now, ctx);
        }
        let session = self.window.control.as_ref().ok_or("창 명령을 받을 수 없어요.")?.session();
        session.start_job(id, |ticket| {
            if kind == Kind::Open {
                self.start_live_open(request, ticket, ctx)
            } else if kind == Kind::Export {
                self.live_c3d(request, ticket)
            } else if let Some(rows) = &request.edit {
                self.live_edit(ctx, rows.get().as_bytes().to_vec(), ticket, request.dry_run)
            } else {
                self.agent_save(ctx, ticket, request.save_as.as_deref(), request.dry_run)
            }
        })
    }
}
