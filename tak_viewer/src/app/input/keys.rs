//! Keyboard shortcuts of the main window and exact key matching.
use crate::app::*;

/// Use up presses of Ctrl + `key` with no Shift or Alt (exact, unlike egui's `consume_key`,
/// which also takes Ctrl+Shift + `key`). True when there was one.
fn ctrl_key(ctx: &egui::Context, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut found = false;
        i.events.retain(|e| match e {
            egui::Event::Key { key: k, pressed: true, modifiers: m, .. } if *k == key && m.command && !m.shift && !m.alt => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

/// Consume a pressed key only when all shortcut modifiers match exactly.
pub(in crate::app) fn exact_key(ctx: &egui::Context, key: Key, control: bool, shift: bool, alt: bool) -> bool {
    ctx.input_mut(|input| {
        let mut found = false;
        input.events.retain(|event| match event {
            egui::Event::Key { key: actual, pressed: true, modifiers, .. }
                if *actual == key
                    && (modifiers.command || modifiers.ctrl) == control
                    && modifiers.shift == shift
                    && modifiers.alt == alt => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

/// Ctrl+W uses physical Ctrl alone; egui's platform `command` also accepts Cmd/Meta.
fn close_view_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| {
        let mut found = false;
        input.events.retain(|event| match event {
            egui::Event::Key { key: Key::W, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift && !modifiers.alt && !modifiers.mac_cmd => {
                found = true;
                false
            }
            _ => true,
        });
        found
    })
}

impl TakViewerApp {
    /// Only actual text editors own typing shortcuts; focused buttons/menus do not.
    pub(in crate::app) fn typing(&self, ctx: &egui::Context) -> bool {
        self.layout_strip.is_renaming() || self.strip_writing() || key_focus::text_input_focused(ctx)
            || crate::ui::working_range::owns_escape(ctx, self.active, self.view().file_id)
    }

    /// Keys act on the active view.
    pub(in crate::app) fn handle_keys(&mut self, ctx: &egui::Context, now: f64) {
        if self.typing(ctx) || self.dirty_prompt.is_some() || self.scene_marker_menu.is_open()
            || crate::ui::explorer::menu::is_open(ctx) || ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        // Ctrl+Z / Ctrl+Y work on the whole app (v0.16.0), also with no file in the active view.
        self.undo_keys(ctx);
        // A focused 3D tab takes precedence, including the final view;
        // a panel keeps the last chosen 3D view as the shortcut's target.
        if self.hold.is_none() && self.comment_edit.is_none() && !ctx.input(|i| i.key_down(Key::M))
            && close_view_key(ctx)
        {
            let open = self.open_views();
            if !open.is_empty() {
                let slot = match self.dock.find_active_focused().map(|(_, tab)| *tab) {
                    Some(Pane::View(slot)) => usize::from(slot),
                    _ => self.active,
                };
                if open.contains(&slot) {
                    self.close_view(slot);
                }
            }
            return;
        }
        if self.view().data.is_none() {
            return;
        }
        self.marker_keys(ctx);
        // `T` (step 5): the selected comment's next type. A real press only (an auto-repeat
        // of a held T is used up and does nothing more).
        let t = ctx.input_mut(|i| {
            let mut hit = false;
            i.events.retain(|e| match e {
                egui::Event::Key { key: Key::T, pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
                    hit |= !repeat;
                    false
                }
                _ => true,
            });
            hit
        });
        if t {
            self.cycle_type(ctx);
        }
        let edit_keys_allowed = self.hold.is_none() && self.comment_edit.is_none();
        if edit_keys_allowed && !key_focus::keys_blocked(ctx) && scene_modes::plain_scene_press(ctx, Key::L) {
            self.settings.scene.names = !self.settings.scene.names;
        }
        let slot = self.active;
        // Consume keys before widgets so a focused button/slider never steals Space or arrows.
        let pressed = |key: Key| exact_key(ctx, key, false, false, false);
        if pressed(Key::Space) {
            self.views[slot].pb.toggle(now);
        }
        for (key, delta) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1), (Key::ArrowUp, 10),
            (Key::ArrowDown, -10), (Key::Home, i64::MIN / 2), (Key::End, i64::MAX / 2)] {
            if pressed(key) {
                let before = self.views[slot].pb.frame;
                self.views[slot].pb.step(delta, now);
                self.log_step_key(slot, key, before);
            }
        }
        let v = &mut self.views[slot];
        // Motive live2 §2: replace both flags and seek to the earlier middle frame.
        let shift_z = edit_keys_allowed && exact_key(ctx, Key::Z, false, true, false);
        let z = edit_keys_allowed && pressed(Key::Z);
        let mut no_gap = false;
        if z || shift_z {
            if let Some((first, last)) = v.next_selected_gap(z) {
                v.set_range(first, last);
                let middle = first + (last - first) / 2;
                v.pb.step(middle - v.pb.frame, now);
            } else {
                if !v.selected.is_empty() {
                    v.range = None;
                }
                no_gap = true;
            }
        }
        if edit_keys_allowed && pressed(Key::V) { v.range_start_here(); }
        if edit_keys_allowed && pressed(Key::B) { v.range_end_here(); }
        if edit_keys_allowed && exact_key(ctx, Key::B, false, true, false) { v.range = None; }
        if edit_keys_allowed && exact_key(ctx, Key::V, false, true, false) {
            if let Some(data) = &v.data { v.range = Some((data.start_frame, data.end_frame)); }
        }
        // Keys and file tags toggle the same numbered slots.
        for (key, which) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
            if pressed(key) && v.has_overlays() && (which == 0 || v.overlays[which - 1].is_some()) {
                v.shown[which] = !v.shown[which];
            }
        }
        if no_gap {
            self.takm_note = Some(("빈 구간을 찾지 못했어요.".into(), now));
        }
        if edit_keys_allowed && !ctx.input(|i| i.key_down(Key::M)) {
            self.working_range_keys(ctx, now);
        }
    }

    fn working_range_keys(&mut self, ctx: &egui::Context, now: f64) {
        let presses = ctx.input_mut(|input| {
            let mut presses = Vec::new();
            input.events.retain(|event| {
                let egui::Event::Key { key, modifiers, pressed: true, repeat, .. } = event else {
                    return true;
                };
                if !matches!(key, Key::OpenBracket | Key::CloseBracket)
                    || !matches!(*modifiers, Modifiers::NONE | Modifiers::SHIFT)
                {
                    return true;
                }
                if !repeat {
                    presses.push((*key, modifiers.shift));
                }
                false
            });
            presses
        });
        if presses.is_empty() {
            return;
        }
        // Two presses can arrive in one UI frame. Record each changed range separately.
        self.observe(true);
        for (key, reset) in presses {
            let pb = &mut self.views[self.active].pb;
            let (start, end) = pb.working_range();
            let bounds = if reset {
                (pb.first, pb.last)
            } else if key == Key::OpenBracket {
                (pb.frame, end)
            } else {
                (start, pb.frame)
            };
            pb.set_working_range(bounds.0, bounds.1, now);
            if pb.working_range() != (start, end) {
                self.observe(true);
            }
        }
    }

    /// Exact modifiers separate global history shortcuts from gap jumps.
    pub(in crate::app) fn undo_keys(&mut self, ctx: &egui::Context) {
        let redo = exact_key(ctx, Key::Z, true, true, false) | ctrl_key(ctx, Key::Y);
        let undo = ctrl_key(ctx, Key::Z) || exact_key(ctx, Key::Z, true, false, true);
        // Not while a cell of the COMMENTS pane is edited (Enter / Esc first; its line at the
        // top says so).
        if self.hold.is_none() && self.comment_edit.is_none() {
            if undo {
                self.undo_redo(ctx, false);
            }
            if redo {
                self.undo_redo(ctx, true);
            }
        }
    }

    pub(in crate::app) fn apply(&mut self, action: Option<Action>, now: f64) {
        if self.dirty_prompt.is_some() { return; }
        match action {
            Some(Action::Select { marker, additive }) => {
                self.view_mut().select(marker, additive);
            }
            Some(Action::GotoFrame(f)) => {
                let v = self.view_mut();
                v.pb.playing = false;
                v.pb.set_frame(f, now);
            }
            Some(Action::GraphOver3d) => self.set_graph_float(true),
            Some(Action::ChoosePlate(p)) => self.view_mut().toggle_plate(p),
            None => {}
        }
    }
}
