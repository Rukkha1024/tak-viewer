//! The state last recorded, and the comparison that finds what a person changed.
use super::*;
use super::records::{layout_document, layout_overlays};
use crate::ui::panels::fold_keys;
use tak_core::edit::EditError;

/// What a person can change about a shown file, as last recorded (the view's own types).
#[derive(Clone)]
pub(super) struct FileBase {
    pub(super) file: PathBuf,
    file_id: usize,
    frame: i64,
    cam: Camera,
    selection: Selection,
    range: Range,
    playback_controls: PlaybackControls,
    plate: Option<usize>,
    speed: f64,
    folds: HashSet<FoldKey>,
    cells: crate::ui::graph::cells::Arrangement,
}

impl FileBase {
    fn of(v: &View) -> Option<FileBase> {
        Some(FileBase {
            file: v.path()?.to_path_buf(),
            file_id: v.file_id,
            frame: v.pb.frame,
            cam: v.cam,
            selection: v.selection(),
            range: v.range,
            playback_controls: v.pb.controls(),
            plate: v.plate,
            speed: v.pb.speed,
            folds: v.data.as_ref().map(|data| fold_keys(data, &v.labels.collapsed)).unwrap_or_default(),
            cells: v.graph.arrangement(),
        })
    }
}

/// The state last recorded.
pub(super) struct Base {
    pub(super) views: [Option<FileBase>; MAX_VIEWS],
    pub(super) layout: LayoutSnap,
    options: Options,
    pub(super) folders: Folders,
    sort: comment_list::Sort,
}

impl TakViewerApp {
    /// The state now, all of it (first frame, or taken as it is).
    fn base_now(&self) -> Base {
        let views: [Option<FileBase>; MAX_VIEWS] = std::array::from_fn(|k| FileBase::of(&self.views[k]));
        Base { layout: self.layout_now(), views, options: Options::of(&self.settings), folders: Folders::of(&self.workspace, &self.explorer), sort: self.comment_sort }
    }

    /// Explicit list gestures share any layout action (plain overlay row click) in this gesture.
    pub(in crate::app) fn record_editor_selection(&mut self, before: crate::ui::explorer::open_editors::EditorSelection, seen: u64) {
        if let Some(base) = &mut self.history.base { base.layout.editor_selection = self.editor_selection.clone(); }
        if self.no_persist || before == self.editor_selection { return; }
        // The layout already contains both sides of this list selection.
        if self.history.seen > seen && self.history.seen_layout { return; }
        self.push_history(vec![Part::EditorSelection { before, after: self.editor_selection.clone() }]);
    }

    /// Plain activation keeps its historical undo behavior while remembering the selected
    /// row for a later close and for any existing layout action.
    pub(in crate::app) fn absorb_plain_editor_selection(&mut self) {
        if let Some(base) = &mut self.history.base { base.layout.editor_selection = self.editor_selection.clone(); }
    }

    /// A view about to close: the log tells which overlays it had, and a save that ends before the
    /// next `observe` finds its file by the document (`rebind_saved_history`).
    pub(in crate::app) fn remember_closing(&mut self, slot: usize) {
        let v = &self.views[slot];
        if let Some(base) = self.history.base.as_mut().filter(|b| b.layout.files[slot].as_deref() == v.target()) {
            base.layout.documents[slot] = layout_document(v);
            base.layout.overlays[slot] = layout_overlays(v).map(|path| path.map(Path::to_path_buf));
        }
    }

    /// End of every frame: record what a person changed (see the module text). Not while a
    /// mouse button is down, a text field has the keyboard or a capture runs.
    pub(in crate::app) fn observe_frame(&mut self, ctx: &egui::Context) {
        if self.capture.is_some() || ctx.input(|i| i.pointer.any_down()) || self.typing(ctx) {
            return;
        }
        self.observe(true);
    }

    /// Compare the state with the base; `record` = push what changed as actions (false = only
    /// take it as it is, e.g. after an undo). Command runs never record.
    pub(in crate::app) fn observe(&mut self, record: bool) {
        if self.overlay_owner_scope { return; }
        let record = record && !self.no_persist;
        let Some(mut base) = self.history.base.take() else {
            self.history.base = Some(Box::new(self.base_now()));
            return;
        };
        // Tab switching has its own explicit history part. Comparing the newly active
        // runtime to the previous tab would invent opens, closes and viewing changes.
        if base.layout.tab != self.layout_tabs.active_id() {
            *base = self.base_now();
            self.history.base = Some(base);
            self.history.quiet_layout = false;
            self.history.quiet_all = false;
            return;
        }
        if std::mem::take(&mut self.history.quiet_all) {
            *base = self.base_now();
            self.history.base = Some(base);
            return;
        }
        let mut file_parts = Vec::new();
        let mut app_parts = Vec::new();
        // The document arrives after a markers-first open. `rebind_saved_history` tells by it
        // which files of the layout a save renamed.
        for k in 0..MAX_VIEWS {
            let v = &self.views[k];
            if base.layout.files[k].as_deref() == v.path() && v.edit_document.is_some()
                && !base.layout.documents[k].as_ref().zip(v.edit_document.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b)) {
                base.layout.documents[k] = v.edit_document.clone();
            }
        }
        let marker_edit = self.marker_edit();
        let frame_edit = self.frame_edit();
        let quiet_layout = std::mem::take(&mut self.history.quiet_layout);
        let shape = dock::shape(&self.dock);
        let same_files = (0..MAX_VIEWS).all(|k| {
            let v = &self.views[k];
            v.target() == base.layout.files[k].as_deref() && layout_overlays(v) == base.layout.overlays[k].each_ref().map(|path| path.as_deref()) && v.shown == base.layout.shown[k]
        });
        if shape != base.layout.shape || self.hidden != base.layout.hidden || !same_files {
            let after = self.layout_now();
            let before = std::mem::replace(&mut base.layout, after.clone());
            if record && !quiet_layout {
                app_parts.push(Part::Layout { before: Box::new(before), after: Box::new(after) });
            }
        }
        for k in 0..MAX_VIEWS {
            let v = &mut self.views[k];
            if v.data.is_none() {
                base.views[k] = None;
                continue;
            }
            if v.loading.is_some() {
                // Another file is coming: the shown one keeps its base until it is replaced.
                continue;
            }
            if v.fresh {
                // Just shown with its spot / framing: taken as it is once the framing is done.
                if !v.fit_pending {
                    v.fresh = false;
                    base.views[k] = FileBase::of(v);
                }
                continue;
            }
            let Some(b) = base.views[k].as_mut().filter(|b| b.file_id == v.file_id) else {
                base.views[k] = FileBase::of(v);
                continue;
            };
            let mut parts = Vec::new();
            // A Frames edit whose boxes were dragged (v0.17.3): the frame is its draft until
            // Enter (one action with the comment) or Esc (put back), like the marker edit below.
            let frame_draft = frame_edit == Some((k, v.file_id));
            if !frame_draft && !v.pb.playing && v.pb.frame != b.frame {
                parts.push(Part::Frame { file: b.file.clone(), before: b.frame, after: v.pb.frame });
                b.frame = v.pb.frame;
            }
            if v.cam != b.cam {
                parts.push(Part::Camera { file: b.file.clone(), before: b.cam, after: v.cam });
                b.cam = v.cam;
            }
            // The marker edit of a comment (v0.17.1): the selection is its draft until Enter
            // (one action with the comment) or Esc (put back), so it is not compared meanwhile.
            let drafting = marker_edit == Some((k, v.file_id));
            if !drafting && !v.selection_is(&b.selection) {
                let after = v.selection();
                let before = std::mem::replace(&mut b.selection, after.clone());
                parts.push(Part::Selection { file: b.file.clone(), before, after });
            }
            if v.range != b.range {
                parts.push(Part::Range { file: b.file.clone(), before: b.range, after: v.range });
                b.range = v.range;
            }
            if v.pb.controls() != b.playback_controls {
                let after = v.pb.controls();
                let before = std::mem::replace(&mut b.playback_controls, after);
                parts.push(Part::PlaybackControls { file: b.file.clone(), before, after });
            }
            if v.plate != b.plate {
                parts.push(Part::Plate { file: b.file.clone(), before: b.plate, after: v.plate });
                b.plate = v.plate;
            }
            if v.pb.speed != b.speed {
                parts.push(Part::Speed { file: b.file.clone(), before: b.speed, after: v.pb.speed });
                b.speed = v.pb.speed;
            }
            let folds = v.data.as_ref().map(|data| fold_keys(data, &v.labels.collapsed)).unwrap_or_default();
            if folds != b.folds {
                let before = std::mem::replace(&mut b.folds, folds.clone());
                parts.push(Part::Folds { file: b.file.clone(), before, after: folds });
            }
            if !v.graph.is(&b.cells) {
                let after = v.graph.arrangement();
                let before = std::mem::replace(&mut b.cells, after.clone());
                // The first arrangement of a file is no action, and not the user's choice.
                if before.layout.is_some() {
                    if record && before.layout != after.layout {
                        graph_conveniences::remember(&mut self.settings, &mut self.graph_source, v);
                    }
                    parts.push(Part::GraphCells { file: b.file.clone(), before, after });
                }
            }
            if record {
                file_parts.extend(parts.into_iter().map(|part| Part::View {
                    tab: base.layout.tab, slot: k, part: Box::new(part),
                }));
            }
        }
        if !base.options.same(&self.settings) {
            let after = Options::of(&self.settings);
            let before = std::mem::replace(&mut base.options, after.clone());
            if record {
                app_parts.push(Part::Options { before: Box::new(before), after: Box::new(after) });
            }
        }
        if !base.folders.same(&self.workspace, &self.explorer) {
            let after = Folders::of(&self.workspace, &self.explorer);
            let before = std::mem::replace(&mut base.folders, after.clone());
            if record {
                app_parts.push(Part::Folders { before: Box::new(before), after: Box::new(after) });
            }
        }
        if base.sort != self.comment_sort {
            let before = std::mem::replace(&mut base.sort, self.comment_sort);
            if record {
                app_parts.push(Part::Sort { before, after: self.comment_sort });
            }
        }
        self.history.base = Some(base);
        // What belongs to files first, then what belongs to the whole app.
        self.push_history(file_parts);
        self.push_history(app_parts);
    }

    /// A comment was added, edited or deleted in view `slot` (its line is on its way to the
    /// file): one action, with the picked range it cleared and the change of the selection it
    /// made (v0.17.1: a new comment is selected, a deleted one is not any more; the marker
    /// selection picked during a marker edit) and the frame a dragged frame box of a Frames edit
    /// moved (v0.17.3). Call `observe(true)` before the change.
    pub(in crate::app) fn push_comment(&mut self, slot: usize, change: Change, cleared: Range) {
        let v = &self.views[slot];
        let Some(file) = v.path().map(Path::to_path_buf) else { return };
        let (range, now) = (v.range, v.selection());
        let mut parts = vec![Part::Comment { file: file.clone(), change, cleared }];
        if let Some(b) = self.history.base.as_mut().and_then(|b| b.views[slot].as_mut()).filter(|b| b.file_id == v.file_id) {
            b.range = range;
            if !v.pb.playing && b.frame != v.pb.frame {
                parts.push(Part::Frame { file: file.clone(), before: b.frame, after: v.pb.frame });
                b.frame = v.pb.frame;
            }
            if b.selection != now {
                let before = std::mem::replace(&mut b.selection, now.clone());
                parts.push(Part::Selection { file, before, after: now });
            }
        }
        if !self.no_persist {
            let parts = parts.into_iter().map(|part| self.view_undo_part(slot, part)).collect();
            self.push_history(parts);
        }
    }

    /// Publish a prepared marker edit as exactly one global history action. Stale/no-op jobs
    /// never call `History::push`; selection is carried inside the same patch.
    pub(in crate::app) fn commit_marker_edit(&mut self, slot: usize, patch: Arc<EditPatch>) -> Result<(), EditError> {
        let result = self.commit_marker_edit_ref(slot, &patch);
        if result.is_err() {
            // A rejected worker result can own the last copy of full-length edited tracks.
            drop_later(Some(patch));
        }
        result
    }

    fn commit_marker_edit_ref(&mut self, slot: usize, patch: &Arc<EditPatch>) -> Result<(), EditError> {
        let explicit_remote_probe=self.remote.write_probe && self.views.get(slot).is_some_and(|view|view.remote.is_some());
        if self.no_persist && !explicit_remote_probe && !self.label_shot_in_progress(slot)
            && !self.edit_benchmark_view(slot)
        {
            return Err(EditError::Other("명령 실행에서는 편집할 수 없어요".into()));
        }
        self.observe(true);
        let file = self.views.get(slot).and_then(View::path).ok_or(EditError::NotLoaded)?.to_path_buf();
        self.views[slot].apply_marker_patch(patch, true)?;
        self.push_history(vec![self.view_undo_part(slot, Part::MarkerEdit { file, patch: patch.clone() })]);
        self.observe(false);
        Ok(())
    }

    /// Apply a finished refresh without recording its selection remap as a second user action.
    pub(in crate::app) fn publish_marker_view(&mut self, slot: usize, data: tak_core::view_data::ViewData) -> Result<(), EditError> {
        self.observe(true);
        self.views.get_mut(slot).ok_or(EditError::NotLoaded)?.publish_edited_view(data)?;
        self.observe(false);
        Ok(())
    }

    /// Called only after the user chooses Discard. Other files' global history is kept.
    pub(in crate::app) fn discard_marker_edits(&mut self, slot: usize) -> Result<(), EditError> {
        self.observe(true);
        let view = self.views.get_mut(slot).ok_or(EditError::NotLoaded)?;
        let session = view.edit_document.as_ref().ok_or(EditError::NotLoaded)?;
        let mut document = session.lock().map_err(|_| EditError::Other("편집 문서를 열 수 없어요".into()))?;
        let discarded = document.snapshot();
        let id = document.id();
        let saved = document.saved_revision();
        document.discard_unsaved();
        view.edit_refresh = Some(document.revision());
        view.edit_selection = None;
        drop(document);
        view.notify_editor_updates();
        drop_later(Some(discarded));
        self.history.forget_marker_document(id, saved);
        self.observe(false);
        Ok(())
    }

    /// Tests: take everything as it is now (setup that is not a person's action).
    #[cfg(test)]
    pub(in crate::app) fn quiet(&mut self) {
        self.observe(false);
    }
}
