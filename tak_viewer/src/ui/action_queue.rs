//! Widget events on their way to the action log. Panes add them while they are drawn and
//! `app/history/action_log.rs` takes them once at the end of the frame. egui keeps the queue by key and
//! type, so its type, key, writers and readers stay together here.
use eframe::egui;
use crate::model::action_source::{ActionSource, By, Via};
#[cfg(test)]
use crate::model::action_source::unknown_source;
use serde_json::Value;
use std::path::Path;

#[derive(Clone)]
pub(crate) enum UiAction {
    Event(&'static str, &'static str, Value, ActionSource),
    Seek { slot: usize, before: i64, after: i64, control: &'static str, drag: bool, source: ActionSource },
    ViewSource { slot: usize, part: &'static str, control: Option<&'static str>, source: ActionSource },
}

/// egui also sets clicked() for a focused widget activated with Space or Enter.
/// A key on one control cannot change the source of a click on another.
pub(crate) fn widget_source(response: &egui::Response, via: Via) -> ActionSource {
    use egui::PointerButton::{Primary, Secondary, Middle};
    let by = if response.clicked_by(Primary) || response.clicked_by(Secondary)
        || response.clicked_by(Middle) || response.long_touched() {
        By::Mouse
    } else if response.fake_primary_click && response.ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)) {
        By::Keyboard
    } else if response.dragged() || response.drag_stopped() || response.is_pointer_button_down_on()
        || (!response.enabled() && response.contains_pointer() && response.ctx.input(|i| i.pointer.primary_clicked())) {
        By::Mouse
    } else {
        By::Unknown
    };
    ActionSource::user(by, Some(via)).widget(response.rect)
}

/// Only for an egui Window whose title-bar × just set its open flag to false.
/// Window does not return that control's Response. Recover the actual clicked
/// or focused response. If both fired, the flag alone cannot tell which won.
pub(crate) fn window_close_source(ctx: &egui::Context) -> ActionSource {
    let clicked = ctx.interaction_snapshot(|i| i.clicked)
        .and_then(|id| ctx.read_response(id))
        .filter(|r| r.clicked_by(egui::PointerButton::Primary));
    let focused = ctx.memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .filter(|r| r.fake_primary_click);
    match (clicked, focused) {
        (Some(r), None) | (None, Some(r)) => widget_source(&r, Via::Window),
        (Some(r), Some(key)) if r.id == key.id => widget_source(&r, Via::Window),
        _ => ActionSource::user(By::Unknown, Some(Via::Window)),
    }
}

/// A changed graph extent on the input pass comes from a wheel, pan or reset.
pub(crate) fn graph_pointer() -> ActionSource {
    ActionSource::user(By::Mouse, Some(Via::Graph))
}

pub(crate) fn text_source(response: &egui::Response) -> ActionSource {
    let by = response.ctx.input(|i| {
        if i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Tab)
            || (response.changed() && i.events.iter().any(|event| matches!(event,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut |
                egui::Event::Key { pressed: true, .. }))) {
            By::Keyboard
        } else if i.pointer.any_pressed() || i.pointer.any_click() {
            By::Mouse
        } else {
            By::Unknown
        }
    });
    ActionSource::user(by, Some(Via::TextField)).widget(response.rect)
}

fn ui_queue_id() -> egui::Id {
    egui::Id::new("action_log_ui_events")
}

/// Recording starts: events wait here from now on.
pub(crate) fn start_ui_queue(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        data.insert_temp(ui_queue_id(), Vec::<UiAction>::new());
    });
}

/// Only call at a semantic widget event (click, commit, etc.). The inactive window has no queue.
#[cfg(test)]
pub(crate) fn ui_action(ctx: &egui::Context, kind: &'static str, text: &'static str, details: impl FnOnce() -> Value) {
    ui_action_from(ctx, unknown_source(), kind, text, details);
}

pub(crate) fn ui_action_from(
    ctx: &egui::Context,
    source: ActionSource,
    kind: &'static str,
    text: &'static str,
    details: impl FnOnce() -> Value,
) {
    ctx.data_mut(|data| {
        let id = ui_queue_id();
        if let Some(mut queue) = data.remove_temp::<Vec<UiAction>>(id) {
            queue.push(UiAction::Event(kind, text, details(), source));
            data.insert_temp(id, queue);
        }
    });
}

pub(crate) fn view_source(ctx: &egui::Context, slot: usize, part: &'static str, control: Option<&'static str>, source: ActionSource) {
    ctx.data_mut(|data| {
        if let Some(mut queue) = data.remove_temp::<Vec<UiAction>>(ui_queue_id()) {
            queue.push(UiAction::ViewSource { slot, part, control, source });
            data.insert_temp(ui_queue_id(), queue);
        }
    });
}

#[cfg(test)]
pub(crate) fn ui_seek(ctx: &egui::Context, slot: usize, before: i64, after: i64, control: &'static str, drag: bool) {
    seek_from(ctx, unknown_source(), slot, before, after, control, drag);
}

pub(crate) fn seek_from(ctx: &egui::Context, source: ActionSource, slot: usize, before: i64, after: i64, control: &'static str, drag: bool) {
    if before != after {
        ctx.data_mut(|data| {
            let id = ui_queue_id();
            if let Some(mut queue) = data.remove_temp::<Vec<UiAction>>(id) {
                queue.push(UiAction::Seek { slot, before, after, control, drag, source });
                data.insert_temp(id, queue);
            }
        });
    }
}

/// The waiting events, each once. The queue stays for the next frame.
pub(crate) fn drain_ui_queue(ctx: &egui::Context) -> Vec<UiAction> {
    ctx.data_mut(|data| {
        let queue = data.get_temp_mut_or_default::<Vec<UiAction>>(ui_queue_id());
        std::mem::take(queue)
    })
}

/// Recording ended: nothing waits any more.
pub(crate) fn clear_ui_queue(ctx: &egui::Context) {
    crate::model::action_source::PanelDraw::recording(ctx, false);
    ctx.data_mut(|data| {
        data.remove::<Vec<UiAction>>(ui_queue_id());
    });
}

pub(crate) fn path_text(path: &Path) -> std::borrow::Cow<'_, str> {
    path.to_string_lossy()
}
