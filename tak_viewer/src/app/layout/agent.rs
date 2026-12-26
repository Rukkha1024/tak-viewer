//! Single agent entry point for action attribution. Cache hits bypass this hook.
use crate::app::TakViewerApp;
use crate::platform::control::{Kind, Request};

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
        match kind {
            Kind::Read | Kind::View => self.live_view(request, now, ctx),
            Kind::Edit | Kind::Save | Kind::Open | Kind::Close => Err("지원하지 않는 명령이에요.".into()),
        }
    }
}
