use crate::app::TakViewerApp;
use crate::model::action_source::{ActionSource, By, Via};
use crate::ui::action_queue::widget_source;
use crate::ui::labeling::LabelingState;
use eframe::egui::{self, menu, Button, Pos2, Response, RichText, ScrollArea, Ui};
use tak_core::edit::LabelKey;
use tak_core::tak::Uid;
use tak_core::view_data::{GroupKind, MarkerView, ViewData};

mod additional;

#[derive(Default)]
pub(in crate::app) struct Menu {
    root: menu::MenuRootManager,
    owner: Option<(usize, usize)>,
    catalog: Option<Vec<CatalogRow>>,
    pending: Option<(usize, usize, Action, ActionSource)>,
    additional: Option<additional::Draft>,
    drawn: bool,
    shot_hover: Option<Pos2>,
    shot_visible_since: Option<f64>,
}

impl Menu {
    pub(in crate::app) fn is_open(&self) -> bool {
        self.root.is_some() || self.additional.is_some()
    }
}

enum Action {
    Label(LabelKey),
    Additional(Uid, Pos2),
    Unlabel,
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Action) = |action| match action {
    Action::Label { .. } | Action::Unlabel { .. } | Action::Additional { .. } => (),
};

struct Selection {
    count: usize,
    source: Option<Uid>,
    named: bool,
    free: bool,
}

impl Selection {
    fn read(data: &ViewData, selected: &std::collections::BTreeSet<usize>) -> Self {
        let mut markers = selected.iter().filter_map(|&index| data.markers.get(index));
        let first = markers.next();
        let source = first
            .filter(|m| selected.len() == 1 && super::is_free(m, data.groups[m.group].kind))
            .map(|marker| marker.uid);
        let named = first
            .into_iter()
            .chain(markers)
            .any(|marker| label_key(marker, data.groups[marker.group].kind).is_some());
        Self {
            count: selected.len(),
            source,
            named,
            free: selected.iter().filter_map(|&i| data.markers.get(i))
                .any(|m| super::is_free(m, data.groups[m.group].kind)),
        }
    }
}

pub(in crate::app) fn label_key(marker: &MarkerView, group: GroupKind) -> Option<LabelKey> {
    if super::is_free(marker, group) {
        return None;
    }
    let (parent, slot) = marker.parent.filter(|p| *p != [0; 16]).zip(marker.slot)?;
    Some(LabelKey { parent, slot })
}

enum CatalogRow {
    /// Names of the left column, then of the right one, and how many are on the left.
    Group(String, Vec<CatalogRow>, usize),
    Label(String, LabelKey),
}

#[cfg(test)]
pub(in crate::app) fn check_columns(state: &LabelingState, data: &ViewData, expected: &[i32]) {
    let rows = label_catalog(state, data);
    let labels = rows.iter().find_map(|row| match row {
        CatalogRow::Group(_, labels, _) => Some(labels),
        _ => None,
    }).unwrap();
    assert_eq!(labels.iter().filter_map(|r| match r {
        CatalogRow::Label(_, key) => Some(key.slot),
        _ => None,
    }).collect::<Vec<_>>(), expected);
}

/// An open menu with these names in one set: `R…` on the right.
#[cfg(test)]
pub(in crate::app) fn use_names(app: &mut TakViewerApp, names: &[String]) {
    let labels = names.iter().zip(1..).map(|(name, slot)| CatalogRow::Label(name.clone(), LabelKey { parent: [90; 16], slot })).collect();
    let left = names.iter().filter(|name| !name.starts_with('R')).count();
    app.scene_marker_menu.catalog = Some(vec![CatalogRow::Group("Set".into(), labels, left)]);
}

fn label_catalog(state: &LabelingState, data: &ViewData) -> Vec<CatalogRow> {
    // Ignore display filters and coverage sort.
    let mut labels: Vec<_> = state.groups.iter().flat_map(|group| &group.labels)
        .filter_map(|row| Some((row.key?, &row.name))).collect();
    labels.sort_by_key(|(key, _)| state.inventory.get(key).copied().unwrap_or(usize::MAX));
    let mut rows = Vec::new();
    for asset in &state.assets {
        let skeleton = data.take.assets.iter().any(|a| a.uid == asset.uid);
        let mut children = Vec::new();
        for &(key, name) in labels.iter().filter(|(key, _)| key.parent == asset.uid) {
            if skeleton {
                children.push(CatalogRow::Label(name.clone(), key));
            } else {
                rows.push(CatalogRow::Label(format!("{}_{name}", asset.name), key));
            }
        }
        if !children.is_empty() {
            // The two columns of Labeling.
            let left = if let Some(columns) = state.conventional_columns(asset.uid) {
                let slots = columns.concat();
                children.sort_by_key(|row| match row {
                    CatalogRow::Label(_, key) => slots.iter().position(|&s| s == key.slot).unwrap_or(usize::MAX),
                    _ => usize::MAX,
                });
                columns[0].len().min(children.len())
            } else {
                let right = |row: &CatalogRow| matches!(row, CatalogRow::Label(name, _) if name.starts_with('R'));
                children.sort_by_key(right);
                children.iter().filter(|row| !right(row)).count()
            };
            rows.push(CatalogRow::Group(asset.name.clone(), children, left));
        }
    }
    for (key, name) in labels {
        if !state.assets.iter().any(|asset| asset.uid == key.parent) {
            rows.push(CatalogRow::Label(name.clone(), key));
        }
    }
    rows
}

const LIST_WIDTH: f32 = 200.0;
const NAME_WIDTH: f32 = 104.0;

/// `left`: the rows are names in two columns, this many of them on the left.
fn show_labels(ui: &mut Ui, rows: &[CatalogRow], left: Option<usize>) -> Option<(LabelKey, ActionSource)> {
    let gap = ui.spacing().item_spacing;
    let left = left.unwrap_or(rows.len());
    let two = left < rows.len() && left > 0;
    let lines = if two { left.max(rows.len() - left) } else { rows.len() };
    let width = if two { 2.0 * NAME_WIDTH + gap.x } else { LIST_WIDTH };
    ui.set_width(width);
    if rows.is_empty() {
        ui.label("이 파일에 붙일 라벨이 없어요.");
        return None;
    }
    let row_height = ui.spacing().interact_size.y;
    // egui moves the popup up to keep it in the window, so only the window limits its height.
    let room = ui.ctx().screen_rect().height() - egui::Frame::menu(ui.style()).total_margin().sum().y - 8.0;
    // A new popup starts 400 points high at most and keeps its size.
    ui.set_max_height(room);
    let mut area = ScrollArea::vertical().max_height(room);
    if lines as f32 * (row_height + gap.y) - gap.y > room {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        area = area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
        ui.set_width(width + ui.spacing().scroll.allocated_width());
    }
    area.show_rows(ui, row_height, lines, |ui, visible| {
        let mut label = None;
        for line in visible {
            if !two {
                label = label.or(show_label(ui, &rows[line], width, row_height));
                continue;
            }
            ui.horizontal(|ui| {
                match rows[..left].get(line) {
                    Some(row) => label = label.or(show_label(ui, row, NAME_WIDTH, row_height)),
                    None => { ui.allocate_space(egui::vec2(NAME_WIDTH, row_height)); }
                }
                if let Some(row) = rows[left..].get(line) {
                    label = label.or(show_label(ui, row, NAME_WIDTH, row_height));
                }
            });
        }
        label
    }).inner
}

fn show_label(ui: &mut Ui, row: &CatalogRow, width: f32, height: f32) -> Option<(LabelKey, ActionSource)> {
    match row {
        CatalogRow::Group(name, children, left) => {
            ui.menu_button(name, |ui| show_labels(ui, children, Some(*left))).inner.flatten()
        }
        CatalogRow::Label(name, key) => {
            let response = ui.add_sized([width, height], Button::new(name).truncate());
            let response = response.on_hover_text(name);
            let clicked = response.clicked();
            if clicked { ui.close_menu(); }
            clicked.then(|| (*key, widget_source(&response, Via::ContextMenu)))
        }
    }
}

/// Where the menu's right edge must seem to be for egui to open the label lists beside it: they
/// go to the left of the menu when both lists do not fit on its right.
fn label_menu_edge(ui: &Ui, menu: egui::Rect) -> f32 {
    let screen = ui.ctx().screen_rect();
    let gap = ui.spacing().menu_spacing;
    let frame = egui::Frame::menu(ui.style()).total_margin().sum().x;
    let names = 2.0 * NAME_WIDTH + ui.spacing().item_spacing.x + frame;
    let both = LIST_WIDTH + frame + names + 2.0 * gap;
    if menu.right() + both <= screen.right() { return menu.right(); }
    (menu.left() - LIST_WIDTH - frame - 2.0 * gap).min(screen.right() - both).max(screen.left() - gap)
}

fn marker_info(ui: &mut Ui, marker: &MarkerView, frame: i64) {
    ui.label(RichText::new(&marker.name).strong());
    if let Some(p) = marker.position(frame) {
        let mm = tak_core::view_data::capture_xyz_mm([p.x, p.y, p.z]);
        for (axis, value) in ["X", "Y", "Z"].into_iter().zip(mm) {
            ui.label(format!("{axis}  {value:.2} mm"));
        }
    } else {
        ui.label("No point at this frame");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shot {
    Menu,
    Info,
    Label,
}

#[cfg(test)]
#[test]
fn shown_10_both_marker_views_match_capture_at_half_a_hundredth_mm() {
    let mut take = crate::model::views::sample_take("point.takm", &["M"]);
    take.trajectories[0].xyz = (0..10).map(|_| [1.191625, -1.191625, 0.0]).collect();
    let data = ViewData::build(take);
    let ctx = egui::Context::default();
    let out = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            marker_info(ui, &data.markers[0], 0);
            crate::ui::panels::selected_pane(ui, &data, 0, &Default::default(), Some(0), None);
        });
    });
    let labels: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => Some(t.galley.text()),
        _ => None,
    }).collect();
    for text in ["X  1191.63 mm", "Y  -1191.63 mm", "1191.63  -1191.63  0.00"] {
        assert!(labels.contains(&text), "missing {text} in {labels:?}");
    }
}

static SHOT: std::sync::OnceLock<Shot> = std::sync::OnceLock::new();

pub(crate) fn take_probe(args: &mut Vec<String>, headless: bool) -> Result<(), &'static str> {
    let Some(i) = args.iter().position(|arg| arg == "--shot-marker-menu") else {
        return Ok(());
    };
    let shot = match args.get(i + 1).map(String::as_str) {
        Some("menu") => Shot::Menu,
        Some("info") => Shot::Info,
        Some("label") => Shot::Label,
        _ => return Err("--shot-marker-menu: use menu, info or label"),
    };
    if !headless
        || !args.iter().any(|arg| arg == "--screenshot")
        || !args.iter().any(|arg| arg == "--select")
        || args
            .iter()
            .filter(|arg| *arg == "--shot-marker-menu")
            .count()
            != 1
    {
        return Err("--shot-marker-menu requires --headless --screenshot and --select");
    }
    let _ = SHOT.set(shot);
    args.drain(i..i + 2);
    Ok(())
}

impl TakViewerApp {
    pub(in crate::app) fn draw_scene_marker_menu(
        &mut self,
        slot: usize,
        response: &Response,
        picked: Option<usize>,
    ) {
        let ctx = &response.ctx;
        let file_id = self.views[slot].file_id;
        let shot = SHOT.get().copied().filter(|_| {
            slot == self.active && self.auto.as_ref().is_some_and(|auto| auto.stage >= 6)
        });
        if picked.is_none() && shot.is_none() && self.scene_marker_menu.root.is_none() {
            return;
        }
        let blocked = self.capture.is_some()
            || self.hold.is_some()
            || self.comment_edit.is_some()
            || self.dirty_prompt.is_some()
            || self.typing(ctx)
            || ctx.memory(|m| m.any_popup_open())
            || ctx.input(|input| !input.focused || input.key_down(egui::Key::M));
        if blocked {
            self.scene_marker_menu.root = menu::MenuRootManager::default();
            return;
        }
        let mut root = std::mem::take(&mut self.scene_marker_menu.root);
        if let Some((index, pos)) = picked.zip(response.interact_pointer_pos()) {
            let source = ActionSource::user(By::Mouse, Some(Via::Scene)).scene(&response.ctx, false);
            self.log_action_from(source, "scene_marker_menu", "Opened 3D marker menu", || serde_json::json!({
                "view": slot + 1, "marker": self.views[slot].data.as_ref().and_then(|d| d.markers.get(index)).map(|m| &m.name),
            }));
            let view = &mut self.views[slot];
            if !view.selected.contains(&index) {
                view.select(index, false);
                self.remember_view_source(slot, "selection", source);
            }
            self.scene_marker_menu.owner = Some((slot, file_id));
            self.scene_marker_menu.catalog = None;
            *root = Some(menu::MenuRoot::new(pos, response.id));
        } else if root.is_none() && shot.is_some() {
            let view = &self.views[slot];
            let marker = view
                .primary
                .and_then(|i| view.data.as_ref()?.markers.get(i));
            let pos = marker
                .and_then(|marker| {
                    view.cam
                        .view(view.scene_rect)
                        .project(marker.position(view.pb.frame)?)
                        .map(|p| p.0)
                })
                .filter(|p| view.scene_rect.contains(*p));
            if let Some(pos) = pos {
                *root = Some(menu::MenuRoot::new(pos, response.id));
                self.scene_marker_menu.owner = Some((slot, file_id));
            } else {
                self.fail_scene_menu_shot(ctx, "select a point visible in the active 3D view");
            }
        } else if self.scene_marker_menu.owner == Some((slot, file_id)) {
            if response.secondary_clicked() {
                root = menu::MenuRootManager::default();
            } else {
                menu::MenuRoot::context_click_interaction(response, &mut root);
            }
        }
        if root.is_none() || self.scene_marker_menu.owner != Some((slot, file_id)) {
            self.scene_marker_menu.root = root;
            return;
        }

        let view = &self.views[slot];
        let data = view.data.as_ref().unwrap().clone();
        let selection = Selection::read(&data, &view.selected);
        let primary = view.primary.filter(|index| view.selected.contains(index));
        let frame = view.pb.frame;
        let labeling = &self.marker_ui[slot].labeling;
        let can_edit = (labeling.backward || labeling.forward)
            && (!self.no_persist || shot.is_some())
            && view.edit_document.is_some()
            && view.edit_refresh.is_none()
            && view.loading.is_none()
            && view.remote_loading.is_none()
            && view.waiting_shared_path().is_none()
            && view.analog_rx.is_none()
            && !data.analog_pending
            && !self.marker_job_running(slot)
            && !self.remote_saving(slot);
        let mut catalog = self.scene_marker_menu.catalog.take();
        let state = root.as_ref().map(|root| root.menu_state.clone());
        root.show(response, |ui| {
            self.scene_marker_menu.drawn = true;
            ui.label(RichText::new(format!("Selected Markers ({})", selection.count)).strong());
            ui.separator();
            let info = ui
                .add_enabled_ui(primary.is_some(), |ui| {
                    ui.menu_button("Marker Info", |ui| {
                        let view = &self.views[slot];
                        ScrollArea::vertical().max_height(350.0).show(ui, |ui| {
                            for index in view.ordered_selection() {
                                if let Some(marker) = data.markers.get(index) {
                                    marker_info(ui, marker, frame);
                                }
                            }
                            if let Some(value) = view.measurement(true) {
                                ui.label(format!("{}  {}", value.name(), value.text()));
                            }
                        });
                    })
                })
                .inner;
            if info.inner.is_some() {
                self.log_notice("marker_info", Some("Marker Info"));
            } else {
                self.log_notice("marker_info", None);
            }
            let can_label = can_edit && !self.labeling_reorder;
            if let Some(state) = &state {
                // egui places a submenu by this edge and sets it again after drawing.
                let mut state = state.write();
                state.rect.max.x = label_menu_edge(ui, state.rect);
            }
            let label = ui
                .add_enabled_ui(can_label && selection.source.is_some(), |ui| {
                    ui.menu_button("Label Marker", |ui| {
                        if !can_label || selection.source.is_none() {
                            ui.close_menu();
                            return None;
                        }
                        let rows = catalog.get_or_insert_with(|| {
                            self.refresh_marker_ui(slot);
                            label_catalog(&self.marker_ui[slot].labeling, &data)
                        });
                        show_labels(ui, rows, None)
                    })
                })
                .inner;

            if self.labeling_reorder {
                // Not a hover text: the open Marker Info submenu beside it would keep that hidden.
                ui.add(egui::Label::new(RichText::new(crate::ui::labeling::LABEL_REORDER).size(11.0)
                    .color(crate::ui::theme::TEXT_DIM)).extend());
            }

            let mut additional = None;
            if selection.free {
                let blocked = if self.labeling_reorder {
                    Some(crate::ui::labeling::LABEL_REORDER)
                } else {
                    (!can_edit).then_some("지금은 마커를 편집할 수 없어요.")
                };
                let add = crate::ui::labeling::additional_button(
                    ui, selection.count != 1, data.take.label_groups_unread, blocked,
                );
                if let Some(uid) = selection.source.filter(|_| add.clicked()) {
                    let anchor = ui.min_rect().min;
                    additional = Some((Action::Additional(uid, anchor), widget_source(&add, Via::ContextMenu)));
                }
            }
            let action = if let Some((key, source)) = label.inner.flatten() {
                Some((Action::Label(key), source))
            } else {
                let response = ui.add_enabled(can_edit && selection.named, Button::new("Unlabel Marker(s)"));
                additional.or_else(|| response.clicked().then(|| (Action::Unlabel, widget_source(&response, Via::ContextMenu))))
            };
            if let Some((action, source)) = action {
                self.scene_marker_menu.pending = Some((slot, file_id, action, source));
                ui.close_menu();
            }

            let shot_ready = match shot {
                Some(Shot::Info) => info.inner.is_some(),
                Some(Shot::Label) => label.inner.is_some(),
                Some(Shot::Menu) => true,
                None => false,
            };
            if shot_ready {
                self.scene_marker_menu
                    .shot_visible_since
                    .get_or_insert_with(|| ctx.input(|input| input.time));
            } else {
                self.scene_marker_menu.shot_visible_since = None;
            }
            self.scene_marker_menu.shot_hover = match shot {
                Some(Shot::Info) if !shot_ready => Some(info.response.rect.center()),
                Some(Shot::Label) if !shot_ready && can_edit && selection.source.is_some() => {
                    Some(label.response.rect.center())
                }
                Some(Shot::Label) if !can_edit || selection.source.is_none() => {
                    self.fail_scene_menu_shot(
                        ctx,
                        "Label Marker needs one selected free point and a ready file",
                    );
                    None
                }
                _ => None,
            };
        });
        self.scene_marker_menu.catalog = catalog;
        self.scene_marker_menu.root = root;
    }

    pub(in crate::app) fn apply_scene_marker_menu(&mut self, ctx: &egui::Context) {
        self.draw_additional(ctx);
        if !std::mem::take(&mut self.scene_marker_menu.drawn) || !self.scene_marker_menu.is_open() {
            self.scene_marker_menu.root = menu::MenuRootManager::default();
            self.scene_marker_menu.catalog = None;
        }
        if let Some((slot, file_id, action, source)) = self.scene_marker_menu.pending.take() {
            if self.views[slot].file_id != file_id || self.dirty_prompt.is_some() {
                return;
            }
            self.with_source(source, |app| {
                app.log_menu("3D marker", match action {
                    Action::Label(..) => "Label Marker",
                    Action::Additional(..) => "Add Additional…",
                    Action::Unlabel => "Unlabel Marker(s)",
                });
                match action {
                    Action::Label(key) => app.labeling_action(ctx, slot, crate::ui::labeling::LabelingAction::LabelMarker(key)),
                    Action::Additional(uid, anchor) => {
                        app.begin_additional(slot, uid, anchor);
                        ctx.request_repaint();
                    }
                    Action::Unlabel => app.unlabel_selected(ctx, slot),
                }
            });
        }
    }

    pub(in crate::app) fn wait_for_scene_menu_shot(&self, ctx: &egui::Context) -> bool {
        // The real egui Areas size on their first frame and then fade in.
        if SHOT.get().is_some()
            && self
                .scene_marker_menu
                .shot_visible_since
                .is_none_or(|since| {
                    ctx.input(|input| input.time)
                        < since + 2.0 * f64::from(ctx.style().animation_time)
                })
        {
            ctx.request_repaint();
            return true;
        }
        false
    }

    pub(crate) fn scene_menu_shot_hover(&self) -> Option<Pos2> {
        self.scene_marker_menu.shot_hover
    }

    fn fail_scene_menu_shot(&mut self, ctx: &egui::Context, message: &str) {
        eprintln!("--shot-marker-menu: {message}");
        self.failed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[cfg(test)]
mod tests;
