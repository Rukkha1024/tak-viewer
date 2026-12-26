//! The `Export to C3D` window, 760 × 600: folder part above (`folder_browser.rs`), below it file
//! names, buttons and four setting lines. In a low viewer only the two panes get shorter (user).

use crate::model::c3d_export::{first_options, first_range, Edge, OpenTake, Range};
use crate::model::folder_browser::Browser;
use crate::storage::file_ops::{check_name, Op};
use crate::ui::folder_browser::{self as folders, button, cut_middle, field, icon, words, ARROW, BOX, ICON, OFF, RESET, TOP_H};
use crate::ui::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Key, Rect, Response, RichText, Sense, Stroke, Ui};
use std::path::PathBuf;
use tak_core::c3d::{Axis, Options, Units};

#[cfg(test)]
mod tests;

const WIDTH: f32 = 746.0;
/// Inside the edge line: 760 × 600 with it (user). The two panes take what the rest leaves, 369.
const HEIGHT: f32 = 598.0;
const LEAST_PANES: f32 = 67.0;
/// File name to the last setting line, with the room above and below.
const LOWER: f32 = 153.0;
/// Free room around the window in a low viewer.
const MARGIN: f32 = 4.0;
/// Below the tab row, where the window opened before.
const FROM_TOP: f32 = 10.0;

const LABEL: Color32 = Color32::from_rgb(0xa6, 0xa6, 0xa6);
const EXPORT: Color32 = Color32::from_rgb(0x00, 0x7e, 0xc1);
const EXPORT_OFF: Color32 = Color32::from_rgb(0x28, 0x28, 0x28);
const MORE: Color32 = Color32::from_rgb(0x3c, 0xbf, 0xff);

/// Names shown beside `12 files`; `+9 more` opens the rest (user).
const NAMES_SHOWN: usize = 3;

pub struct Window {
    pub browser: Browser,
    /// The name box of a single file.
    name: String,
    /// The free name that was put in the box last.
    given: String,
    pub options: Options,
    pub range: Range,
    /// The one file of this export, when it is open.
    pub open: Option<OpenTake>,
}

pub enum Event { Export(Chosen), Cancel, MakeFolder(Op) }

/// Where to write. `names` have no number yet: the writer finds the free one again.
#[derive(Debug, PartialEq)]
pub struct Chosen { pub folder: PathBuf, pub names: Vec<String>, pub frames: Option<(i64, i64)> }

impl Window {
    pub fn new(browser: Browser, options: Options, open: Option<OpenTake>) -> Self {
        let name = browser.names().first().cloned().unwrap_or_default();
        Window { given: name.clone(), name, browser, options, range: first_range(open.as_ref()), open }
    }

    fn single(&self) -> bool { self.browser.wanted().len() == 1 }

    /// Why the typed name cannot be used. An empty box needs no words.
    fn name_problem(&self) -> Option<String> {
        if !self.single() || self.name.trim().is_empty() { return None; }
        check_name(&c3d_name(&self.name)).err()
    }

    pub fn can_export(&self) -> bool {
        self.browser.ready() && self.name_problem().is_none() && !(self.single() && self.name.trim().is_empty())
    }

    pub fn chosen(&self) -> Chosen {
        let names = if self.single() && self.name != self.given { vec![c3d_name(&self.name)] } else { self.browser.wanted().to_vec() };
        Chosen { folder: self.browser.here().to_path_buf(), names, frames: self.open.as_ref().map(|open| self.range.frames(open)) }
    }

    /// The free name goes into the box, except while somebody types there.
    fn fill_name(&mut self, typing: bool) {
        if typing || !self.browser.names_known() { return; }
        let Some(free) = self.browser.names().first().filter(|free| **free != self.given) else { return };
        self.given = free.clone();
        self.name = free.clone();
    }

    fn name_typed(&mut self) {
        if self.name == self.given || self.name.trim().is_empty() || self.name_problem().is_some() { return; }
        self.given.clear();
        self.browser.want(vec![c3d_name(&self.name)]);
    }
}

fn c3d_name(typed: &str) -> String {
    let typed = typed.trim();
    if tak_core::c3d::command::is_c3d(std::path::Path::new(typed)) { typed.to_owned() } else { format!("{typed}.c3d") }
}

/// Title bar and margins. The title's height depends on the font of the system.
fn frame_height(ctx: &egui::Context) -> f32 {
    let style = ctx.style();
    let title = egui::TextStyle::Heading.resolve(&style);
    ctx.fonts(|fonts| fonts.row_height(&title)) + 2.0 * style.spacing.window_margin.sum().y
}

/// Height of the two panes in a viewer area of this height.
fn pane_height(area: f32, frame: f32) -> f32 { ((area - 2.0 * MARGIN).min(HEIGHT) - frame - TOP_H - LOWER).max(LEAST_PANES) }

pub fn show(ctx: &egui::Context, area: Rect, window: &mut Window, locked: bool, picture: bool) -> (Option<Event>, Option<Rect>) {
    window.browser.poll();
    let frame = frame_height(ctx);
    let panes = pane_height(area.height(), frame);
    let size = vec2(WIDTH + 14.0, frame + TOP_H + panes + LOWER);
    let at = pos2((area.center().x - size.x * 0.5).max(area.left()), (area.bottom() - MARGIN - size.y).clamp(area.top(), area.top() + FROM_TOP));
    let mut open = true;
    let mut event = None;
    let shown = egui::Window::new("Export to C3D").id(egui::Id::new("c3d export")).open(&mut open).fade_in(!picture)
        .collapsible(false).resizable(false).default_pos(at).constrain_to(area)
        .show(ctx, |ui| {
            if locked { ui.disable(); }
            let (body, _) = ui.allocate_exact_size(vec2(WIDTH, TOP_H + panes + LOWER), Sense::hover());
            // Whole pixels, whatever the title's height.
            let body = Rect::from_min_max(body.min.round(), body.max.round());
            let panes = body.height() - TOP_H - LOWER;
            ui.set_clip_rect(body.expand(2.0).intersect(ui.clip_rect()));
            let problem = window.name_problem();
            let upper = Rect::from_min_size(body.min, vec2(WIDTH, TOP_H + panes));
            if let Some(op) = folders::show(ui, upper, &mut window.browser, problem.as_deref()) { event = Some(Event::MakeFolder(op)); }
            let lower = names(ui, Rect::from_min_size(pos2(body.left(), upper.bottom() + 8.0), vec2(WIDTH, 24.0)), window);
            event = event.take().or(lower);
            let line = upper.bottom() + 40.5;
            ui.painter().hline(body.x_range(), line, Stroke::new(1.0_f32, theme::GRAPH_SEP));
            settings(ui, Rect::from_min_max(pos2(body.left(), line + 8.5), body.max), window);
        });
    if !open { event = Some(Event::Cancel); }
    (event, shown.map(|shown| shown.response.rect))
}

fn label(ui: &Ui, right: f32, y: f32, text: &str) { ui.painter().text(pos2(right, y), Align2::RIGHT_CENTER, text, folders::font(), LABEL); }

fn text_button(ui: &Ui, rect: Rect, name: &str, on: bool, fill: Color32, color: Color32) -> Response {
    let response = button(ui, rect, name, on, fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, name, folders::font(), color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, name));
    response
}

/// File name or the names of several files, `Export` and `Cancel`.
fn names(ui: &mut Ui, row: Rect, window: &mut Window) -> Option<Event> {
    let y = row.center().y;
    let area = Rect::from_min_size(row.min + vec2(100.0, 0.0), vec2(518.0, row.height()));
    let mut entered = false;
    if window.single() {
        label(ui, row.left() + 88.0, y, "File name");
        ui.painter().rect_filled(area, 2.0, BOX);
        let id = ui.id().with("file name");
        let typing = ui.memory(|m| m.has_focus(id));
        window.fill_name(typing);
        let response = field(ui, area.shrink2(vec2(8.0, 0.0)), id, &mut window.name, Color32::WHITE);
        if response.lost_focus() {
            entered = ui.input(|i| i.key_pressed(Key::Enter));
            if !entered { window.name_typed(); }
        }
    } else {
        label(ui, row.left() + 88.0, y, &format!("{} files", window.browser.wanted().len()));
        several_names(ui, area, &window.browser);
    }
    // A press on Export while a new folder is named makes the folder first.
    let on = window.can_export();
    let export = Rect::from_min_size(pos2(area.right() + 12.0, row.top()), vec2(60.0, row.height()));
    let (fill, color) = if on { (EXPORT, Color32::WHITE) } else { (EXPORT_OFF, OFF) };
    let clicked = text_button(ui, export, "Export", on, fill, color).clicked();
    let cancel = Rect::from_min_size(pos2(export.right() + 6.0, row.top()), vec2(50.0, row.height()));
    if text_button(ui, cancel, "Cancel", true, BOX, theme::TEXT).clicked() { return Some(Event::Cancel); }
    (on && window.browser.draft.is_none() && (clicked || entered)).then(|| Event::Export(window.chosen()))
}

/// At most three names, a numbered one white.
fn several_names(ui: &mut Ui, area: Rect, browser: &Browser) {
    const GAP: f32 = 14.0;
    let (names, wanted) = (browser.names(), browser.wanted());
    let rest = names.len().saturating_sub(NAMES_SHOWN);
    let more = format!("+{rest} more");
    let room = (area.width() - 8.0 - if rest > 0 { 60.0 } else { 0.0 }) / NAMES_SHOWN as f32 - GAP;
    let mut x = area.left() + 8.0;
    let color = |k: usize, plain: Color32| if names[k] == wanted[k] { plain } else { Color32::WHITE };
    for (k, name) in names.iter().enumerate().take(NAMES_SHOWN) {
        x = words(ui.painter(), pos2(x, area.center().y), cut_middle(ui, name, room), color(k, theme::TEXT)).right() + GAP;
    }
    if rest == 0 { return; }
    let link = words(ui.painter(), pos2(x, area.center().y), more, MORE);
    let response = ui.interact(link.expand(3.0), ui.id().with("more names"), Sense::click());
    if response.clicked() { ui.memory_mut(|m| m.toggle_popup(more_list())); }
    let below = response.with_new_rect(Rect::from_min_size(area.min - vec2(1.0, 0.0), vec2(area.width() + 2.0, area.height() + 1.0)));
    egui::popup::popup_below_widget(ui, more_list(), &below, egui::popup::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        const ROW: f32 = 22.0;
        const COLUMNS: usize = 3;
        let rows = names.len().div_ceil(COLUMNS);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        egui::ScrollArea::vertical().max_height(12.0 * ROW).show_rows(ui, ROW, rows, |ui, range| {
            for row in range {
                let (rect, _) = ui.allocate_exact_size(vec2(504.0, ROW), Sense::hover());
                for (column, k) in (row..names.len()).step_by(rows).enumerate() {
                    let at = pos2(rect.left() + 6.0 + 168.0 * column as f32, rect.center().y - 1.0);
                    words(ui.painter(), at, cut_middle(ui, &names[k], 156.0), color(k, LABEL));
                }
            }
        });
    });
}

/// Ids of the lists, so that a picture can show them open.
pub fn more_list() -> egui::Id { egui::Id::new("c3d more names") }
pub fn choice_list(name: &str) -> egui::Id { egui::Id::new(("c3d list", name)) }

/// A text with an arrow and its list. Returns where it ends.
fn choice(ui: &mut Ui, left: f32, row: Rect, name: &str, shown: &str, rows: impl FnOnce(&mut Ui)) -> f32 {
    let y = row.center().y;
    let id = choice_list(name);
    let hover = ui.painter().add(egui::Shape::Noop);
    let text = words(ui.painter(), pos2(left, y), shown, theme::TEXT);
    icon(ui.painter(), pos2(text.right() + 6.0, y - 3.0), ARROW, 1.2, theme::TEXT);
    let end = text.right() + 15.0;
    let touch = Rect::from_min_max(pos2(left - 4.0, row.top()), pos2(end + 4.0, row.bottom()));
    let response = ui.interact(touch, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, name));
    if response.hovered() { ui.painter().set(hover, egui::Shape::rect_filled(touch, 2.0, BOX)); }
    if response.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
    let below = response.with_new_rect(Rect::from_min_size(pos2(left - 12.0, row.top()), vec2(212.0, row.height())));
    egui::popup::popup_below_widget(ui, id, &below, egui::popup::PopupCloseBehavior::CloseOnClick, rows);
    end
}

/// The small arrow after a changed value.
fn reset(ui: &Ui, left: f32, row: Rect, name: &str, changed: bool) -> bool {
    if !changed { return false; }
    let at = pos2(left + 8.0, row.center().y - 5.0);
    let response = ui.interact(Rect::from_min_size(at, vec2(12.0, 10.0)).expand(4.0), ui.id().with(("reset", name)), Sense::click());
    icon(ui.painter(), at, RESET, 1.1, if response.hovered() { Color32::WHITE } else { ICON });
    response.on_hover_text("First value").clicked()
}

fn settings(ui: &mut Ui, area: Rect, window: &mut Window) {
    let first = first_options();
    let line = |k: usize| Rect::from_min_size(area.min + vec2(0.0, 27.0 * k as f32), vec2(WIDTH, 21.0));
    let (left, right) = (area.left() + 100.0, area.left() + 482.0);
    let name = |ui: &Ui, value: f32, row: Rect, text: &str| label(ui, value - 12.0, row.center().y, text);

    let row = line(0);
    name(ui, left, row, "Start Frame");
    name(ui, right, row, "End Frame");
    edge(ui, left, row, window, false);
    edge(ui, right, row, window, true);

    let row = line(1);
    name(ui, left, row, "Frame Rate");
    // Other rates come once Motive's own result has been compared.
    let rate = window.open.map_or("Current Frame Rate".into(), |open| format!("{} Hz", tak_core::summary::rate_text(open.rate)));
    words(ui.painter(), pos2(left, row.center().y), rate, theme::TEXT_DIM);
    name(ui, right, row, "Zero Based");
    let options = &mut window.options;
    if switch(ui, pos2(right, row.center().y), "Zero Based", options.zero_based) { options.zero_based ^= true; }
    if reset(ui, right + 24.0, row, "Zero Based", options.zero_based != first.zero_based) { options.zero_based = first.zero_based; }

    let row = line(2);
    name(ui, left, row, "Units");
    let end = choice(ui, left, row, "Units", options.units.label(), |ui| {
        for units in Units::ALL { ui.selectable_value(&mut options.units, units, units.label()); }
    });
    if reset(ui, end, row, "Units", options.units != first.units) { options.units = first.units; }
    name(ui, right, row, "Scale");
    let area = Rect::from_min_size(pos2(right, row.top()), vec2(40.0, row.height()));
    ui.put(area, egui::DragValue::new(&mut options.scale).speed(0.01).range(0.001..=1000.0).min_decimals(2).max_decimals(4));
    if reset(ui, area.right(), row, "Scale", options.scale != first.scale) { options.scale = first.scale; }

    let row = line(3);
    name(ui, left, row, "X · Y · Z Axis");
    let mut x = left;
    for (k, name) in ["X Axis", "Y Axis", "Z Axis"].into_iter().enumerate() {
        let mut axis = options.axes[k];
        x = choice(ui, x, row, name, axis.label(), |ui| for a in Axis::ALL { ui.selectable_value(&mut axis, a, a.label()); }) + 26.0;
        set_axis(&mut options.axes, k, axis);
    }
    if reset(ui, x - 26.0, row, "Axes", options.axes != first.axes) { options.axes = first.axes; }
}

/// One end of the range. Files that are not open, and several files, give all their frames:
/// nothing to choose there, so only words.
fn edge(ui: &mut Ui, left: f32, row: Rect, window: &mut Window, end: bool) {
    let now = if end { window.range.end } else { window.range.start };
    let y = row.center().y;
    let Some(open) = window.open else {
        words(ui.painter(), pos2(left, y), Edge::Take.label(end), theme::TEXT_DIM);
        return;
    };
    let frame = |range: Range| { let (first, last) = range.frames(&open); if end { last } else { first } };
    let mut picked = None;
    let name = if end { "End Frame" } else { "Start Frame" };
    let mut x = choice(ui, left, row, name, now.label(end), |ui| {
        let number = Edge::Custom(frame(window.range));
        for (edge, chosen) in [(Edge::Take, now == Edge::Take), (Edge::Working, now == Edge::Working), (number, matches!(now, Edge::Custom(_)))] {
            if ui.selectable_label(chosen, RichText::new(edge.label(end))).clicked() { picked = Some(edge); }
        }
    });
    if let Edge::Custom(_) = now {
        let mut number = frame(window.range);
        let area = Rect::from_min_size(pos2(x + 8.0, row.top()), vec2(56.0, row.height()));
        if ui.put(area, egui::DragValue::new(&mut number).range(open.whole.0..=open.whole.1)).changed() { picked = Some(Edge::Custom(number)); }
        x = area.right();
    } else {
        x = words(ui.painter(), pos2(x + 8.0, y), frame(window.range), theme::TEXT_DIM).right();
    }
    let first = first_range(Some(&open));
    let first = if end { first.end } else { first.start };
    if reset(ui, x, row, name, now != first) { picked = Some(first); }
    if let Some(edge) = picked { window.range.set(end, edge, &open); }
}

fn switch(ui: &Ui, left: egui::Pos2, name: &str, on: bool) -> bool {
    let rect = Rect::from_min_size(left - vec2(0.0, 6.0), vec2(24.0, 12.0));
    let response = ui.interact(rect.expand(4.0), ui.id().with(("switch", name)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, name));
    ui.painter().rect_filled(rect, 6.0, Color32::from_rgb(0x1a, 0x1a, 0x1a));
    let knob = if on { (rect.right() - 6.0, theme::ACCENT) } else { (rect.left() + 6.0, theme::TEXT_DIM) };
    ui.painter().circle_filled(pos2(knob.0, rect.center().y), 4.0, knob.1);
    response.clicked()
}

/// Each file axis is used once: the list that had it takes what this one gives up.
fn set_axis(axes: &mut [Axis; 3], row: usize, axis: Axis) {
    if let Some(other) = (0..3).find(|&other| other != row && axes[other].from == axis.from) { axes[other] = axes[row]; }
    axes[row] = axis;
}
