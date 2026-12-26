//! Putting one side of an action back, and reopening a closed batch of files.
use super::*;

fn overlay_load_kept(view: &View, to: &LayoutSnap, slot: usize, index: usize) -> bool {
    view.target() == to.files[slot].as_deref()
        && view.overlay_loads[index].as_ref().is_some_and(|load| {
            to.overlays[slot][index].as_ref() == Some(&load.path) && view.overlay_path_at(index) != Some(load.path.as_path())
        })
}

/// Can an action be done now?
enum Ready {
    Go,
    /// A file it needs is being read: wait (name of the file).
    Wait(String),
    /// It cannot be done any more: drop it.
    Gone,
}

/// The side an undo (`redo` false) or a redo puts back.
fn pick<T>(redo: bool, before: T, after: T) -> T {
    if redo {
        after
    } else {
        before
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a comment part does going back (`redo` false) or forward: (line kind, comment).
fn comment_kind(change: &Change, redo: bool) -> (EventKind, &Comment) {
    match (change, redo) {
        (Change::Added(c), false) | (Change::Deleted(c), true) => (EventKind::Delete, c),
        (Change::Deleted(c), false) | (Change::Added(c), true) => (EventKind::Add, c),
        (Change::Edited { before, after }, redo) => (EventKind::Edit, pick(redo, before, after)),
        (Change::DeletedMany(items), redo) => (if redo { EventKind::Delete } else { EventKind::Add }, &items[0]),
    }
}

/// The comment as it must be now for a comment part to be done: an edit needs the other side
/// of it (nobody changed it since); an add needs it gone, a delete needs it there (`None` =
/// only presence counts).
fn comment_now(change: &Change, redo: bool) -> Option<&Comment> {
    match change {
        Change::Edited { before, after } => Some(pick(redo, after, before)),
        _ => None,
    }
}

impl TakViewerApp {
    /// A save changes the path associated with the same editable document, not its history.
    pub(in crate::app) fn rebind_saved_history(&mut self, old: &Path, new: &Path, document: DocumentId) {
        self.editor_selection.rebind(old, new);
        self.editor_batch.rebind(old, new);
        fn layout(snap: &mut LayoutSnap, old: &Path, new: &Path, id: DocumentId) {
            snap.editor_selection.rebind(old, new);
            for k in 0..MAX_VIEWS {
                for path in &mut snap.overlays[k] { if path.as_deref() == Some(old) { *path = Some(new.to_path_buf()); } }
                let same = snap.documents[k].as_ref().is_some_and(|s| s.lock().ok().is_some_and(|d| d.id() == id));
                if same && snap.files[k].as_deref() == Some(old) {
                    snap.files[k] = Some(new.to_path_buf());
                    if let Some(spot) = &mut snap.spots[k] { spot.path = new.to_string_lossy().into_owned(); }
                }
            }
        }
        for action in self.history.undo.iter_mut().chain(&mut self.history.redo) {
            for part in action {
                match part.inner_mut() {
                    Part::Frame { file, .. } | Part::Selection { file, .. } | Part::Comment { file, .. } => {
                        if file == old { *file = new.to_path_buf(); }
                    }
                    Part::MarkerEdit { file, patch } if file == old && patch.document_id() == document => *file = new.to_path_buf(),
                    _ => {}
                }
            }
        }
        if let Some(base) = &mut self.history.base {
            layout(&mut base.layout, old, new, document);
            for item in base.views.iter_mut().flatten() { if item.file == old { item.file = new.to_path_buf(); } }
        }
    }

    /// Check the exact retained runtimes native restore will consume, without taking any
    /// leaf out of its recent batch. A later refusal must not split the batch or open an
    /// earlier tab. Native marker/save ownership and adoption checks stay authoritative.
    fn editor_batch_restore_ready(&self, desired: &[TabSnapshot], files: &mut HashSet<PathBuf>) -> bool {
        for snapshot in desired {
            let Some(tab) = snapshot.layout.tab else { continue };
            let live = self.layout_tabs.tab(tab);
            let effective_views = if live.is_some() {
                if self.layout_tabs.active_id() == Some(tab) { Some(&self.views) }
                else { live.and_then(|tab| tab.layout.as_ref()).map(|runtime| &runtime.views) }
            } else {
                let retained = self.layout_tabs.closed_items().rev().find_map(|item| match item {
                    layout_tabs::ClosedItem::Tab(closed) if closed.tab.id == tab => Some(closed),
                    _ => None,
                });
                if let Some(runtime) = retained.and_then(|closed| closed.tab.layout.as_ref()) {
                    if runtime.views.iter().enumerate().any(|(slot, view)|
                        runtime.marker_ui[slot].has_pending_work() || !self.retained_view_ready(view)) {
                        return false;
                    }
                    for view in &runtime.views { Self::add_view_file_identities(view, files); }
                    Some(&runtime.views)
                } else { None }
            };
            for slot in 0..MAX_VIEWS {
                let Some(path) = snapshot.layout.files[slot].as_deref() else { continue };
                // restore_layout keeps an occurrence already present at this destination.
                if effective_views.is_some_and(|views| views[slot].target() == Some(path)) { continue; }
                let retained = self.layout_tabs.closed_items().rev().find_map(|item| match item {
                    layout_tabs::ClosedItem::View { tab_id, index, view }
                        if *tab_id == tab && *index == slot && view.view.file_id == snapshot.layout.file_ids[slot]
                            && view.view.target() == Some(path) => Some(view),
                    _ => None,
                });
                if let Some(closed) = retained {
                    if closed.marker_ui.has_pending_work() || !self.retained_view_ready(&closed.view) { return false; }
                    Self::add_view_file_identities(&closed.view, files);
                }
            }
        }
        true
    }

    /// Restore occurrences, never deduplicate by file path. A recent reopen may merge into
    /// free slots.
    pub(in crate::app) fn restore_editor_batch(&mut self, ctx: &egui::Context, archive: &EditorBatchArchive, record: bool) -> bool {
        let origin = self.layout_tabs.active_id();
        let tabs: BTreeSet<_> = archive.open.iter().filter_map(|tab| tab.layout.tab).collect();
        let closed_before = self.editor_batch_snapshot(&tabs);
        let mut desired = Vec::new();
        let mut remap = BTreeMap::new();
        let mut paths = Vec::new();
        for original in &archive.open {
            let Some(tab) = original.layout.tab else { continue };
            let prior = archive.closed.iter().find(|state| state.layout.tab == Some(tab));
            let live = closed_before.iter().find(|state| state.layout.tab == Some(tab));
            let exact = match (prior, live) {
                (None, None) => true,
                (Some(a), Some(b)) => a.layout.files == b.layout.files && a.layout.overlays == b.layout.overlays && a.layout.file_ids == b.layout.file_ids && a.layout.shape == b.layout.shape,
                _ => false,
            };
            let mut wanted = if exact || live.is_none() { (**original).clone() } else { (**live.unwrap()).clone() };
            if !exact && live.is_some() {
                let mut used: BTreeSet<_> = dock::views(&wanted.layout.dock).into_iter().map(usize::from).collect();
                for old in 0..MAX_VIEWS {
                    let removed = prior.map_or(true, |after| original.layout.files[old] != after.layout.files[old] || original.layout.file_ids[old] != after.layout.file_ids[old]);
                    if !removed || original.layout.files[old].is_none() { continue; }
                    let Some(slot) = (!used.contains(&old)).then_some(old).or_else(|| (0..MAX_VIEWS).find(|slot| !used.contains(slot))) else {
                        self.notice = Some("화면이 가득 차서 닫은 파일 묶음을 다시 열 수 없어요.".into());
                        if let Some(tab) = origin { self.switch_layout_tab_internal(tab); self.observe(false); }
                        return false;
                    };
                    used.insert(slot);
                    remap.insert((tab, old), slot);
                    wanted.layout.files[slot] = original.layout.files[old].clone();
                    wanted.layout.file_ids[slot] = original.layout.file_ids[old];
                    wanted.layout.spots[slot] = original.layout.spots[old].clone();
                    wanted.layout.picked[slot] = original.layout.picked[old];
                    wanted.layout.comments[slot] = original.layout.comments[old].clone();
                    wanted.layout.list_anchors[slot] = original.layout.list_anchors[old].clone();
                    wanted.layout.linked_picks[slot] = original.layout.linked_picks[old];
                    wanted.layout.documents[slot] = original.layout.documents[old].clone();
                    wanted.layout.source_stamps[slot] = original.layout.source_stamps[old].clone();
                    wanted.layout.edit_selections[slot] = original.layout.edit_selections[old].clone();
                    wanted.layout.ranges[slot] = original.layout.ranges[old];
                    wanted.layout.playback_controls[slot] = original.layout.playback_controls[old];
                    wanted.layout.overlays[slot] = original.layout.overlays[old].clone();
                    wanted.layout.shown[slot] = original.layout.shown[old];
                    dock::add_view(&mut wanted.layout.dock, slot as u8, self.dock_area);
                }
                for old in 0..MAX_VIEWS {
                    if remap.contains_key(&(tab, old)) { continue; }
                    if prior.is_some_and(|after| original.layout.overlays[old] == after.layout.overlays[old]) { continue; }
                    if original.layout.overlays[old].iter().all(Option::is_none) { continue; }
                    let Some(slot) = wanted.layout.files.iter().enumerate().position(|(slot, path)| path == &original.layout.files[old] && wanted.layout.file_ids[slot] == original.layout.file_ids[old]) else {
                        self.notice = Some("얹은 파일의 기본 화면을 먼저 다시 열어 주세요.".into()); return false;
                    };
                    for index in 0..views::OVERLAY_LIMIT {
                        let source = &original.layout.overlays[old][index];
                        if prior.is_some_and(|after| &after.layout.overlays[old][index] == source) { continue; }
                        let Some(path) = source else { continue };
                        let target = &mut wanted.layout.overlays[slot][index];
                        if target.as_ref().is_some_and(|existing| existing != path) {
                            self.notice = Some("다른 파일이 이미 얹혀 있어 닫은 파일 묶음을 다시 열 수 없어요.".into()); return false;
                        }
                        *target = Some(path.clone());
                        wanted.layout.shown[slot][index + 1] = original.layout.shown[old][index + 1];
                    }
                    wanted.layout.shown[slot][0] = original.layout.shown[old][0];
                    remap.insert((tab, old), slot);
                }
            } else { for slot in 0..MAX_VIEWS { remap.insert((tab, slot), slot); } }
            let runtime = if Some(tab) == self.layout_tabs.active_id() { Some(&self.views) }
                else { self.layout_tabs.tab(tab).and_then(|tab| tab.layout.as_ref()).map(|layout| &layout.views) };
            if self.layout_has_duplicate_overlay(&wanted.layout, live.map(|state| &state.layout), runtime) {
                self.notice = Some("같은 파일이 이 화면에 이미 열려 있어 닫은 파일 묶음을 다시 열 수 없어요.".into());
                return false;
            }
            paths.extend(wanted.layout.files.iter().flatten().chain(wanted.layout.overlays.iter().flatten().flatten()).cloned());
            if !self.layout_tabs.has_closed_tab(tab) && !self.layout_snapshot_available(&wanted.layout) {
                self.notice = Some("닫은 파일을 찾을 수 없어 다시 열지 못했어요.".into()); return false;
            }
            desired.push(wanted);
        }
        let mut files = self.open_file_identities(None);
        if !self.editor_batch_restore_ready(&desired, &mut files) {
            self.notice = Some("닫은 파일 묶음의 읽기·편집·저장이 아직 끝나지 않았어요. 작업을 마친 뒤 다시 열어 주세요.".into());
            return false;
        }
        files.extend(paths.iter().map(|path| self.known_identity(path)));
        if files.len() > MAX_OPEN_FILES { self.notice_open_file_limit(); return false; }
        self.observe(true);
        let saved_undo = std::mem::take(&mut self.history.undo);
        let saved_redo = std::mem::take(&mut self.history.redo);
        let saved_pushed = self.history.pushed;
        let applied = (|| {
        let mut restored_positions = Vec::new();
        for wanted in &desired {
            let tab = wanted.layout.tab.expect("batch tab");
            if self.layout_tabs.tab(tab).is_none() {
                if self.layout_tabs.has_closed_tab(tab) {
                    if !self.restore_closed_tab_internal(ctx, tab) { return false; }
                } else if !self.create_layout_tab_for_undo(tab, &wanted.name, wanted.index, &paths) { return false; }
                restored_positions.push((tab, wanted.index));
            }
            if self.layout_tabs.active_id() != Some(tab) { self.switch_layout_tab_internal(tab); self.observe(false); }
            self.settings.graph_boxes = wanted.graph_boxes.clone();
            self.settings.plate_boxes = wanted.plate_boxes.clone();
            self.settings.plate_channels = wanted.plate_channels.clone();
            // Side panels are app-wide. A recent reopen restores only this tab's editor
            // layout, retaining shared pane changes made after the batch was closed.
            let mut target = wanted.layout.clone();
            let current = closed_before.iter().find(|state| state.layout.tab == Some(tab)).map(|state| &state.layout);
            let editor = dock::editor_layout(&target.dock);
            target.dock = self.dock.clone();
            dock::set_editor_layout(&mut target.dock, &editor);
            target.hidden = self.hidden.clone();
            target.panel_places = self.settings.panel_places.clone();
            self.restoring_layout = true;
            self.restore_layout(ctx, current, &target);
            self.restoring_layout = false;
            self.observe(false);
        }
        // Native close indices shift during the gesture. Wait until every missing tab
        // exists before restoring saved positions, so move_tab never clamps an index to an
        // incomplete strip. Already-live tabs retain their relative order.
        restored_positions.sort_by_key(|&(_, index)| index);
        for (tab, index) in restored_positions { self.layout_tabs.move_tab(tab, index); }
        true
        })();
        drop_later(Some(std::mem::replace(&mut self.history.undo, saved_undo)));
        drop_later(Some(std::mem::replace(&mut self.history.redo, saved_redo)));
        self.history.pushed = saved_pushed;
        self.history.merge_open = false;
        if !applied { self.observe(false); return false; }
        let mut selection = archive.selection.clone();
        selection.remap_occurrences(&remap);
        self.editor_selection = selection.clone();
        drop_later(self.layout_tabs.take_closed_where(|item| matches!(item, layout_tabs::ClosedItem::Batch { id, .. } if *id == archive.id)));
        if let Some(tab) = archive.open_active.filter(|tab| self.layout_tabs.tab(*tab).is_some()).or(origin) {
            self.switch_layout_tab_internal(tab);
        }
        self.observe(false);
        if record && !self.no_persist {
            let open = self.editor_batch_snapshot(&tabs);
            let mut rows = archive.rows.clone();
            for row in &mut rows { if let Some(slot) = remap.get(&(row.tab_id, row.slot)) { row.slot = *slot; } }
            let reopened = Arc::new(EditorBatchArchive::new(archive.id, open, closed_before, selection, self.layout_tabs.active_id(), rows));
            self.push_editor_batch_history(reopened, false);
        }
        true
    }

    /// A legacy unscoped part is safe only when exactly one active view has this path.
    fn slot_of(&self, file: &Path) -> Option<usize> {
        let mut slots = (0..MAX_VIEWS).filter(|&k| self.views[k].target() == Some(file));
        let slot = slots.next()?;
        slots.next().is_none().then_some(slot)
    }

    fn part_slot(&self, part: &Part) -> Option<usize> {
        if let Part::View { tab, slot, part } = part {
            if *tab == self.layout_tabs.active_id() && self.views.get(*slot).is_some_and(|view| {
                if let Part::MarkerEdit { patch, .. } = part.inner() {
                    return view.edit_document.iter().chain(view.restore_edit_document.iter()).any(|s| {
                        s.lock().ok().is_some_and(|d| d.id() == patch.document_id())
                    });
                }
                part.file().is_some_and(|file| view.target() == Some(file))
            }) {
                return Some(*slot);
            }
            // Document changes and Comments belong to the file, even after their original view was
            // closed. What a view showed must never fall through to another view of the file.
            if let Part::Comment { file, .. } = part.inner() { return self.views.iter().position(|view| view.target() == Some(file)); }
            if !matches!(part.inner(), Part::MarkerEdit { .. }) { return None; }
        }
        if let Part::MarkerEdit { patch, .. } = part.inner() {
            return self.views.iter().position(|v| {
                v.edit_document.iter().chain(v.restore_edit_document.iter()).any(|s| s.lock().ok().is_some_and(|d| d.id() == patch.document_id()))
            });
        }
        part.file().and_then(|file| self.slot_of(file))
    }

    /// The tab that shows `file`: `first` if it does, else the active one, else any.
    fn tab_showing(&self, file: &Path, first: Option<layout_tabs::TabId>) -> Option<layout_tabs::TabId> {
        let shows = |tab: layout_tabs::TabId| if self.layout_tabs.active_id() == Some(tab) {
            self.views.iter().any(|view| view.target() == Some(file))
        } else {
            self.layout_tabs.tab(tab).and_then(|tab| tab.layout.as_ref()).is_some_and(|layout| layout.views.iter().any(|view| view.target() == Some(file)))
        };
        first.into_iter().chain(self.layout_tabs.active_id()).chain(self.layout_tabs.tabs().iter().map(|tab| tab.id)).find(|&tab| shows(tab))
    }

    /// The file of a marker edit or Comment that no view shows any more.
    fn closed_file<'a>(&self, parts: &'a [Part]) -> Option<&'a Path> {
        let part = parts.iter().find(|part| part.changes_file_content())?;
        let file = part.file()?;
        (self.tab_showing(file, None).is_none() && self.history_owner(std::slice::from_ref(part)).is_none()).then_some(file)
    }

    /// Bring the newest action that can be reached to the top: those of closed files wait for
    /// their file. Files are independent of each other, so passing them changes no other state.
    /// Returns the name of the file to open when nothing else is left.
    fn raise_reachable(&mut self, redo: bool) -> Option<String> {
        let list = if redo { &self.history.redo } else { &self.history.undo };
        let reachable = list.iter().rposition(|action| self.closed_file(action).is_none());
        if reachable.is_none() { return list.last().and_then(|action| self.closed_file(action)).map(file_name); }
        let list = if redo { &mut self.history.redo } else { &mut self.history.undo };
        if let Some(index) = reachable.filter(|index| index + 1 < list.len()) {
            let action = list.remove(index);
            list.push(action);
        }
        None
    }

    /// Prefer the command's original view; a shared document may remain in another tab.
    fn history_owner(&self, parts: &[Part]) -> Option<layout_tabs::TabId> {
        for part in parts {
            if let Part::Comment { file, .. } = part.inner() { return self.tab_showing(file, part.owner()); }
            if let Part::MarkerEdit { patch, .. } = part.inner() {
                let owns = |view: &View| view.overlay_index(patch.document_id()).is_some()
                    || view.edit_document.iter().chain(view.restore_edit_document.iter()).any(|session| {
                        session.lock().ok().is_some_and(|doc| doc.id() == patch.document_id())
                    });
                if let Part::View { tab: Some(tab), slot, .. } = part {
                    let view = if Some(*tab) == self.layout_tabs.active_id() { self.views.get(*slot) }
                        else { self.layout_tabs.tab(*tab).and_then(|tab| tab.layout.as_ref()).and_then(|layout| layout.views.get(*slot)) };
                    if view.is_some_and(owns) { return Some(*tab); }
                }
                if self.views.iter().any(owns) { return self.layout_tabs.active_id(); }
                if let Some(tab) = self.layout_tabs.tabs().iter().find(|tab| tab.layout.as_ref().is_some_and(|layout| layout.views.iter().any(owns))) {
                    return Some(tab.id);
                }
            } else if let Some(tab) = part.owner() { return Some(tab); }
        }
        None
    }

    fn layout_snapshot_available(&self, to: &LayoutSnap) -> bool {
        let live = |path: &Path| self.views.iter().any(|view| view.target() == Some(path))
            || self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).any(|runtime| runtime.views.iter().any(|view| view.target() == Some(path)));
        let retained_view = |slot: usize| self.layout_tabs.closed_items().find_map(|item| match item {
            layout_tabs::ClosedItem::View { tab_id, index, view }
                if Some(*tab_id) == to.tab && *index == slot && view.view.file_id == to.file_ids[slot]
                    && view.view.target() == to.files[slot].as_deref() => Some(&view.view),
            _ => None,
        });
        for (slot, file) in to.files.iter().enumerate() {
            let Some(file) = file else { continue };
            if retained_view(slot).is_some() || live(file) { continue; }
            if remote_ui::is_remote_key(file) {
                let cached = self.ssh_cache.iter().any(|cached| cached.key == *file);
                let connected = self.ssh_sources.get(file).is_some_and(|location| self.ssh.is_connected(&location.host));
                if !cached && !connected { return false; }
            } else if !file.is_file() { return false; }
        }
        for (slot, file) in to.overlays.iter().enumerate().flat_map(|(slot, paths)| paths.iter().flatten().map(move |file| (slot, file))) {
            // The exact closed runtime restores its overlay without another disk read;
            // an already-live primary can also supply this overlay's shared document.
            let retained = retained_view(slot).is_some_and(|view| view.overlay_paths().any(|path| path == file))
                || live(file)
                || self.views.iter().any(|view| view.overlay_paths().any(|path| path == file))
                || self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).any(|runtime| runtime.views.iter().any(|view| view.overlay_paths().any(|path| path == file)));
            if !retained && !file.is_file() { return false; }
        }
        true
    }

    /// Compare source identities per numbered file. An untouched slot can have both a
    /// displayed source and an incoming source, and neither may occur in another slot.
    fn layout_has_duplicate_overlay(&self, to: &LayoutSnap, from: Option<&LayoutSnap>, runtime: Option<&[View; MAX_VIEWS]>) -> bool {
        for slot in 0..MAX_VIEWS {
            let Some(primary) = &to.files[slot] else { continue };
            let mut seen = HashMap::from([(self.known_identity(primary), 0)]);
            for index in 0..views::OVERLAY_LIMIT {
                let live = runtime.map(|views| &views[slot]).filter(|_| from.is_some_and(|from| !from.changes_overlay(to, slot, index)));
                let unchanged = live.into_iter().flat_map(|view| [view.overlay_path_at(index), view.overlay_target_at(index)].into_iter().flatten());
                for path in to.overlays[slot][index].as_deref().into_iter().chain(unchanged) {
                    if seen.insert(self.known_identity(path), index + 1).is_some_and(|file| file != index + 1) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn ready(&self, parts: &[Part], redo: bool) -> Ready {
        // The selection, range and frame of a Comment go back only in the view they came from.
        let file_content = parts.iter().any(Part::changes_file_content);
        for scoped in parts {
            let p = scoped.inner();
            if file_content && !scoped.changes_file_content() && self.part_slot(scoped).is_none() { continue; }
            if scoped.owner().is_some_and(|tab| self.layout_tabs.active_id() != Some(tab))
                && !scoped.changes_file_content() { return Ready::Gone; }
            match p {
                Part::TakmSwitch { batch } => {
                    if !self.takm_batch_ready(batch) { return Ready::Gone; }
                    continue;
                }
                Part::TabRename { id, before, after } => {
                    if self.layout_tabs.validate_name(*id, if redo { after } else { before }).is_err() { return Ready::Gone; }
                    continue;
                }
                _ => {}
            }
            let Some(file) = p.file() else { continue };
            let Some(k) = self.part_slot(scoped) else { return Ready::Gone };
            let v = &self.views[k];
            if v.remote_loading.is_some() || v.loading.is_some() || v.data.is_none() {
                return Ready::Wait(file_name(file));
            }
            if let Part::MarkerEdit { patch, .. } = p {
                let expected = if redo { patch.before_revision() } else { patch.after_revision() };
                if !v.edit_document.as_ref().and_then(|s| s.lock().ok()).is_some_and(|d| d.id() == patch.document_id() && d.revision() == expected) { return Ready::Gone; }
            }
            if let Part::Comment { change, .. } = p {
                match &v.comments.target {
                    None => return Ready::Wait(file_name(file)),
                    Some(Err(_)) => return Ready::Gone,
                    Some(Ok(_)) if self.no_persist => return Ready::Gone,
                    Some(Ok(_)) => {}
                }
                if let Change::DeletedMany(items) = change {
                    if items.iter().any(|c| v.comments.list.get(c.id).is_some() != redo) { return Ready::Gone; }
                    continue;
                }
                let (kind, c) = comment_kind(change, redo);
                let ok = match comment_now(change, redo) {
                    Some(now) => v.comments.list.get(c.id) == Some(now),
                    None => v.comments.list.get(c.id).is_some() == (kind == EventKind::Delete),
                };
                if !ok {
                    return Ready::Gone;
                }
            }
        }
        Ready::Go
    }

    /// Ctrl+Z (`redo` false) takes back the newest action; Ctrl+Y (`redo` true) does the newest
    /// undone one again. What was changed just before is recorded first. An action on a file
    /// being read waits; one that cannot be done any more is dropped and the next one is taken.
    pub(in crate::app) fn finish_progress_history(&mut self, pick: crate::storage::take_progress::Pick, replay: Option<bool>, now: f64) {
        if self.progress_batch_took(pick.clone()) { return; }
        match replay {
            None => self.push_history(vec![Part::Progress(pick)]),
            Some(redo) => {
                let (from, to) = if redo { (&mut self.history.redo, &mut self.history.undo) }
                    else { (&mut self.history.undo, &mut self.history.redo) };
                if let Some(index) = from.iter().rposition(|action| matches!(action.as_slice(),
                    [Part::Progress(old)] if old.target == pick.target
                        && (if redo { (old.before, old.after) } else { (old.after, old.before) }) == (pick.before, pick.after))) {
                    let action = from.remove(index);
                    if redo || index == from.len() { to.push(action); }
                }
                let word = if redo { "Redo" } else { "Undo" };
                self.history.note = Some((format!("{word} · {}", pick.after.label()), now));
                self.history.merge_open = false;
            }
        }
    }

    pub(in crate::app) fn finish_comment_types_history(
        &mut self, change: crate::model::comment_types::Change, replay: Option<(crate::model::comment_types::Change, bool)>, now: f64,
    ) {
        if let Some((original, redo)) = replay {
            let (from, to) = if redo { (&mut self.history.redo, &mut self.history.undo) }
                else { (&mut self.history.undo, &mut self.history.redo) };
            if let Some(index) = from.iter().rposition(|action|
                matches!(action.as_slice(), [Part::CommentTypes(old)] if *old == original))
            {
                let action = from.remove(index);
                if redo || index == from.len() { to.push(action); }
            }
            let word = if redo { "Redo" } else { "Undo" };
            self.history.note = Some((format!("{word} · Comment types"), now));
        } else if change.before != change.after {
            self.push_history(vec![Part::CommentTypes(change)]);
            self.history.note = Some(("Saved Comment types".into(), now));
        }
    }

    pub(in crate::app) fn undo_redo(&mut self, ctx: &egui::Context, redo: bool) {
        if self.comment_types_saving() {
            self.history.note = Some(("Comment 종류 저장이 끝난 뒤 다시 해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if self.progress_job.is_some() || self.progress_batch.is_some() {
            self.history.note = Some(("진행 상태 저장이 끝난 뒤 다시 해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if self.file_working() {
            self.history.note = Some(("파일 작업이 끝난 뒤 다시 해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if self.open_views().into_iter().any(|slot| self.marker_saving(slot))
            || self.overlay_marker_ui.values().any(marker_edit::MarkerUi::has_save) {
            self.history.note = Some(("저장 중에는 되돌릴 수 없어요.".into(), ctx.input(|i| i.time)));
            return;
        }
        // Playback stops first: the play run so far is an action (then undone, or it drops the
        // redo side like any new action).
        self.stop_history_playback();
        self.observe(true);
        self.history.merge_open = false;
        if let Some(name) = self.raise_reachable(redo) {
            self.history.note = Some((format!("{name} 파일이 닫혀 있어요. Ctrl+Shift+T로 다시 연 뒤 해 주세요."), ctx.input(|i| i.time)));
            return;
        }
        let picks = (if redo { self.history.redo.last() } else { self.history.undo.last() }).and_then(|action| {
            let picks: Vec<_> = action.iter().filter_map(|part| match part { Part::Progress(pick) => Some(pick.clone()), _ => None }).collect();
            (picks.len() > 1 && picks.len() == action.len()).then_some(picks)
        });
        if let Some(picks) = picks {
            if let Some(top) = (if redo { &self.history.redo } else { &self.history.undo }).last() { self.log_history_replay(top, redo); }
            self.replay_progress_batch(ctx, picks, redo);
            return;
        }
        let files = (if redo { self.history.redo.last() } else { self.history.undo.last() })
            .and_then(|action| match action.as_slice() { [Part::Files(done)] => Some(done.clone()), _ => None });
        if let Some(done) = files {
            if let Some(top) = (if redo { &self.history.redo } else { &self.history.undo }).last() { self.log_history_replay(top, redo); }
            self.replay_file_change(ctx, done, redo);
            return;
        }
        let progress = (if redo { self.history.redo.last() } else { self.history.undo.last() })
            .and_then(|action| match action.as_slice() { [Part::Progress(pick)] => Some(pick.clone()), _ => None });
        if let Some(mut pick) = progress {
            if let Some(top) = (if redo { &self.history.redo } else { &self.history.undo }).last() { self.log_history_replay(top, redo); }
            if !redo { std::mem::swap(&mut pick.before, &mut pick.after); }
            pick.stamp = None;
            self.start_progress(ctx, pick, Some(redo));
            return;
        }
        let now = ctx.input(|i| i.time);
        let word = if redo { "Redo" } else { "Undo" };
        let mut skipped = 0;
        loop {
            let closed = self.raise_reachable(redo);
            let list = if redo { &self.history.redo } else { &self.history.undo };
            let Some(top) = list.last().filter(|_| closed.is_none()) else {
                if skipped > 0 {
                    self.history.note = Some((format!("{word} · {skipped} skipped"), now));
                }
                return;
            };
            if let [Part::CommentTypes(change)] = top.as_slice() {
                self.log_history_replay(top, redo);
                self.replay_comment_types(change.clone(), redo);
                return;
            }
            let owner = self.history_owner(top);
            if let Some(tab) = owner {
                if self.layout_tabs.active_id() != Some(tab) && self.switch_layout_tab_internal(tab) {
                    self.observe(false);
                }
            }
            // The internal switch moves runtimes only. It does not record another action.
            let top = if redo { self.history.redo.last() } else { self.history.undo.last() }.expect("history unchanged by internal switch");
            if let Some(batch) = top.iter().find_map(|part| match part.inner() {
                Part::TakmSwitch { batch } => Some(batch.clone()), _ => None,
            }) {
                if self.guard_takm_batch(&batch, redo) { return; }
            }
            let top = if redo { self.history.redo.last() } else { self.history.undo.last() }.expect("conversion guard keeps history");
            // A worker may finish after its final primary closes. Its latest shared
            // marker action still belongs to the surviving overlay document.
            if !self.overlay_owner_scope {
                let overlay_slot = top.iter().find_map(|part| {
                    let Part::MarkerEdit { patch, .. } = part.inner() else { return None };
                    if self.views.iter().any(|view| view.document_id() == Some(patch.document_id())) { return None; }
                    self.views.iter().enumerate().find_map(|(slot, view)| view.overlay_index(patch.document_id()).map(|i| (slot, i)))
                });
                if let Some((slot, index)) = overlay_slot {
                    self.with_overlay_owner_at(ctx, slot, index, |app| { app.undo_redo(ctx, redo); app.poll_marker_jobs(ctx); });
                    return;
                }
            }
            match self.ready(top, redo) {
                Ready::Wait(name) => {
                    self.history.note = Some((format!("{name} 파일을 다 읽은 뒤 다시 해 주세요."), now));
                    return;
                }
                Ready::Gone => {
                    let retired = if redo {
                        self.history.redo.pop()
                    } else {
                        self.history.undo.pop()
                    };
                    drop_later(retired);
                    skipped += 1;
                }
                Ready::Go => {
                    let parts = if redo { self.history.redo.pop() } else { self.history.undo.pop() }.unwrap_or_default();
                    self.log_history_replay(&parts, redo);
                    if let [Part::TakmSwitch { batch }] = parts.as_slice() {
                        if !self.swap_takm_batch(batch, now) {
                            if redo { self.history.redo.push(parts); } else { self.history.undo.push(parts); }
                            self.observe(false);
                            self.restore_tab_close_origin();
                            self.history.note = Some((format!("{word} · 지금은 파일을 바꿀 수 없어요."), now));
                            return;
                        }
                        let words = self.takm_batch_words(batch);
                        self.restore_tab_close_origin();
                        self.stop_history_playback();
                        if redo { self.history.undo.push(parts); } else { self.history.redo.push(parts); }
                        self.observe(false);
                        self.history.note = Some((format!("{word} · {words}"), now));
                        return;
                    }
                    let mut words: Vec<String> = parts.iter().map(|p| self.apply_part(ctx, p, redo, now)).collect();
                    self.show_change(&parts, redo, now);
                    self.stop_history_playback();
                    // A comment added or deleted carries the change of the selected comment it
                    // made: the comment's own words say enough.
                    if parts.iter().any(|p| matches!(p.inner(), Part::Comment { .. })) {
                        for (p, w) in parts.iter().zip(words.iter_mut()) {
                            if matches!(p.inner(), Part::Selection { before, after, .. } if (&before.selected, &before.order, before.primary) == (&after.selected, &after.order, after.primary)) {
                                w.clear();
                            }
                        }
                        words.retain(|w| !w.is_empty());
                    }
                    if redo {
                        self.history.undo.push(parts);
                    } else {
                        self.history.redo.push(parts);
                    }
                    // The base takes what this did (not an action of its own).
                    self.observe(false);
                    let more = if skipped > 0 { format!(" · {skipped} skipped") } else { String::new() };
                    self.history.note = Some((format!("{word} · {}{more}", words.join(" · ")), now));
                    return;
                }
            }
        }
    }

    /// A change must not happen out of sight: its view comes to the front, and the frame moves to
    /// the nearest changed one when it lies outside. An action that puts its own frame back is
    /// already where the person was. The camera stays.
    fn show_change(&mut self, parts: &[Part], redo: bool, now: f64) {
        let Some(part) = parts.iter().find(|part| part.changes_file_content()) else { return };
        let Some(slot) = self.part_slot(part) else { return };
        let (first, last) = match part.inner() {
            Part::MarkerEdit { patch, .. } => (i64::from(patch.affected.first), i64::from(patch.affected.last)),
            Part::Comment { change, .. } => { let (_, c) = comment_kind(change, redo); (c.start, c.end) }
            _ => return,
        };
        // An overlay has no frame of its own.
        if !self.overlay_owner_scope && self.active != slot { self.activate(slot); }
        if parts.iter().any(|part| matches!(part.inner(), Part::Frame { .. })) { return; }
        let pb = &mut self.views[slot].pb;
        let near = pb.frame.clamp(first.min(last), first.max(last));
        if near != pb.frame { pb.set_frame(near, now); }
    }

    fn stop_history_playback(&mut self) {
        for view in &mut self.views { view.pb.playing = false; }
        for runtime in self.layout_tabs.tabs_mut().iter_mut().filter_map(|tab| tab.layout.as_mut()) {
            for view in &mut runtime.views { view.pb.playing = false; }
        }
    }

    /// Put one part's "before" (undo) or "after" (redo) side back; returns its status bar words.
    fn apply_part(&mut self, ctx: &egui::Context, part: &Part, redo: bool, now: f64) -> String {
        let slot = self.part_slot(part);
        let original_view = match part { Part::View { tab, slot, .. } => Some((*tab, *slot)), _ => None };
        let part = part.inner();
        match part {
            Part::TabRename { id, before, after } => {
                let name = if redo { after } else { before };
                let _ = self.layout_tabs.rename(*id, name);
                return format!("Tab {name}");
            }
            Part::Options { before, after } => {
                let (from, to) = if redo { (before, after) } else { (after, before) };
                let s = &mut self.settings;
                if from.channel_names != to.channel_names { s.channel_names = to.channel_names.clone(); }
                if from.marker_order != to.marker_order { s.marker_order = to.marker_order.clone(); }
                if from.marker_orders != to.marker_orders { s.marker_orders = to.marker_orders.clone(); }
                if from.graph_layouts != to.graph_layouts { s.graph_layouts = to.graph_layouts.clone(); }
                return from.words(to);
            }
            Part::Folders { before, after } => {
                let to = if redo { after } else { before };
                // What is folded now stays. A folder that comes back opens as it was.
                let back: Vec<_> = to.roots.iter().filter(|root| !self.workspace.roots().contains(root)).collect();
                let (expanded, section_collapsed) = self.explorer.folds();
                let mut expanded = expanded.clone();
                expanded.extend(to.expanded.iter().filter(|path| back.iter().any(|root| path.starts_with(root))).cloned());
                self.workspace.restore(to.roots.clone(), to.names.clone());
                self.explorer.set_folds(&mut self.workspace, expanded, section_collapsed);
                return "Folders".into();
            }
            _ => {}
        }
        let Some(k) = slot else { return String::new() };
        match part {
            Part::Frame { before, after, .. } => {
                let v = &mut self.views[k];
                v.pb.playing = false;
                v.pb.set_frame(pick(redo, *before, *after), now);
                format!("Frame {}", v.pb.frame)
            }
            Part::Selection { before, after, .. } => {
                let v = &mut self.views[k];
                v.set_selection(if redo { after } else { before }.clone());
                // Only the selected comment changed (v0.17.1).
                if before.linked_pick != after.linked_pick {
                    v.selection_words()
                } else if (&before.selected, &before.order, before.primary) == (&after.selected, &after.order, after.primary) {
                    v.picked_words()
                } else {
                    v.selection_words()
                }
            }
            // Not reached: GRAPH cells are no step. Goes together with `State::restore` of `ui/graph/cells.rs`.
            Part::GraphCells { before, after, start, .. } => {
                self.views[k].graph.restore(if redo { after } else { before });
                if let Some(start) = start {
                    if redo { graph_conveniences::remember(&mut self.settings, &mut self.graph_source, &self.views[k]); }
                    else { (self.settings.graph_start, self.graph_source) = (**start).clone(); }
                    self.refresh_graph_start();
                }
                "Graph cells".into()
            }
            Part::Comment { change, cleared, .. } => {
                if let Change::DeletedMany(items) = change {
                    let kind = if redo { EventKind::Delete } else { EventKind::Add };
                    self.write_comment_batch(ctx, k, kind, items);
                    return format!("{} Comments {}", items.len(), if redo { "removed" } else { "restored" });
                }
                let (kind, c) = comment_kind(change, redo);
                let c = c.clone();
                self.write_change(ctx, k, kind, &c);
                if cleared.is_some() {
                    self.views[k].range = if redo { None } else { *cleared };
                }
                let word = match kind {
                    EventKind::Add => "added",
                    EventKind::Edit => "edited",
                    EventKind::Delete => "removed",
                };
                format!("Comment {} {word}", self.views[k].comments.list.number(c.id))
            }
            Part::MarkerEdit { patch, .. } => {
                let started = Instant::now();
                let preserve = original_view.is_some_and(|owner| owner != (self.layout_tabs.active_id(), k));
                let selection = preserve.then(|| (self.views[k].selection(), self.views[k].edit_selection_state()));
                let result = self.views[k].apply_marker_patch(patch, redo);
                if result.is_ok() {
                    // The document outlived its original view. Replaying its shared edit
                    // must not replace the surviving view's independent selection.
                    if let Some((visible, uid)) = selection {
                        self.views[k].set_selection(visible);
                        self.views[k].edit_selection = Some(uid);
                    }
                }
                marker_edit::trace_timing(if redo { "redo commit" } else { "undo commit" }, started);
                match result {
                    Ok(()) => if patch.result.message.is_empty() { "Marker edit restored".into() } else { format!("{} · restored", patch.result.message) },
                    Err(_) => "Marker edit failed".into(),
                }
            }
            // Done above or by `undo_redo`.
            Part::Progress(_) | Part::Files(_) | Part::CommentTypes(_) | Part::TakmSwitch { .. } | Part::TabRename { .. }
            | Part::Options { .. } | Part::Folders { .. } | Part::View { .. }
            // Written to the action log only: `split_content` keeps them out of the history.
            | Part::Camera { .. } | Part::PanelSetting { .. } | Part::LabelingMode { .. } | Part::Range { .. }
            | Part::PlaybackControls { .. } | Part::Plate { .. } | Part::GraphLock { .. } | Part::Speed { .. } | Part::Folds { .. }
            | Part::Layout { .. } | Part::ViewTransfer(_) | Part::EditorBatch { .. } | Part::EditorSelection { .. }
            | Part::WorkspaceSelection { .. } | Part::FileClipboard { .. } | Part::FolderScope { .. } | Part::Sort { .. }
            | Part::TabSwitch { .. } | Part::TabMove { .. } | Part::TabLifecycle { .. } => String::new(),
        }
    }

    /// Put a layout back: the panes, the hidden sides, the file of each view (read again with
    /// its remembered spot and the range it had) and the active view. A snapshot belongs to
    /// one stable tab and keeps that tab's at-most-four-view split, including repeated files.
    fn restore_layout(&mut self, ctx: &egui::Context, from: Option<&LayoutSnap>, snap: &LayoutSnap) {
        let changed = |slot, index| from.is_none_or(|from| from.changes_overlay(snap, slot, index));
        // Release every superseded reader before admitting any source in this action.
        for slot in 0..MAX_VIEWS {
            for index in 0..views::OVERLAY_LIMIT {
                if changed(slot, index) && !overlay_load_kept(&self.views[slot], snap, slot, index) {
                    self.cancel_overlay_reader(slot, index);
                }
            }
        }
        // Keep the shared document and its readers while its final current reference
        // migrates to a different slot in the destination layout.
        let kept: Vec<_> = snap.files.iter().flatten().chain(snap.overlays.iter().flatten().flatten()).cloned().collect();
        for slot in 0..MAX_VIEWS {
            let keep = |path: Option<PathBuf>| path.is_some_and(|path| kept.iter().any(|kept| Self::same_local_path(&path, kept)));
            if self.views[slot].target() != snap.files[slot].as_deref()
                && (keep(self.views[slot].shared_target()) || self.views[slot].overlay_owners().any(|owner| keep(owner.shared_target()))) {
                self.remember(slot);
                self.hold_layout_reference(slot, None, snap.files[slot].is_none() && !dock::views(&snap.dock).contains(&(slot as u8)));
            } else {
                for index in 0..views::OVERLAY_LIMIT {
                    if changed(slot, index) && self.views[slot].overlay_path_at(index) != snap.overlays[slot][index].as_deref()
                        && keep(self.views[slot].overlays[index].as_ref().and_then(|o| o.owner().shared_target())) {
                        self.hold_layout_reference(slot, Some(index), false);
                    }
                }
            }
        }
        // Save the pre-close split in mixed reopen history before installing the target
        // dock. Redoing a view close is then the same move as closing it by hand.
        if let Some(tab) = snap.tab {
            let wanted = dock::views(&snap.dock);
            for slot in 0..MAX_VIEWS {
                if !wanted.contains(&(slot as u8)) && snap.files[slot].is_none() {
                    self.remember_closed_view_for_history(tab, slot);
                }
            }
        }
        self.editor_selection = snap.editor_selection.clone();
        self.dock = snap.dock.clone();
        dock::place_windows(&mut self.dock);
        self.hidden = snap.hidden.clone();
        self.settings.panel_places = snap.panel_places.clone();
        let open = self.open_views();
        for k in 0..MAX_VIEWS {
            let want = snap.files[k].as_ref().filter(|_| open.contains(&k));
            if self.views[k].target() == want.map(PathBuf::as_path) {
                continue;
            }
            match want {
                None => {
                    self.cancel_remote_load(k);
                    self.remember(k);
                    drop_later(self.views[k].clear());
                }
                Some(p) => {
                    if let Some(tab) = snap.tab {
                        if self.restore_closed_view_for_history(ctx, tab, k, p, snap.file_ids[k]) { continue; }
                    }
                    self.open_in(ctx, k, p.clone());
                    if self.views[k].loading.is_some() {
                        let candidate = snap.documents[k].clone().map(|document| crate::model::views::RetainedDocument::new(document, snap.source_stamps[k].clone()));
                        self.views[k].set_fresh_open_candidate(candidate);
                    }
                    self.views[k].restore_edit_selection = snap.edit_selections[k].clone();
                    if !pending_view(&self.views[k]) && self.views[k].path() == Some(p.as_path()) {
                        // Same-file sharing can complete synchronously, just like a cached
                        // remote open. There will be no future show() to consume restores.
                        let view = &mut self.views[k];
                        if let Some(spot) = &snap.spots[k] {
                            let spot = spot.clone().with_camera_of(view.spot());
                            view.fit_pending = false;
                            view.apply_spot(&spot, ctx.input(|i| i.time));
                        }
                        view.range = snap.ranges[k];
                        view.pb.restore_controls(snap.playback_controls[k], ctx.input(|i| i.time));
                        view.picked = snap.picked[k];
                        view.comment_selection = snap.comments[k].clone();
                        view.labels.list_selection = snap.list_anchors[k].clone();
                        view.labels.linked_pick = snap.linked_picks[k];
                        if let (Some(selection), Some(data)) = (&snap.edit_selections[k], &view.data) {
                            let find = |uid: &[u8; 16]| data.markers.iter().position(|marker| marker.uid == *uid);
                            let visible = Selection {
                                selected: selection.selected.iter().filter_map(find).collect(),
                                order: selection.order.iter().filter_map(find).collect(),
                                primary: selection.primary.as_ref().and_then(find),
                                comment: snap.picked[k],
                                comments: snap.comments[k].clone(),
                                list_anchors: snap.list_anchors[k].clone(),
                                armed_label: selection.armed_label,
                                linked_pick: snap.linked_picks[k],
                            };
                            view.set_selection(visible);
                            view.edit_selection = Some(selection.clone());
                        }
                        drop_later(view.restore_edit_document.take());
                        view.restore_edit_selection = None;
                        view.restore = None;
                        view.restore_range = None;
                        view.restore_playback_controls = None;
                        view.restore_picked = None;
                        view.restore_comment_selection = None;
                        view.restore_list_anchors = None;
                        view.restore_linked_pick = None;
                    } else {
                        let older = self.views[k].restore.take();
                        self.views[k].restore = match snap.spots[k].clone() { Some(spot) => Some(spot.with_camera_of(older)), None => older };
                        self.views[k].restore_range = Some(snap.ranges[k]);
                        self.views[k].restore_playback_controls = Some(snap.playback_controls[k]);
                        self.views[k].restore_picked = Some(snap.picked[k]);
                        self.views[k].restore_comment_selection = Some(snap.comments[k].clone());
                        self.views[k].restore_list_anchors = Some(snap.list_anchors[k].clone());
                        self.views[k].restore_linked_pick = Some(snap.linked_picks[k]);
                    }
                }
            }
        }
        // The file laid over each view (plan step 7; read again, arriving quietly, checked once
        // the view's own file is in) and whose markers were shown.
        for k in 0..MAX_VIEWS {
            for index in 0..views::OVERLAY_LIMIT {
                if !changed(k, index) { continue; }
                let want = snap.overlays[k][index].as_ref().filter(|_| open.contains(&k));
                let v = &mut self.views[k];
                match want {
                    None => drop_later(v.take_overlay_at(index)),
                    Some(path) if v.overlay_path_at(index) == Some(path.as_path()) => self.cancel_overlay_reader(k, index),
                    Some(path) if v.overlay_loads[index].as_ref().is_some_and(|load| &load.path == path) => {
                        v.overlay_loads[index].as_mut().expect("pending overlay").quiet = true;
                    }
                    Some(path) => {
                        if !self.install_layout_restore_overlay(k, index, path) {
                            self.start_overlay_at(ctx, k, index, path.clone(), true);
                        }
                    }
                }
            }
            self.views[k].shown = snap.shown[k];
        }
        self.finish_layout_reference_handoffs();
        if let Some(active) = open.iter().copied().find(|k| *k == snap.active).or_else(|| open.first().copied()) {
            self.activate(active);
        } else {
            self.active = 0;
            self.focused_tab = self.dock.find_active_focused().map(|(_, pane)| *pane);
        }
    }
}
