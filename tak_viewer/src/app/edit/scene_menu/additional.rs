//! One editor for a free track picked in 3D or in Labeling.
use super::super::{actions::label_scope, MarkerCommand};
use super::*;
use crate::ui::{action_queue::text_source, theme};
use egui::{vec2, Color32, Key, Rect};
use std::collections::HashMap;
use tak_core::edit::{validate_new_marker_name, validate_additional_set_name};
use tak_core::tak::LabelGroup;
use tak_core::edit::{label::LabelRequest, validate_additional_name, EditError, Revision};

pub(super) struct Draft {
    slot: usize,
    file: usize,
    uid: Uid,
    anchor: Pos2,
    name: String,
    choice: Option<usize>,
    set_name: String,
    highlight: Option<usize>,
    focus: usize,
    first: bool,
    attempted: bool,
    texts: Vec<String>,
    hover: Vec<bool>,
    numbered: Vec<bool>,
    rows_ready: bool,
    revision: Option<Revision>,
    cached_error: Option<(usize, &'static str)>,
    error_key: Option<ErrorKey>,
    #[cfg(test)]
    error_checks: usize,
}

struct ErrorKey {
    name: String,
    choice: Option<usize>,
    set_name: String,
    attempted: bool,
}

impl TakViewerApp {
    pub(in crate::app::edit) fn reveal_additional(&mut self, slot: usize, target: LabelKey) {
        let view = &mut self.views[slot];
        let Some(marker) = view.primary.and_then(|i| view.data.as_ref()?.markers.get(i)) else { return };
        if marker.parent != Some(target.parent) || marker.slot != Some(target.slot) { return; }
        view.labels.collapsed.remove(&marker.group);
        if self.settings.labeling_link {
            view.link_labeling_to_scene(true);
        } else {
            let pane = &mut self.marker_ui[slot].labeling;
            if pane.asset_filter != Some(target.parent) {
                pane.asset_filter = None;
            }
            if !marker.name.to_lowercase().contains(&view.labels.filter.trim().to_lowercase()) {
                view.labels.filter.clear();
            }
        }
    }

    pub(in crate::app::edit) fn begin_additional(&mut self, slot: usize, uid: Uid, anchor: Pos2) {
        let Some(data) = &self.views[slot].data else { return };
        let groups = &data.take.label_groups;
        self.scene_marker_menu.additional = Some(Draft {
            choice: (groups.len() <= 1).then_some(0),
            set_name: if groups.is_empty() { "Additional".into() } else { String::new() },
            highlight: None, focus: 0,
            slot, file: self.views[slot].file_id, uid, anchor,
            name: String::new(), first: true, attempted: false,
            texts: Vec::new(), hover: Vec::new(), numbered: Vec::new(), rows_ready: false, revision: data.edit_revision,
            cached_error: None, error_key: None,
            #[cfg(test)]
            error_checks: 0,
        });
    }

    pub(super) fn draw_additional(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.scene_marker_menu.additional.take() else { return };
        let slot = draft.slot;
        if self.active != slot || self.dirty_prompt.is_some() || self.labeling_reorder {
            return;
        }
        let view = &self.views[slot];
        if view.file_id != draft.file || view.selected.len() != 1 { return; }
        let Some(data) = view.data.as_ref() else { return };
        // Every edit rebuilds the view with a new revision; sets cannot change while the box is open.
        if data.edit_revision != draft.revision { return; }
        let groups = &data.take.label_groups;
        let Some(marker) = view.selected.first().and_then(|&i| data.markers.get(i)) else { return };
        if marker.uid != draft.uid || !super::super::is_free(marker, data.groups[marker.group].kind) {
            return;
        }
        if !draft.rows_ready {
            draft.work_out_rows(ctx, groups);
            draft.rows_ready = true;
        }
        let cancel = ctx.input(|i| i.key_pressed(Key::Escape));
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let down = ctx.input(|i| i.key_pressed(Key::ArrowDown));
        let up = ctx.input(|i| i.key_pressed(Key::ArrowUp));
        let space = ctx.input(|i| i.key_pressed(Key::Space));
        let tab = ctx.input(|i| i.key_pressed(Key::Tab));
        let mut submit = false;
        if let Some(row) = draft.highlight {
            if cancel || tab {
                draft.highlight = None;
            } else if enter {
                draft.select(row, groups.len());
            } else if down || up {
                draft.highlight = Some(if down { (row + 1).min(groups.len()) } else { row.saturating_sub(1) });
            }
        } else if cancel {
            ctx.memory_mut(|m| m.stop_text_input());
            return;
        } else if draft.focus == 1 && (down || space) {
            draft.highlight = Some(draft.choice.unwrap_or(0));
        } else if enter {
            draft.attempted = true;
            submit = true;
        }
        if tab {
            let count = draft.fields(groups.len());
            let delta = if ctx.input(|i| i.modifiers.shift) { count - 1 } else { 1 };
            draft.focus = (draft.focus + delta) % count;
        }

        let id = egui::Id::new(("additional_name", draft.file, draft.uid));
        let shown = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(draft.anchor)
            .movable(false).show(ctx, |ui| draft.show(ui, groups, submit));
        if !std::mem::take(&mut draft.first) && shown.response.clicked_elsewhere() {
            return;
        }
        if let Some(source) = shown.inner {
            let Ok(current_frame) = u32::try_from(view.pb.frame) else { return };
            let (target, new_set) = match draft.choice.and_then(|i| groups.get(i)) {
                Some(group) => {
                    let Ok(slot) = i32::try_from(group.labels.len()) else { return };
                    (LabelKey { parent: group.uid, slot }, None)
                }
                None => (LabelKey { parent: [0; 16], slot: 0 }, Some(draft.set_name)),
            };
            let pane = &self.marker_ui[slot].labeling;
            let range = view.range.and_then(|(a, b)| Some((u32::try_from(a).ok()?, u32::try_from(b).ok()?)));
            let request = LabelRequest {
                source: draft.uid,
                target,
                current_frame,
                scope: label_scope(pane, range, data, Some(marker)),
                backward: pane.backward,
                forward: pane.forward,
                increment: false,
                visible_labels: Vec::new(),
                selection: view.edit_selection_state(),
            };
            self.with_source(source, |app| {
                app.start_marker_command(ctx, slot, MarkerCommand::Additional { request, name: draft.name, new_set });
            });
        } else {
            self.scene_marker_menu.additional = Some(draft);
        }
    }
}

const NEW: &str = "New set…";
const FIELD_WIDTH: f32 = 142.;
const ROW_HEIGHT: f32 = 24.;
const RED: Color32 = Color32::from_rgb(240, 90, 90);

fn row_font() -> egui::FontId { egui::FontId::proportional(13.) }

fn row_text(groups: &[LabelGroup], i: usize, numbered: bool) -> String {
    if i >= groups.len() { return NEW.into(); }
    if numbered { format!("{} · {}", i + 1, groups[i].name) } else { groups[i].name.clone() }
}

fn cut_text(name: &str, width: &impl Fn(&str) -> f32) -> String {
    let mut end = 0;
    for (i, ch) in name.char_indices() {
        let next = i + ch.len_utf8();
        if width(&name[..next]) > FIELD_WIDTH { break; }
        end = next;
    }
    name[..end].to_owned()
}

impl Draft {
    fn fields(&self, count: usize) -> usize {
        if count == 0 { 1 } else if self.choice == Some(count) { 3 } else { 2 }
    }

    fn select(&mut self, row: usize, count: usize) {
        self.choice = Some(row);
        self.focus = if row == count { 2 } else { 1 };
        self.highlight = None;
        self.attempted = false;
    }

    #[cfg(test)]
    fn count_error_check(&mut self) { self.error_checks += 1; }
    #[cfg(not(test))]
    fn count_error_check(&mut self) {}

    fn work_out_rows(&mut self, ctx: &egui::Context, groups: &[LabelGroup]) {
        let font = row_font();
        let width = |text: &str| ctx.fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font.clone(), theme::TEXT).size().x);
        let name_fits: Vec<bool> = groups.iter().map(|group| width(&group.name) <= FIELD_WIDTH).collect();
        let cut: Vec<String> = groups.iter().zip(&name_fits).map(|(group, &fits)| {
            if fits { group.name.clone() } else { cut_text(&group.name, &width) }
        }).collect();
        let mut names: HashMap<&str, usize> = HashMap::new();
        for group in groups { *names.entry(group.name.as_str()).or_default() += 1; }
        let mut cuts: HashMap<&str, usize> = HashMap::new();
        for text in &cut { *cuts.entry(text.as_str()).or_default() += 1; }
        let mut numbered: Vec<bool> = groups.iter().enumerate().map(|(i, group)| {
            names[group.name.as_str()] > 1
                || (!name_fits[i] && cuts[cut[i].as_str()] > 1)
                || group.name == NEW
        }).collect();
        numbered.push(false);
        self.numbered = numbered;
        let texts: Vec<String> = (0..=groups.len())
            .map(|i| row_text(groups, i, self.numbered[i]))
            .collect();
        let hover: Vec<bool> = (0..=groups.len()).map(|i| {
            if i == groups.len() { width(NEW) > FIELD_WIDTH }
            else if !name_fits[i] { true }
            else if self.numbered[i] { width(&texts[i]) > FIELD_WIDTH }
            else { false }
        }).collect();
        self.texts = texts;
        self.hover = hover;
    }

    fn error(&mut self, groups: &[LabelGroup]) -> Option<(usize, &'static str)> {
        let fresh = self.error_key.as_ref().is_some_and(|key| {
            key.name == self.name && key.choice == self.choice
                && key.set_name == self.set_name && key.attempted == self.attempted
        });
        if !fresh {
            self.count_error_check();
            self.error_key = Some(ErrorKey {
                name: self.name.clone(),
                choice: self.choice,
                set_name: self.set_name.clone(),
                attempted: self.attempted,
            });
            self.cached_error = self.compute_error(groups);
        }
        self.cached_error
    }

    fn compute_error(&self, groups: &[LabelGroup]) -> Option<(usize, &'static str)> {
        let group = self.choice.and_then(|i| groups.get(i));
        let marker = group.map_or_else(|| validate_new_marker_name(&self.name),
            |g| validate_additional_name(g, &self.name));
        if let Err(error) = marker {
            if self.attempted || !self.name.is_empty() {
                return Some((0, if error == EditError::DuplicateLabel {
                    "이미 있는 이름입니다."
                } else { "마커 이름을 확인해 주세요." }));
            }
        }
        if self.choice.is_none() && self.attempted {
            return Some((1, "세트를 선택해 주세요."));
        }
        if self.fields(groups.len()) == 3 && (self.attempted || !self.set_name.is_empty()) {
            if let Err(error) = validate_additional_set_name(groups, &self.set_name) {
                return Some((2, if error == EditError::DuplicateLabel {
                    "이미 있는 이름입니다."
                } else { "세트 이름을 확인해 주세요." }));
            }
        }
        None
    }

    fn show(&mut self, ui: &mut Ui, groups: &[LabelGroup], submit: bool) -> Option<ActionSource> {
        let top = ui.min_rect().min;
        let field = |i: usize| Rect::from_min_size(top + vec2(12., 36. + 32. * i as f32), vec2(167., 24.));
        let paint = ui.painter().clone();
        let background = paint.add(egui::Shape::Noop);
        let border = (1.0_f32, Color32::from_gray(80));
        let font = row_font();
        let title = Rect::from_min_size(top + vec2(12., 7.), vec2(167., 18.));
        ui.new_child(egui::UiBuilder::new().max_rect(title).layout(egui::Layout::top_down(egui::Align::Min)))
            .label(RichText::new("Add Additional").strong().size(13.));
        let input = |ui: &mut Ui, row: usize, text: &mut String, hint: &str| {
            paint.rect_filled(field(row), 0., Color32::from_gray(26));
            ui.put(field(row), egui::TextEdit::singleline(text).font(font.clone())
                .id(ui.id().with(row)).frame(false).margin(vec2(6., 2.)).hint_text(hint))
        };
        let name = input(ui, 0, &mut self.name, "");
        if name.clicked() {
            self.focus = 0;
            self.highlight = None;
        }
        let count = self.fields(groups.len());
        let mut responses = vec![name];
        if count > 1 {
            let rect = field(1);
            let select = ui.interact(rect, ui.id().with(1_usize), egui::Sense::click());
            let label = self.choice.map_or("Select set", |i| self.texts.get(i).map_or(NEW, |text| text.as_str()));
            paint.rect_filled(rect, 0., Color32::from_gray(45));
            let p = rect.min + vec2(147., 9.);
            paint.add(egui::Shape::convex_polygon(vec![p, p + vec2(10., 0.), p + vec2(5., 6.)],
                theme::TEXT, egui::Stroke::NONE));
            paint.with_clip_rect(Rect::from_min_max(rect.min, rect.max - vec2(25., 0.)))
                .text(rect.left_center() + vec2(6., 0.), egui::Align2::LEFT_CENTER, label, font.clone(), theme::TEXT);
            let select = if self.choice.is_some_and(|i| self.hover.get(i).copied().unwrap_or(false)) {
                select.on_hover_text(label)
            } else { select };
            if select.clicked() && ui.input(|i| i.pointer.any_click()) {
                self.focus = 1;
                self.highlight = if self.highlight.is_some() { None } else { Some(self.choice.unwrap_or(0)) };
            }
            responses.push(select);
        }
        if count == 3 && self.highlight.is_none() {
            let set = input(ui, 2, &mut self.set_name, "Set name");
            if set.clicked() { self.focus = 2; }
            responses.push(set);
        }
        let error = self.error(groups);
        let mut height = 74. + (count - 1) as f32 * 32.;
        if let Some((row, message)) = error {
            if submit { self.focus = row; }
            paint.text(top + vec2(12., height - 4.), egui::Align2::LEFT_TOP, message, font, RED);
            height += 34.;
        }
        let panel = Rect::from_min_size(top, vec2(196., height));
        paint.set(background, egui::Shape::rect_filled(panel, 4., Color32::from_gray(40)));
        paint.rect_stroke(panel, 4., border);
        ui.expand_to_include_rect(panel);
        for (i, response) in responses.iter().enumerate() {
            let color = if error.is_some_and(|(row, _)| row == i) {
                RED
            } else if i == self.focus { theme::ACCENT } else { border.1 };
            paint.rect_stroke(field(i), 0., (1.0, color));
            if i == self.focus { response.request_focus(); }
        }
        if let Some(row) = self.highlight {
            self.menu(ui, groups, row, top + vec2(12., 94.));
        }
        if submit && error.is_none() {
            ui.memory_mut(|m| m.stop_text_input());
            return Some(text_source(&responses[0]));
        }
        None
    }

    fn menu(&mut self, ui: &mut Ui, groups: &[LabelGroup], current: usize, origin: Pos2) {
        let rows = groups.len() + 1;
        let list = Rect::from_min_size(origin, vec2(167., 6. + ROW_HEIGHT * rows.min(8) as f32));
        ui.expand_to_include_rect(list);
        ui.painter().rect(list, 2., Color32::from_gray(40), (1., Color32::from_gray(80)));
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink(3.)));
        body.spacing_mut().item_spacing.y = 0.;
        let mut chosen = None;
        let key = body.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Key { .. })));
        ScrollArea::vertical().max_height(list.height() - 6.).show_rows(&mut body, ROW_HEIGHT, rows, |ui, range| {
            if key {
                let row_rect = Rect::from_min_size(
                    Pos2::new(ui.max_rect().left(), ui.max_rect().top() + (current as f32 - range.start as f32) * ROW_HEIGHT),
                    vec2(ui.max_rect().width(), ROW_HEIGHT),
                );
                ui.scroll_to_rect_animation(row_rect, None, egui::style::ScrollAnimation::none());
            }
            for i in range {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), egui::Sense::click());
                if response.hovered() || current == i {
                    ui.painter().rect_filled(rect, 0., Color32::from_rgb(8, 70, 107));
                }
                let text = self.texts.get(i).map_or(NEW, |text| text.as_str());
                ui.painter().with_clip_rect(rect).text(rect.left_center() + vec2(4., 0.),
                    egui::Align2::LEFT_CENTER, text, row_font(), theme::TEXT);
                let response = if self.hover.get(i).copied().unwrap_or(false) {
                    response.on_hover_text(text)
                } else { response };
                if response.clicked() { chosen = Some(i); }
            }
        });
        if let Some(row) = chosen {
            self.select(row, groups.len());
            ui.memory_mut(|m| m.request_focus(ui.id().with(self.focus)));
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
impl TakViewerApp {
    pub(in crate::app) fn additional_error_checks(&self) -> Option<usize> {
        self.scene_marker_menu.additional.as_ref().map(|draft| draft.error_checks)
    }
}
