//! Stage a candidate with the ordinary anatomy worker. Never publish a failed choice.
use super::{LiveOpen, Request, Source, TakViewerApp, Ticket, egui, remote_ui, tak, takm};
use crate::anatomy::driver::Driver;
use crate::app::View;
use crate::app::layout::live_view::ready;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tak_core::biomech::static_find::StaticLookup;

pub(super) struct Check {
    driver: Driver,
    view: View,
    lookup: StaticLookup,
    old: Option<Arc<PathBuf>>,
}

impl TakViewerApp {
    pub(in crate::app::layout::agent) fn start_live_static(
        &mut self, request: &Request, path: &str, ticket: Ticket, ctx: &egui::Context,
    ) -> Result<(), String> {
        let listed = PathBuf::from(path);
        if !listed.is_absolute() || remote_ui::is_remote_key(&listed)
            || !(tak::is_take_path(&listed) || takm::is_takm_path(&listed)) {
            return Err(format!("로컬 TAK 또는 TAKM 파일을 골라 주세요. {path}"));
        }
        let current = self.view();
        if current.remote.is_some() || !ready(current) {
            return Err("로컬 촬영 파일을 먼저 열어 주세요.".into());
        }
        let mut view = View::default();
        view.data = current.data.clone();
        view.file_id = current.file_id;
        view.skeleton_choice = current.skeleton_choice.clone();
        view.pb = current.pb.clone();
        view.pb.pause();
        let mut check = Box::new(Check {
            driver: Driver::default(), view,
            lookup: StaticLookup::new(Some(Arc::new(listed.clone())), false),
            old: self.angles.picked_static(&current.data.as_ref().unwrap().take.path),
        });
        check.poll(self, ctx)?;
        self.window.live_open = Some(LiveOpen {
            origin: self.live_command_origin(),
            ticket, request: request.clone(), tab: self.layout_tabs.active_id(),
            slot: self.active, file: current.live_file_id(), source: current.target().map(PathBuf::from),
            listed, pending: Source::Static(check),
        });
        Ok(())
    }
}

impl Check {
    pub(super) fn poll(&mut self, app: &TakViewerApp, ctx: &egui::Context) -> Result<bool, String> {
        let current = app.view();
        let data = self.view.data.as_ref().unwrap();
        // Analog loading republishes ViewData even when the file and marker revision stay put.
        // Navigation checks the live binding, source, tab and slot before each poll.
        if !ready(current) || current.file_id != self.view.file_id
            || !current.data.as_ref().is_some_and(|d| d.edit_revision == data.edit_revision)
            || current.chosen_skeleton() != self.view.chosen_skeleton()
            || app.angles.picked_static(&data.take.path) != self.old {
            return Err("촬영 파일이나 선택한 모형이 바뀌었어요.".into());
        }
        self.driver.update(&mut self.view, ctx, self.lookup.clone(), false);
        if let Some(reason) = &self.driver.error { return Err(reason.clone()); }
        if !self.driver.ready(&self.view) {
            ctx.request_repaint_after(Duration::from_millis(20));
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn install(&mut self, app: &mut TakViewerApp, path: PathBuf) {
        app.choose_body_static(app.active, path);
        if app.settings.scene.anatomy {
            app.anatomy.driver = Some(std::mem::take(&mut self.driver));
            app.views[app.active].anatomy = self.view.anatomy.take();
        }
    }
}
