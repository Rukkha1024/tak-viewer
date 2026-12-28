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
