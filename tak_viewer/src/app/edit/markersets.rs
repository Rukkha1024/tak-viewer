//! Markersets shows file declarations, including names without a sample.
use super::*;
use eframe::egui::{vec2, Color32, Key, RichText, Sense};

#[derive(Default)]
pub(super) struct State {
    asset: Option<Uid>,
    selected: Option<LabelKey>,
    rename: Option<(LabelKey, String, bool)>,
}

pub(super) fn display_slots<'a>(state: &LabelingState, parent: Uid, inventory: &'a [i32]) -> std::borrow::Cow<'a, [i32]> {
    let Some(slots) = state.conventional_slots(parent) else { return inventory.into() };
    let mut ordered = inventory.to_vec();
    ordered.sort_by_key(|slot| slots.iter().position(|s| s == slot).unwrap_or(usize::MAX));
    ordered.into()
}

fn choices(i: usize, n: usize, writable: bool) -> [(&'static str, bool); 6] {
    [
        ("Move To Top", writable && i > 0),
        ("Move Up", writable && i > 0),
        ("Move Down", writable && i + 1 < n),
        ("Move To Bottom", writable && i + 1 < n),
        ("Rename", writable),
        ("Delete", writable),
    ]
}

impl State {
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        key: LabelKey,
        name: &str,
        color: Color32,
        n: usize,
        writable: bool,
    ) -> Option<DefinitionEdit> {
        let i = key.slot as usize;
        let width = ui.available_width();
        if writable {
            if let Some((_, text, first)) = self.rename.as_mut().filter(|r| r.0 == key) {
                let id = ui.id().with("name");
                let response = ui.add_sized([width, 25.0], egui::TextEdit::singleline(text).id(id));
                if std::mem::take(first) {
                    response.request_focus();
                    if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(text.chars().count()),
                        )));
                        state.store(ui.ctx(), id);
                    }
                }
                ui.painter()
                    .rect_stroke(response.rect, 1.0, (1.5, Color32::from_rgb(209, 180, 0)));
                if response.lost_focus() {
                    let commit = ui.input(|i| i.key_pressed(Key::Enter)) && text.as_str() != name;
                    let value = std::mem::take(text);
                    self.rename = None;
                    return commit.then_some(DefinitionEdit::Rename(value));
                }
                return None;
            }
        }
        let selected = self.selected == Some(key);
        let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
        let mut body = rect;
        body.max.x -= 32.0;
        let row = ui.interact(body, ui.id().with("row"), Sense::click());
        if selected || row.hovered() {
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_gray(if selected { 66 } else { 53 }));
        }
        let mut label_rect = body;
        label_rect.max.x -= 32.0;
        ui.painter().with_clip_rect(ui.clip_rect().intersect(label_rect)).text(
            rect.left_center() + vec2(10.0, 0.0),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(13.0),
            if selected { Color32::WHITE } else { theme::TEXT },
        );
        ui.painter().rect_filled(
            egui::Rect::from_center_size(rect.right_center() - vec2(53.0, 0.0), vec2(11.0, 11.0)),
            1.0,
            color,
        );
        let dots = ui.put(
            egui::Rect::from_min_max(body.right_top(), rect.max),
            egui::Button::new(RichText::new("•••").size(11.0)).frame(false),
        );
        let popup = ui.id().with("actions");
        if row.clicked() || row.secondary_clicked() || dots.clicked() {
            self.selected = Some(key);
        }
        if row.clicked() {
            ui.memory_mut(|m| m.close_popup());
        } else if row.secondary_clicked() || dots.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let mut action = None;
        // Both row and dots open this popup. Include the row in the outside-click test.
        let mut anchor = dots;
        anchor.interact_rect = rect;
        anchor.rect.min.x = rect.right() - 155.0;
        egui::popup::popup_below_widget(
            ui,
            popup,
            &anchor,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(141.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, (title, enabled)) in choices(i, n, writable).into_iter().enumerate() {
                    if index == 4 {
                        ui.separator();
                    }
                    let button = egui::Button::new(title)
                        .frame(false)
                        .min_size(vec2(140.0, 29.0))
                        .wrap_mode(egui::TextWrapMode::Extend);
                    if ui.add_enabled(enabled, button).clicked() {
                        ui.memory_mut(|m| m.close_popup());
                        use DefinitionEdit::*;
                        action = match index {
                            0 => Some(MoveTo(0)),
                            1 => Some(MoveTo(i - 1)),
                            2 => Some(MoveTo(i + 1)),
                            3 => Some(MoveTo(n - 1)),
                            4 => {
                                self.rename = Some((key, name.into(), true));
                                None
                            }
                            _ => Some(Delete),
                        };
                    }
                }
            },
        );
        action
    }
}

impl TakViewerApp {
    pub(in crate::app) fn change_definition(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        key: LabelKey,
        action: DefinitionEdit,
    ) {
        if self.views[slot].data.as_ref().is_some_and(|v| v.c3d.is_some()) {
            if let Some(reason) = tak_core::c3d::definition_error(&action) {
                self.takm_note = Some((reason.into(), ctx.input(|i| i.time)));
                return;
            }
        }
        let selection = self.views[slot].edit_selection_state();
        self.start_marker_command(ctx, slot, MarkerCommand::Definition { key, action, selection });
    }

    pub(in crate::app) fn markersets_tab(&mut self, ui: &mut egui::Ui) {
        let slot = self.active;
        self.refresh_marker_ui(slot);
        let view = &self.views[slot];
        let Some(data) = &view.data else {
            ui.label("Open a take to start.");
            return;
        };
        let ready = view.remote.is_none() && self.marker_command_block(slot, false, true).is_none();
        let panel = &mut self.marker_ui[slot];
        let state = &mut panel.definitions;
        let assets = &panel.labeling.assets;
        let Some(asset) = assets.iter().find(|a| Some(a.uid) == state.asset).or(assets.first()) else {
            ui.label("No marker sets");
            return;
        };
        let mut parent = asset.uid;
        egui::ComboBox::from_id_salt("markerset asset")
            .width(ui.available_width())
            .selected_text(&asset.name)
            .show_ui(ui, |ui| {
                for a in assets {
                    ui.selectable_value(&mut parent, a.uid, &a.name);
                }
            });
        if state.asset != Some(parent) {
            *state = State {
                asset: Some(parent),
                ..State::default()
            };
        }
        let take = &data.take;
        let mut pending = None;
        let mut count = 0;
        egui::ScrollArea::vertical()
            .max_height((ui.available_height() - 30.0).max(0.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if let Some(asset) = take.assets.iter().find(|a| a.uid == parent) {
                    if let Some(model) = asset.labeling_model() {
                        for &slot in display_slots(&panel.labeling, parent, &model.inventory).iter() {
                            if let Some(c) = model.constraints.iter().find(|c| c.primary && c.slot == slot) {
                                count += 1;
                                ui.push_id((parent, slot), |ui| {
                                    state.row(ui, LabelKey { parent, slot }, &c.name, theme::TEXT_DIM, 0, false)
                                });
                            }
                        }
                    }
                } else if let Some(group) = take.label_groups.iter().find(|a| a.uid == parent) {
                    count = group.labels.len();
                    for (name, slot) in &group.labels {
                        let slot = *slot;
                        let key = LabelKey {
                            parent,
                            slot: slot as i32,
                        };
                        let color = group
                            .member_rgb
                            .iter()
                            .find(|r| r.0 == slot)
                            .map_or(theme::TEXT_DIM, |r| theme::rgb_f(r.1));
                        if let Some(action) = ui
                            .push_id((view.file_id, parent, slot, name), |ui| {
                                state.row(ui, key, name, color, count, ready)
                            })
                            .inner
                        {
                            pending = Some((key, action));
                        }
                    }
                }
            });
        ui.separator();
        ui.vertical_centered(|ui| {
            ui.label(format!("{count} items"));
        });
        if let Some((key, action)) = pending {
            state.selected = match &action {
                DefinitionEdit::MoveTo(to) => Some(LabelKey {
                    parent,
                    slot: *to as i32,
                }),
                DefinitionEdit::Delete => None,
                DefinitionEdit::Rename(_) => Some(key),
            };
            self.change_definition(ui.ctx(), slot, key, action);
        }
    }
}

#[test]
fn markersets_edges_and_skeleton_permissions() {
    assert_eq!(choices(0, 4, true).map(|c| c.1), [false, false, true, true, true, true]);
    assert_eq!(choices(3, 4, true).map(|c| c.1), [true, true, false, false, true, true]);
    assert_eq!(choices(1, 4, false).map(|c| c.1), [false; 6]);
}
