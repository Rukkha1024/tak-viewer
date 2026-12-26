//! Widget events on their way to the action log. Panes add them while they are drawn and
//! `app/history/action_log.rs` takes them once at the end of the frame. egui keeps the queue by key and
//! type, so its type, key, writers and readers stay together here.
use eframe::egui;
use serde_json::Value;
use std::path::Path;

#[derive(Clone)]
pub(crate) enum UiAction {
    Event(&'static str, &'static str, Value),
    Seek { slot: usize, before: i64, after: i64, control: &'static str, drag: bool },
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
pub(crate) fn ui_action(
    ctx: &egui::Context,
    kind: &'static str,
    text: &'static str,
    details: impl FnOnce() -> Value,
) {
    ctx.data_mut(|data| {
        let id = ui_queue_id();
        if let Some(mut queue) = data.remove_temp::<Vec<UiAction>>(id) {
            queue.push(UiAction::Event(kind, text, details()));
            data.insert_temp(id, queue);
        }
    });
}

pub(crate) fn ui_seek(ctx: &egui::Context, slot: usize, before: i64, after: i64, control: &'static str, drag: bool) {
    if before != after {
        ctx.data_mut(|data| {
            let id = ui_queue_id();
            if let Some(mut queue) = data.remove_temp::<Vec<UiAction>>(id) {
                queue.push(UiAction::Seek { slot, before, after, control, drag });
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
    ctx.data_mut(|data| {
        data.remove::<Vec<UiAction>>(ui_queue_id());
    });
}

pub(crate) fn path_text(path: &Path) -> std::borrow::Cow<'_, str> {
    path.to_string_lossy()
}
