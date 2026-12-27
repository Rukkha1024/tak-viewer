//! The folder part of the export window: top row, tree and list. State and disk work are in
//! `model/folder_browser.rs`. Sizes and colors: `dialog_c3d_export` of the panel spec, Figma `1430:5794`.

use crate::model::folder_browser::{Browser, TreeRow};
use crate::storage::file_ops::Op;
use crate::model::action_source::{ActionSource, Via};
use crate::ui::action_queue::{path_text, widget_source, text_source, ui_action_from};
use crate::storage::folder_reader::{Column, Entry};
use crate::ui::explorer::{ACTIVE_SEL_BG, FOCUS_OUTLINE, HOVER_BG, OTHER_SEL_BG};
use crate::ui::input::{raw_press, select_all};
use crate::ui::theme;
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Key, Painter, Pos2, Rect, Response, ScrollArea, Sense, Shape, Stroke, Ui};
use std::path::PathBuf;

/// Top row and the gap under it.
pub(super) const TOP_H: f32 = 28.0;
const TREE_W: f32 = 214.0;
const GAP: f32 = 6.0;
const HEADER_H: f32 = 22.0;
const ROW_H: f32 = 20.0;
/// Above the first row, and at the sides of every row.
const PAD: f32 = 5.0;
const SIDE: f32 = 6.0;
const INDENT: f32 = 16.0;
/// Columns, from the right edge of the list.
const DATE_X: f32 = 200.0;
const SIZE_X: f32 = 72.0;

pub(super) const BOX: Color32 = Color32::from_rgb(0x36, 0x36, 0x36);
pub(super) const ICON: Color32 = Color32::from_rgb(0xb4, 0xb4, 0xb4);
pub(super) const OFF: Color32 = Color32::from_rgb(0x74, 0x74, 0x74);
const FILE: Color32 = Color32::from_rgb(0x4f, 0xb3, 0xc4);
const SCROLL: Color32 = Color32::from_rgb(0x5a, 0x5a, 0x5a);
const LINE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);

pub(super) fn font() -> FontId { FontId::proportional(12.5) }

// ───────────────────────────── Icons ─────────────────────────────

type Lines = &'static [&'static [[f32; 2]]];
const BACK: Lines = &[&[[11.0, 6.0], [1.5, 6.0]], &[[5.5, 10.0], [1.5, 6.0], [5.5, 2.0]]];
const FORWARD: Lines = &[&[[1.0, 6.0], [10.5, 6.0]], &[[6.5, 10.0], [10.5, 6.0], [6.5, 2.0]]];
const UP: Lines = &[&[[6.0, 11.0], [6.0, 1.5]], &[[10.0, 5.5], [6.0, 1.5], [2.0, 5.5]]];
const FOLDER: Lines = &[&[[1.0, 2.5], [2.0, 1.5], [5.0, 1.5], [6.5, 3.0], [12.0, 3.0], [13.0, 4.0], [13.0, 9.5], [12.0, 10.5], [2.0, 10.5], [1.0, 9.5], [1.0, 2.5]]];
const C3D_FILE: Lines = &[&[[11.0, 3.0], [8.5, 0.5], [3.5, 0.5], [3.5, 11.5], [11.0, 11.5], [11.0, 3.0], [8.5, 3.0], [8.5, 0.5]]];
const CLEAR: Lines = &[&[[2.5, 2.5], [9.5, 9.5]], &[[9.5, 2.5], [2.5, 9.5]]];
const SORTED_UP: Lines = &[&[[1.0, 5.0], [4.5, 1.5], [8.0, 5.0]]];
pub(super) const ARROW: Lines = &[&[[1.0, 1.0], [4.5, 4.5], [8.0, 1.0]]];
const FOLDED: Lines = &[&[[1.0, 1.0], [4.5, 4.5], [1.0, 8.0]]];
pub(super) const RESET: Lines = &[&[[4.0, 6.0], [1.2, 3.4], [4.0, 0.8]],
    &[[1.2, 3.4], [8.2, 3.4], [9.5, 3.7], [10.5, 4.7], [10.9, 6.1], [10.5, 7.5], [9.5, 8.5], [8.2, 8.8], [5.2, 8.8]]];

pub(super) fn icon(p: &Painter, at: Pos2, lines: Lines, width: f32, color: Color32) {
    for line in lines { p.add(Shape::line(line.iter().map(|&[x, y]| at + vec2(x, y)).collect(), Stroke::new(width, color))); }
}

// ───────────────────────────── Small parts ─────────────────────────────

/// A button box. Its text or icon comes on top.
pub(super) fn button(ui: &Ui, rect: Rect, id: &str, on: bool, fill: Color32) -> Response {
    let response = ui.interact(rect, ui.id().with(id), if on { Sense::click() } else { Sense::hover() });
    let fill = if on && response.hovered() { theme::lerp(fill, Color32::WHITE, 0.08) } else { fill };
    ui.painter().rect_filled(rect, 2.0, fill);
    response
}

pub(super) fn words(p: &Painter, at: Pos2, text: impl ToString, color: Color32) -> Rect { p.text(at, Align2::LEFT_CENTER, text, font(), color) }

/// A one-line text field without its own box.
pub(super) fn field(ui: &mut Ui, rect: Rect, id: egui::Id, text: &mut String, color: Color32) -> Response {
    ui.put(rect, egui::TextEdit::singleline(text).id(id).frame(false).margin(egui::Margin::ZERO)
        .vertical_align(Align::Center).font(font()).text_color(color).desired_width(rect.width()))
}

fn width_of(ui: &Ui, text: &str) -> f32 { ui.fonts(|fonts| text.chars().map(|c| fonts.glyph_width(&font(), c)).sum()) }

/// `text`, or its start and its end with `…` between them, so that the number and `.c3d` stay.
pub(super) fn cut_middle(ui: &Ui, text: &str, width: f32) -> String {
    if width_of(ui, text) <= width { return text.to_owned(); }
    let head: String = text.chars().take(4).collect();
    let mut room = width - width_of(ui, &head) - width_of(ui, "…");
    let tail: Vec<char> = text.chars().skip(4).collect();
    let mut from = tail.len();
    ui.fonts(|fonts| while from > 0 {
        room -= fonts.glyph_width(&font(), tail[from - 1]);
        if room < 0.0 { break; }
        from -= 1;
    });
    format!("{head}…{}", tail[from..].iter().collect::<String>())
}

// ───────────────────────────── Folder part ─────────────────────────────

/// `problem` = an error of the lower part, such as a file name that cannot be used. All errors
/// stand at one place (user). Returns the folder to make.
pub(super) fn show(ui: &mut Ui, area: Rect, browser: &mut Browser, problem: Option<&str>) -> Option<(ActionSource, Op)> {
    top_row(ui, Rect::from_min_max(area.min, pos2(area.right(), area.top() + TOP_H - GAP)), browser);
    let panes = Rect::from_min_max(pos2(area.left(), area.top() + TOP_H), area.max);
    let tree = Rect::from_min_max(panes.min, pos2(panes.left() + TREE_W, panes.bottom()));
    let list = Rect::from_min_max(pos2(tree.right() + GAP, panes.top()), panes.max);
    for pane in [tree, list] { ui.painter().rect_filled(pane, 2.0, theme::PANEL_BG_DARK); }
    show_tree(ui, tree, browser);
    show_list(ui, list, browser, problem)
}

fn top_row(ui: &mut Ui, row: Rect, browser: &mut Browser) {
    let mut left = row.left();
    let mut next = |width: f32| { let rect = Rect::from_min_size(pos2(left, row.top()), vec2(width, row.height())); left += width + GAP; rect };
    let above = browser.above().map(PathBuf::from);
    let ways = [("Back", BACK, browser.can_back()), ("Forward", FORWARD, browser.can_forward()), ("Up", UP, above.is_some())];
    let mut clicked = None;
    for (name, lines, on) in ways {
        let rect = next(24.0);
        let response = button(ui, rect, name, on, BOX);
        icon(ui.painter(), rect.min + vec2(6.0, 5.0), lines, 1.2, if on { theme::TEXT } else { OFF });
        let response = response.on_hover_text(name);
        if response.clicked() { clicked = Some((widget_source(&response, Via::Button), name)); }
    }
    let path = next(row.width() - 3.0 * (24.0 + GAP) - 150.0 - 84.0 - 2.0 * GAP);
    let step = show_path(ui, path, browser);
    show_search(ui, next(150.0), browser);
    let rect = next(84.0);
    let on = browser.can_name_folder();
    let response = button(ui, rect, "New Folder", on, BOX);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "New Folder", font(), if on { theme::TEXT } else { OFF });
    if response.clicked() {
        browser.start_draft();
        ui_action_from(ui.ctx(), widget_source(&response, Via::Button), "c3d_new_folder", "Opened new folder field", || serde_json::json!({"folder": path_text(browser.here())}));
    }
    match (clicked.map(|(_, name)| name), above) {
        (Some("Back"), _) => browser.go_back(),
        (Some("Forward"), _) => browser.go_forward(),
        (Some(_), Some(above)) => browser.go(None, above),
        _ => if let Some((_, step)) = &step { browser.go(None, step.clone()); }
    }
    if let Some(source) = clicked.map(|(source, _)| source).or_else(|| step.map(|(source, _)| source)) {
        ui_action_from(ui.ctx(), source, "c3d_folder", "Changed C3D folder", || serde_json::json!({"folder": path_text(browser.here())}));
    }
}

/// The way to this folder. A long one loses its first folders.
fn show_path(ui: &mut Ui, rect: Rect, browser: &Browser) -> Option<(ActionSource, PathBuf)> {
    const SEP: f32 = 8.0;
    ui.interact(rect, ui.id().with("path"), Sense::hover()).on_hover_ui(|ui| { ui.label(browser.here().display().to_string()); });
    ui.painter().rect_filled(rect, 2.0, theme::PANEL_BG_DARK);
    icon(ui.painter(), rect.min + vec2(8.0, 5.0), FOLDER, 1.0, ICON);
    let p = ui.painter().with_clip_rect(rect.shrink2(vec2(4.0, 0.0)));
    let steps = browser.steps();
    let between = 2.0 * SEP + width_of(ui, "›");
    let widths: Vec<f32> = steps.iter().map(|(name, _)| width_of(ui, name)).collect();
    let room = rect.width() - 30.0 - SEP;
    let all = |from: usize| widths[from..].iter().sum::<f32>() + between * (steps.len() - from).saturating_sub(1) as f32;
    let mut first = 0;
    while first + 1 < steps.len() && all(first) + if first > 0 { between + width_of(ui, "…") } else { 0.0 } > room { first += 1; }
    let (mut x, y) = (rect.left() + 30.0, rect.center().y);
    let sep = |x: f32| words(&p, pos2(x + SEP, y), "›", theme::TEXT_DIM).right() + SEP;
    if first > 0 { x = sep(words(&p, pos2(x, y), "…", theme::TEXT_DIM).right()); }
    let mut clicked = None;
    for (k, (name, path)) in steps.iter().enumerate().skip(first) {
        let at = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[k], rect.height())).intersect(rect);
        let response = ui.interact(at, ui.id().with(("path step", k)), Sense::click());
        let end = words(&p, pos2(x, y), name, if response.hovered() { Color32::WHITE } else { theme::TEXT }).right();
        if response.clicked() { clicked = Some((widget_source(&response, Via::Button), path.clone())); }
        x = if k + 1 < steps.len() { sep(end) } else { end };
    }
    clicked
}

pub(crate) fn search_box() -> egui::Id { egui::Id::new("c3d search") }

fn show_search(ui: &mut Ui, rect: Rect, browser: &mut Browser) {
    let id = search_box();
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter().rect(rect, 2.0, theme::PANEL_BG_DARK, if focused { Stroke::new(1.0_f32, FOCUS_OUTLINE) } else { Stroke::NONE });
    let inner = Rect::from_min_max(rect.min + vec2(8.0, 0.0), rect.max - vec2(24.0, 0.0));
    if browser.search.is_empty() && !focused {
        let hint = format!("Search {}", browser.steps().last().map_or("", |(name, _)| name));
        words(&ui.painter().with_clip_rect(inner), inner.left_center(), hint, theme::TEXT_DIM);
    }
    let field = field(ui, inner, id, &mut browser.search, theme::TEXT);
    if field.lost_focus() { ui_action_from(ui.ctx(), text_source(&field), "c3d_search", "Committed C3D search", || serde_json::json!({"query": browser.search})); }
    let at = rect.min + vec2(130.0, 5.0);
    if browser.search.is_empty() {
        ui.painter().circle_stroke(at + vec2(5.0, 5.0), 4.0, Stroke::new(1.1_f32, theme::TEXT_DIM));
        icon(ui.painter(), at, &[&[[8.2, 8.2], [11.2, 11.2]]], 1.1, theme::TEXT_DIM);
    } else {
        icon(ui.painter(), at, CLEAR, 1.1, theme::TEXT);
        let clear = ui.interact(Rect::from_min_size(at, vec2(12.0, 12.0)).expand(4.0), ui.id().with("clear search"), Sense::click());
        if clear.clicked() {
            browser.search.clear();
            ui_action_from(ui.ctx(), widget_source(&clear, Via::Button), "c3d_search", "Cleared C3D search", || serde_json::json!({"query": ""}));
        }
    }
}

/// Scrolls inside `rect`. `rows` get the top left corner of the first row and the rows in sight.
fn scroll_rows<R>(ui: &mut Ui, rect: Rect, id: &str, count: usize, rows: impl FnOnce(&mut Ui, Pos2, std::ops::Range<usize>) -> R) -> R {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().scroll = egui::style::ScrollStyle {
        bar_width: 5.0, floating_width: 5.0, bar_outer_margin: 1.0, foreground_color: false,
        dormant_handle_opacity: 1.0, active_handle_opacity: 1.0, interact_handle_opacity: 1.0, active_background_opacity: 0.0,
        interact_background_opacity: 0.0, ..egui::style::ScrollStyle::floating()
    };
    let look = &mut child.visuals_mut().widgets;
    (look.inactive.bg_fill, look.hovered.bg_fill) = (SCROLL, SCROLL);
    ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show_viewport(&mut child, |ui, view| {
        ui.set_min_height(count as f32 * ROW_H + PAD);
        let first = ui.max_rect().min + vec2(SIDE, PAD);
        let from = ((view.top() - PAD) / ROW_H).max(0.0) as usize;
        rows(ui, first, from.min(count)..(((view.bottom() - PAD) / ROW_H).max(0.0).ceil() as usize).min(count))
    }).inner
}

fn show_tree(ui: &mut Ui, pane: Rect, browser: &mut Browser) {
    enum Click { Fold(usize), Go(usize) }
    let mut click = None;
    let here = std::mem::take(&mut browser.reveal).then(|| browser.tree().iter().position(|row| row.here));
    let missing = here == Some(None);
    let tree = browser.tree();
    scroll_rows(ui, pane, "export tree", tree.len(), |ui, first, range| {
        let place = |k: usize| Rect::from_min_size(first + vec2(0.0, k as f32 * ROW_H), vec2(TREE_W - 2.0 * SIDE, ROW_H));
        if let Some(Some(k)) = here { ui.scroll_to_rect_animation(place(k), None, egui::style::ScrollAnimation::none()); }
        for k in range {
            let (row, rect) = (&tree[k], place(k));
            let text = tree_row(ui, rect, row, k);
            if !text.0.clicked() { continue; }
            let on_arrow = text.0.interact_pointer_pos().is_some_and(|at| at.x < text.1);
            let fold = row.path.is_none() || (on_arrow && row.fold.is_some());
            click = Some(if fold { Click::Fold(k) } else { Click::Go(k) });
            ui_action_from(ui.ctx(), widget_source(&text.0, Via::List), "c3d_folder", if fold { "Toggled C3D folder" } else { "Changed C3D folder" }, ||
                serde_json::json!({"folder": row.path.as_deref().map(path_text), "name": row.name, "expanded": fold.then(|| row.fold.map(|open| !open))}));
        }
    });
    match click {
        Some(Click::Fold(k)) if tree[k].fold.is_some() => { let (group, path) = (tree[k].group, tree[k].path.clone()); browser.fold(group, path); }
        Some(Click::Go(k)) => if let (group, Some(path)) = (tree[k].group, tree[k].path.clone()) { browser.go(Some(group), path); }
        _ => {}
    }
    // Its row comes when the folders above it have been read.
    browser.reveal |= missing;
}

/// The row and where its name starts.
fn tree_row(ui: &Ui, rect: Rect, row: &TreeRow, k: usize) -> (Response, f32) {
    let response = ui.interact(rect, ui.id().with(("tree", k)), if row.path.is_some() || row.fold.is_some() { Sense::click() } else { Sense::hover() });
    let (p, y) = (ui.painter(), rect.center().y);
    if row.here {
        p.rect(rect.shrink(0.5), 2.0, ACTIVE_SEL_BG, Stroke::new(1.0_f32, FOCUS_OUTLINE));
    } else if response.hovered() && response.sense.click {
        p.rect_filled(rect, 2.0, HOVER_BG);
    }
    let left = rect.left() + 4.0 + INDENT * row.depth as f32;
    match row.fold {
        Some(true) => icon(p, pos2(left + 0.5, y - 3.0), ARROW, 1.2, theme::TEXT),
        Some(false) => icon(p, pos2(left + 2.0, y - 4.5), FOLDED, 1.2, ICON),
        None => {}
    }
    let text = left + 16.0;
    let note = row.path.is_none() && row.fold.is_none();
    let p = p.with_clip_rect(rect.intersect(ui.clip_rect()));
    let end = words(&p, pos2(text, y), &row.name, if note { theme::TEXT_DIM } else { theme::TEXT }).right() + 6.0;
    if !row.hint.is_empty() {
        // Without room for the whole way, the folder right above says enough.
        let hint = if end + width_of(ui, &row.hint) <= rect.right() { &row.hint } else { row.hint.rsplit(" › ").next().unwrap_or(&row.hint) };
        words(&p, pos2(end, y), hint, theme::TEXT_DIM);
    }
    let response = match &row.path { Some(path) => response.on_hover_ui(|ui| { ui.label(path.display().to_string()); }), None => response };
    (response, text)
}

fn show_list(ui: &mut Ui, pane: Rect, browser: &mut Browser, problem: Option<&str>) -> Option<(ActionSource, Op)> {
    header(ui, Rect::from_min_size(pane.min, vec2(pane.width(), HEADER_H)), browser);
    let body = Rect::from_min_max(pane.min + vec2(0.0, HEADER_H), pane.max);
    let naming = usize::from(browser.draft.is_some());
    let (mut open, mut pick) = (None, None);
    let problem = problem.or(browser.problem());
    let count = if problem.is_some() { 0 } else { browser.rows().map_or(0, |(_, rows)| rows.len()) };
    if let Some(why) = problem {
        let galley = ui.painter().layout(why.to_owned(), font(), theme::WARN, body.width() - 40.0);
        ui.painter().galley(body.center() - galley.size() * 0.5, galley, theme::WARN);
    }
    let (columns, search) = ((pane.right() - DATE_X, pane.right() - SIZE_X), browser.is_search());
    let to_top = browser.draft.as_ref().is_some_and(|draft| draft.focus);
    let top = scroll_rows(ui, body, "export list", count + naming, |ui, first, range| {
        if to_top { ui.scroll_to_rect_animation(Rect::from_min_size(first - vec2(0.0, PAD), vec2(1.0, ROW_H)), Some(Align::Min), egui::style::ScrollAnimation::none()); }
        let Some((folder, rows)) = browser.rows() else { return first };
        for k in range.filter(|&k| k >= naming) {
            let entry = &folder.entries[rows[k - naming] as usize];
            let rect = Rect::from_min_size(first + vec2(0.0, k as f32 * ROW_H), vec2(pane.width() - 2.0 * SIDE, ROW_H));
            let response = list_row(ui, rect, columns, entry, k, browser.picked.as_ref() == Some(&entry.path), search);
            if response.clicked() {
                let go = response.double_clicked() && entry.is_dir;
                if go { open = Some(entry.path.clone()); } else { pick = Some(entry.path.clone()); }
                ui_action_from(ui.ctx(), widget_source(&response, Via::List), "c3d_folder", if go { "Opened C3D folder" } else { "Selected C3D row" }, ||
                    serde_json::json!({"path": path_text(&entry.path), "opened": go}));
            }
        }
        first
    });
    let made = if naming == 1 {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        name_folder(&mut child, Rect::from_min_size(top, vec2(columns.0 - pane.left() - SIDE, ROW_H)), browser)
    } else { None };
    if pick.is_some() { browser.picked = pick; }
    if let Some(dir) = open { browser.go(None, dir); }
    made
}

fn header(ui: &Ui, rect: Rect, browser: &mut Browser) {
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, LINE));
    let columns = [("Name", Column::Name, rect.left() + 10.0, rect.right() - DATE_X), ("Date modified", Column::Date, rect.right() - DATE_X, rect.right() - SIZE_X),
        ("Size", Column::Size, rect.right() - SIZE_X, rect.right())];
    let progress = browser.progress();
    let sort = browser.sort;
    for (name, column, left, right) in columns {
        let response = ui.interact(Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom())), ui.id().with(name), Sense::click());
        let y = rect.top() + 10.5;
        let mut end = words(ui.painter(), pos2(left, y), name, if response.hovered() { theme::TEXT } else { theme::TEXT_DIM }).right();
        if sort.column == column {
            icon(ui.painter(), pos2(end + 6.0, y - 3.0), if sort.down { ARROW } else { SORTED_UP }, 1.2, theme::TEXT_DIM);
            end += 15.0;
        }
        if let (Column::Name, Some(progress)) = (column, &progress) { words(ui.painter(), pos2(end + 6.0, y), progress, theme::TEXT_DIM); }
        if response.clicked() {
            browser.sort_by(column);
            ui_action_from(ui.ctx(), widget_source(&response, Via::Button), "c3d_sort", "Sorted C3D rows", || serde_json::json!({"column": name, "down": browser.sort.down}));
        }
    }
}

fn list_row(ui: &Ui, rect: Rect, (date, size): (f32, f32), entry: &Entry, k: usize, picked: bool, search: bool) -> Response {
    let response = ui.interact(rect, ui.id().with(("list", k)), Sense::click());
    let (p, y) = (ui.painter(), rect.center().y);
    if picked { p.rect_filled(rect, 2.0, OTHER_SEL_BG); } else if response.hovered() { p.rect_filled(rect, 2.0, HOVER_BG); }
    let (lines, color) = if entry.is_dir { (FOLDER, ICON) } else { (C3D_FILE, FILE) };
    icon(p, pos2(rect.left() + 4.0, y - 6.0), lines, 1.0, color);
    let left = rect.left() + 24.0;
    let room = date - left - 6.0;
    let beside = if search { (6.0 + width_of(ui, &entry.inside)).min(room * 0.4) } else { 0.0 };
    let name = cut_middle(ui, &entry.name, room - beside);
    let cut = name.len() != entry.name.len();
    let end = words(p, pos2(left, y), name, theme::TEXT).right();
    if search { words(p, pos2(end + 6.0, y), cut_middle(ui, &entry.inside, beside - 6.0), theme::TEXT_DIM); }
    words(p, pos2(date, y), &entry.date, theme::TEXT_DIM);
    words(p, pos2(size, y), &entry.size_text, theme::TEXT_DIM);
    if cut || search { response.on_hover_ui(|ui| { ui.label(entry.path.display().to_string()); }) } else { response }
}

/// The first row while a new folder gets its name: Enter or a click elsewhere makes it, Esc does not.
fn name_folder(ui: &mut Ui, row: Rect, browser: &mut Browser) -> Option<(ActionSource, Op)> {
    icon(ui.painter(), pos2(row.left() + 4.0, row.center().y - 6.0), FOLDER, 1.0, ICON);
    let area = Rect::from_min_max(row.min + vec2(24.0, 1.0), pos2(row.left() + 244.0, row.bottom() - 1.0));
    ui.painter().rect(area.shrink(0.5), 0.0, BOX, Stroke::new(1.0_f32, FOCUS_OUTLINE));
    let id = ui.id().with("new folder name");
    let draft = browser.draft.as_mut()?;
    let response = ui.add_enabled_ui(!draft.pending, |ui| field(ui, area.shrink2(vec2(5.0, 1.0)), id, &mut draft.name, Color32::WHITE)).inner;
    if draft.pending { return None; }
    if std::mem::take(&mut draft.focus) {
        response.request_focus();
        select_all(ui.ctx(), id, &draft.name);
        return None;
    }
    if raw_press(ui, Key::Escape) { browser.draft = None; return None; }
    let outside = ui.input(|i| i.focused && i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|at| !area.contains(at)));
    if raw_press(ui, Key::Enter) || outside { browser.commit_draft().map(|op| (text_source(&response), op)) } else { None }
}
