//! Keyboard shortcuts of the main window, and how every key rule takes its key.
use crate::app::*;
use crate::app::hotkeys::Stroke;

/// A press that a key rule used up.
struct Press {
    key: Key,
    modifiers: Modifiers,
    /// The system repeats a held key.
    repeat: bool,
    stroke: Stroke,
}

/// The stroke behind an event, also for a held key, a key-up and a clipboard action.
/// `raw_input_hook` turns Ctrl+Tab into Ctrl+PageDown and leaves Tab as the physical key.
pub(in crate::app) fn stroke_that_ran(event: &egui::Event) -> Option<Stroke> {
    match event {
        egui::Event::Key { key: key @ (Key::PageUp | Key::PageDown), physical_key: Some(Key::Tab), modifiers, .. } =>
            Some(Stroke::new(Key::Tab, Modifiers { shift: *key == Key::PageUp, ..*modifiers })),
        _ => hotkeys::event_stroke(event),
    }
}

/// Take the events that `wanted` knows out of this frame, in order. All others stay for the
/// rules that come later.
pub(in crate::app) fn take_events<T>(ctx: &egui::Context, mut wanted: impl FnMut(&egui::Event) -> Option<T>) -> Vec<T> {
    ctx.input_mut(|input| {
        let mut taken = Vec::new();
        input.events.retain(|event| {
            let value = wanted(event);
            let stays = value.is_none();
            taken.extend(value);
            stays
        });
        taken
    })
}

fn take_presses(ctx: &egui::Context, wanted: impl Fn(Key, Modifiers) -> bool) -> Vec<Press> {
    take_events(ctx, |event| match *event {
        egui::Event::Key { key, pressed: true, repeat, modifiers, .. } if wanted(key, modifiers) =>
            Some(Press { key, modifiers, repeat, stroke: stroke_that_ran(event)? }),
        _ => None,
    })
}

/// The stroke when `key` was pressed with modifiers that fit. A held key runs its function again.
fn take_key(ctx: &egui::Context, key: Key, fits: impl Fn(Modifiers) -> bool) -> Option<Stroke> {
    take_presses(ctx, |pressed, modifiers| pressed == key && fits(modifiers)).first().map(|press| press.stroke)
}

/// All shortcut modifiers must match (egui's `consume_key` also takes extra Shift and Alt).
pub(in crate::app) fn exact_key(ctx: &egui::Context, key: Key, control: bool, shift: bool, alt: bool) -> Option<Stroke> {
    take_key(ctx, key, |m| (m.command || m.ctrl) == control && m.shift == shift && m.alt == alt)
}

/// Ctrl + `key`, on macOS Cmd + `key`, with no Shift or Alt.
fn ctrl_key(ctx: &egui::Context, key: Key) -> Option<Stroke> {
    take_key(ctx, key, |m| m.command && !m.shift && !m.alt)
}

/// Ctrl+W uses physical Ctrl alone; egui's platform `command` also accepts Cmd/Meta.
fn close_view_key(ctx: &egui::Context) -> Option<Stroke> {
    take_key(ctx, Key::W, |m| m.ctrl && !m.shift && !m.alt && !m.mac_cmd)
}

/// `key` with nothing else held.
pub(in crate::app) fn plain_key(ctx: &egui::Context, key: Key) -> Option<Stroke> {
    take_key(ctx, key, |m| m.is_none())
}

/// Like `plain_key`, for a function that must run once per press: the repeats of a held key are
/// used up and do nothing.
pub(in crate::app) fn plain_key_once(ctx: &egui::Context, key: Key) -> Option<Stroke> {
    take_presses(ctx, |pressed, m| pressed == key && m.is_none()).into_iter()
        .find(|press| !press.repeat).map(|press| press.stroke)
}

/// egui's own rule, for keys of lists and fields: extra Shift and Alt do not matter.
pub(in crate::app) fn loose_key(ctx: &egui::Context, key: Key) -> Option<Stroke> {
    take_key(ctx, key, |m| m.matches_logically(Modifiers::NONE))
}

impl TakViewerApp {
    /// Only actual text editors own typing shortcuts; focused buttons/menus do not.
    pub(in crate::app) fn typing(&self, ctx: &egui::Context) -> bool {
        self.layout_strip.is_renaming() || self.strip_writing() || key_focus::text_input_focused(ctx)
            || crate::ui::working_range::owns_escape(ctx, self.active, self.view().file_id)
    }

    /// Keys act on the active view.
    pub(in crate::app) fn handle_keys(&mut self, ctx: &egui::Context, now: f64) {
        if self.typing(ctx) || self.asking() || self.scene_marker_menu.is_open()
            || crate::ui::explorer::menu::is_open(ctx) || ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        // Ctrl+Z / Ctrl+Y work on the whole app (v0.16.0), also with no file in the active view.
        self.undo_keys(ctx);
        // A focused 3D tab takes precedence, including the final view;
        // a panel keeps the last chosen 3D view as the shortcut's target.
        if let Some(stroke) = (self.hold.is_none() && self.comment_edit.is_none() && !ctx.input(|i| i.key_down(Key::M)))
            .then(|| close_view_key(ctx)).flatten()
        {
            let open = self.open_views();
            if !open.is_empty() {
                let slot = match self.dock.find_active_focused().map(|(_, tab)| *tab) {
                    Some(Pane::View(slot)) => usize::from(slot),
                    _ => self.active,
                };
                if open.contains(&slot) {
                    self.with_source(stroke.source(), |app| app.close_view(slot));
                }
            }
            return;
        }
        // Undo and Ctrl+W above still work with the keyboard on a box in Settings.
        if self.view().data.is_none() || key_focus::control_has_keys(ctx) {
            return;
        }
        let edit_keys_allowed = self.hold.is_none() && self.comment_edit.is_none();
        if let Some(stroke) = edit_keys_allowed.then(|| exact_key(ctx, Key::R, false, true, false)).flatten() {
            self.with_source(stroke.source(), |app| app.request_reconstruct(ctx, app.active));
        }
        self.marker_keys(ctx);
        // `T`: the selected comment's next type. A real press only (an auto-repeat
        // of a held T is used up and does nothing more).
        if let Some(stroke) = plain_key_once(ctx, Key::T) {
            self.with_source(stroke.source(), |app| app.cycle_type(ctx));
        }
        if let Some(stroke) = (edit_keys_allowed && !key_focus::keys_blocked(ctx)).then(|| plain_key_once(ctx, Key::L)).flatten() {
            self.settings.scene.names = !self.settings.scene.names;
            self.remember_app_source("options", stroke.source());
        }
        let slot = self.active;
        // Consume keys before widgets so a focused button/slider of a pane never steals Space or arrows.
        let pressed = |key: Key| exact_key(ctx, key, false, false, false);
        if let Some(stroke) = pressed(Key::Space) {
            self.views[slot].pb.toggle(now);
            self.action_log.mark_motion(slot, "playback", stroke.source());
        }
        for (key, delta) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1), (Key::ArrowUp, 10),
            (Key::ArrowDown, -10), (Key::Home, i64::MIN / 2), (Key::End, i64::MAX / 2)] {
            if let Some(stroke) = pressed(key) {
                let before = self.views[slot].pb.frame;
                self.views[slot].pb.step(delta, now);
                self.log_step_key(slot, key, before, stroke.source());
                self.remember_view_source(slot, "frame", stroke.source());
            }
        }
        let v = &mut self.views[slot];
        let before_gap = v.range;
        // Motive live2 §2: replace both flags and seek to the earlier middle frame.
        let shift_z = edit_keys_allowed.then(|| exact_key(ctx, Key::Z, false, true, false)).flatten();
        let z = edit_keys_allowed.then(|| pressed(Key::Z)).flatten();
        let mut no_gap = false;
        if let Some(stroke) = z.or(shift_z) {
            if v.jump_selected_gap(z.is_some(), now) {
                self.remember_frame_source(slot, "Go to gap", stroke.source());
            } else {
                if !v.selected.is_empty() {
                    v.range = None;
                }
                no_gap = true;
            }
            self.log_range_key(slot, stroke, before_gap, no_gap);
        }
        if edit_keys_allowed {
            for (key, shift) in [(Key::V, false), (Key::B, false), (Key::B, true), (Key::V, true)] {
                let Some(stroke) = exact_key(ctx, key, false, shift, false) else { continue };
                let v = &mut self.views[slot];
                let before = v.range;
                match (key, shift) {
                    (Key::V, false) => v.range_start_here(),
                    (Key::B, false) => v.range_end_here(),
                    (Key::B, true) => v.range = None,
                    _ => if let Some(data) = &v.data { v.range = Some((data.start_frame, data.end_frame)); },
                }
                self.log_range_key(slot, stroke, before, false);
            }
        }
        // Snapshot each toggle before applying the next one.
        for (key, which) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
            let v = &mut self.views[slot];
            if let Some(stroke) = pressed(key).filter(|_| v.has_overlays() && (which == 0 || v.overlays[which - 1].is_some())) {
                v.shown[which] = !v.shown[which];
                self.log_action_from(stroke.source(), "overlay_visibility", "Toggle file visibility",
                    || serde_json::json!({"view":slot + 1, "shown":self.views[slot].shown}));
            }
        }
        if no_gap {
            self.takm_note = Some(("빈 구간을 찾지 못했어요.".into(), now));
        }
        if edit_keys_allowed && !ctx.input(|i| i.key_down(Key::M)) {
            self.working_range_keys(ctx, now);
        }
    }

    fn log_range_key(&mut self, slot: usize, stroke: Stroke, before: Option<(i64, i64)>, no_gap: bool) {
        if !self.action_log.on() { return; }
        let after = self.views[slot].range;
        let text = if no_gap { "No gap found" } else if before == after { "Kept frame range" } else { "Changed frame range" };
        self.log_action_from(stroke.source(), "range", text, || serde_json::json!({
            "no_gap":no_gap, "parts":[{"kind":"range","text":text,"data":{
                "layout_tab":self.layout_tabs.active_id(),"view":slot + 1,"data":{"before":before,"after":after}
            }}]
        }));
        self.remember_logged_source(slot, "range", stroke.source());
    }

    fn working_range_keys(&mut self, ctx: &egui::Context, now: f64) {
        let presses: Vec<_> = take_presses(ctx, |key, modifiers| matches!(key, Key::OpenBracket | Key::CloseBracket)
            && matches!(modifiers, Modifiers::NONE | Modifiers::SHIFT)).into_iter().filter(|press| !press.repeat).collect();
        if presses.is_empty() {
            return;
        }
        // Two presses can arrive in one UI frame. Record each changed range separately.
        for press in presses {
            let stroke = press.stroke;
            let slot = self.active;
            let pb = &self.views[slot].pb;
            let (start, end) = pb.working_range();
            let bounds = if press.modifiers.shift {
                (pb.first, pb.last)
            } else if press.key == Key::OpenBracket {
                (pb.frame, end)
            } else {
                (start, pb.frame)
            };
            self.set_working_range_action(slot, bounds, now, stroke.source());
        }
    }

    /// Set the green working range at `now` as one recorded action and action-log row with
    /// `source` when it changes. Shared by `[` / `]` and `F` over the playback bar.
    pub(in crate::app) fn set_working_range_action(
        &mut self,
        slot: usize,
        bounds: (i64, i64),
        now: f64,
        source: crate::model::action_source::ActionSource,
    ) {
        self.observe(true);
        let pb = &mut self.views[slot].pb;
        let (start, end) = pb.working_range();
        pb.set_working_range(bounds.0, bounds.1, now);
        if pb.working_range() != (start, end) {
            self.action_log.mark_motion(slot, "working_range", source);
            self.remember_view_source(slot, "playback_controls", source);
            self.observe(true);
        }
    }

    /// Exact modifiers separate global history shortcuts from gap jumps.
    pub(in crate::app) fn undo_keys(&mut self, ctx: &egui::Context) {
        let redo = exact_key(ctx, Key::Z, true, true, false).or(ctrl_key(ctx, Key::Y));
        let undo = ctrl_key(ctx, Key::Z).or_else(|| exact_key(ctx, Key::Z, true, false, true));
        // Not while a cell of the COMMENTS pane is edited (Enter / Esc first; its line at the
        // top says so).
        if self.hold.is_none() && self.comment_edit.is_none() {
            if let Some(stroke) = undo {
                self.with_source(stroke.source(), |app| app.undo_redo(ctx, false));
            }
            if let Some(stroke) = redo {
                self.with_source(stroke.source(), |app| app.undo_redo(ctx, true));
            }
        }
    }

    pub(in crate::app) fn apply(&mut self, action: Option<Action>, now: f64) {
        if self.dirty_prompt.is_some() { return; }
        match action {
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

#[cfg(test)]
mod tests;
