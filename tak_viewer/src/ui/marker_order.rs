//! Summary and entry point for the Labeling pane's Reorder mode.

use super::theme;
use super::action_queue::widget_source;
use crate::model::action_source::{ActionSource, Via};
use eframe::egui::{self, RichText, Ui};

pub enum Action {
    GoToLabeling,
    UseFileOrder,
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Action) = |action| match action {
    Action::GoToLabeling { .. } | Action::UseFileOrder { .. } => (),
};

pub fn show(ui: &mut Ui, summaries: &[String], can_reset: bool) -> Option<(Action, ActionSource)> {
    ui.separator();
    ui.label("Labeled marker order");
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if summaries.is_empty() {
            let summary = if can_reset { "Open a take to see moved names" } else { "File order" };
            ui.label(RichText::new(summary).color(theme::TEXT_DIM));
        } else {
            ui.label(RichText::new(summaries.join(" · ")).color(theme::TEXT_DIM));
        }
        let button = ui.button("Go to Labeling");
        if button.clicked() {
            action = Some((Action::GoToLabeling, widget_source(&button, Via::Button)));
        }
        let button = ui.add_enabled(can_reset, egui::Button::new("Use file order"));
        if button.clicked() {
            action = Some((Action::UseFileOrder, widget_source(&button, Via::Button)));
        }
    });
    action
}
