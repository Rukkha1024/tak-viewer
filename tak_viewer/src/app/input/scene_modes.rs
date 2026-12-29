use crate::app::*;
use crate::app::keys::plain_key_once;
use crate::model::action_source::Via;
use crate::ui::action_queue::{widget_source, ui_action_from};
use crate::model::camera::Preset;

// winit can send CursorLeft followed by a captured move outside. A bare
// CursorLeft also makes egui-winit drop button releases until the next move.
// `primary`: also for the left button.
pub(in crate::app) fn cancel_lost_drag(ctx: &egui::Context, raw: &egui::RawInput, primary: bool) {
    use egui::{Event, PointerButton as Button};
    let blur = !raw.focused || raw.events.contains(&Event::WindowFocused(false));
    let gone = raw.events.iter().rposition(|e| matches!(e, Event::PointerGone));
    let lost = ctx.input(|i| {
        let p = &i.pointer;
        if !p.secondary_down() && !p.middle_down() && !(primary && p.primary_down()) { return false; }
        if blur { return true; }
        if gone.is_none() && p.latest_pos().is_some() { return false; }
        let screen = raw.screen_rect.unwrap_or(i.screen_rect);
        if raw.events[gone.map_or(0, |n| n + 1)..].iter().any(|e|
            matches!(e, Event::PointerMoved(pos) if !screen.contains(*pos))) {
            return false;
        }
        let held = [Button::Primary, Button::Secondary, Button::Middle];
        held.into_iter().any(|b| p.button_down(b) && !physical_button(b))
    });
    if lost {
        // Cancel without creating a click at the last known position.
        ctx.stop_dragging();
        ctx.input_mut(|i| i.pointer = Default::default());
    }
}

fn physical_button(button: egui::PointerButton) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON};
        let key = match button {
            egui::PointerButton::Primary => VK_LBUTTON,
            egui::PointerButton::Secondary => VK_RBUTTON,
            _ => VK_MBUTTON,
        };
        // SAFETY: query only the current UI thread's button state.
        unsafe { GetKeyState(key.into()) < 0 }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: NSEvent class method on the window thread returns an NSUInteger bit mask.
        let mask: usize = unsafe { objc2::msg_send![objc2::class!(NSEvent), pressedMouseButtons] };
        mask & (1 << button as usize) != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    { let _ = button; false }
}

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
