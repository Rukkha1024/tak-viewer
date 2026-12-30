//! Filter steps of one device, inside the filter box of `controls.rs`. Values and workers are in
//! `model/device_filter.rs`.
use crate::model::device_filter::{new_step, Device, NAMES};
use crate::model::action_source::{ActionSource, Via};
use crate::ui::action_queue::{widget_source, text_source};
use eframe::egui::{self, Color32, RichText, Ui};
use tak_core::signal::{self, Step};

/// Each step remains one readable sentence. Horizontal scrolling preserves it on narrow panes.
pub(super) fn controls(ui: &mut Ui, device: &mut Device, fs: Option<f64>, recording: bool) {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("device_filter.controls"));
    let computing = device.pending();
    let mut source = None;
    let before = recording.then(|| device.settings.clone());
    ui.horizontal(|ui| {
        let check = ui.checkbox(&mut device.settings.enabled, "Filter");
        if check.changed() { source = Some(widget_source(&check, Via::Button)); }
        ui.label(
            RichText::new(fs.map_or("fs = ? Hz".into(), |v| format!("fs = {} Hz", tak_core::summary::rate_text(v))))
                .small()
                .color(crate::ui::theme::TEXT_DIM),
        );
        let check = ui.checkbox(&mut device.settings.show_raw, "Show raw");
        if check.changed() { source = Some(widget_source(&check, Via::Button)); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_sized(
                [96.0, 18.0],
                egui::Label::new(
                    RichText::new(if computing { "◌ Computing" } else { "" })
                        .small()
                        .weak(),
                )
                .selectable(false),
            );
        });
    });
    let mut remove = None;
    let mut swap = None;
    let len = device.settings.steps.len();
    egui::ScrollArea::horizontal()
        .id_salt("filter_rows")
        .show(ui, |ui| {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for style in [
                    egui::TextStyle::Body,
                    egui::TextStyle::Button,
                    egui::TextStyle::Monospace,
                ] {
                    ui.style_mut()
                        .text_styles
                        .insert(style, egui::FontId::proportional(10.0));
                }
                egui::Grid::new("steps")
                    .num_columns(5)
                    .spacing([4.0, 3.0])
                    .show(ui, |ui| {
                        for (i, step) in device.settings.steps.iter_mut().enumerate() {
                            let name = match step {
                                Step::Demean => NAMES[0],
                                Step::LowPass { .. } => NAMES[1],
                                Step::HighPass { .. } => NAMES[2],
                                Step::BandPass { .. } => NAMES[3],
                                Step::BandStop { .. } => NAMES[4],
                                Step::Rectify => NAMES[5],
                                Step::MovingRms { .. } => NAMES[6],
                            };
                            ui.label(name);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().interact_size.x = 18.0;
                                match step {
                                    Step::MovingRms { window_ms } => number(
                                        ui, &mut source,
                                        window_ms,
                                        " ms",
                                        !window_ms.is_finite() || *window_ms <= 0.0,
                                    ),
                                    Step::LowPass { cutoff_hz, .. }
                                    | Step::HighPass { cutoff_hz, .. } => {
                                        number(ui, &mut source, cutoff_hz, " Hz", cutoff_invalid(*cutoff_hz, fs))
                                    }
                                    Step::BandPass {
                                        low_hz, high_hz, ..
                                    }
                                    | Step::BandStop {
                                        low_hz, high_hz, ..
                                    } => {
                                        number(
                                            ui, &mut source,
                                            low_hz,
                                            "",
                                            cutoff_invalid(*low_hz, fs) || *low_hz >= *high_hz,
                                        );
                                        ui.label("–");
                                        number(
                                            ui, &mut source,
                                            high_hz,
                                            " Hz",
                                            cutoff_invalid(*high_hz, fs) || *low_hz >= *high_hz,
                                        );
                                    }
                                    _ => {
                                        ui.label("");
                                    }
                                }
                            });
                            match step {
                                Step::LowPass {
                                    order, zero_phase, ..
                                }
                                | Step::HighPass {
                                    order, zero_phase, ..
                                }
                                | Step::BandPass {
                                    order, zero_phase, ..
                                }
                                | Step::BandStop {
                                    order, zero_phase, ..
                                } => {
                                    ui.horizontal(|ui| {
                                        ui.label("order");
                                        if !(1..=8).contains(order) {
                                            ui.visuals_mut().override_text_color =
                                                Some(Color32::LIGHT_RED);
                                        }
                                        typed(ui, &mut source, order, !(1..=8).contains(order), 28.0);
                                    });
                                    let check = ui.checkbox(zero_phase, "Zero-lag");
                                    if check.changed() { source = Some(widget_source(&check, Via::Button)); }
                                }
                                _ => {
                                    ui.label("");
                                    ui.label("");
                                }
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().button_padding = egui::vec2(1.0, 0.0);
                                let arrow = ui.add_enabled(i > 0, egui::Button::new("↑").small());
                                if arrow.clicked() {
                                    source = Some(widget_source(&arrow, Via::Button));
                                    swap = Some((i, i - 1));
                                }
                                let arrow = ui.add_enabled(i + 1 < len, egui::Button::new("↓").small());
                                if arrow.clicked() {
                                    source = Some(widget_source(&arrow, Via::Button));
                                    swap = Some((i, i + 1));
                                }
                                let close = ui.small_button("×");
                                if close.clicked() {
                                    source = Some(widget_source(&close, Via::Button));
                                    remove = Some(i);
                                }
                            });
                            ui.end_row();
                            let error = signal::validate(
                                std::slice::from_ref(step),
                                fs.unwrap_or(f64::NAN),
                            )
                            .err()
                            .unwrap_or_default();
                            // Paint across the reserved row without widening the stage-name column.
                            let (slot, _) =
                                ui.allocate_exact_size(egui::vec2(1.0, 14.0), egui::Sense::hover());
                            ui.painter().text(
                                slot.left_center(),
                                egui::Align2::LEFT_CENTER,
                                error,
                                egui::FontId::proportional(9.0),
                                Color32::LIGHT_RED,
                            );
                            for _ in 0..4 {
                                ui.label("");
                            }
                            ui.end_row();
                        }
                    });
            });
        });
    if let Some(i) = remove {
        device.settings.steps.remove(i);
    } else if let Some((a, b)) = swap {
        device.settings.steps.swap(a, b);
    }
    ui.menu_button("+ Add", |ui| {
        for (i, name) in NAMES.iter().enumerate() {
            let item = ui.button(*name);
            if item.clicked() {
                source = Some(widget_source(&item, Via::Menu));
                device.settings.steps.push(new_step(i, fs));
                device.settings.enabled = true;
                ui.close_menu();
            }
        }
    });
    if let (Some(source), Some(before)) = (source, before.filter(|before| before != &device.settings)) {
        let after = &device.settings;
        crate::ui::action_queue::ui_action_from(ui.ctx(), source, "device_filter", "Changed device filter", ||
            serde_json::json!({
                "before": {"enabled": before.enabled, "show_raw": before.show_raw, "steps": format!("{:?}", before.steps)},
                "after": {"enabled": after.enabled, "show_raw": after.show_raw, "steps": format!("{:?}", after.steps)},
            }));
    }
    ui.label(
        RichText::new("Display only · file values unchanged")
            .small()
            .color(crate::ui::theme::TEXT_DIM),
    );
    if computing {
        ui.ctx().request_repaint();
    }
    let error = device
        .error
        .as_deref()
        .filter(|_| signal::validate(&device.settings.steps, fs.unwrap_or(f64::NAN)).is_ok())
        .unwrap_or("");
    ui.add_sized(
        [ui.available_width(), 14.0],
        egui::Label::new(RichText::new(error).small().color(Color32::LIGHT_RED)).truncate(),
    );
    let short = device
        .ready
        .as_ref()
        .filter(|o| o.skipped_runs > 0)
        .map_or(String::new(), |o| {
            format!("{} short runs unchanged", o.skipped_runs)
        });
    ui.add_sized(
        [ui.available_width(), 14.0],
        egui::Label::new(RichText::new(short).small().weak()).truncate(),
    );
}

fn cutoff_invalid(value: f64, fs: Option<f64>) -> bool {
    !value.is_finite() || value <= 0.0 || fs.is_none_or(|fs| value >= fs / 2.0)
}

#[derive(Clone)]
struct NumericDraft {
    text: String,
    source: String,
}

fn typed<T: Copy + ToString + std::str::FromStr>(
    ui: &mut Ui,
    action: &mut Option<ActionSource>,
    value: &mut T,
    invalid: bool,
    width: f32,
) {
    let id = ui.next_auto_id();
    let source = value.to_string();
    let mut draft = ui
        .ctx()
        .data_mut(|d| d.get_temp::<NumericDraft>(id))
        .filter(|d| d.source == source)
        .unwrap_or_else(|| NumericDraft {
            text: source.clone(),
            source,
        });
    let bad_text = draft.text.parse::<T>().is_err();
    let response = ui.add(
        egui::TextEdit::singleline(&mut draft.text)
            .desired_width(width)
            .text_color(if invalid || bad_text {
                Color32::LIGHT_RED
            } else {
                crate::ui::theme::TEXT
            }),
    );
    if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        draft.text = draft.source.clone();
        response.surrender_focus();
    } else if response.lost_focus()
        || response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    {
        if let Ok(parsed) = draft.text.parse::<T>() {
            *action = Some(text_source(&response));
            *value = parsed;
            draft.source = value.to_string();
        }
        response.surrender_focus();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, draft));
}

fn number(ui: &mut Ui, action: &mut Option<ActionSource>, value: &mut f64, suffix: &str, invalid: bool) {
    typed(ui, action, value, invalid, 48.0);
    if !suffix.is_empty() {
        ui.label(suffix.trim());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::device_filter::Output;
    use std::sync::Arc;

    fn render(
        ctx: &egui::Context,
        device: &mut Device,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    controls(ui, device, Some(1000.0), false);
                    ui.label("after_controls");
                });
            },
        )
    }
    fn text(out: &egui::FullOutput, want: &str) -> egui::Rect {
        out.shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    (t.galley.text() == want)
                        .then(|| egui::Rect::from_min_size(t.pos, t.galley.size()))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing {want}"))
    }
    #[test]
    fn pending_errors_and_short_runs_keep_existing_rows_stationary() {
        let ctx = egui::Context::default();
        let mut device = Device::default();
        device.settings.steps = vec![
            Step::BandPass {
                low_hz: 20.0,
                high_hz: 450.0,
                order: 4,
                zero_phase: true,
            },
            Step::Rectify,
        ];
        render(&ctx, &mut device, vec![]);
        let out = render(&ctx, &mut device, vec![]);
        let row = text(&out, "Rectify");
        let end = text(&out, "after_controls");
        let _tx = device.wait_forever();
        device.error = Some("worker failure".into());
        device.ready = Some(Arc::new(Output {
            channels: vec![],
            bands: vec![],
            badge: String::new(),
            steps: vec![],
            skipped_runs: 3,
        }));
        if let Step::BandPass { high_hz, .. } = &mut device.settings.steps[0] {
            *high_hz = 600.0;
        }
        let out = render(&ctx, &mut device, vec![]);
        assert_eq!(text(&out, "Rectify"), row);
        assert_eq!(text(&out, "after_controls"), end);
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="◌ Computing")));
    }
}
