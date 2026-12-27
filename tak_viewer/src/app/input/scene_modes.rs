use crate::app::*;
use crate::app::keys::plain_key_once;
use crate::model::action_source::Via;
use crate::ui::action_queue::{widget_source, ui_action_from};
use crate::model::camera::Preset;

impl TakViewerApp {
    pub(in crate::app) fn follow_scene_key(&mut self, ctx: &egui::Context) {
        if key_focus::keys_blocked(ctx) || self.typing(ctx) || self.capture.is_some() || self.dirty_prompt.is_some()
            || self.comment_edit.is_some() || self.hold.is_some()
        {
            return;
        }
        if let key_focus::Target::Scene(slot) = key_focus::target(ctx) {
            if let Some(stroke) = plain_key_once(ctx, Key::G) {
                self.views[slot].toggle_follow();
                self.remember_view_source(slot, "camera", stroke.source());
                ctx.request_repaint();
            }
        }
    }

    pub(in crate::app) fn camera_menu(&mut self, ui: &mut egui::Ui) {
        let mut changed = None;
        let view = self.view_mut();
        ui.add_enabled_ui(view.camera_ready(), |ui| {
            ui.menu_button("View Direction", |ui| {
                for preset in Preset::ALL {
                    let response = ui.selectable_label(view.cam.preset == preset, preset.label());
                    if response.clicked() {
                        let source = widget_source(&response, Via::Menu);
                        changed = Some(source);
                        ui_action_from(ui.ctx(), source, "menu", "View Direction",
                            || serde_json::json!({"menu": "View", "item": preset.label()}));
                        view.cam.preset = preset;
                        ui.close_menu();
                    }
                }
            });
            let mut follow = view.cam.follow;
            let response = ui.checkbox(&mut follow, "Follow Selected (G)");
            if response.changed() {
                let source = widget_source(&response, Via::Menu);
                changed = Some(source);
                ui_action_from(ui.ctx(), source, "menu", "Follow Selected (G)",
                    || serde_json::json!({"menu": "View", "checked": follow}));
                view.toggle_follow();
            }
        });
        if let Some(source) = changed { self.remember_view_source(self.active, "camera", source); }
    }
}
