//! Explorer input dispatch. Disk mutations use the existing file and save workers.

use crate::app::*;
use crate::app::history::undo::Part;
use crate::app::hotkeys::Stroke;
use crate::model::action_source::ActionSource;
use crate::storage::file_ops::{self, Op};
use crate::storage::take_progress::{Pick, State, Target};
use crate::ui::explorer::{Clipboard, EditKind};
use crate::ui::explorer::menu::{self as menu, Command};

pub(in crate::app) struct ProgressRead {
    request: crate::model::action_source::Request,
    local: Option<std::sync::mpsc::Receiver<Vec<Pick>>>,
    remote: std::collections::VecDeque<(crate::storage::ssh::RemoteLocation, Option<State>)>,
    picks: Vec<Pick>,
    after: State,
    total: usize,
}

/// Ctrl+C, X and V. The window backend sends Copy, Cut and Paste events in place of the presses.
#[derive(Default)]
pub(in crate::app) struct ClipboardKeys {
    pub copy: Option<Stroke>,
    pub cut: Option<Stroke>,
    pub paste: Option<Stroke>,
    /// The `V` key went up, with its stroke only when Ctrl alone was held. An empty clipboard
    /// sends no Paste event, only this.
    pub v_up: Option<Option<Stroke>>,
}

pub(in crate::app) fn clipboard_keys(ctx: &egui::Context) -> ClipboardKeys {
    let mut taken = ClipboardKeys::default();
    keys::take_events(ctx, |event| {
        let stroke = keys::stroke_that_ran(event);
        match event {
            egui::Event::Copy => taken.copy = stroke,
            egui::Event::Cut => taken.cut = stroke,
            egui::Event::Paste(_) => taken.paste = stroke,
            egui::Event::Key { key: Key::V, pressed: false, modifiers, .. } => {
                let ctrl = (modifiers.command || modifiers.ctrl) && !modifiers.alt && !modifiers.shift;
                taken.v_up = Some(stroke.filter(|_| ctrl));
            }
            _ => return None,
        }
        Some(())
    });
    taken
}

impl TakViewerApp {
    pub(in crate::app) fn workspace_pick(&mut self, ctx: &egui::Context, path: PathBuf, ctrl: bool, shift: bool, open: bool, plain: bool) {
        let before = (!plain).then(|| self.explorer.selection.clone());
        self.explorer.pick(path.clone(), ctrl, shift);
        if let Some(before) = before { self.record_workspace_selection(before); }
        if open { self.explorer_action(ctx, WsAction::Open(path)); }
    }

    fn record_workspace_selection(&mut self, before: explorer::Selection) {
        if self.no_persist || before == self.explorer.selection { return; }
        self.observe(true);
        self.push_history(vec![Part::WorkspaceSelection { before, after: self.explorer.selection.clone() }]);
        self.history.merge_open = false;
    }

    pub(in crate::app) fn change_file_clipboard(&mut self, after: Option<Clipboard>) {
        if self.explorer.clipboard == after { return; }
        let before = std::mem::replace(&mut self.explorer.clipboard, after.clone());
        if !self.no_persist {
            self.observe(true);
            self.push_history(vec![Part::FileClipboard { before, after }]);
            self.history.merge_open = false;
        }
    }

    pub(in crate::app) fn set_folder_scope(&mut self, after: Option<PathBuf>, focus: bool) {
        self.explorer.pending_search = after.as_ref().map(|_| (self.explorer.filter.clone(), self.action_source()));
        self.explorer.scope = after;
        self.explorer.focus_search = focus;
        self.explorer.invalidate_rows();
        self.folder_find = None;
    }

    pub(in crate::app) fn change_folder_scope(&mut self, after: Option<PathBuf>) {
        let before = self.explorer.scope.clone();
        if before == after { return; }
        self.set_folder_scope(after.clone(), after.is_some());
        if !self.no_persist {
            self.observe(true);
            self.push_history(vec![Part::FolderScope { before, after }]);
            self.history.merge_open = false;
        }
    }

    pub(in crate::app) fn workspace_menu_command(&mut self, ctx: &egui::Context, command: Command, paths: Vec<PathBuf>) {
        self.log_action("explorer_menu", "Chose workspace menu item",
            || serde_json::json!({"menu": "Workspace", "command": format!("{command:?}"),
                "files": paths.iter().map(|p| action_queue::path_text(p)).collect::<Vec<_>>()}));
        use Command::*;
        let Some(path) = paths.first() else { return };
        let local = |p: &Path| !workspace::is_remote_root_key(p);
        let remote = |p: &Path| workspace::remote_address(p).map(|(_, location)| location);
        let mutable_paths = |app: &Self| {
            let open = app.open_file_paths();
            paths.iter().filter(|p| explorer::can_change_file(p, &open)).cloned().collect::<Vec<_>>()
        };
        match command {
            Open => self.explorer_action(ctx, WsAction::Open(path.clone())),
            Beside => {
                // Deferred alias checks have not allocated their slots yet.
                let available = if self.moving_batch().is_some() {
                    if self.only_empty_view() { MAX_VIEWS } else { (MAX_VIEWS - self.open_views().len()).max(1) }
                } else { paths.len() };
                for path in paths.into_iter().take(available) {
                    self.explorer_action(ctx, WsAction::OpenSide(path));
                    if dock::free_slot(&self.dock).is_none() { break; }
                }
            }
            NewTab => self.explorer_action(ctx, WsAction::OpenNewTab(path.clone())),
            Overlay => self.explorer_action(ctx, WsAction::Overlay(path.clone())),
            Convert if paths.len() == 1 => {
                if let Some(location) = remote(path) { self.save_remote_takm(ctx, location); }
                else { self.save_takm(ctx, path.clone()); }
            }
            Convert => self.convert_explorer_batch(ctx, menu::Conversions::workspace(&self.workspace, &paths)),
            ExportC3d => self.open_c3d_export(ctx, paths),
            ShowFiles => {
                for p in paths.iter().filter(|p| local(p)) { file_ops::show_in_files(p); }
            }
            CopyPath => {
                ctx.copy_text(paths.iter().map(|p| remote(p).map_or_else(|| file_ops::paths_text(std::slice::from_ref(p)),
                    |location| file_ops::remote_path_text(&location.host, &location.path))).collect::<Vec<_>>().join("\n"));
            }
            CopyName => {
                let name = remote(path).map_or_else(|| file_ops::name_of(path), |loc| remote_name(&loc.path).to_owned());
                ctx.copy_text(name);
            }
            Copy | Cut => {
                let paths = if command == Cut { mutable_paths(self) }
                    else { paths.iter().filter(|p| local(p)).cloned().collect() };
                if !paths.is_empty() { self.change_file_clipboard(Some(Clipboard { paths, cut: command == Cut })); }
            }
            Paste => {
                let dest = if self.explorer.focused_folder.as_ref() == Some(path) { Some(path.as_path()) } else { path.parent() };
                if let (Some(clip), Some(dest)) = (&self.explorer.clipboard, dest.filter(|p| local(p) && menu::may_write(p))) {
                    self.file_op(ctx, Op::Paste { sources: clip.paths.clone(), dest: dest.to_path_buf(), cut: clip.cut });
                }
            }
            Rename if paths.len() == 1 && !mutable_paths(self).is_empty() => {
                self.explorer.start_disk_edit(ctx, EditKind::Rename, path.clone());
            }
            Delete => {
                let paths = mutable_paths(self);
                if !paths.is_empty() { self.file_op(ctx, Op::Trash { paths }); }
            }
            NewFolder => self.explorer.start_disk_edit(ctx, EditKind::NewFolder, path.clone()),
            Find if local(path) => self.change_folder_scope(Some(path.clone())),
            ConvertFolder => self.save_folder_takm(ctx, path.clone()),
            AddRoot => self.add_folder_to_workspace(ctx, path.clone()),
            Progress(value) => {
                let (local_paths, remote_paths) = paths.into_iter().filter(|p| menu::takm(p))
                    .partition::<Vec<_>, _>(|p| local(p));
                self.prepare_explorer_progress(ctx, local_paths,
                    remote_paths.iter().filter_map(|p| remote(p)).map(|location| (location, None)).collect(), value);
            }
            _ => {}
        }
    }

    pub(in crate::app) fn convert_explorer_batch(&mut self, ctx: &egui::Context, batch: menu::Conversions) {
        if !batch.local.is_empty() { self.save_takm_many(ctx, batch.local); }
        let source = self.action_source();
        self.explorer_remote_saves.extend(batch.remote.into_iter().map(|location| (source, location)));
        self.poll_explorer_saves(ctx);
    }

    pub(in crate::app) fn poll_explorer_saves(&mut self, ctx: &egui::Context) {
        if self.remote_convert.is_none() && self.takm_job.is_none() && self.takm_batch.is_none() {
            if let Some((source, location)) = self.explorer_remote_saves.pop_front() {
                self.with_source(source, |app| app.save_remote_takm(ctx, location));
            }
        }
    }

    pub(in crate::app) fn prepare_explorer_progress(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>,
        remote: Vec<(crate::storage::ssh::RemoteLocation, Option<State>)>, value: i64) {
        if self.explorer_progress_read.is_some() || self.progress_batch.is_some() || self.progress_job.is_some() {
            self.takm_note = Some(("진행 중인 작업이 끝난 뒤 진행 상태를 바꿔 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let total = paths.len() + remote.len();
        let after = State(Some(value));
        let local = work_queue::spawn(ctx, move ||
            paths.into_iter().filter_map(|path| crate::storage::take_progress::read_pick(path, after)).collect());
        let request = self.action_request("progress_read", "Read file progress", || serde_json::json!({"files":total}));
        self.explorer_progress_read = Some(ProgressRead { request, local: Some(local), remote: remote.into(), picks: vec![], after, total });
    }

    pub(in crate::app) fn poll_explorer_progress(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(mut read) = self.explorer_progress_read.take() else { return };
        if let Some(rx) = &read.local {
            match rx.try_recv() {
                Ok(picks) => { read.picks.extend(picks); read.local = None; }
                Err(TryRecvError::Disconnected) => read.local = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        for _ in 0..read.remote.len().min(8) {
            let (location, before) = read.remote.pop_front().unwrap();
            match before.map(|value| Some(Some(value))).unwrap_or_else(|| self.remote.manager.queued_progress(&location)) {
                Some(Some(before)) => read.picks.push(Pick {
                    target: Target::Remote(location), before, after: read.after, stamp: None,
                }),
                Some(None) => {}
                None => read.remote.push_back((location, before)),
            }
        }
        if read.local.is_some() || !read.remote.is_empty() {
            self.explorer_progress_read = Some(read);
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let missing = read.total - read.picks.len();
        if read.picks.is_empty() || missing > 0 {
            self.takm_note = Some((format!("진행 상태를 읽지 못한 파일 {missing}개가 있어요."), ctx.input(|i| i.time)));
        }
        read.picks.retain(|p| p.before.0.unwrap_or(0) != read.after.0.unwrap_or(0));
        self.with_result(&read.request, |app| {
            app.log_action("progress_read_result", "Read file progress", || serde_json::json!({"missing":missing, "changes":read.picks.len()}));
            if !read.picks.is_empty() { app.set_progress_many(ctx, read.picks); }
        });
    }

    pub(in crate::app) fn workspace_list_keys(&mut self, ctx: &egui::Context) {
        if key_focus::target(ctx) != key_focus::Target::Workspace || key_focus::keys_blocked(ctx)
            || self.typing(ctx) || self.capture.is_some() || self.hold.is_some() || self.comment_edit.is_some()
            || self.dirty_prompt.is_some() {
            self.explorer_paste_seen = false;
            return;
        }
        let hit = |key, ctrl, shift, alt| exact_key(ctx, key, ctrl, shift, alt).map(Stroke::source);
        let all = hit(Key::A, true, false, false);
        let clear = hit(Key::Escape, false, false, false);
        if let Some(source) = clear.or(all) {
            let before = self.explorer.selection.clone();
            if clear.is_none() {
                self.explorer.pick_all_files();
            } else {
                self.explorer.selection = Default::default();
            }
            self.explorer.focused_folder = None;
            self.with_source(source, |app| app.record_workspace_selection(before));
        }
        let ClipboardKeys { copy, cut, paste: pasted, v_up } = clipboard_keys(ctx);
        // The backend merges Ctrl+C and Ctrl+Insert into Copy. Only Key events prove a stroke.
        let clipboard = |merged: Option<Stroke>, key| merged.map(|_| ActionSource::clipboard())
            .or_else(|| hit(key, true, false, false));
        let paste_pressed = clipboard(pasted, Key::V);
        let paste = paste_pressed.or_else(|| v_up.flatten().filter(|_| !self.explorer_paste_seen).map(|_| ActionSource::clipboard()));
        self.explorer_paste_seen = v_up.is_none() && (self.explorer_paste_seen || paste_pressed.is_some());
        let command = hit(Key::Enter, true, false, false).map(|s| (Command::Beside, s))
            .or_else(|| hit(Key::Enter, false, false, false).map(|s| (Command::Open, s)))
            .or_else(|| hit(Key::F2, false, false, false).map(|s| (Command::Rename, s)))
            .or_else(|| hit(Key::Delete, false, false, false).map(|s| (Command::Delete, s)))
            .or_else(|| hit(Key::C, false, true, true).map(|s| (Command::CopyPath, s)))
            .or_else(|| hit(Key::R, false, true, true).map(|s| (Command::ShowFiles, s)))
            .or_else(|| hit(Key::F, false, true, true).map(|s| (Command::Find, s)))
            .or_else(|| clipboard(cut, Key::X).map(|s| (Command::Cut, s)))
            .or_else(|| clipboard(copy, Key::C).map(|s| (Command::Copy, s)))
            .or_else(|| paste.map(|s| (Command::Paste, s)));
        let Some((command, source)) = command else { return };
        let paths = if let Some(folder) = &self.explorer.focused_folder {
            if !matches!(command, Command::Find | Command::Paste | Command::CopyPath | Command::ShowFiles) { return; }
            vec![folder.clone()]
        } else {
            if command == Command::Find { return; }
            let mut picked = self.explorer.picked_paths();
            if matches!(command, Command::Open | Command::Paste | Command::ShowFiles) { picked.truncate(1); }
            picked
        };
        self.with_source(source, |app| app.workspace_menu_command(ctx, command, paths));
    }
}

pub(in crate::app) fn remote_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}
