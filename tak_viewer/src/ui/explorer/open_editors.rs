//! OPEN EDITORS: the files open in the 3D views, at the top of the EXPLORER above WORKSPACE (VS
//! Code "Open Editors").
//!
//! - Grouped by whole-layout tab and view, including hidden tabs: "tab1 · View 1" … in
//!   tab order, then reading order within that layout. The active view header is blue.
//! - Under it the view's file and, below that, the file laid over it. Each row: progress · × (always drawn,
//!   lines, not a font glyph) · mark (filled dot / white ring like name tags 1 / 2 when the view
//!   has a file laid over it, else the WORKSPACE file icon) · name with ending · folder name, dim.
//!   Hidden with key 1 / 2 = dim with " · Hidden"; still being read = " …". The active view's own
//!   file occurrences selected in this list have the blue selection. Too narrow (v0.27.1): the
//!   folder name goes first, then the name is cut in the MIDDLE (`000000_S01_p…20_001.takm`) so
//!   .takm / .tak can always be told apart; at the least "…" + ending (`fit`).
//! - Row = make that view the active one. A view with a file laid over it: the row is also that
//!   file's name tag, so a click = a click on name tag 1 / 2 (key 1 / 2): the view becomes the
//!   active one and that file's markers are hidden / shown, one undo action,
//!   the same as in the playback view (a row of a view that is not the active one does both). A row still being read does what its name tag does then (none yet =
//!   only the view is chosen). × and `폴더 추가` never also hide. × = close that file (the view's tab ✕ action; the only
//!   view closes its layout tab too) / take the laid-over file off. `폴더 추가` (only on a file whose
//!   folder is inside no WORKSPACE folder) = add that folder to WORKSPACE; dim while WORKSPACE is
//!   full, a click then says why in the status bar.
//! - Ctrl toggles rows; Shift ranges follow displayed tab/view order; Ctrl+Shift adds a range.
//!   Focused Ctrl+A, Delete and Esc are dispatched after drawing; counts stay visible.
//! - Progress has a hover word and a click menu. The file name keeps its current click behavior. Rows follow the live tab/view occurrences,
//!   with one shared document allowed in several rows; no folder scan. A list taller than half the pane scrolls on its own.

use super::{ActionSource, Via, widget_source};
use crate::ui::explorer::{chevron, file_icon, ACTIVE_SEL_BG, BUTTON_BG, FG, FG_DIM, HOVER_BG, ICON_FG, SIDEBAR_BG, TAK_ICON};
use crate::ui::explorer::menu::{self as menu, Command, Section};
use crate::ui::{scene, theme};
use eframe::egui::{self, pos2, text::LayoutJob, vec2, Align2, Color32, FontId, Rect, ScrollArea, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};
use std::collections::BTreeSet;
use tak_core::take_paths::{file_name_or_path, split_ending};

const HEADER_H: f32 = 22.0;
const GROUP_H: f32 = 20.0;
const ROW_H: f32 = 22.0;
/// x of the ×, the mark and the name inside a row.
const CLOSE_X: f32 = 26.0;
const MARK_X: f32 = 44.0;
const NAME_X: f32 = 54.0;
/// Gap between the name and the dim folder name.
const FOLDER_GAP: f32 = 8.0;
/// The active view's group header (VS Code link blue).
pub const CHOSEN: Color32 = Color32::from_rgb(0x37, 0x94, 0xff);
/// The × of every row.
pub const CLOSE_FG: Color32 = ICON_FG;
/// Dim text (a full WORKSPACE's `폴더 추가`, a hidden file, the empty line).
pub const DIM: Color32 = FG_DIM;
pub const ADD_FOLDER: &str = "Add Folder";
pub const EMPTY: &str = "No open files";
pub const CHOSEN_VIEW: &str = "Active View";

/// One file in the list.
#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub host: Option<String>,
    /// The view has a file laid over it: 0 = its own file (filled dot), 1 = the laid-over file
    /// (white ring). None = no file laid over (file icon).
    pub mark: Option<usize>,
    /// Hidden with key 1 / 2 (name tag dim).
    pub hidden: bool,
    /// Still being read.
    pub loading: bool,
    pub progress: Option<crate::storage::take_progress::State>,
    pub remote: Option<crate::storage::ssh::RemoteLocation>,
    pub remote_windows: bool,
    pub connected: bool,
    pub dirty: bool,
    /// The file's folder, when it is inside no WORKSPACE folder (`폴더 추가` adds it).
    pub add_folder: Option<PathBuf>,
    /// The open document has replacement points for Reconstruct.
    pub reconstruct: bool,
}

/// One view with a file: its own file first, then the file laid over it.
#[derive(Clone)]
pub struct Group {
    /// Stable whole-layout tab id; never the tab's current index.
    pub tab_id: u64,
    pub tab_name: String,
    /// Zero-based reading order among this tab's populated views.
    pub view_index: usize,
    pub slot: usize,
    pub active: bool,
    pub entries: Vec<Entry>,
}

/// Occurrence identity: a path alone cannot distinguish duplicate views or tabs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EditorRowId {
    pub tab_id: u64,
    pub slot: usize,
    pub file_slot: usize,
    pub path: PathBuf,
}

impl Group {
    pub fn row_id(&self, index: usize) -> EditorRowId {
        EditorRowId { tab_id: self.tab_id, slot: self.slot, file_slot: self.entries[index].mark.unwrap_or(0), path: self.entries[index].path.clone() }
    }
}

pub type EditorSelection = super::interaction::FileSelection<EditorRowId>;

impl EditorSelection {
    pub fn click(&mut self, rows: &[EditorRowId], id: EditorRowId, ctrl: bool, shift: bool) {
        if !rows.contains(&id) { return; }
        self.retain(rows);
        self.pick(rows, id, ctrl, shift);
    }

    pub fn clear(&mut self) { *self = Self::default(); }

    pub fn remap_occurrences(&mut self, remap: &std::collections::BTreeMap<(u64, usize), usize>) {
        self.remap(|id| if let Some(slot) = remap.get(&(id.tab_id, id.slot)) { id.slot = *slot; });
    }

    pub fn rebind(&mut self, old: &Path, new: &Path) {
        self.remap(|id| if id.path == old { id.path = new.to_path_buf(); });
    }
}

pub fn displayed_rows(groups: &[Group]) -> Vec<EditorRowId> {
    groups.iter().flat_map(|group| (0..group.entries.len()).map(|index| group.row_id(index))).collect()
}

#[derive(Debug, PartialEq)]
pub enum EditorAction {
    Progress(crate::storage::take_progress::Pick),
    Select { id: EditorRowId, ctrl: bool, shift: bool },
    /// Make this view the active one (row click of a view with no file laid over it).
    Activate(u64, usize),
    /// Row click of a view with a file laid over it: as a click on that file's name tag
    /// (tab id, slot, 0 = the view's own file / 1 = the laid-over file): the view becomes the active
    /// one and that file's markers are hidden / shown.
    ToggleShown(u64, usize, usize),
    /// Close this view's file (× on its own file).
    Close(u64, usize),
    /// Take the file laid over this view off (× on the laid-over file).
    OverlayOff(u64, usize, usize),
    /// Add this folder to WORKSPACE (`폴더 추가`).
    AddFolder(PathBuf),
    /// `폴더 추가` while WORKSPACE is full: say why.
    Full,
    Command { command: Command, row: EditorRowId, selected: BTreeSet<EditorRowId> },
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(EditorAction) = |action| match action {
    EditorAction::Progress { .. } | EditorAction::Select { .. } | EditorAction::Activate { .. }
    | EditorAction::ToggleShown { .. } | EditorAction::Close { .. } | EditorAction::OverlayOff { .. }
    | EditorAction::AddFolder { .. } | EditorAction::Full { .. } | EditorAction::Command { .. } => (),
};

/// Files listed, laid-over ones included.
pub fn count(groups: &[Group]) -> usize {
    groups.iter().map(|g| g.entries.len()).sum()
}

pub fn title(groups: &[Group]) -> String {
    format!("OPEN EDITORS ({})", count(groups))
}

/// The layout name and its view's reading-order number, also shown for a single group.
pub fn group_title(group: &Group) -> String {
    format!("{} · View {}", group.tab_name, group.view_index + 1)
}

/// A row's text in pieces: (file name, " …" / " · Hidden" suffix, folder name).
fn row_parts(e: &Entry) -> (String, String, String) {
    let mut suffix = String::new();
    if e.dirty { suffix.push('*'); }
    if e.loading {
        suffix.push_str(" …");
    }
    if e.hidden {
        suffix.push_str(" · Hidden");
    }
    let folder = e.host.clone().unwrap_or_else(|| e.path.parent().and_then(Path::file_name).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    (file_name_or_path(&e.path), suffix, folder)
}

/// A row's text: (name with " …" / " · Hidden", folder name).
#[cfg(test)]
pub fn row_text(e: &Entry) -> (String, String) {
    let (name, suffix, folder) = row_parts(e);
    (name + &suffix, folder)
}

/// `name` with only `keep` characters of the part before its ending: the first two thirds and
/// the last third, "…" between them, and the ending (".takm" / ".tak") always whole.
pub fn middle_cut(name: &str, keep: usize) -> String {
    let (stem, ending) = split_ending(name);
    let chars: Vec<char> = stem.chars().collect();
    if keep >= chars.len() {
        return name.to_owned();
    }
    let tail = keep / 3;
    let mut s: String = chars[..keep - tail].iter().collect();
    s.push('…');
    s.extend(&chars[chars.len() - tail..]);
    s.push_str(ending);
    s
}

/// What a row shows in `avail` points: the whole name + suffix and the folder when all fits;
/// else the folder goes first; then the name is cut in the middle so its start and its whole
/// ending (.takm / .tak) stay; at the least "…" + ending.
/// `width` measures a text in the name's font; `folder_w` = the folder with its gap (0 = none).
/// Returns (text, show the folder). A few layouts per row (binary search), cached by egui.
pub fn fit(name: &str, suffix: &str, folder_w: f32, avail: f32, width: impl Fn(&str) -> f32) -> (String, bool) {
    let whole = format!("{name}{suffix}");
    let w = width(&whole);
    if w <= avail {
        return (whole, folder_w > 0.0 && w + folder_w <= avail);
    }
    let n = split_ending(name).0.chars().count();
    let (mut lo, mut hi) = (0, n.saturating_sub(1));
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if width(&format!("{}{suffix}", middle_cut(name, mid))) <= avail {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    (format!("{}{suffix}", middle_cut(name, lo)), false)
}

/// The section: header, then the groups (or the empty line). Drawn at the top of the Explorer
/// pane; it paints the whole pane's background (the WORKSPACE part paints its own again).
pub fn show(ui: &mut Ui, groups: &[Group], ws_full: bool, collapsed: &mut bool, selection: &EditorSelection, fold: &mut Option<ActionSource>) -> Option<(ActionSource, EditorAction)> {
    let mut action = None;
    ui.painter().rect_filled(ui.max_rect(), 0.0, SIDEBAR_BG);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let (h, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), Sense::click());
    chevron(ui.painter(), pos2(h.left() + 10.0, h.center().y), !*collapsed, ICON_FG);
    ui.painter().with_clip_rect(h).text(pos2(h.left() + 20.0, h.center().y), Align2::LEFT_CENTER, title(groups), FontId::proportional(11.5), FG);
    if hresp.clicked() {
        *collapsed = !*collapsed;
        *fold = Some(widget_source(&hresp, Via::Panel));
    }
    let preview_selection = menu::preview(Section::Editors).filter(|names| names.len() > 1).map(|names| {
        let mut picked = EditorSelection::default();
        picked.selected = groups.iter().flat_map(|group| group.entries.iter().enumerate().filter_map(|(index, entry)| {
            names.iter().any(|name| name.eq_ignore_ascii_case(&entry_name(entry))).then(|| group.row_id(index))
        })).collect();
        picked
    });
    let selection = preview_selection.as_ref().unwrap_or(selection);
    if selection.selected.len() > 1 {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
        ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(pos2(r.left() + 20.0, r.center().y), Align2::LEFT_CENTER,
            format!("{} selected", selection.selected.len()), FontId::proportional(11.0), FG);
    }
    if *collapsed { return None; }
    if groups.is_empty() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
        ui.painter().with_clip_rect(r).text(pos2(r.left() + 20.0, r.center().y), Align2::LEFT_CENTER, EMPTY, FontId::proportional(12.0), FG_DIM);
        return None;
    }
    let max_h = (ui.available_height() * 0.5).max(ROW_H * 3.0);
    let area = crate::model::action_source::Scroll::Editors.restore(ui.ctx(), ScrollArea::vertical());
    let list = area.id_salt("open_editors").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for g in groups {
            group_header(ui, g);
            for (j, e) in g.entries.iter().enumerate() {
                if let Some(a) = row(ui, g, j, e, ws_full, selection, groups) {
                    action = Some(a);
                }
            }
        }
    });
    crate::model::action_source::Scroll::Editors.record(ui.ctx(), list.state.offset.y);
    action
}

fn group_header(ui: &mut Ui, group: &Group) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), GROUP_H), Sense::hover());
    if !ui.is_rect_visible(r) { return; }
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let y = r.center().y + 1.0;
    let shown = p.text(pos2(r.left() + 20.0, y), Align2::LEFT_CENTER, group_title(group), FontId::proportional(11.5), if group.active { CHOSEN } else { FG });
    if group.active {
        p.text(pos2(shown.right() + 6.0, y), Align2::LEFT_CENTER, CHOSEN_VIEW, FontId::proportional(11.0), FG_DIM);
    }
}

pub fn entry_path(entry: &Entry) -> &Path {
    entry.remote.as_ref().map_or(entry.path.as_path(), |location| Path::new(&location.path))
}

fn entry_name(entry: &Entry) -> String {
    if let Some(location) = &entry.remote {
        return location.path.rsplit(['/', '\\']).next().unwrap_or(&location.path).to_owned();
    }
    file_name_or_path(&entry.path)
}

fn editor_menu(groups: &[Group], entry: &Entry, row: &EditorRowId, selected: &EditorSelection) -> menu::Menu {
    if selected.selected.contains(row) && selected.selected.len() > 1 {
        let mut entries = Vec::new();
        let mut local = std::collections::HashSet::new();
        let mut progress = false;
        for group in groups {
            for (index, entry) in group.entries.iter().enumerate() {
                if !selected.selected.contains(&group.row_id(index)) { continue; }
                entries.push(entry);
                if entry.remote.is_none() { local.insert(&entry.path); }
                progress |= menu::takm(entry_path(entry)) && entry.connected && !entry.loading;
            }
        }
        let takes = menu::Conversions::editors(entries.into_iter());
        return menu::batch(selected.selected.len(), takes.len(), local.len(), progress, 0, 0, false, true);
    }
    menu::editors_file(menu::take(entry_path(entry)), entry.connected && !entry.loading && menu::may_write(entry_path(entry)),
        entry.dirty && entry.connected && !entry.loading, row.file_slot > 0, entry.add_folder.is_none(),
        entry.remote.is_none(), groups.len() > 1, groups.iter().any(|g| g.entries.iter().all(|entry| !entry.dirty)),
        row.file_slot == 0 && groups.iter().any(|g| g.tab_id == row.tab_id && g.slot == row.slot && g.entries.len() > 1),
        entry.reconstruct)
}

fn row(ui: &mut Ui, g: &Group, j: usize, e: &Entry, ws_full: bool, selection: &EditorSelection, groups: &[Group]) -> Option<(ActionSource, EditorAction)> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    if !ui.is_rect_visible(rect) { return None; }
    let resp = ui.interact(rect, ui.id().with(("open-editor-row", g.tab_id, g.slot, j, &e.path)), Sense::click());
    crate::ui::key_focus::region(ui, rect.intersect(ui.clip_rect()), crate::ui::key_focus::Target::Editors);
    let row_id = g.row_id(j);
    let selected = selection.selected.contains(&row_id);
    let cy = rect.center().y;
    // × and `폴더 추가` are registered after the row, so they get their clicks.
    let x_rect = Rect::from_center_size(pos2(rect.left() + CLOSE_X, cy), vec2(20.0, 20.0));
    let x_resp = ui.interact(x_rect, ui.id().with(("open_editor_close", g.tab_id, g.slot, j)), Sense::click());
    let button = e.add_folder.as_ref().map(|dir| {
        let galley = ui.painter().layout_no_wrap(ADD_FOLDER.to_owned(), FontId::proportional(11.0), Color32::WHITE);
        let w = galley.size().x + 12.0;
        let r = Rect::from_min_size(pos2(rect.right() - 6.0 - w, cy - 8.0), vec2(w, 16.0));
        (dir, r, ui.interact(r, ui.id().with(("open_editor_add", g.tab_id, g.slot, j)), Sense::click()))
    });

    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if selected {
        p.rect_filled(rect, 0.0, ACTIVE_SEL_BG);
    } else if resp.hovered() {
        p.rect_filled(rect, 0.0, HOVER_BG);
    }
    if x_resp.hovered() {
        p.rect_filled(x_rect.shrink(2.0), 3.0, Color32::from_rgba_unmultiplied(0x5a, 0x5d, 0x5e, 0x50));
    }
    theme::paint_cross(&p, x_rect.center(), 4.0, false, Stroke::new(1.2_f32, CLOSE_FG));

    let dim = |c: Color32| if e.hidden { c.gamma_multiply(0.35) } else { c };
    let mark = pos2(rect.left() + MARK_X, cy);
    match e.mark {
        Some(0) => {
            p.circle_filled(mark, 4.5, dim(theme::ASSET_COLORS[0]));
        }
        Some(_) => {
            p.circle_stroke(mark, 4.5, Stroke::new(scene::OVERLAY_RING_W, dim(theme::OVERLAY_COLORS[e.mark.expect("overlay mark") - 1])));
        }
        None => file_icon(&p, mark, TAK_ICON),
    }

    let mut right = rect.right() - 6.0;
    if let Some((_, r, b)) = &button {
        let (fill, text) = if ws_full {
            (Color32::from_gray(0x3a), DIM)
        } else if b.hovered() {
            (Color32::from_rgb(0x11, 0x77, 0xbb), Color32::WHITE)
        } else {
            (BUTTON_BG, Color32::WHITE)
        };
        p.rect_filled(*r, 3.0, fill);
        p.text(r.center(), Align2::CENTER_CENTER, ADD_FOLDER, FontId::proportional(11.0), text);
        right = r.left() - 6.0;
    }

    let target = e.remote.clone().map_or_else(|| crate::storage::take_progress::Target::Local(e.path.clone()),
        crate::storage::take_progress::Target::Remote);
    let mark_id = ui.id().with(("editor-progress", g.tab_id, g.slot, j));
    if let Some((source, pick)) = crate::ui::explorer::progress_mark::row_mark(ui, rect, rect.left(), mark_id, target,
        e.progress, None, e.connected) {
        return Some((source, EditorAction::Progress(pick)));
    }
    // Name, then the folder dim. Too narrow: the folder goes, then the name is cut in the middle
    // with its ending kept (`fit`); × and button stay.
    let (name, suffix, folder) = row_parts(e);
    let color = if e.hidden {
        FG_DIM
    } else if selected {
        Color32::WHITE
    } else {
        FG
    };
    let (name_font, folder_font) = (FontId::proportional(13.0), FontId::proportional(11.5));
    let folder_w = if folder.is_empty() { 0.0 } else { FOLDER_GAP + ui.fonts(|f| f.layout_no_wrap(folder.clone(), folder_font.clone(), FG_DIM).size().x) };
    let avail = right - rect.left() - NAME_X;
    let (shown, with_folder) = fit(&name, &suffix, folder_w, avail, |s| ui.fonts(|f| f.layout_no_wrap(s.to_owned(), name_font.clone(), color).size().x));
    let mut job = LayoutJob::default();
    job.append(&shown, 0.0, egui::TextFormat::simple(name_font, color));
    if with_folder {
        job.append(&folder, FOLDER_GAP, egui::TextFormat::simple(folder_font, FG_DIM));
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    // Never under the button, even when "…" + ending alone is wider than the room.
    let text_clip = Rect::from_min_max(rect.min, pos2(right.max(rect.left() + NAME_X), rect.max.y)).intersect(ui.clip_rect());
    p.with_clip_rect(text_clip).galley(pos2(rect.left() + NAME_X, cy - galley.size().y / 2.0), galley, FG);

    let preview = menu::preview(Section::Editors).is_some() && menu::matches_preview(Section::Editors, &entry_name(e));
    if let Some((source, command)) = menu::popup(ui, &resp, Section::Editors, preview, || editor_menu(groups, e, &row_id, selection)) {
        let selected = if selected { selection.selected.clone() } else { BTreeSet::from([row_id.clone()]) };
        return Some((source, EditorAction::Command { command, row: row_id, selected }));
    }
    if resp.secondary_clicked() && !selected {
        return Some((widget_source(&resp, Via::List), EditorAction::Select { id: row_id, ctrl: false, shift: false }));
    }
    let modifiers = ui.input(|input| input.modifiers);
    if (modifiers.ctrl || modifiers.command || modifiers.shift) && (resp.clicked() || x_resp.clicked() || button.as_ref().is_some_and(|(_, _, response)| response.clicked())) {
        let source = if resp.clicked() { widget_source(&resp, Via::List) }
            else if x_resp.clicked() { widget_source(&x_resp, Via::Button) }
            else { widget_source(&button.as_ref().unwrap().2, Via::Button) };
        return Some((source, EditorAction::Select { id: g.row_id(j), ctrl: modifiers.ctrl || modifiers.command, shift: modifiers.shift }));
    }
    if x_resp.clicked() {
        return Some((widget_source(&x_resp, Via::Button), if j == 0 { EditorAction::Close(g.tab_id, g.slot) } else { EditorAction::OverlayOff(g.tab_id, g.slot, row_id.file_slot - 1) }));
    }
    if let Some((dir, _, b)) = button {
        if b.clicked() {
            return Some((widget_source(&b, Via::Button), if ws_full { EditorAction::Full } else { EditorAction::AddFolder(dir.clone()) }));
        }
    }
    if !resp.clicked() {
        return None;
    }
    // A view with a file laid over it: the row is that file's name tag (1 / 2).
    Some((widget_source(&resp, Via::List), match e.mark {
        Some(which) => EditorAction::ToggleShown(g.tab_id, g.slot, which),
        None => EditorAction::Activate(g.tab_id, g.slot),
    }))
}

#[cfg(test)]
mod tests;
