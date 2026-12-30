//! Controls beside the cells: toolbar, shape menu, list of what the file has, filter box.
use super::content::{device_title, display_badge};
use super::filter;
use crate::ui::action_queue::{ui_action_from, view_source, widget_source, text_source};
use crate::model::action_source::{Via, By, ActionSource};
use super::{
    Edit, FilterBox, Out, Pane, Payload, Preset, State, AUTO_DIR, AXES, BADGE_BG, BUTTON_BG, TOOL_GAP,
};
use crate::ui::{
    graph,
    graph_float::{LaneSet, PLATE_LANES},
    key_focus::{self, Target},
    panels::{self, Action},
    theme,
};
use crate::{
    body_curves::Source,
    device_filter::{self, Display, SharedFilters},
    graph_cells::{self as model, Axes, Cell, CopView, Joint, Layout, Open, Side},
    model::plates,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, Ui,
};
use std::{collections::HashSet, sync::Arc};

/// Holds a whole Band-pass row with its ×.
const FILTER_W: f32 = 356.0;
const ROW_H: f32 = 17.0;
/// A list narrower than this has smaller plate buttons.
const NARROW_LIST_W: f32 = 220.0;
/// Column of the ticks, and a `COP` button.
const TICK_W: f32 = 15.0;
const COP_W: f32 = 22.0;
/// `Fx` … `Fz` of a plate in a list that is not narrow.
const LETTER_W: f32 = 18.0;

// ───────────────────────────── Toolbar ─────────────────────────────

fn text_color(ui: &Ui) -> Color32 {
    ui.visuals().widgets.inactive.fg_stroke.color
}

/// Cells of a shape, small.
fn shape_icon(painter: &egui::Painter, rect: Rect, rows: usize, cols: usize, color: Color32) {
    let gap = if rows.max(cols) > 2 { 1.0 } else { 1.5 };
    let size = vec2((rect.width() - gap * (cols - 1) as f32) / cols as f32, (rect.height() - gap * (rows - 1) as f32) / rows as f32);
    for row in 0..rows {
        for col in 0..cols {
            let min = rect.min + vec2(col as f32 * (size.x + gap), row as f32 * (size.y + gap));
            painter.rect_filled(Rect::from_min_size(min, size), 0.0, color);
        }
    }
}

pub(super) fn toolbar(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.toolbar"));
    let row = ui.horizontal(|ui| {
        let open = st.list_open;
        let arrow = ui.add(egui::Button::new(if open { "◀" } else { "▶" }).small().min_size(vec2(20.0, 18.0)))
            .on_hover_text(if open { "Close the list" } else { "Markers, body, force plates and EMG to show" });
        if arrow.clicked() { out.action_source = Some(widget_source(&arrow, Via::Button)); *edit = Some(Edit::List(!open)); }
        shape_button(ui, st, p, layout, edit, out);
        // The rest from the right; what has no room goes to the menu, the right one first.
        let lockable = layout.cells.iter().flatten().any(|c| matches!(c, Cell::Selected { .. } | Cell::Combined));
        let zoomed = st.zoomed();
        let scales = || serde_json::json!(st.zoom_scales().iter().zip(&layout.cells).filter_map(|(scales, cell)| cell.as_ref().map(|_| scales)).collect::<Vec<_>>());
        let names = ["Float Graph", "Zoom Fit", "Auto Extents", "Lock Selection"];
        let mut auto = false;
        let mut item = |ui: &mut Ui, i: usize, via: Via| {
            let response = match i {
                0 => panels::over_3d_button(ui),
                1 => graph::conveniences::fit_button(ui, p.range.is_some(), via),
                2 => graph::conveniences::auto_button(ui, zoomed, scales, via),
                _ => graph::conveniences::lock_button(ui, p.locked, lockable && !p.graphed.0.is_empty()),
            };
            if response.clicked() {
                let source = widget_source(&response, via);
                out.action_source = Some(source);
                match i {
                    0 => out.action = Some(Action::GraphOver3d),
                    1 => { out.fit = true; view_source(ui.ctx(), p.slot, "graph_time", None, source); }
                    2 => { auto = true; view_source(ui.ctx(), p.slot, "graph_value", None, source); }
                    _ => out.toggle_lock = true,
                }
                ui.close_menu();
            }
        };
        let pad = 2.0 * ui.spacing().button_padding.x;
        let font = egui::TextStyle::Small.resolve(ui.style());
        let width = |name: &str| ui.painter().layout_no_wrap(name.to_owned(), if name == names[0] { font.clone() } else { egui::TextStyle::Body.resolve(ui.style()) }, Color32::WHITE).size().x + pad + TOOL_GAP;
        let widths = names.map(width);
        let room = ui.available_width();
        let fit = if widths.iter().sum::<f32>() <= room { names.len() } else {
            (0..names.len()).rev().find(|&n| widths[..n].iter().sum::<f32>() + 30.0 <= room).unwrap_or(0)
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if fit < names.len() {
                ui.menu_button("···", |ui| for i in fit..names.len() { item(ui, i, Via::Menu); });
            }
            for i in (0..fit).rev() { item(ui, i, Via::Button); }
        });
        auto
    });
    if row.inner { st.reset_zoom(); }
}

fn shape_button(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) {
    let id = Id::new(("graph_shape_menu", p.slot));
    st.menus.push(id);
    if matches!(st.open, Some(Open::Shape | Open::Save)) {
        ui.memory_mut(|m| m.open_popup(id));
        if st.open == Some(Open::Save) { st.save_name = Some("Heel TA".into()); }
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    let text = format!("{}×{}", layout.rows, layout.cols);
    let color = if open { Color32::WHITE } else { text_color(ui) };
    let galley = ui.painter().layout_no_wrap(text, egui::TextStyle::Body.resolve(ui.style()), color);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 18.0), Sense::click());
    let response = response.on_hover_text("Rows × columns, ready and saved layouts");
    let fill = if open { theme::ACTIVE_VIEW } else { ui.style().interact(&response).weak_bg_fill };
    ui.painter().rect_filled(rect, 2.0, fill);
    shape_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(12.0, 11.0)), layout.rows, layout.cols, color);
    ui.painter().galley(pos2(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0), galley, color);
    theme::triangle(ui.painter(), pos2(rect.right() - 8.0, rect.center().y), theme::Arrow::Down, color);
    if response.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
    let shown = egui::popup::popup_below_widget(ui, id, &response, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        shape_menu(ui, st, p, layout, edit, out)
    });
    match shown {
        Some(true) => ui.memory_mut(|m| m.close_popup()),
        Some(false) => {}
        None => st.save_name = None,
    }
}

/// Returns whether something was chosen: the menu closes.
fn shape_menu(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) -> bool {
    const CELL: egui::Vec2 = vec2(21.0, 15.0);
    const STEP: egui::Vec2 = vec2(25.0, 18.0);
    ui.set_width(150.0);
    let mut chosen = false;
    let (area, _) = ui.allocate_exact_size(STEP * model::SIDE as f32, Sense::hover());
    let square = |row: usize, col: usize| Rect::from_min_size(area.min + vec2(col as f32 * STEP.x, row as f32 * STEP.y), CELL);
    let mut pointed = None;
    for row in 0..model::SIDE {
        for col in 0..model::SIDE {
            let response = ui.interact(square(row, col).expand2((STEP - CELL) / 2.0), ui.id().with(("shape", row, col)), Sense::click());
            if response.hovered() { pointed = Some((row + 1, col + 1)); }
            if response.clicked() {
                out.action_source = Some(widget_source(&response, Via::Menu));
                *edit = Some(Edit::Reshape(row + 1, col + 1));
                chosen = true;
            }
        }
    }
    let (rows, cols) = pointed.unwrap_or((layout.rows, layout.cols));
    for row in 0..model::SIDE {
        for col in 0..model::SIDE {
            let on = row < rows && col < cols;
            ui.painter().rect_filled(square(row, col), 2.0, if on { theme::ACTIVE_VIEW } else { BUTTON_BG });
        }
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    ui.label(RichText::new(format!("{rows} row{} × {cols} column{}", s(rows), s(cols))).size(11.0));
    ui.separator();
    let devices = &p.data.devices;
    let plates = devices.iter().any(|d| d.plate.is_some() && !d.channels.is_empty());
    let other = devices.iter().position(|d| d.plate.is_none() && !d.channels.is_empty());
    let mut ready = |ui: &mut Ui, on: bool, name: &str, make: &dyn Fn() -> Option<Edit>| {
        let choice = ui.add_enabled(on, egui::SelectableLabel::new(false, name));
        if choice.clicked() {
            out.action_source = Some(widget_source(&choice, Via::Menu));
            *edit = make();
            chosen = true;
        }
    };
    ready(ui, true, "Channels", &|| Some(Edit::Load(Layout::channels())));
    ready(ui, true, "Combined", &|| Some(Edit::Load(Layout::stacked(vec![Cell::Combined]))));
    ready(ui, true, "Tracks", &|| Some(Edit::Load(Layout::stacked(vec![Cell::Tracks]))));
    ready(ui, plates, "Force plates", &|| Some(Edit::Load(Layout::plates(p.data))));
    ready(ui, other.is_some(), "EMG", &|| other.map(Edit::Fill));
    ui.separator();
    for (i, preset) in (p.presets)().iter().enumerate() {
        let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
        let cross = Rect::from_min_max(pos2(row.right() - 18.0, row.top()), row.max);
        let delete = ui.interact(cross, ui.id().with(("delete_layout", i)), Sense::click()).on_hover_text("Delete this layout");
        if response.hovered() || delete.hovered() { ui.painter().rect_filled(row, 2.0, BADGE_BG); }
        let name = elided(ui.painter(), &[(preset.name.clone(), text_color(ui))], 11.0 + 1.5, row.width() - 24.0);
        ui.painter().galley(pos2(row.left() + 4.0, row.center().y - name.size().y / 2.0), name, theme::TEXT);
        ui.painter().text(cross.center(), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), if delete.hovered() { theme::TEXT } else { theme::TEXT_DIM });
        if delete.clicked() {
            out.action_source = Some(widget_source(&delete, Via::Button));
            out.preset = Some(Preset::Delete(i));
        } else if response.clicked() {
            out.action_source = Some(widget_source(&response, Via::Menu));
            *edit = Some(Edit::Load(preset.loaded(p.data)));
            chosen = true;
        }
    }
    if ui.add_enabled(st.save_name.is_none(), egui::SelectableLabel::new(false, "+ Save layout")).clicked() {
        st.save_name = Some(String::new());
        st.focus_name = true;
    }
    if let Some(name) = &mut st.save_name {
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(88.0).char_limit(64));
            if std::mem::take(&mut st.focus_name) { field.request_focus(); }
            let named = !name.trim().is_empty();
            let save = ui.add_enabled(named, egui::Button::new("Save").fill(theme::ACTIVE_VIEW));
            if named && (save.clicked() || field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                out.action_source = Some(if save.clicked() { widget_source(&save, Via::Button) } else { text_source(&field) });
                let mut layout = layout.clone();
                layout.name = name.trim().to_owned();
                out.preset = Some(Preset::Save(layout.remembered(p.data, st.front)));
                chosen = true;
            }
        });
    }
    // A click in the menu leaves the keys with GRAPH.
    key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
    chosen
}

// ───────────────────────────── List ─────────────────────────────

/// Colored texts on one line, cut with `…` at `width`.
pub(super) fn elided(painter: &egui::Painter, parts: &[(String, Color32)], size: f32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in parts {
        job.append(text, 0.0, egui::TextFormat::simple(FontId::proportional(size), *color));
    }
    painter.layout_job(theme::one_line(job, width.max(1.0)))
}

/// As many whole words of a name as fit: the number before a plate's name tells it from the others.
/// All of it when not even one does.
fn whole_words<'a>(painter: &egui::Painter, name: &'a str, width: f32) -> &'a str {
    let fits = |text: &str| elided(painter, &[(text.to_owned(), theme::TEXT)], 11.0, f32::INFINITY).size().x <= width;
    std::iter::successors(Some(name), |text| text.rsplit_once(' ').map(|(head, _)| head)).find(|text| fits(text)).unwrap_or(name)
}

/// Rows of the list, drawn by hand so a row of 190 pt holds a name and four buttons.
struct Rows<'a, 'b> {
    ui: &'a mut Ui,
    layout: &'b Layout,
    edit: &'b mut Option<Edit>,
    source: Option<ActionSource>,
    /// Lit cell under the pointer.
    outlined: Option<usize>,
    /// Color of the names, when it does not tell whether their cell is open.
    name_color: Option<Color32>,
}

/// A row being filled from the right.
struct Row {
    rect: Rect,
    right: f32,
}

impl Rows<'_, '_> {
    fn row(&mut self, id: Id) -> Row {
        let (rect, _) = self.ui.allocate_exact_size(vec2(self.ui.available_width(), ROW_H), Sense::hover());
        let hovered = self.ui.rect_contains_pointer(rect) && !self.ui.ctx().is_being_dragged(id);
        if hovered { self.ui.painter().rect_filled(rect, 2.0, theme::ROW_ALT); }
        // The list's scroll bar floats over the last points.
        Row { rect, right: rect.right() - 9.0 }
    }

    fn point(&mut self, response: &egui::Response, control: &Cell) {
        if response.hovered() { self.outlined = self.layout.lit(control).or(self.outlined); }
    }

    /// A small button at the right end of the row.
    fn button(&mut self, row: &mut Row, id: Id, text: &str, width: f32, on: Option<Color32>) -> egui::Response {
        self.button_with(row, id, text, width, on.map(|fill| (fill, Color32::WHITE)), false)
    }

    /// `on`: fill and text color of a lit one. `warn`: amber edge and letter. A lit one keeps its own
    /// fill and letter inside the edge. Same size either way.
    fn button_with(&mut self, row: &mut Row, id: Id, text: &str, width: f32, on: Option<(Color32, Color32)>, warn: bool) -> egui::Response {
        let rect = Rect::from_min_size(pos2(row.right - width, row.rect.center().y - 6.5), vec2(width, 13.0));
        row.right = rect.left() - 2.0;
        let response = self.ui.interact(rect, id, Sense::click());
        let (fill, color) = match on {
            Some(lit) => lit,
            None if response.hovered() => (Color32::from_gray(70), theme::TEXT),
            None => (Color32::from_gray(48), theme::TEXT_DIM),
        };
        if warn {
            // Boxes inside each other: the edge is one sharp point. A dark line parts it from a bright fill.
            self.ui.painter().rect_filled(rect, 2.0, theme::WARN);
            if on.is_some() { self.ui.painter().rect_filled(rect.shrink(1.0), 1.0, theme::PANEL_BG); }
            self.ui.painter().rect_filled(rect.shrink(if on.is_some() { 2.0 } else { 1.0 }), 1.0, fill);
        } else {
            self.ui.painter().rect_filled(rect, 2.0, fill);
        }
        let color = if warn && on.is_none() { theme::WARN } else { color };
        self.ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(9.5), color);
        response
    }

    /// Letter that adds or removes a one-line cell, or switches a line of `Selected`.
    fn letter(&mut self, row: &mut Row, id: Id, text: &str, width: f32, color: Color32, control: Cell) {
        self.letter_about(row, id, text, width, (color, Color32::WHITE), control, "", false);
    }

    /// `about`: what the letter stands for, said first. `warn` as in `button_with`.
    #[allow(clippy::too_many_arguments)]
    fn letter_about(&mut self, row: &mut Row, id: Id, text: &str, width: f32, lit: (Color32, Color32), control: Cell, about: &str, warn: bool) {
        let on = self.layout.lit(&control).is_some();
        let response = self.button_with(row, id, text, width, on.then_some(lit), warn).on_hover_text(match (&control, on) {
            (Cell::Selected { .. }, _) => format!("Show or hide {text}"),
            (_, on) if !about.is_empty() => format!("{about}\n{} this cell", if on { "Close" } else { "Add" }),
            (_, true) => format!("Close the {text} cell"),
            (_, false) => format!("Add a {text} cell"),
        });
        if !matches!(control, Cell::Selected { .. }) { self.point(&response, &control); }
        if response.clicked() { self.source = Some(widget_source(&response, Via::List)); *self.edit = Some(Edit::Click(control)); }
    }

    /// Box at the right end of a row. `on` = `None`: nothing to tick here.
    fn tick(&mut self, row: &mut Row, id: Id, on: Option<bool>) -> egui::Response {
        let rect = Rect::from_center_size(pos2(row.right - 6.5, row.rect.center().y), vec2(11.0, 11.0));
        row.right -= TICK_W;
        let response = self.ui.interact(rect.expand(2.0), id, if on.is_some() { Sense::click() } else { Sense::hover() });
        tick_box(self.ui.painter(), rect, on == Some(true));
        if on != Some(true) {
            let edge = if on.is_none() { 58 } else if response.hovered() { 160 } else { 106 };
            self.ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0_f32, Color32::from_gray(edge)));
        }
        response
    }

    /// The name of a row: a click adds or closes `control`, a drag carries `items` to a cell.
    fn name(&mut self, row: &Row, id: Id, left: f32, text: &str, control: Option<Cell>, items: impl FnOnce() -> Vec<Cell>) -> egui::Response {
        let on = control.as_ref().is_some_and(|c| self.layout.lit(c).is_some());
        let response = self.title(row, id, left, text, on, items);
        if let Some(control) = control {
            self.point(&response, &control);
            if response.clicked() { self.source = Some(widget_source(&response, Via::List)); *self.edit = Some(Edit::Click(control)); }
        }
        response
    }

    /// A name that carries `items` when dragged.
    fn title(&mut self, row: &Row, id: Id, left: f32, text: &str, on: bool, items: impl FnOnce() -> Vec<Cell>) -> egui::Response {
        let rect = Rect::from_min_max(pos2(row.rect.left() + left, row.rect.top()), pos2(row.right, row.rect.bottom()));
        let response = self.ui.interact(rect, id, Sense::click_and_drag());
        let color = if on { Color32::WHITE } else if response.hovered() { theme::TEXT } else { theme::TEXT_DIM.gamma_multiply(1.25) };
        let color = self.name_color.unwrap_or(color);
        let galley = elided(self.ui.painter(), &[(text.to_owned(), color)], 11.0, rect.width());
        self.ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, color);
        if response.drag_started() {
            response.dnd_set_drag_payload(Payload { label: text.to_owned(), items: items(), from: None });
        }
        response
    }

    /// ▶ / ▼ in front of a row. Returns whether it was clicked.
    fn fold(&mut self, row: &Row, id: Id, left: f32, open: bool) -> egui::Response {
        let rect = Rect::from_min_size(row.rect.min + vec2(left, 0.0), vec2(13.0, ROW_H));
        let response = self.ui.interact(rect, id, Sense::click());
        theme::triangle(self.ui.painter(), rect.center(), if open { theme::Arrow::Down } else { theme::Arrow::Right }, if response.hovered() { theme::TEXT } else { theme::TEXT_DIM });
        response
    }

    /// The filter badge of `devices`, or `Filter`, right of `left`. Clicked: where the box opens.
    fn filter(&mut self, row: &mut Row, id: Id, left: f32, badge: Option<&str>, same: bool) -> Option<(egui::Pos2, ActionSource)> {
        let text = if same { badge.unwrap_or("Filter") } else { "Mixed" };
        let galley = elided(self.ui.painter(), &[(text.to_owned(), if badge.is_some() { Color32::WHITE } else { theme::TEXT_DIM })], 9.5, (row.right - row.rect.left() - left - 6.0).max(24.0));
        let rect = Rect::from_min_size(pos2(row.right - galley.size().x - 6.0, row.rect.center().y - 7.0), vec2(galley.size().x + 6.0, 14.0));
        row.right = rect.left() - 3.0;
        let response = self.ui.interact(rect, id, Sense::click()).on_hover_text(match badge { Some(badge) => format!("{badge} · Filter these signals"), None => "Filter these signals".into() });
        if badge.is_some() { self.ui.painter().rect_filled(rect, 2.0, BADGE_BG); }
        else if response.hovered() { self.ui.painter().rect_filled(rect, 2.0, BUTTON_BG); }
        self.ui.painter().galley(rect.min + vec2(3.0, (rect.height() - galley.size().y) / 2.0), galley, theme::TEXT);
        response.clicked().then(|| (rect.left_bottom(), widget_source(&response, Via::Button)))
    }

    fn checkbox(&mut self, id: Id, left: f32, text: &str, control: Cell) -> egui::Response {
        let row = self.row(id);
        let on = self.layout.lit(&control).is_some();
        let tick = Rect::from_center_size(pos2(row.rect.left() + left + 6.0, row.rect.center().y), vec2(11.0, 11.0));
        tick_box(self.ui.painter(), tick, on);
        let items = vec![control.clone()];
        // The box is part of the name's click area.
        let whole = Row { rect: row.rect.with_min_x(row.rect.left()), right: row.right };
        let square = self.ui.interact(Rect::from_min_max(pos2(row.rect.left(), row.rect.top()), pos2(tick.right() + 4.0, row.rect.bottom())), id.with("tick"), Sense::click());
        self.point(&square, &control);
        if square.clicked() { self.source = Some(widget_source(&square, Via::List)); *self.edit = Some(Edit::Click(control.clone())); }
        self.name(&whole, id, left + 17.0, text, Some(control), || items)
    }
}

fn tick_box(painter: &egui::Painter, rect: Rect, on: bool) {
    painter.rect_filled(rect, 2.0, if on { theme::ACTIVE_VIEW } else { BUTTON_BG });
    if on {
        let c = rect.center();
        painter.add(egui::Shape::line(vec![c + vec2(-3.0, 0.0), c + vec2(-1.0, 2.5), c + vec2(3.5, -2.5)], Stroke::new(1.5_f32, Color32::WHITE)));
    }
}

fn display_of(filters: &SharedFilters, di: usize) -> Display {
    filters.lock().unwrap().devices.get(&di).map(|f| f.display()).unwrap_or_default()
}

/// Returns the lit cell under the pointer.
pub(super) fn list(ui: &mut Ui, st: &mut State, p: &Pane<'_>, layout: &Layout, edit: &mut Option<Edit>, out: &mut Out) -> Option<usize> {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.list"));
    let data = p.data;
    ui.spacing_mut().item_spacing.y = 0.0;
    let list = egui::ScrollArea::vertical().id_salt(("graph_list", p.file_id)).auto_shrink([false, false]).show(ui, |ui| {
        let base = ui.id().with("graph_rows");
        let mut rows = Rows { ui, layout, edit, outlined: None, source: None, name_color: None };

        if header(&mut rows, st, base, 0, "Markers", None).0 {
            let marker_row = |rows: &mut Rows<'_, '_>, key: usize, name: &str, cell: &dyn Fn(Axes) -> Cell| {
                let id = base.with(("marker", key));
                let mut row = rows.row(id);
                for (k, (letter, color)) in AXES.into_iter().enumerate().rev() {
                    rows.letter(&mut row, id.with(k), letter, 17.0, color, cell(Axes::only(k)));
                }
                rows.name(&row, id, 16.0, name, Some(cell(Axes::default())), || vec![cell(Axes::default())])
            };
            marker_row(&mut rows, 0, "Selected", &|axes| Cell::Selected { axes }).on_hover_text("Follows the selected markers");
            // Selected markers, then those that only a cell still shows, so every lit row is here.
            let mut offered = p.offered.clone();
            for cell in layout.cells.iter().flatten() {
                if let Some(marker) = st.lookup.find(data, p.file_id, cell).filter(|m| !offered.contains(m)) { offered.push(marker); }
            }
            for marker in offered {
                marker_row(&mut rows, marker + 1, &data.markers[marker].name, &|axes| model::marker_cell(data, marker, axes).unwrap());
            }
            for (key, name, cell) in [("combined", "Combined", Cell::Combined), ("tracks", "Tracks", Cell::Tracks)] {
                let id = base.with(key);
                let row = rows.row(id);
                let items = vec![cell.clone()];
                rows.name(&row, id, 16.0, name, Some(cell), || items);
            }
        }

        body_rows(&mut rows, st, p, base, out);

        let plates: Vec<_> = (0..data.devices.len()).filter(|&di| data.devices[di].plate.is_some() && !data.devices[di].channels.is_empty()).collect();
        let others: Vec<_> = (0..data.devices.len()).filter(|&di| data.devices[di].plate.is_none() && !data.devices[di].channels.is_empty()).collect();
        if data.analog_pending {
            rows.ui.label(RichText::new("Loading force plates…").small().weak());
        }
        if !plates.is_empty() {
            let (open, mut row) = header(&mut rows, st, base, 1, "Force plates", None);
            // Two plates that can be added up make the column.
            let usable = plates::usable(data);
            let combines = usable.len() > 1;
            let narrow = row.rect.width() < NARROW_LIST_W;
            let (letter_w, over_w) = if narrow { (17.0, 17.0) } else { (LETTER_W, 19.0) };
            if combines {
                let word = elided(rows.ui.painter(), &[("Combine".to_owned(), theme::TEXT_DIM)], 9.5, f32::INFINITY);
                let at = pos2(row.right - word.size().x, row.rect.center().y - word.size().y / 2.0);
                rows.ui.painter().galley(at, word, theme::TEXT_DIM);
                row.right = at.x - 2.0;
            }
            filter_button(&mut rows, &mut row, st, p, base.with("plate_filter"), &plates);
            for &di in plates.iter().filter(|_| open) {
                let device = &data.devices[di];
                let id = base.with(("device", di));
                let mut row = rows.row(id);
                let unfolded = st.expanded.contains(&di);
                if combines {
                    let on = usable.contains(&di).then(|| p.ticks.contains(&device.title));
                    let tick = rows.tick(&mut row, id.with("combine"), on)
                        .on_hover_text(if on.is_some() { "Add up this force plate with the other ticked ones" } else { plates::refusal(data, di).unwrap_or_default() });
                    if let Some(on) = on.filter(|_| tick.clicked()) {
                        let source = widget_source(&tick, Via::List);
                        ui_action_from(rows.ui.ctx(), source, "graph_combine", "Changed combined force plates",
                            || serde_json::json!({"device":di, "enabled":!on}));
                        out.action_source = Some(source);
                        out.combine = Some((device.title.clone(), !on));
                    }
                }
                let cop = Cell::Cop { device: Some(device.title.clone()), view: CopView::Time };
                if cop.fits(data) { rows.letter(&mut row, id.with("cop"), "COP", COP_W, theme::ACTIVE_VIEW, cop); }
                for ci in (0..device.channels.len().min(3)).rev() {
                    let (letter, color) = PLATE_LANES[ci];
                    if let Some(cell) = model::channel(data, di, ci) { rows.letter(&mut row, id.with(ci), letter, letter_w, color, cell); }
                }
                if let Some(plate) = device.plate {
                    let chosen = p.chosen_plate == Some(plate);
                    let plate_button = rows.button(&mut row, id.with("3d"), "3D", over_w, chosen.then_some(theme::ACTIVE_VIEW)).on_hover_text("Graph over the 3D view");
                    if plate_button.clicked() {
                        out.action_source = Some(widget_source(&plate_button, Via::Button));
                        out.action = Some(Action::ChoosePlate(plate));
                    }
                }
                toggle(&mut st.expanded, di, &rows.fold(&row, id.with("fold"), 4.0, unfolded));
                // Its number on the floor.
                let mut left = 18.0;
                if let Some(plate) = plates::plate(data, di) {
                    let bold = FontId::new(11.0, theme::title_family(rows.ui.ctx()));
                    let number = rows.ui.painter().layout_no_wrap(plate.number.to_string(), bold, Color32::WHITE);
                    let width = number.size().x;
                    rows.ui.painter().galley(pos2(row.rect.left() + left, row.rect.center().y - number.size().y / 2.0), number, Color32::WHITE);
                    left += width + 4.0;
                }
                let title = device_title(data, di);
                let short = whole_words(rows.ui.painter(), &title, row.right - row.rect.left() - left);
                let name = rows.name(&row, id, left, short, model::items(data, di).into_iter().next(), || model::items(data, di));
                if short.len() < title.len() { name.on_hover_text(&title); }
                if unfolded {
                    let id = id.with("filter");
                    let mut row = rows.row(id);
                    filter_button(&mut rows, &mut row, st, p, id, &[di]);
                    for ci in 3..device.channels.len() {
                        let name = if ci < 6 { PLATE_LANES[ci].0 } else { model::display_name(p.names, data, di, ci) };
                        if let Some(cell) = model::channel(data, di, ci) { rows.checkbox(base.with(("channel", di, ci)), 18.0, name, cell); }
                    }
                }
            }
        }
        if !plates.is_empty() && !st.closed_groups[1] { combined_row(&mut rows, p, base.with("combined_plates")); }
        if !others.is_empty() {
            let one = (others.len() == 1).then(|| others[0]);
            // One device has no row of its own: its title carries all its channels.
            let all = one.map(|di| move || model::items(data, di));
            let (open, mut row) = header(&mut rows, st, base, 2, "EMG", all.as_ref().map(|items| items as &dyn Fn() -> Vec<Cell>));
            filter_button(&mut rows, &mut row, st, p, base.with("emg_filter"), &others);
            if let Some(di) = one { fill_channels(&mut rows, base, row.rect.left() + 48.0, row.rect, di); }
            for &di in others.iter().filter(|_| open) {
                let id = base.with(("device", di));
                if one.is_none() {
                    let mut row = rows.row(id);
                    row.right -= 48.0;
                    let left = row.right + 2.0;
                    fill_channels(&mut rows, id, left, row.rect, di);
                    let unfolded = st.expanded.contains(&di);
                    toggle(&mut st.expanded, di, &rows.fold(&row, id.with("fold"), 4.0, unfolded));
                    toggle(&mut st.expanded, di, &rows.name(&row, id, 18.0, &device_title(data, di), None, || model::items(data, di)));
                    if !unfolded { continue; }
                    let id = id.with("filter");
                    let mut row = rows.row(id);
                    filter_button(&mut rows, &mut row, st, p, id, &[di]);
                }
                for ci in 0..data.devices[di].channels.len() {
                    if let Some(cell) = model::channel(data, di, ci) {
                        rows.checkbox(base.with(("channel", di, ci)), 16.0, model::display_name(p.names, data, di, ci), cell).on_hover_text(format!("ch {ci}"));
                    }
                }
            }
        }
        if rows.source.is_some() { out.action_source = rows.source; }
        rows.outlined
    });
    if p.recording {
        if st.list_scroll != list.state.offset.y {
            view_source(ui.ctx(), p.slot, "graph_scroll", None, ActionSource::user(By::Mouse, Some(Via::Graph)));
        }
        st.list_scroll = list.state.offset.y;
    }
    list.inner
}

/// The ticked plates together, or what is missing for that. Its buttons lie under those of the plates.
fn combined_row(rows: &mut Rows<'_, '_>, p: &Pane<'_>, id: Id) {
    let ticked = plates::ticked(p.data, p.ticks);
    if ticked.is_empty() || plates::usable(p.data).len() < 2 { return; }
    let mut row = rows.row(id);
    let narrow = row.rect.width() < NARROW_LIST_W;
    let left = if narrow { 8.0 } else { 17.0 };
    if ticked.len() == 1 {
        let words = elided(rows.ui.painter(), &[("Choose one more plate".to_owned(), theme::TEXT_DIM)], 11.0, row.right - row.rect.left() - left);
        rows.ui.painter().galley(pos2(row.rect.left() + left, row.rect.center().y - words.size().y / 2.0), words, theme::TEXT_DIM);
        return;
    }
    row.right -= TICK_W;
    rows.letter(&mut row, id.with("cop"), "COP", COP_W, theme::ACTIVE_VIEW, Cell::Cop { device: None, view: CopView::Time });
    for (ci, &(letter, color)) in PLATE_LANES.iter().enumerate().take(3).rev() {
        rows.letter(&mut row, id.with(ci), letter, if narrow { 17.0 } else { LETTER_W }, color, Cell::PlateSum { lanes: LaneSet::only(ci) });
    }
    let whole = Cell::PlateSum { lanes: LaneSet::first(3) };
    rows.name_color = Some(theme::PLATE_SUM_TEXT);
    rows.name(&row, id, left, &format!("Combined {}", plates::numbers(p.data, &ticked)), Some(whole.clone()), || vec![whole]);
    rows.name_color = None;
}

/// `auto dir` of the COM cell, at the right end of `row`. Blue like its tag in the cell while on.
fn auto_dir_button(rows: &mut Rows<'_, '_>, row: &mut Row, id: Id, on: bool, out: &mut Out) {
    let response = rows.button(row, id, AUTO_DIR, 40.0, on.then_some(BADGE_BG));
    let response = response.on_hover_text("Center of Mass follows the walking direction.\nWalk both ways: AP plus = forward, ML plus = one side of the body. Gray = turning.\nOne way only: nothing is turned.");
    if response.clicked() {
        let source = widget_source(&response, Via::Button);
        ui_action_from(rows.ui.ctx(), source, "graph_auto_dir", "Changed automatic direction",
            || serde_json::json!({"enabled":!on}));
        out.action_source = Some(source);
        out.auto_dir = Some(!on);
    }
}

/// Values computed from the markers: center of mass, then the joint angles.
fn body_rows(rows: &mut Rows<'_, '_>, st: &mut State, p: &Pane<'_>, base: Id, out: &mut Out) {
    let (open, mut head) = header(rows, st, base, 3, "Body", None);
    auto_dir_button(rows, &mut head, base.with("auto_dir"), p.auto_dir, out);
    // `Fill grid` gives way in a narrow list.
    let left = head.rect.left() + 48.0;
    let fits = [("Fill grid", 44.0), ("Fill", 20.0)].into_iter().find(|(_, width)| left + width <= head.right);
    if let Some((text, width)) = fits {
        let fill = rows.button(&mut Row { rect: head.rect, right: left + width }, base.with("body").with("fill"), text, width, None);
        let fill = fill.on_hover_text("All cells become the six joint angles");
        if fill.clicked() { rows.source = Some(widget_source(&fill, Via::Button)); *rows.edit = Some(Edit::FillJoints); }
    }
    if !open { return; }
    // Its lanes have their names once the result is there.
    let named = if let Source::Ready(curves) = p.com { Some(&**curves) } else { None };
    let front = named.and_then(|curves| curves.front);
    let lanes = named.map_or([0, 1, 2].map(|k| (AXES[k].0, k, "")), |curves| curves.lanes.each_ref().map(|l| (l.letter, l.axis, l.about)));
    let id = base.with("com");
    let mut row = rows.row(id);
    for (letter, axis, about) in lanes.into_iter().rev() {
        let width = if front.is_some() { 19.0 } else { 17.0 };
        rows.letter_about(&mut row, id.with(axis), letter, width, (AXES[axis].1, Color32::WHITE), Cell::com(Axes::only(axis), front), about, false);
    }
    let whole = Cell::com(Axes::default(), None);
    rows.name(&row, id, 16.0, model::COM, Some(whole.clone()), || vec![whole]);
    for joint in Joint::ALL {
        let id = base.with(("joint", joint.name()));
        let mut row = rows.row(id);
        let sides = joint.sides();
        for (side, color) in Side::ALL.into_iter().zip(theme::SIDE_COLORS).rev() {
            let missing = p.missing.map_or(&[][..], |missing| missing[side as usize][joint as usize].at(p.frame));
            let mut about = model::joint_about(joint, side);
            if !missing.is_empty() {
                about = format!("{} · Frame {} · Missing {}\n{about}", model::joint_name(joint, side), p.frame, missing.join(", "));
            }
            rows.letter_about(&mut row, id.with(side.letter()), side.letter(), 17.0, (color, Color32::BLACK),
                Cell::Joint { joint, side }, &about, !missing.is_empty());
        }
        let both = sides.iter().all(|cell| rows.layout.lit(cell).is_some());
        let joint_name = rows.title(&row, id, 16.0, joint.name(), both, || sides.to_vec());
        if joint_name.clicked() { rows.source = Some(widget_source(&joint_name, Via::List)); *rows.edit = Some(Edit::Joint(joint)); }
    }
}

fn toggle(set: &mut HashSet<usize>, di: usize, response: &egui::Response) {
    if !response.clicked() { return; }
    if !set.remove(&di) { set.insert(di); }
    ui_action_from(&response.ctx, widget_source(response, Via::List), "graph_fold", "Toggled device",
        || serde_json::json!({"device":di, "expanded":set.contains(&di)}));
}

/// Group title. Returns whether the group is open.
/// `items`: what dragging the title carries.
fn header(rows: &mut Rows<'_, '_>, st: &mut State, base: Id, group: usize, title: &str, items: Option<&dyn Fn() -> Vec<Cell>>) -> (bool, Row) {
    let id = base.with(("group", group));
    let row = rows.row(id);
    let open = !st.closed_groups[group];
    let arrow = rows.fold(&row, id.with("fold"), 2.0, open);
    let rect = Rect::from_min_size(row.rect.min + vec2(16.0, 0.0), vec2(if group >= 2 { 30.0 } else { 80.0 }, ROW_H));
    let response = rows.ui.interact(rect, id, if items.is_some() { Sense::click_and_drag() } else { Sense::click() });
    rows.ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, title, FontId::proportional(11.5), theme::TEXT);
    if let Some(items) = items.filter(|_| response.drag_started()) {
        response.dnd_set_drag_payload(Payload { label: title.to_owned(), items: items(), from: None });
    }
    if arrow.clicked() || response.clicked() {
        st.closed_groups[group] = open;
        let source = widget_source(if arrow.clicked() { &arrow } else { &response }, Via::List);
        ui_action_from(rows.ui.ctx(), source, "graph_fold", "Toggled graph group",
            || serde_json::json!({"group":title, "expanded":!open}));
    }
    (open, row)
}

fn fill_button(rows: &mut Rows<'_, '_>, id: Id, left: f32, row: Rect) -> egui::Response {
    let mut place = Row { rect: row, right: left + 44.0 };
    rows.button(&mut place, id.with("fill"), "Fill grid", 44.0, None)
}

fn fill_channels(rows: &mut Rows<'_, '_>, id: Id, left: f32, row: Rect, di: usize) {
    let response = fill_button(rows, id, left, row).on_hover_text("All cells become these channels");
    if response.clicked() { rows.source = Some(widget_source(&response, Via::List)); *rows.edit = Some(Edit::Fill(di)); }
}

fn filter_button(rows: &mut Rows<'_, '_>, row: &mut Row, st: &mut State, p: &Pane<'_>, id: Id, devices: &[usize]) {
    let badges: Vec<_> = devices.iter().map(|&di| display_badge(&display_of(p.filters, di)).map(str::to_owned)).collect();
    let same = badges.iter().all(|b| *b == badges[0]);
    // Right of the title and, for EMG, of `Fill grid`.
    if let Some((at, source)) = rows.filter(row, id, 95.0, badges[0].as_deref().filter(|_| same), same) {
        st.toggle_filter(devices, at);
        ui_action_from(rows.ui.ctx(), source, "graph_filter", "Toggled filter box",
            || serde_json::json!({"slot":p.slot, "devices":devices, "open":st.filter.is_some()}));
    }
}

impl State {
    pub(super) fn toggle_filter(&mut self, devices: &[usize], at: egui::Pos2) {
        let open = self.filter.as_ref().is_some_and(|f| f.devices == devices);
        self.filter = (!open).then(|| FilterBox { devices: devices.to_vec(), shown: devices[0], at, busy: false });
    }
}

/// The chain of one device, over the pane. Esc first ends a field or list in it, then closes it.
pub(super) fn filter_box(ui: &Ui, st: &mut State, p: &Pane<'_>) {
    let Some(mut open) = st.filter.take() else { return };
    if open.devices.iter().any(|&di| di >= p.data.devices.len()) { return; }
    let mut close = false;
    let id = Id::new(("graph_filter", p.slot));
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(open.at).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            if !p.enabled { ui.disable(); }
            ui.set_width(FILTER_W);
            ui.horizontal(|ui| {
                for &di in &open.devices {
                    if open.devices.len() == 1 { ui.label(RichText::new(device_title(p.data, di)).strong()); }
                    else {
                        let choice = ui.selectable_value(&mut open.shown, di, device_title(p.data, di));
                        if choice.changed() {
                            ui_action_from(ui.ctx(), widget_source(&choice, Via::List), "graph_filter", "Selected filter device",
                                || serde_json::json!({"slot":p.slot, "device":di}));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let cross = ui.small_button("×");
                    close = cross.clicked();
                    if close {
                        ui_action_from(ui.ctx(), widget_source(&cross, Via::Button), "graph_filter", "Closed filter box",
                            || serde_json::json!({"slot":p.slot}));
                    }
                });
            });
            let mut guard = p.filters.lock().unwrap();
            let filter = guard.devices.entry(open.shown).or_default();
            ui.push_id(open.shown, |ui| filter::controls(ui, filter, device_filter::sample_rate(p.data, open.shown), p.recording));
            // A click in the box leaves the keys with GRAPH.
            key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
        });
    });
    let busy = std::mem::replace(&mut open.busy, key_focus::text_input_focused(ui.ctx()) || key_focus::other_popup_open(ui.ctx(), id));
    let escape = ui.input(|i| i.events.iter().find_map(|event| match event {
        egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if !busy =>
            Some(ActionSource::key(egui::Key::Escape, *modifiers)),
        _ => None,
    }));
    if let Some(source) = escape {
        if !close {
            ui_action_from(ui.ctx(), source, "graph_filter", "Closed filter box",
                || serde_json::json!({"slot":p.slot}));
        }
        close = true;
    }
    // Also after a click in a list of the box, which lies on a layer of its own.
    if close { key_focus::give(ui.ctx(), Target::GraphTools(p.slot)); } else { st.filter = Some(open); }
}
