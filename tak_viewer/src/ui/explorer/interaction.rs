//! Shared file list selection, WORKSPACE clipboard, and inline disk name draft.

use super::*;
use crate::storage::file_ops::{self, Op};
use crate::ui::input::raw_press;
use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver};

pub type Selection = FileSelection<PathBuf>;

/// Both lists draw and dispatch from the set. Only pick order can tell which
/// row should take over when Ctrl removes the current Shift anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSelection<T> {
    pub selected: BTreeSet<T>,
    anchor: Option<T>,
    pick_order: Vec<T>,
    range_basis: Option<Vec<T>>,
}

impl<T> Default for FileSelection<T> {
    fn default() -> Self {
        Self { selected: BTreeSet::new(), anchor: None, pick_order: Vec::new(), range_basis: None }
    }
}

impl<T: Clone + Ord + Send + 'static> FileSelection<T> {
    fn replace(&mut self, next: Self) {
        let old = std::mem::replace(self, next);
        if old.selected.len() > 512 { crate::platform::work_queue::drop_later(Some(old)); }
    }

    pub(super) fn pick(&mut self, rows: &[T], id: T, ctrl: bool, shift: bool) {
        if shift {
            let Some(end) = rows.iter().position(|row| row == &id) else { return };
            let start = self.anchor.as_ref().and_then(|anchor| rows.iter().position(|row| row == anchor));
            // Each Ctrl+Shift gesture rebuilds from the original picks, so the range can shrink.
            let mut next = Self { anchor: Some(rows[start.unwrap_or(end)].clone()), ..Self::default() };
            if ctrl {
                let basis = self.range_basis.take().filter(|_| start.is_some())
                    .unwrap_or_else(|| std::mem::take(&mut self.pick_order));
                next.selected.extend(basis.iter().cloned());
                next.pick_order = basis.clone();
                next.range_basis = Some(basis);
            }
            let start = start.unwrap_or(end);
            for row in &rows[start.min(end)..=start.max(end)] {
                if next.selected.insert(row.clone()) { next.pick_order.push(row.clone()); }
            }
            next.pick_order.retain(|row| row != &id);
            next.pick_order.push(id);
            self.replace(next);
        } else if ctrl {
            self.range_basis = None;
            if self.selected.remove(&id) {
                self.pick_order.retain(|row| row != &id);
                if self.anchor.as_ref() == Some(&id) {
                    self.anchor = self.pick_order.iter().rev().find(|row| rows.contains(row)).cloned();
                }
            } else {
                self.selected.insert(id.clone());
                self.pick_order.push(id.clone());
                self.anchor = Some(id);
            }
        } else {
            self.replace(Self {
                selected: BTreeSet::from([id.clone()]), anchor: Some(id.clone()),
                pick_order: vec![id], range_basis: None,
            });
        }
    }

    pub fn all(&mut self, rows: &[T]) {
        let anchor = self.anchor.as_ref().filter(|id| rows.contains(id)).or_else(|| rows.first()).cloned();
        self.replace(Self { selected: rows.iter().cloned().collect(), anchor, pick_order: rows.to_vec(), range_basis: None });
    }

    pub fn retain(&mut self, rows: &[T]) {
        let count = self.selected.len();
        self.selected.retain(|id| rows.contains(id));
        if count == self.selected.len() { return; }
        self.pick_order.retain(|id| self.selected.contains(id));
        if self.anchor.as_ref().is_some_and(|id| !self.selected.contains(id)) {
            self.anchor = None;
            self.range_basis = None;
        } else if let Some(basis) = &mut self.range_basis {
            basis.retain(|id| self.selected.contains(id));
        }
    }

    pub(super) fn remap(&mut self, update: impl Fn(&mut T)) {
        self.selected = std::mem::take(&mut self.selected).into_iter().map(|mut id| { update(&mut id); id }).collect();
        for id in self.anchor.iter_mut().chain(&mut self.pick_order).chain(self.range_basis.iter_mut().flatten()) {
            update(id);
        }
    }
}

impl Selection {
    pub fn click(&mut self, rows: &[PathBuf], path: PathBuf, ctrl: bool, shift: bool) {
        self.pick(rows, path, ctrl, shift);
    }

    pub fn moved(&mut self, from: &Path, to: &Path) {
        if self.selected.contains(from) {
            self.remap(|path| if path.as_path() == from { *path = to.to_path_buf(); });
        }
    }

    pub fn moved_files(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        if let [(from, to)] = pairs { return self.moved(from, to); }
        // A batch cut can move every picked file. Walk the pick history just once.
        let moved: HashMap<_, _> = pairs.iter().filter(|(from, _)| self.selected.contains(from))
            .map(|(from, to)| (from.as_path(), to)).collect();
        if !moved.is_empty() {
            self.remap(|path| if let Some(to) = moved.get(path.as_path()) { path.clone_from(to); });
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind { Rename, NewFolder }

pub(super) struct DiskEdit {
    kind: EditKind,
    anchor: PathBuf,
    name: String,
    initial: Option<Receiver<String>>,
    focus: bool,
    pending: bool,
    error: Option<String>,
}

pub(super) struct RowEdit {
    kind: EditKind,
    anchor: PathBuf,
    error: Option<String>,
}

impl RowEdit {
    pub(super) fn insert(self, rows: &mut Vec<Row>) {
        let Some(index) = rows.iter().position(|row| row.path() == Some(self.anchor.as_path())) else { return };
        let depth = rows[index].depth();
        let index = match self.kind {
            EditKind::Rename => index + 1,
            EditKind::NewFolder => {
                rows.insert(index + 1, Row::NewFolder { depth: depth + 1, path: self.anchor });
                index + 2
            }
        };
        if let Some(text) = self.error { rows.insert(index, Row::EditError { depth, text }); }
    }
}

impl DiskEdit {
    fn new(ctx: &egui::Context, kind: EditKind, anchor: PathBuf) -> Self {
        let (name, initial) = match kind {
            EditKind::Rename => (file_ops::name_of(&anchor), None),
            EditKind::NewFolder => {
                let parent = anchor.clone();
                (String::new(), Some(crate::platform::work_queue::spawn(ctx, move || file_ops::free_folder_name(&parent, "New Folder"))))
            }
        };
        Self { kind, anchor, name, initial, focus: true, pending: false, error: None }
    }
}

impl ExplorerState {
    pub fn start_disk_edit(&mut self, ctx: &egui::Context, kind: EditKind, path: PathBuf) {
        self.disk_edit = Some(DiskEdit::new(ctx, kind, path));
        self.invalidate_rows();
    }

    pub fn disk_edit_result(&mut self, error: Option<String>) {
        if let Some(edit) = &mut self.disk_edit {
            if !edit.pending { return; }
            if let Some(why) = error {
                edit.pending = false;
                edit.focus = true;
                edit.error = Some(why);
            } else {
                self.disk_edit = None;
            }
            self.invalidate_rows();
        }
    }

    pub(super) fn row_edit(&self) -> Option<RowEdit> {
        self.disk_edit.as_ref().map(|edit| RowEdit { kind: edit.kind, anchor: edit.anchor.clone(), error: edit.error.clone() })
    }

    pub(super) fn paint_disk_edit(&mut self, ui: &mut Ui, rect: Rect, left: f32, path: &Path, kind: EditKind) -> Option<(ActionSource, WsAction)> {
        let edit = self.disk_edit.as_mut().filter(|edit| edit.anchor == path && edit.kind == kind)?;
        if let Some(rx) = &edit.initial {
            match rx.try_recv() {
                Ok(name) => edit.name = name,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.painter().text(pos2(left, rect.center().y), Align2::LEFT_CENTER, "New Folder…", FontId::proportional(13.0), FG);
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => edit.name = "New Folder".into(),
            }
            edit.initial = None;
        }
        let box_rect = Rect::from_min_max(pos2(left, rect.top() + 1.0), pos2(rect.right() - 6.0, rect.bottom() - 1.0));
        let id = egui::Id::new(("ws_disk_edit", path, kind == EditKind::Rename));
        let edge = if edit.error.is_some() { Color32::LIGHT_RED } else { FOCUS_OUTLINE };
        ui.painter().rect(box_rect, 1.0, INPUT_BG, Stroke::new(1.0, edge));
        let response = ui.put(box_rect, egui::TextEdit::singleline(&mut edit.name)
            .id(id).clip_text(true).frame(false).font(FontId::proportional(12.5)).interactive(!edit.pending));
        if edit.pending { return None; }
        let focus = std::mem::take(&mut edit.focus);
        if focus {
            response.request_focus();
            select_all(ui.ctx(), id, &edit.name);
            return None;
        }
        if raw_press(ui, egui::Key::Escape) {
            self.disk_edit = None;
            self.invalidate_rows();
            return None;
        }
        let outside = ui.input(|i| i.focused && i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|pos| !box_rect.contains(pos)));
        if !raw_press(ui, egui::Key::Enter) && !outside { return None; }
        let name = match file_ops::check_name(&edit.name) {
            Ok(name) => name.to_owned(),
            Err(why) => {
                edit.error = Some(why);
                response.request_focus();
                self.invalidate_rows();
                ui.ctx().request_repaint();
                return None;
            }
        };
        edit.pending = true;
        self.invalidate_rows();
        Some((text_source(&response), WsAction::CommitName(match kind {
            EditKind::Rename => Op::Rename { from: path.to_path_buf(), name },
            EditKind::NewFolder => Op::NewFolder { parent: path.to_path_buf(), name },
        })))
    }

    pub(super) fn editing_disk_name(&self, path: &Path, kind: EditKind) -> bool {
        self.disk_edit.as_ref().is_some_and(|edit| edit.anchor == path && edit.kind == kind)
    }

    #[cfg(test)]
    pub fn draft(&self) -> Option<(&str, Option<&str>, bool)> {
        self.disk_edit.as_ref().map(|edit| (edit.name.as_str(), edit.error.as_deref(), edit.pending))
    }
}
