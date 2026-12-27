//! Remote files use typed addresses. Their Take.path is an opaque in-memory key, never a disk path.
use super::*;
use super::layout::view_walk::ViewPlace as RemoteOwner;
use crate::storage::ssh::{RemoteLocation, SshAction, SshErrorKind, SshEvent, WriteFailure};
use std::sync::Arc;
use tak_core::take_paths::file_size_mb;
use tak_core::view_data::ViewData;

const LOST: &str = "⚠ 연결이 끊겼어요. 받은 마커는 계속 볼 수 있어요.";
const CHANGED: &str = "⚠ 서버의 파일이 바뀌었어요. 다시 열면 처음부터 읽어요.";

/// Requests keep their original layout identity while other layouts occupy the same slots.
#[derive(Clone)]
pub(super) struct RemoteRead {
    request: crate::model::action_source::Request,
    owner: RemoteOwner,
    pub(super) location: RemoteLocation,
    file_id: Option<usize>,
    resume_frame: Option<i64>,
    document: Option<tak_core::edit::DocumentId>,
}

impl RemoteRead {
    fn matches(&self, view: &View, request: u64) -> bool {
        if let Some(file_id) = self.file_id {
            view.file_id == file_id && view.remote.as_ref() == Some(&self.location)
                && view.remote_loading.is_none()
        } else {
            view.remote_loading.as_ref().is_some_and(|(id, location, _)| *id == request && location == &self.location)
        }
    }
}

/// Finish only the pending startup flag; an empty selection preserves every received sample.
fn stop_remote_analog_wait(view: &mut views::View, location: &RemoteLocation, message: &str) {
    if view.remote.as_ref() != Some(location) || view.remote_loading.is_some() { return; }
    let Some(data) = view.data.as_ref().filter(|data| data.analog_pending) else { return; };
    let target = data.analog_target();
    view.remote_warning.get_or_insert_with(|| message.to_owned());
    view.queue_analog(tak_core::view_data::AnalogPart::prepare_selected(
        Vec::new(), Some(message.to_owned()), &target, Vec::new(), true,
    ));
}
/// Recent remote snapshots only (at most four). Undo can re-read older ones while connected.
pub(super) struct Cached {
    pub(super) key: PathBuf,
    data: Arc<ViewData>,
    comments: comments::Comments,
    spot: Option<Spot>,
}

pub(super) fn is_remote_key(path: &Path) -> bool {
    path.components()
        .next()
        .is_some_and(|c| c.as_os_str() == "@ssh")
}
pub(super) fn remote_name(location: &RemoteLocation) -> &str {
    location
        .path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&location.path)
}

/// TAKM Comment identity uses the sealed fixed region, so appending the tail never
/// changes file_a. Plain TAK staging keeps the original file's byte size.
pub(super) fn remote_comment_label(location:&RemoteLocation,fixed_len:u64,file_size:u64)->String {
    let length=if location.path.to_ascii_lowercase().ends_with(".takm") {fixed_len} else {file_size};
    format!("{}|{}",remote_name(location),length)
}

impl TakViewerApp {
    /// Agent-only WORKSPACE restart proof. Settings travel through eframe's real RON path;
    /// nothing is written to the user's app.ron and no process starts before explicit expand.
    pub fn ssh_workspace_probe(&mut self, ctx: &egui::Context, host: &str, path: &str,
        platform: &str, python: &str, expand: bool) -> Result<PathBuf, String> {
        struct MemoryStorage(Option<String>);
        impl eframe::Storage for MemoryStorage {
            fn get_string(&self, key: &str) -> Option<String> { (key == eframe::APP_KEY).then(|| self.0.clone()).flatten() }
            fn set_string(&mut self, key: &str, value: String) { if key == eframe::APP_KEY { self.0 = Some(value); } }
            fn flush(&mut self) {}
        }
        let root = workspace::RemoteRoot { alias: host.into(), path: path.into(), platform: platform.into() };
        let key = root.key();
        self.workspace.add_root(key.clone());
        self.sync_settings();
        let mut storage = MemoryStorage(None);
        eframe::set_value(&mut storage, eframe::APP_KEY, &self.settings);
        let mut restarted = Self::build(ctx, Some(&storage), vec![], None, None);
        restarted.set_command_run();
        let dormant = !restarted.remote.manager.workers_running() && !restarted.remote.manager.is_busy()
            && restarted.workspace.listing(&key).is_none() && !restarted.explorer.folds().0.contains(&key);
        println!("{}", serde_json::json!({"stage":"workspace_restart","alias":host,"path":path,"platform":platform,"root_restored":restarted.workspace.roots().contains(&key),"not_connected":!restarted.remote.manager.is_connected(host),"collapsed":!restarted.explorer.folds().0.contains(&key),"no_startup_network":dormant}));
        if !dormant || !restarted.workspace.roots().contains(&key) { return Err("WORKSPACE 복원 검사가 맞지 않아요.".into()); }
        restarted.remote.manager.add_host(host);
        restarted.remote.manager.set_platform(host, platform);
        restarted.remote.manager.set_python(host, python)?;
        if expand { restarted.explorer.expand(&mut restarted.workspace, &key); }
        *self = restarted;
        Ok(key)
    }

    pub fn ssh_workspace_probe_ready(&self, key: &Path) -> Result<bool, String> {
        match self.workspace.listing(key) {
            Some(workspace::Listing::Ready { dirs, files }) => {
                println!("{}", serde_json::json!({"stage":"workspace_expanded","folders":dirs.len(),"files":files.len()}));
                Ok(true)
            }
            Some(workspace::Listing::Failed(message)) => Err(message.clone()),
            _ => Ok(false),
        }
    }

    pub(super) fn relocate_remote_reads(&mut self, from: layout_tabs::TabId, to: layout_tabs::TabId, slot: usize) {
        for read in self.remote.reads.values_mut() {
            if read.owner == (RemoteOwner { tab: Some(from), slot }) { read.owner.tab = Some(to); }
        }
    }

    fn remote_view(&self, owner: RemoteOwner) -> Option<&View> {
        if owner.tab == self.layout_tabs.active_id() { return self.views.get(owner.slot); }
        self.layout_tabs.tab(owner.tab?)?.layout.as_ref()?.views.get(owner.slot)
    }

    fn remote_view_mut(&mut self, owner: RemoteOwner) -> Option<&mut View> {
        if owner.tab == self.layout_tabs.active_id() { return self.views.get_mut(owner.slot); }
        self.layout_tabs.tab_mut(owner.tab?)?.layout.as_mut()?.views.get_mut(owner.slot)
    }

    fn find_remote_owner(&self, mut matches: impl FnMut(RemoteOwner, &View) -> bool) -> Option<RemoteOwner> {
        self.live_places().find(|&(owner, view)| matches(owner, view)).map(|(owner, _)| owner)
    }

    fn visit_remote_views(&mut self, mut visit: impl FnMut(RemoteOwner, &mut View)) {
        for (owner, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) { visit(owner, view); }
    }

    fn track_remote_read(&mut self, request: u64, slot: usize, location: RemoteLocation) {
        let view = &self.views[slot];
        let loaded = view.remote_loading.as_ref().map(|load| load.0) != Some(request);
        self.remote.reads.insert(request, RemoteRead {
            request: self.action_request("ssh_read", "Read remote file", || serde_json::json!({"view":slot + 1})),
            owner: self.view_place(slot), location,
            file_id: loaded.then_some(view.file_id),
            resume_frame: None,
            document: loaded.then(|| view.document_id()).flatten(),
        });
    }

    /// Find the original request owner, or an open survivor of that same shared document.
    fn resolve_remote_read(&self, request: u64, read: &RemoteRead) -> Option<RemoteOwner> {
        if self.remote_view(read.owner).is_some_and(|view| read.matches(view, request)) { return Some(read.owner); }
        self.find_remote_owner(|_, view| read.matches(view, request)
            || (read.document.is_some() && view.document_id() == read.document
                && view.remote.as_ref() == Some(&read.location) && view.remote_loading.is_none()))
    }

    fn finish_remote_waiters(&mut self, key: &Path) {
        self.visit_remote_views(|_, view| {
            if view.waiting_shared_path() == Some(key) { view.clear_shared_wait(); }
        });
    }

    /// Generic shared attachment deliberately has no remote policy. Restore that boundary
    /// before returning to input handling; no remote key can reach a local editing API.
    fn attach_remote_waiters(&mut self, ctx: &egui::Context, location: &RemoteLocation) {
        let key = location.memory_key();
        if self.find_remote_owner(|_, view| view.waiting_shared_path() == Some(key.as_path())).is_none() { return; }
        self.attach_shared_waiters(ctx, &key);
        self.visit_remote_views(|_, view| {
            if view.path() == Some(key.as_path()) && view.waiting_shared_path().is_none() && view.remote_loading.is_none() {
                view.remote = Some(location.clone());
                view.comments.target = view.path().map(|p| Ok(p.to_path_buf()));
            }
        });
    }

    /// A deliberate reread replaces the live remote file for all its aliases. Its source is
    /// chosen explicitly so an older visible alias cannot satisfy newly attached waiters.
    fn publish_remote_aliases(&mut self, ctx: &egui::Context, source: RemoteOwner, location: &RemoteLocation) {
        let key = location.memory_key();
        let has_alias = self.find_remote_owner(|owner, view| owner != source
            && (view.waiting_shared_path() == Some(key.as_path())
                || (view.remote.as_ref() == Some(location) && view.remote_loading.is_none()))).is_some();
        if !has_alias { return; }
        let Some(shared) = self.remote_view_mut(source).and_then(View::shared_file) else { return };
        let mut next = self.next_file_id;
        let speed = self.settings.speed;
        let now = ctx.input(|input| input.time);
        self.visit_remote_views(|owner, view| {
            if owner == source { return; }
            let waiting = view.waiting_shared_path() == Some(key.as_path());
            if !waiting && (view.remote.as_ref() != Some(location) || view.remote_loading.is_some()) { return; }
            let selection = (!waiting).then(|| view.edit_selection_state());
            let picked = view.picked;
            if !waiting {
                view.restore = views::Restore { spot: view.spot(), range: Some(view.range), playback_controls: Some(view.pb.controls()), ..Default::default() };
            }
            next += 1;
            drop_later(view.show_shared_file(shared.clone(), next, speed, now));
            view.remote = Some(location.clone());
            view.remote_warning = None;
            view.comments.target = view.path().map(|p| Ok(p.to_path_buf()));
            if !waiting { view.picked = picked.filter(|id| view.comments.list.get(*id).is_some()); }
            if let (Some(selection), Some(data)) = (selection, view.data.as_ref()) {
                view.selected = data.markers.iter().enumerate().filter_map(|(index, marker)| selection.selected.contains(&marker.uid).then_some(index)).collect();
                view.selection_order = selection.order.iter().filter_map(|uid| data.markers.iter().position(|marker| &marker.uid == uid)).collect();
                view.primary = selection.primary.and_then(|uid| data.markers.iter().position(|marker| marker.uid == uid));
                view.armed_label = selection.armed_label;
                view.labels.scroll_to = view.primary;
            }
        });
        self.next_file_id = next;
    }
    pub fn ssh_probe_start(&mut self, probe: &crate::command::ssh_probe::Probe) -> Result<(), String> {
        self.set_command_run();
        if !probe.list_only { dock::set_editor_layout(&mut self.dock, &dock::EditorLayout::Empty); }
        self.remote.manager.timeline = probe.timeline.clone();
        self.remote.manager.full_analog_probe = probe.dump.is_some() && !probe.markers_only;
        self.remote.manager.add_host(&probe.alias);
        self.remote.manager.set_platform(&probe.alias, &probe.platform);
        self.remote.manager.set_python(&probe.alias, &probe.python)?;
        self.remote.manager.connect_at(&probe.alias, &probe.folder())
    }
    pub fn ssh_probe_open(&mut self, ctx: &egui::Context, host: &str, path: &str, frame: Option<i64>) {
        self.remote.probe_frame = frame;
        self.remote.probe_row = Some(SshAction::Open {
            location: RemoteLocation { host: host.into(), path: path.into() }, side: false,
        });
        if let Some(trace) = &self.remote.manager.timeline { trace.click(); }
        ctx.request_repaint();
    }

    pub(crate) fn ssh_probe_scene(&self) -> Option<(&ViewData, egui::Rect, i64)> {
        let view = self.view();
        if view.remote.is_none() || !view.scene_rect.is_positive() { return None; }
        Some((view.data.as_deref()?, view.scene_rect, view.pb.frame))
    }
    pub fn ssh_probe_state(&self, alias: &str) -> crate::command::ssh_probe::State {
        let host = self.remote.manager.hosts.iter().find(|h| h.alias == alias);
        let view = self.view();
        crate::command::ssh_probe::State {
            connected: self.remote.manager.is_connected(alias), listing:self.remote.manager.listing_json(alias),
            error:host.and_then(|h|h.note.clone()).or_else(||self.ssh_note.as_ref().map(|n|n.0.clone())),
            diagnostic:host.and_then(|h|h.diagnostic.clone()), markers:view.remote.is_some() && view.data.is_some(),
            preview: view.is_ssh_preview(),
            pending:view.data.as_ref().is_some_and(|d|d.analog_pending), busy:self.remote.manager.is_busy(),
            workers:self.remote.manager.workers_running(), bytes:self.remote.manager.received_bytes(alias),
            python:self.remote.manager.python_settings.get(alias).and_then(|s|s.remembered.clone()),
        }
    }
    pub fn ssh_probe_edit_metadata_ready(&self)->bool {
        self.view().remote.as_ref().and_then(|location|self.remote.manager.documents.get(location)).is_some_and(|document|document.next_comment_id>0)
    }
    pub fn ssh_probe_reconnect(&mut self,alias:&str,folder:&str)->Result<(),String>{
        self.ssh_note=None;
        for view in &mut self.views {if view.remote.as_ref().is_some_and(|location|location.host==alias) {view.remote_warning=None;}}
        self.remote.manager.connect_at(alias,folder)
    }
    #[cfg(test)]
    pub(crate) fn for_dump_test(take: tak_core::tak::Take) -> Self {
        let mut app = Self::build(&egui::Context::default(), None, vec![], None, None);
        app.views[0].data = Some(Arc::new(ViewData::build(take)));
        app
    }

    pub fn ssh_probe_dump(&self, path: &Path,markers_only:bool) -> Result<(), String> {
        if tak_core::take_paths::is_take_output(path) { return Err("TAK · TAKM 경로에는 출력할 수 없어요.".into()); }
        let data = self.view().data.as_ref().filter(|data| !data.is_preview()).ok_or("전체 마커를 아직 읽지 못했어요.")?;
        use std::io::Write;
        tak_core::take_paths::replace_output(path, |file| {
            let mut writer = std::io::BufWriter::new(file);
            let mut result = tak_core::remote::verification_data(&data.take);
            if markers_only { result["markers_only"] = true.into(); }
            serde_json::to_writer(&mut writer, &result)?;
            writer.flush()
        }).map_err(|e| e.to_string())
    }
    pub fn start_headless_screenshot(&mut self, auto: crate::pictures::shot::AutoShot) { self.auto = Some(auto); }
    pub fn ssh_probe_disconnect(&mut self, alias: &str) { self.remote.manager.disconnect(alias); }
    pub fn ssh_probe_workers_running(&self) -> bool { self.remote.manager.workers_running() }

    pub(super) fn cache_remote(&mut self, slot: usize) {
        if self.remote.reads.values().any(|read| read.owner == self.view_place(slot)) {
            return;
        }
        let v = &self.views[slot];
        if v.remote.is_none() || v.remote_loading.is_some() || v.waiting_shared_path().is_some() || v.analog_work_pending() {
            return;
        }
        let Some(data) = &v.data else {
            return;
        };
        if data.is_preview() || data.analog_pending { return; }
        let key = data.take.path.clone();
        if let Some(i) = self.remote.cache.iter().position(|c| c.key == key) {
            drop_later(self.remote.cache.remove(i));
        }
        self.remote.cache.push_back(Cached {
            key,
            data: data.clone(),
            comments: v.comments.list.clone(),
            spot: v.spot(),
        });
        while self.remote.cache.len() > MAX_VIEWS {
            drop_later(self.remote.cache.pop_front());
        }
    }

    pub(super) fn cancel_remote_load(&mut self, slot: usize) {
        let owner = self.view_place(slot);
        let pending = self.views[slot].remote_loading.take().map(|load| load.0);
        if pending.is_some() { self.views[slot].restore.discard(); }
        let ids: std::collections::HashSet<u64> = self.remote.reads.iter().filter(|(_, read)| read.owner == owner)
            .map(|(&id, _)| id).chain(pending).collect();
        for id in ids {
            let Some(mut read) = self.remote.reads.remove(&id) else { continue };
            let key = read.location.memory_key();
            let next = self.find_remote_owner(|candidate, view| candidate != owner && if read.file_id.is_none() {
                view.waiting_shared_path() == Some(key.as_path())
            } else {
                view.remote.as_ref() == Some(&read.location) && view.remote_loading.is_none()
                    && read.document.is_some() && view.document_id() == read.document
            });
            if let Some(next) = next {
                if let Some(view) = self.remote_view_mut(next) {
                    if read.file_id.is_none() { view.own_remote_read(id, read.location.clone(), key); }
                    else { read.file_id = Some(view.file_id); }
                }
                read.owner = next;
                self.remote.reads.insert(id, read);
            } else {
                self.remote.manager.cancel_request(id);
            }
        }
    }

    /// A closed history item owns no SSH request. Keep an unfinished open as a waiter so
    /// reopening can adopt an open sibling or explicitly queue a fresh remote read.
    pub(super) fn prepare_close_remote_view(&mut self, slot: usize) {
        let unfinished = self.views[slot].remote_loading.as_ref().map(|(_, location, _)| location.memory_key())
            .or_else(|| self.views[slot].waiting_shared_path().filter(|path| is_remote_key(path)).map(Path::to_path_buf))
            .or_else(|| self.views[slot].remote.as_ref().filter(|_| self.views[slot].data.as_ref()
                .is_some_and(|data| data.is_preview() || data.analog_pending || (data.emg_pending && self.views[slot].emg_requested)))
                .map(RemoteLocation::memory_key));
        let restore = unfinished.is_some().then(|| self.views[slot].take_restore());
        self.cancel_remote_load(slot);
        if let Some((key, restore)) = unfinished.zip(restore) { self.views[slot].wait_for_shared(key, restore); }
    }

    /// True means the key belongs to SSH, including disconnected/unknown addresses. The
    /// controller must never send those keys to its local start_load fallback.
    pub(super) fn promote_remote_shared_waiter(&mut self, ctx: &egui::Context, path: &Path) -> bool {
        if !is_remote_key(path) { return false; }
        let Some(location) = self.remote.sources.get(path).cloned() else {
            self.finish_remote_waiters(path);
            self.ssh_note = Some(("이 원격 파일은 SSH 목록에서 다시 여세요.".into(), ctx.input(|i| i.time)));
            return true;
        };
        if self.find_shared_file(path, usize::MAX).is_some() {
            self.attach_remote_waiters(ctx, &location);
            return true;
        }
        if self.remote.reads.values().any(|read| read.location == location && read.file_id.is_none()) { return true; }
        let Some(owner) = self.find_remote_owner(|_, view| view.waiting_shared_path() == Some(path)) else { return true };
        if !self.allow_open_file(path, None) { return true; }
        let frame = self.remote_view(owner).and_then(|view| view.restore.spot.as_ref()).map(|spot| spot.frame);
        match self.remote.manager.open_at(location.clone(), frame) {
            Ok(id) => {
                if let Some(view) = self.remote_view_mut(owner) { view.own_remote_read(id, location.clone(), path.to_path_buf()); }
                let request = self.action_request("ssh_read", "Resume remote read", || serde_json::Value::Null);
                self.remote.reads.insert(id, RemoteRead { request, owner, location, file_id: None, resume_frame: None, document: None });
            }
            Err(reason) => {
                self.finish_remote_waiters(path);
                self.log_ssh_failure(&location.host, "Open take", &reason);
                self.ssh_note = Some((reason, ctx.input(|i| i.time)));
            }
        }
        true
    }

    pub(super) fn remote_action(&mut self, ctx: &egui::Context, action: SshAction) {
        match action {
            SshAction::Progress(pick) => self.pick_progress(ctx, pick),
            SshAction::AddWorkspace { location, platform } => {
                self.add_remote_workspace(ctx, location, platform);
            }
            SshAction::Notice(s) => {
                self.log_action("notice", s, || serde_json::json!({"channel": "ssh_control", "notice": s}));
                self.ssh_note = Some((s.into(), ctx.input(|i| i.time)));
            }
            SshAction::Failure { host, action, message } => {
                self.log_ssh_failure(&host, action, &message);
                self.ssh_note = Some((message, ctx.input(|i| i.time)));
            }
            SshAction::Menu { command, location, platform } => {
                self.log_action("ssh_menu", "Chose SSH menu item", ||
                    serde_json::json!({"command": format!("{command:?}"), "host": location.host, "path": location.path}));
                use crate::ui::explorer::menu::Command::*;
                match command {
                    Open | Beside => self.remote_action(ctx, SshAction::Open { location, side: command == Beside }),
                    Convert => self.save_remote_takm(ctx, location),
                    AddRoot => self.add_remote_workspace(ctx, location, platform),
                    CopyPath => ctx.copy_text(crate::storage::file_ops::remote_path_text(&location.host, &location.path)),
                    CopyName => ctx.copy_text(crate::app::files::menu::remote_name(&location.path).to_owned()),
                    _ => {}
                }
            }
            SshAction::Open { location, side } => {
                self.log_action("ssh_open", "Opened remote take", ||
                    serde_json::json!({"host": location.host, "path": location.path, "beside": side}));
                let key = location.memory_key();
                self.remote.sources.insert(key.clone(), location.clone());
                let mut slot = self.active;
                if side && !self.only_empty_view() {
                    if !self.allow_open_file(&key, None) { return; }
                    let Ok(new) = self.add_empty_view(None) else {
                        self.ssh_note = Some((
                            "한 탭에는 3D 화면을 4개까지 열 수 있어요.".into(),
                            ctx.input(|i| i.time),
                        ));
                        return;
                    };
                    slot = new;
                }
                self.open_remote_at_frame(ctx, slot, location, false, self.remote.probe_frame);
            }
        }
    }

    pub(super) fn remote_workspace_open(&mut self, ctx: &egui::Context, location: RemoteLocation, side: bool) {
        self.remote_action(ctx, SshAction::Open { location, side });
    }

    pub(super) fn add_remote_workspace(&mut self, ctx: &egui::Context, location: RemoteLocation, platform: String) {
        let root = workspace::RemoteRoot { alias: location.host, path: location.path, platform };
        if root.path.is_empty() { self.ssh_note = Some(("원격 폴더를 먼저 골라 주세요.".into(), ctx.input(|i| i.time))); return; }
        self.observe(true);
        let result = self.workspace.add_root(root.key());
        self.ssh_note = Some((match result {
            AddRoot::Hidden => return,
            AddRoot::Full => format!("저장 폴더는 {MAX_ROOTS}개까지예요. 하나 뺀 뒤 추가해 주세요."),
            AddRoot::AlreadyThere => "이미 WORKSPACE에 있는 SSH 폴더예요.".into(),
            AddRoot::Added => format!("Added {} to Workspace.", root.label()),
        }, ctx.input(|i| i.time)));
        if result == AddRoot::Added {
            self.explorer.filter.clear();
            if !dock::has(&self.dock, Pane::Explorer) { self.show_pane(Pane::Explorer); }
        }
        self.observe(true);
    }

    pub(super) fn open_remote_in(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        location: RemoteLocation,
        cached: bool,
    ) {
        self.open_remote_at_frame(ctx, slot, location, cached, None);
    }

    fn open_remote_at_frame(&mut self, ctx: &egui::Context, slot: usize, location: RemoteLocation, cached: bool, frame: Option<i64>) {
        let created = self.layout_tabs.active_id().is_none();
        let key = location.memory_key();
        if self.progress_writing(&key) {
            self.takm_note = Some(("진행 상태를 저장 중이에요. 저장이 끝난 뒤 열어 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if !self.allow_open_file(&key, Some(slot)) { return; }
        let reload = self.views[slot].remote.as_ref() == Some(&location) && self.views[slot].remote_warning.is_some() && !cached;
        if self.views[slot].target() == Some(key.as_path()) && !reload { return; }
        let shared_elsewhere = self.views[slot].target().is_some_and(|old| self.file_has_other_view(slot, old));
        if !self.restoring_layout
            && self.guard_dirty(slot, marker_edit::PendingTransition::Remote { slot, location: location.clone(), cached }) { return; }
        if shared_elsewhere {
            let work = self.views[slot].owns_shared_file_work() || self.marker_ui[slot].has_pending_work();
            if (self.comments_unsaved(slot) && self.views[slot].remote.is_none()) || (!self.handoff_shared_owner(slot) && work) {
                self.notice = Some("읽기나 편집을 마친 뒤 다시 열어 주세요.".into());
                return;
            }
        }
        if created { self.observe(true); }
        self.remember_app_source("layout", self.action_source());
        self.ensure_open_view(slot);
        self.cancel_pending_marker_job(slot);
        self.cancel_remote_load(slot);
        self.remote.sources.insert(key.clone(), location.clone());
        self.remember(slot);
        let restore = self.views[slot]
            .spot()
            .filter(|_| self.views[slot].path() == Some(key.as_path()));
        if !reload {
            if let Some(shared) = self.find_shared_file(&key, slot) {
                self.next_file_id += 1;
                self.views[slot].restore = restore.into();
                self.remove_view_overlays(slot);
                drop_later(self.views[slot].show_shared_file(shared, self.next_file_id, self.settings.speed, ctx.input(|i| i.time)));
                self.views[slot].remote = Some(location);
                self.views[slot].comments.target = self.views[slot].path().map(|p| Ok(p.to_path_buf()));
                self.record_implicit_file_open(created);
                return;
            }
            if self.remote.reads.values().any(|read| read.location == location && read.file_id.is_none()) {
                self.views[slot].wait_for_shared(key, restore);
                self.record_implicit_file_open(created);
                return;
            }
        }
        if cached {
            if let Some(other) = self
                .open_views()
                .into_iter()
                .find(|&k| k != slot && self.views[k].path() == Some(key.as_path()))
            {
                self.cache_remote(other);
            }
            if let Some(i) = self.remote.cache.iter().position(|c| c.key == key) {
                let c = self.remote.cache.remove(i).unwrap();
                self.remove_view_overlays(slot);
                self.views[slot].cancel_load();
                self.views[slot].restore = c.spot.or(restore).into();
                self.show_remote(ctx, slot, location, c.data, c.comments);
                self.record_implicit_file_open(created);
                return;
            }
        }
        let frame = frame.or_else(|| restore.as_ref().map(|spot| spot.frame));
        match self.remote.manager.open_at(location.clone(), frame) {
            Ok(id) => {
                self.views[slot].cancel_load();
                self.views[slot].restore = restore.into();
                self.views[slot].remote_loading = Some((id, location.clone(), key));
                self.track_remote_read(id, slot, location);
                self.ssh_note = None;
                self.record_implicit_file_open(created);
            }
            Err(why) => {
                self.log_ssh_failure(&location.host, "Open take", &why);
                self.ssh_note = Some((why, ctx.input(|i| i.time)));
                self.history.quiet_layout = true;
                if self.views[slot].data.is_none() && self.open_views().len() > 1 {
                    self.close_view(slot);
                }
                self.record_implicit_file_open(created);
            }
        }
    }

    fn show_remote(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        location: RemoteLocation,
        data: Arc<ViewData>,
        list: comments::Comments,
    ) {
        self.show_remote_at(ctx, self.view_place(slot), location, data, list);
    }

    fn show_remote_at(&mut self, ctx: &egui::Context, owner: RemoteOwner, location: RemoteLocation,
                      data: Arc<ViewData>, list: comments::Comments) -> Option<usize> {
        self.next_file_id += 1;
        let file_id = self.next_file_id;
        let speed = self.settings.speed;
        let (_, rx) = std::sync::mpsc::channel();
        let comment_label=self.remote.manager.documents.get(&location).map(|document|remote_comment_label(&location,document.fixed_len,data.take.file_size));
        let frame = self.remote.probe_frame;
        let v = self.remote_view_mut(owner)?;
        let promotions: Vec<_> = v.overlay_reading_paths().map(|path| Self::bound_overlay_identity(v, path)).collect();
        drop_later(Some(v.take_overlays()));
        let requested = v.restore.spot.is_none().then(|| data.preview_initial_frame().or(frame)).flatten();
        drop_later(v.show_shared(
            data,
            rx,
            file_id,
            speed,
            ctx.input(|i| i.time),
        ));
        if let Some(frame) = requested {
            v.pb.set_frame(frame, ctx.input(|i| i.time));
        }
        // Remote analog comes as a new worker-prepared Arc, never through the local reader.
        v.analog_rx = None;
        v.comments_rx = None;
        v.comments.list = list;
        v.comments.target = Some(Ok(location.memory_key()));
        v.comments.label=comment_label;
        v.remote = Some(location);
        v.remote_warning = None;
        let document=v.document_id();
        let saved=v.comments.list.clone();
        self.pending_shared_promotions.extend(promotions);
        if let Some(document)=document {self.remote.edits.entry(document).or_default().saved=saved;}
        Some(file_id)
    }

    pub(super) fn poll_ssh(&mut self, ctx: &egui::Context) {
        let mut queued = std::mem::take(&mut self.remote.next_frame);
        let mut events = self.remote.manager.drain_events();
        if !queued.is_empty() {
            // Apply cancellation and disconnect before a stage buffered last frame.
            let mut delayed = Vec::new();
            for event in std::mem::take(&mut events) {
                if matches!(event, SshEvent::Cancelled { .. } | SshEvent::Error { .. }) {
                    events.push(event);
                } else {
                    delayed.push(event);
                }
            }
            events.append(&mut queued);
            events.append(&mut delayed);
        }
        self.apply_ssh_events(ctx, events);
    }

    /// Device/graph access only queues the existing SSH worker once per open file.
    pub(super) fn poll_remote_emg(&mut self, ctx: &egui::Context) {
        for slot in 0..self.views.len() {
            self.views[slot].sync_shared();
            let Some(location) = self.views[slot].remote.clone() else { continue; };
            if !self.views[slot].graph.request_emg { continue; }
            self.views[slot].graph.request_emg = false;
            if self.views[slot].emg_requested || !self.views[slot].data.as_ref().is_some_and(|data| data.emg_pending) { continue; }
            if self.remote.reads.values().any(|read| read.location == location) {
                self.views[slot].graph.request_emg = true;
                continue;
            }
            let target = self.views[slot].data.as_ref().unwrap().analog_target();
            let failure = match self.remote.manager.request_analog(location.clone(), target) {
                Ok(id) => { self.track_remote_read(id, slot, location.clone()); None }
                Err(why) => {
                    self.log_ssh_failure(&location.host, "Read analog channels", &why);
                    self.ssh_note = Some((why.clone(), ctx.input(|i| i.time)));
                    Some(why)
                }
            };
            self.visit_remote_views(|_, view| {
                if view.remote.as_ref() == Some(&location) {
                    view.emg_requested = true;
                    view.emg_failure = failure.clone();
                }
            });
        }
    }

    fn finish_remote_read(&mut self, request: u64, read: RemoteRead, message: &str) {
        self.action_log.result(&read.request, "ssh_read_result", "Remote read stopped", || serde_json::json!({"stopped":true}));
        let mut force_wait = false;
        let mut preview = false;
        if let Some(owner) = self.resolve_remote_read(request, &read) {
            let mut failed_initial = false;
            if let Some(view) = self.remote_view_mut(owner) {
                force_wait = read.file_id.is_some() && view.data.as_ref().is_some_and(|data| data.analog_pending);
                preview = view.is_ssh_preview();
                stop_remote_analog_wait(view, &read.location, message);
                if read.file_id.is_some() && view.remote.as_ref() == Some(&read.location) && view.emg_requested {
                    view.emg_failure = Some(message.to_owned());
                }
                if view.remote_loading.as_ref().map(|load| load.0) == Some(request) {
                    view.remote_loading = None;
                    view.restore.discard();
                    failed_initial = true;
                }
            }
            if failed_initial { self.history.quiet_layout = true; }
        }
        if read.file_id.is_some() {
            self.visit_remote_views(|_, view| {
                if view.remote.as_ref() == Some(&read.location)
                    && (read.document.is_none() || view.document_id() == read.document) {
                    if force_wait || preview { view.remote_warning.get_or_insert_with(|| message.to_owned()); }
                    if view.emg_requested { view.emg_failure = Some(message.to_owned()); }
                }
            });
        }
        if read.file_id.is_none() { self.finish_remote_waiters(&read.location.memory_key()); }
    }

    fn apply_ssh_events(&mut self, ctx: &egui::Context, events: Vec<SshEvent>) {
        let mut installed_early = std::collections::HashSet::new();
        for event in events {
            if matches!(&event, SshEvent::Markers { request_id, .. } | SshEvent::ExactMarkers { request_id, .. }
                if installed_early.contains(request_id)) {
                self.remote.next_frame.push(event);
                ctx.request_repaint();
                continue;
            }
            match event {
                SshEvent::Markers {
                    request_id,
                    location,
                    data,
                    comments,
                } => {
                    let Some(mut read) = self.remote.reads.get(&request_id).cloned() else {
                        drop_later(Some(data));
                        continue;
                    };
                    let owner = self.resolve_remote_read(request_id, &read);
                    if read.location != location || owner.is_none() {
                        drop_later(Some(data));
                        self.remote.reads.remove(&request_id);
                        self.remote.manager.cancel_request(request_id);
                        continue;
                    }
                    let owner = owner.unwrap();
                    let pending = data.analog_pending;
                    let preview = data.is_preview();
                    let first_pose = data.is_first_pose();
                    let proof = data.ssh_marker_proof.clone();
                    let milestone = if first_pose { "first_pose_installed" }
                        else if preview { "preview_installed" } else { "exact_installed" };
                    self.action_log.result(&read.request, "ssh_read_result", "Received remote markers", ||
                        serde_json::json!({"stage":milestone}));
                    if read.file_id.is_some() {
                        if first_pose || self.remote_view(owner).is_none_or(|view| !view.is_first_pose()) {
                            drop_later(Some(data));
                            continue;
                        }
                        let label = self.remote.manager.documents.get(&location)
                            .map(|doc| remote_comment_label(&location, doc.fixed_len, data.take.file_size));
                        let now = ctx.input(|i| i.time);
                        let view = self.remote_view_mut(owner).unwrap();
                        let retired = std::mem::replace(&mut view.comments.list, comments);
                        drop_later(Some(retired));
                        view.comments.label = label;
                        let document = view.document_id();
                        let saved = view.comments.list.clone();
                        view.install_remote_saved(data);
                        if let Some(frame) = read.resume_frame {
                            view.pb.set_frame(frame, now);
                        }
                        if let Some(document) = document {
                            self.remote.edits.entry(document).or_default().saved = saved;
                        }
                        if let Some(trace) = &self.remote.manager.timeline {
                            trace.record(milestone, serde_json::json!(proof));
                        }
                        if preview { installed_early.insert(request_id); }
                        if !preview && !pending { self.remote.reads.remove(&request_id); }
                        continue;
                    }
                    if first_pose {
                        read.resume_frame = self.remote_view(owner).and_then(|view| view.restore.spot.as_ref())
                            .map(|spot| spot.frame).or(self.remote.probe_frame);
                    }
                    read.owner = owner;
                    read.file_id = self.show_remote_at(ctx, owner, location.clone(), data, comments);
                    if let Some(trace) = &self.remote.manager.timeline {
                        trace.record(milestone, serde_json::json!(proof));
                    }
                    read.document = self.remote_view(owner).and_then(View::document_id);
                    if preview { installed_early.insert(request_id); }
                    if preview || pending {
                        self.remote_view_mut(owner).unwrap().wait_for_remote_first_paint(request_id);
                        self.remote.reads.insert(request_id, read);
                    } else {
                        self.remote.reads.remove(&request_id);
                    }
                    let older: Vec<_> = self.remote.reads.iter().filter(|(id, read)| **id != request_id && read.location == location)
                        .map(|(&id, _)| id).collect();
                    for id in older { self.remote.reads.remove(&id); self.remote.manager.cancel_request(id); }
                    self.publish_remote_aliases(ctx, owner, &location);
                }
                SshEvent::ExactMarkers { request_id, location, data } => {
                    let Some(read) = self.remote.reads.get(&request_id) else {
                        drop_later(Some(data));
                        continue;
                    };
                    let owner = self.resolve_remote_read(request_id, read);
                    if read.location != location || read.file_id.is_none() || data.is_preview()
                        || owner.and_then(|owner| self.remote_view(owner)).is_none_or(|v| !v.is_ssh_preview()) {
                        drop_later(Some(data));
                        continue;
                    }
                    let label = self.remote.manager.documents.get(&location)
                        .map(|doc| remote_comment_label(&location, doc.fixed_len, data.take.file_size));
                    let pending = data.analog_pending;
                    let proof = data.ssh_marker_proof.clone();
                    self.action_log.result(&read.request, "ssh_read_result", "Received exact remote markers", ||
                        serde_json::json!({"stage":"exact_installed"}));
                    let view = self.remote_view_mut(owner.unwrap()).unwrap();
                    view.comments.label = label;
                    view.install_remote_saved(data);
                    if let Some(trace) = &self.remote.manager.timeline {
                        trace.record("exact_installed", serde_json::json!(proof));
                    }
                    if !pending {
                        self.remote.reads.remove(&request_id);
                    }
                }
                SshEvent::Analog {
                    request_id,
                    location,
                    part,
                } => {
                    let Some(read) = self.remote.reads.remove(&request_id) else {
                        drop_later(Some(part));
                        continue;
                    };
                    let owner = self.resolve_remote_read(request_id, &read);
                    if read.location == location && read.file_id.is_some() && owner.is_some() {
                        self.remote_view_mut(owner.unwrap()).unwrap().queue_analog(part);
                    } else {
                        drop_later(Some(part));
                    }
                }
                SshEvent::Cancelled { request_id } => {
                    if let Some(read) = self.remote.reads.remove(&request_id) {
                        self.finish_remote_read(request_id, read, "Stopped SSH loading. Loaded markers and plates stay visible.");
                    }
                    if !self.views.iter().any(|v| v.remote_warning.is_some()) {
                        self.ssh_note =
                            Some(("Stopped SSH loading.".into(), ctx.input(|i| i.time)));
                    }
                }
                SshEvent::Error {
                    request_id,
                    host,
                    message,
                    kind,
                } => {
                    let action = if request_id.is_some() { "Read take" } else { "SSH connection" };
                    self.log_ssh_failure(&host, action, match kind {
                        SshErrorKind::Lost => "connection lost",
                        SshErrorKind::Changed => "source_changed",
                        SshErrorKind::Failed => &message,
                    });
                    let warning = match kind {
                        SshErrorKind::Lost => Some(LOST),
                        SshErrorKind::Changed => Some(CHANGED),
                        _ => None,
                    };
                    let changed = request_id
                        .and_then(|id| self.remote.reads.get(&id))
                        .map(|read| read.location.clone());
                    self.visit_remote_views(|_, v| {
                        let applies = match kind {
                            SshErrorKind::Lost => v.remote.as_ref().is_some_and(|l| l.host == host),
                            SshErrorKind::Changed => {
                                v.remote.as_ref() == changed.as_ref() && changed.is_some()
                            }
                            _ => false,
                        };
                        if applies {
                            v.remote_warning = warning.map(str::to_owned);
                            if request_id.is_none() && kind == SshErrorKind::Lost {
                                if let Some(location) = v.remote.clone() {
                                    stop_remote_analog_wait(v, &location, LOST);
                                }
                            }
                        }
                    });
                    if let Some(id) = request_id {
                        if let Some(read) = self.remote.reads.remove(&id) {
                            self.finish_remote_read(id, read, warning.unwrap_or(&message));
                        }
                    } else if kind == SshErrorKind::Lost {
                        let ids: Vec<_> = self.remote.reads.iter().filter(|(_, read)| read.location.host == host).map(|(&id, _)| id).collect();
                        for id in ids {
                            if let Some(read) = self.remote.reads.remove(&id) { self.finish_remote_read(id, read, LOST); }
                        }
                    }
                    self.ssh_note = Some((
                        warning.unwrap_or(&message).to_owned(),
                        ctx.input(|i| i.time),
                    ));
                }
            }
        }
    }

    /// Root lays out WORKSPACE above this section with enough reserved space for SSH.
    pub(super) fn ssh_section(&mut self, ui: &mut egui::Ui) -> Vec<(crate::model::action_source::ActionSource, SshAction)> {
        let current = self.view().remote.clone();
        let beside = self.open_views().len() < MAX_VIEWS;
        crate::ui::explorer::ssh::show(ui, &mut self.remote.manager, current.as_ref(), &self.workspace, beside)
    }

    pub(super) fn ssh_status(&self, ui: &mut egui::Ui) -> bool {
        let text = |s: String| RichText::new(s).size(12.0).color(theme::STATUS_TEXT);
        if let Some(note) = self.remote.manager.progress_note() {
            ui.label(text(note).strong());
            ui.label(text("Esc to cancel".into()));
            return true;
        }
        let v = self.view();
        if let Some((_, location, _)) = &v.remote_loading {
            ui.label(
                text(format!(
                    "{} · {} · Loading markers… {}",
                    remote_name(location),
                    location.host,
                    file_size_mb(self.remote.manager.received_bytes(&location.host))
                ))
                .strong(),
            );
            ui.label(text("Esc to cancel".into()));
            return true;
        }
        let Some(location) = &v.remote else {
            return false;
        };
        ui.label(text(format!(
            "{} · {}",
            remote_name(location),
            location.host
        )));
        if let Some(warning) = &v.remote_warning {
            ui.label(text(warning.clone()).strong());
            return true;
        }
        if let Some(data) = &v.data {
            if let Some(state) = self.view().take_progress() {
                ui.label(text(state.label().into_owned()));
            }
            ui.label(text(format!("{} Hz", tak_core::summary::rate_text(data.take.frame_rate))));
            let pending = self
                .remote.reads
                .values()
                .any(|read| read.owner == self.view_place(self.active) && &read.location == location);
            let demo_pending = crate::storage::ssh::demo_state().as_deref() == Some("markers_ready");
            if data.analog_pending && pending || demo_pending {
                ui.label(text(format!("Loading plates and EMG… {}", file_size_mb(self.remote.manager.received_bytes(&location.host)))).strong());
                ui.label(text("Esc to cancel".into()));
            } else {
                let r = ui.add(
                    egui::Label::new(text(format!("Comments {}", v.comments.list.list().len())))
                        .sense(egui::Sense::click()),
                );
                if r.clicked() {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("ssh_open_comments"), true));
                }
            }
        }
        true
    }

    pub(super) fn apply_ssh_demo(&mut self, ctx: &egui::Context) {
        if self.remote.demo_applied {
            return;
        }
        let Some(state) = crate::storage::ssh::demo_state() else {
            return;
        };
        if !self.no_persist {
            return;
        }
        if self.views[0].busy() || self.views[0].data.is_none() {
            return;
        }
        self.remote.manager.set_demo(&state);
        if matches!(state.as_str(), "connected" | "markers_ready" | "lost") {
            let location = RemoteLocation {
                host: "CHO_workstation".into(),
                path: "~/data/2_gait/gait_001.tak".into(),
            };
            let key = location.memory_key();
            let v = &mut self.views[0];
            if let Some(data) = v.data.as_mut().and_then(Arc::get_mut) {
                data.take.path = key.clone();
            }
            v.comments.target = Some(Ok(location.memory_key()));
            for (id, start, end, text) in [
                (1, 450, 620, "Comment from the server"),
                (2, 900, 930, "Read-only example"),
            ] {
                let c = Comment {
                    id,
                    markers: vec!["LKNE".into()],
                    start,
                    end,
                    comment_type: String::new(),
                    type_meaning: None,
                    text: text.into(),
                };
                v.comments
                    .list
                    .apply(&Event::of(EventKind::Add, &c, String::new(), String::new()));
            }
            v.remote = Some(location.clone());
            v.remote_warning = (state == "lost").then(|| LOST.to_owned());
            self.remote.sources.insert(key, location);
        }
        self.remote.demo_applied = true;
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests;

const SAVED_UNREAD: &str = concat!("서버에 저장했지만 다시 읽지 못했어요. 그래서 *가 남아 있어요. 연결을 확인하고 ", command_key!(), "+S를 한 번 더 눌러 주세요.");

/// Remote Comments and save requests stay in memory; no opaque SSH identity reaches a disk API.
#[derive(Default)]
pub(super) struct RemoteEdits {
    queued: Vec<comments::Event>,
    saved: comments::Comments,
    job: Option<RemoteWriteJob>,
    /// The last save is on the server and only its file was not read again.
    unread: bool,
}
struct RemoteWriteJob {
    request: crate::model::action_source::Request,
    location: RemoteLocation,
    rx: std::sync::mpsc::Receiver<Result<crate::storage::ssh::RemoteWritten, WriteFailure>>,
    snapshot: Option<tak_core::edit::DocumentSnapshot>,
    count: usize,
    discard: bool,
}
impl TakViewerApp {
    pub(super) fn remote_saving(&self, slot: usize) -> bool {
        self.views.get(slot).and_then(View::document_id).and_then(|id| self.remote.edits.get(&id))
            .is_some_and(|state| state.job.is_some())
    }
    /// Whether the last failure of this file was only the reading after a save.
    pub(super) fn remote_saved_unread(&self, slot: usize) -> bool {
        self.views.get(slot).and_then(View::document_id).and_then(|id| self.remote.edits.get(&id)).is_some_and(|state| state.unread)
    }
    pub(super) fn queue_remote_comments(&mut self, ctx: &egui::Context, slot:usize, events:Vec<comments::Event>) {
        let Some(document) = self.views[slot].document_id() else { return };
        let state = self.remote.edits.entry(document).or_default();
        self.views[slot].comments.pending += events.len();
        self.views[slot].comments.pending_since.get_or_insert_with(Instant::now);
        state.queued.extend(events);
        state.unread = false;
        self.views[slot].publish_shared_file();
        if self.views[slot].remote.as_ref().is_some_and(|r| !r.path.to_ascii_lowercase().ends_with(".takm")) {
            let note = if self.remote.write_probe {
                concat!("Comment를 화면에 두었어요. ", command_key!(), "+S로 서버에 저장해 주세요.")
            } else {
                concat!("Comment added. ", command_key!(), "+S saves it to the server.")
            };
            self.takm_note = Some((note.into(),ctx.input(|i|i.time)));
        }
        ctx.request_repaint();
    }
    pub(super) fn discard_remote_comments(&mut self, slot:usize) {
        let Some(id) = self.views[slot].document_id() else { return };
        let saved=if let Some(state) = self.remote.edits.get_mut(&id) {
            state.queued.clear();
            if let Some(job) = &mut state.job { job.discard = true; }
            Some(state.saved.clone())
        } else {None};
        if let Some(saved)=saved {self.visit_remote_views(|_,view| {if view.document_id()==Some(id){view.comments.list=saved.clone();view.comments.pending=0;view.comments.failed=None;view.publish_shared_file();}});}
    }
    pub(super) fn save_remote(&mut self, ctx: &egui::Context, slot:usize, close_after:bool) {
        if self.views[slot].is_ssh_preview() {
            self.takm_note = Some(("전체 마커를 읽은 뒤 저장해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        if (self.no_persist && !self.remote.write_probe) || self.remote_saving(slot) || self.marker_job_running(slot)
            || self.views[slot].path().is_some_and(|path| self.progress_writing(path))
            || self.views[slot].edit_refresh.is_some() || self.views[slot].remote_loading.is_some()
            || self.comment_edit.is_some() || self.hold.is_some() {
            self.takm_note = Some(("진행 중인 작업이 끝나면 서버에 저장할 수 있어요.".into(),ctx.input(|i|i.time))); return;
        }
        self.views[slot].sync_shared();
        if self.views[slot].analog_work_pending() || self.views[slot].data.as_ref().is_some_and(|data|data.analog_pending) {
            self.takm_note=Some(("파일을 읽는 중이에요. 잠시 뒤 서버에 저장해 주세요.".into(),ctx.input(|i|i.time)));return;
        }
        let Some(location) = self.views[slot].remote.clone() else { return };
        let Some(id) = self.views[slot].document_id() else { return };
        if self.remote.reads.values().any(|read|read.document==Some(id)) {
            self.takm_note=Some(("서버의 아날로그를 읽는 중이에요. 잠시 뒤 저장해 주세요.".into(),ctx.input(|i|i.time)));return;
        }
        let Some(data) = self.views[slot].data.clone() else { return };
        let snapshot = self.views[slot].marker_dirty().then(||self.views[slot].edit_document.as_ref()
            .and_then(|doc| doc.lock().ok().map(|doc|doc.snapshot()))).flatten();
        self.start_remote_write(ctx,id,location,data,snapshot,close_after);
    }
    fn start_remote_write(&mut self, ctx:&egui::Context, id:tak_core::edit::DocumentId, location:RemoteLocation,
                          data:Arc<ViewData>, snapshot:Option<tak_core::edit::DocumentSnapshot>, close_after:bool) {
        let state = self.remote.edits.entry(id).or_default();
        if state.job.is_some() { return; }
        state.unread = false;
        let events = state.queued.clone();
        let count = events.len();
        match self.remote.manager.write(location.clone(),snapshot.clone(),events,data) {
            Ok(rx) => {
                let request = self.action_request("ssh_save", "Save remote file", ||
                    serde_json::json!({"comments":count,"markers":snapshot.is_some()}));
                self.remote.edits.get_mut(&id).unwrap().job = Some(RemoteWriteJob {request,location:location.clone(),rx,snapshot,count,discard:false});
                self.visit_remote_views(|_,view| {if view.document_id()==Some(id) {view.comments.failed=None;view.publish_shared_file();}});
                if close_after { if let Some(prompt) = &mut self.dirty_prompt {prompt.saving=true;prompt.started=Instant::now();} }
                let progress=if location.path.to_ascii_lowercase().ends_with(".tak") {format!("Saving {}.takm to server…",remote_name(&location).get(..remote_name(&location).len()-4).unwrap_or("File"))}
                    else {format!("Saving {} to server…",remote_name(&location))};
                self.takm_note = Some((progress,ctx.input(|i|i.time)));
            }
            Err(reason) => {
                self.visit_remote_views(|_,view| {if view.document_id()==Some(id) {view.comments.failed=Some(reason.clone());view.publish_shared_file();}});
                self.remote_save_failure(ctx, &location.host, &reason, &reason);
                if let Some(prompt)=&mut self.dirty_prompt {prompt.saving=false;}
            }
        }
        ctx.request_repaint_after(Duration::from_millis(30));
    }

    /// `words` for the person, `error` for the record.
    fn remote_save_failure(&mut self, ctx: &egui::Context, host: &str, words: &str, error: &str) {
        self.ssh_failure_note(host, "Save take", error, format!("서버에 저장 못 했어요: {words}"), ctx.input(|i| i.time));
    }
    fn reconcile_remote_write_prompt(&mut self,ctx:&egui::Context,id:tak_core::edit::DocumentId){
        let matches=self.dirty_prompt.as_ref().is_some_and(|prompt|self.views.get(prompt.slot).and_then(View::document_id)==Some(id));
        if !matches {return;}
        if let Some(prompt)=&mut self.dirty_prompt {prompt.saving=false;}
        let dirty=self.find_remote_owner(|_,view|view.document_id()==Some(id) && (view.marker_dirty()||view.comments.pending>0||view.comments.failed.is_some())).is_some();
        if !dirty {if let Some(prompt)=self.dirty_prompt.take(){self.finish_prompt(ctx,prompt);}}
    }
    pub(super) fn poll_remote_writes(&mut self,ctx:&egui::Context) {
        let ids:Vec<_> = self.remote.edits.keys().copied().collect();
        for id in ids {
            let Some(job) = self.remote.edits.get_mut(&id).and_then(|state|state.job.take()) else { continue };
            match job.rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.remote.edits.get_mut(&id).unwrap().job=Some(job);
                    ctx.request_repaint_after(Duration::from_millis(30));
                }
                result => {
                    const ENDED: &str = "SSH 저장 작업이 중단됐어요.";
                    let result=result.unwrap_or_else(|_|Err(WriteFailure::NotSaved { words: ENDED.into(), error: ENDED.into() }));
                    self.action_log.result(&job.request, "ssh_save_result", "Finished remote save", ||
                        serde_json::json!({"saved":match &result {
                            Ok(written) => !written.outcome.existing,
                            Err(WriteFailure::NotShown(_)) => true,
                            Err(WriteFailure::NotSaved { .. }) => false,
                        }, "unread":matches!(&result, Err(WriteFailure::NotShown(_)))}));
                    match result {
                        Err(failure) => {
                            let host = &job.location.host;
                            let unread = matches!(failure, WriteFailure::NotShown(_));
                            let words = match failure {
                                WriteFailure::NotSaved { words, error } => {
                                    self.remote_save_failure(ctx, host, &words, &error);
                                    words
                                }
                                WriteFailure::NotShown(error) => {
                                    self.ssh_failure_note(host, "Read take", &error, SAVED_UNREAD.into(), ctx.input(|i| i.time));
                                    SAVED_UNREAD.into()
                                }
                            };
                            self.remote.edits.get_mut(&id).unwrap().unread = unread;
                            self.visit_remote_views(|_,view| {if view.document_id()==Some(id) {view.comments.failed=Some(words.clone());view.publish_shared_file();}});
                            if let Some(prompt)=&mut self.dirty_prompt {prompt.saving=false;}
                        }
                        Ok(written) if written.outcome.existing => {
                            let next=RemoteLocation{host:job.location.host.clone(),path:written.outcome.path.clone()};
                            let note = if self.remote.write_probe {
                                "서버에 같은 이름의 .takm이 있어 그 파일을 열어요. 원본의 편집은 저장하지 않고 남겨 둬요."
                            } else {
                                "같은 이름의 .takm이 있어 편집을 저장하지 못했어요. 기존 파일을 열어요."
                            };
                            self.takm_note=Some((note.into(),ctx.input(|i|i.time)));
                            let prompt=self.dirty_prompt.take();
                            self.with_result(&job.request, |app| app.remote_action(ctx,SshAction::Open{location:next,side:true}));
                            self.dirty_prompt=prompt;
                            if let Some(prompt)=&mut self.dirty_prompt {prompt.saving=false;}
                            drop_later(Some(written));
                        }
                        Ok(mut written) => {
                            let next=RemoteLocation{host:job.location.host.clone(),path:written.outcome.path.clone()};
                            let key=next.memory_key();
                            let old=job.location.memory_key();
                            self.remote.sources.insert(key.clone(),next.clone());
                            let mut parsed=written.comments;
                            let fixed=written.outcome.fixed_len;
                            let label=remote_comment_label(&next,fixed,written.outcome.output_bytes);
                            let now=ctx.input(|i|i.time);
                            let remaining={let state=self.remote.edits.get_mut(&id).unwrap();
                                if !job.discard {state.queued.drain(..job.count.min(state.queued.len())); state.saved=parsed.clone();}
                                for event in &state.queued {parsed.apply(event);}
                                state.queued.len()};
                            let snapshot=job.snapshot;
                            let mut prepared=written.prepared.take();
                            let saved_view=Arc::new(written.view);
                            self.visit_remote_views(|_,view| {
                                if view.document_id()!=Some(id) {return;}
                                view.sync_shared();
                                if !job.discard {
                                    apply_remote_saved_markers(view,snapshot.as_ref(),&key,old!=key,&mut prepared,&saved_view);
                                    view.remote=Some(next.clone());
                                    view.comments.list=parsed.clone();
                                    view.comments.target=Some(Ok(key.clone()));
                                    view.comments.label=Some(label.clone());
                                    view.comments.pending=remaining;
                                    view.comments.pending_since=(remaining>0).then(Instant::now);
                                    view.comments.failed=None;
                                    view.comments.saved_at=Some(now);
                                    view.publish_shared_file();
                                }
                            });
                            self.install_remote_marker_session(id,written.creation);
                            self.rebind_saved_history(&old,&key,id);
                            let name = remote_name(&next);
                            let source_mb = file_size_mb(written.outcome.source_bytes);
                            let output_mb = file_size_mb(written.outcome.output_bytes);
                            let note = if self.remote.write_probe {
                                format!("서버에 {name} 저장했어요 · {source_mb} → {output_mb} · SHA-256 확인 완료")
                            } else {
                                format!("Saved {name} to server · {source_mb} → {output_mb} · SHA-256 checked")
                            };
                            self.takm_note=Some((note,now));
                            drop_later(Some(written.loaded));
                            if !job.discard {self.reconcile_remote_write_prompt(ctx,id);}
                        }
                    }
                }
            }
        }
        // Auto-append only TAKM tails. TAK Comments remain staged until explicit Save.
        let requests:Vec<_>=self.remote.edits.iter().filter(|(_,state)|state.job.is_none()&&!state.queued.is_empty())
            .filter_map(|(&id,_)|self.find_remote_owner(|_,v|v.document_id()==Some(id)&&v.remote.as_ref().is_some_and(|r|r.path.to_ascii_lowercase().ends_with(".takm"))
                &&v.comments.failed.is_none()&&!v.analog_work_pending()&&!v.data.as_ref().is_some_and(|d|d.analog_pending)).and_then(|owner|self.remote_view(owner).and_then(|v|Some((id,v.remote.clone()?,v.data.clone()?))))).collect();
        for (id,location,data) in requests {
            let computing=self.views.iter().zip(&self.marker_ui).any(|(view,ui)|view.document_id()==Some(id)&&ui.has_marker_job())
                || self.hidden_document_work(id,hidden_work::DocumentWork::Marker);
            if !computing && !self.remote.reads.values().any(|read|read.document==Some(id)) {self.start_remote_write(ctx,id,location,data,None,false);}
        }
    }
}

/// Comment-tail appends never advance the marker save baseline or publish an older marker
/// snapshot. A conversion/marker write binds the written revision, preserving later edits.
fn apply_remote_saved_markers(view:&mut View,snapshot:Option<&tak_core::edit::DocumentSnapshot>,
    destination:&Path,path_changed:bool,prepared:&mut Option<tak_core::edit::PreparedInput>,data:&Arc<ViewData>){
    if snapshot.is_none() && !path_changed {return;}
    if let Some(doc)=&view.edit_document {if let Ok(mut doc)=doc.lock(){
        if !doc.snapshot().is_loaded() {if let Some(input)=prepared.take(){let revision=doc.revision();let _=doc.install_prepared(revision,input);}}
        let current=snapshot.cloned().unwrap_or_else(||doc.snapshot());
        let _=doc.mark_saved(&current,destination.to_path_buf());
    }}
    let newer=doc_revision(view).is_some_and(|current|snapshot.is_some_and(|s|current!=s.revision()));
    view.install_remote_saved(data.clone());
    if newer {view.edit_refresh=doc_revision(view);}
}

fn doc_revision(view:&View)->Option<tak_core::edit::Revision>{view.edit_document.as_ref()?.lock().ok().map(|doc|doc.revision())}

impl TakViewerApp {
    /// Explicit write-test hooks are the sole exception to command-run remote read-only mode.
    pub fn ssh_probe_enable_writes(&mut self) { self.remote.write_probe=true; }
    pub fn ssh_probe_add_comment(&mut self,ctx:&egui::Context,text:&str)->Result<(),String>{
        let slot=self.active;
        self.comment_writable(slot)?;
        let start=self.views[slot].pb.frame;
        self.add_comment(ctx,slot,Vec::new(),start,start);
        let id=self.views[slot].picked.ok_or("Comment를 만들지 못했어요.")?;
        let mut comment=self.views[slot].comments.list.get(id).cloned().ok_or("Comment가 없어요.")?;
        comment.text=text.into();
        self.edit_comment(ctx,slot,comment);
        self.show_pane(Pane::Comments);
        Ok(())
    }
    pub fn ssh_probe_unlabel(&mut self,ctx:&egui::Context)->Result<(),String>{
        let slot=self.active;
        let (index,frame)=self.views[slot].data.as_ref().and_then(|data|data.markers.iter().enumerate()
            .find(|(_,m)|m.parent.is_some()&&m.slot.is_some()&&m.n_samples>0)
            .map(|(i,m)|(i,m.span.map_or(data.start_frame,|s|s.0))))
            .ok_or("시험 파일에 이름이 붙은 마커가 없어요. 라벨이 있는 TAK를 골라 주세요.")?;
        self.views[slot].select(index,false);
        self.views[slot].pb.set_frame(frame,ctx.input(|i|i.time));
        self.views[slot].range=Some((frame,frame));
        self.unlabel_selected(ctx,slot);
        Ok(())
    }
    pub fn ssh_probe_save(&mut self,ctx:&egui::Context){self.save_remote(ctx,self.active,false);}
    pub fn ssh_probe_edit_result(&self)->serde_json::Value{
        let view=self.view();
        serde_json::json!({"remote_path":view.remote.as_ref().map(|r|&r.path),"comments":view.comments.list.list().iter().enumerate().map(|(i,c)|serde_json::json!({"number":view.comments.list.number_at(i),"id":c.id,"text":c.text,"start":c.start,"end":c.end})).collect::<Vec<_>>(),
            "dirty":view.marker_dirty(),"pending_comments":view.comments.pending,"failed":view.comments.failed,"status":self.takm_note.as_ref().map(|n|&n.0)})
    }
    pub fn ssh_probe_edit_busy(&self)->bool{self.marker_job_running(self.active)||self.marker_saving(self.active)||self.views[self.active].edit_refresh.is_some()}
}

#[cfg(test)]
mod remote_edit_tests {
    use super::*;
    fn staged(ctx:&egui::Context)->TakViewerApp {
        let mut app=TakViewerApp::build(ctx,None,vec![],None,None);
        let location=RemoteLocation{host:"offline-test".into(),path:"/data/a.tak".into()};
        let key=location.memory_key();
        app.remote.sources.insert(key.clone(),location.clone());
        app.show_remote(ctx,0,location,Arc::new(views::sample_data(key.to_str().unwrap(),&["M"])),comments::Comments::default());
        app.history=History::default();app.observe(false);
        app
    }
    #[test]
    fn remote_tak_comments_stage_share_undo_and_discard_without_local_disk_access(){
        let ctx=egui::Context::default();let mut app=staged(&ctx);
        let location=app.views[0].remote.clone().unwrap();
        app.remote_action(&ctx,SshAction::Open{location,side:true});
        assert!(app.views[0].shares_document(&app.views[1]));
        app.make_comment(&ctx,0);
        app.views[1].sync_shared();
        assert_eq!(app.views[0].comments.list.len(),1);
        assert_eq!(app.views[1].comments.list.len(),1);
        assert_eq!(app.views[1].comments.pending,1);
        assert!(app.comments_unsaved(0));assert!(app.comments.writer.is_none());
        app.undo_redo(&ctx,false);
        assert!(app.views[0].comments.list.is_empty());
        app.undo_redo(&ctx,true);
        assert_eq!(app.views[0].comments.list.len(),1);
        let transition=marker_edit::PendingTransition::CloseView{slot:0};
        assert!(!app.guard_view_removal(0,transition.clone()),"another live alias keeps document open");
        app.close_view(1);
        assert!(app.views[0].data.is_some());assert!(app.views[1].data.is_none());
        app.discard_remote_comments(0);
        app.views[1].sync_shared();
        assert!(app.views[0].comments.list.is_empty());assert!(app.views[1].comments.list.is_empty());
        assert_eq!(app.views[0].comments.pending,0);assert!(app.comments.writer.is_none());
    }
    #[test]
    fn failed_remote_save_keeps_pending_comment_for_retry_and_close_cancel(){
        let ctx=egui::Context::default();let mut app=staged(&ctx);
        app.make_comment(&ctx,0);app.poll_remote_writes(&ctx);
        assert!(app.views[0].comments.failed.is_none(),"TAK waits for manual Save");
        app.save_remote(&ctx,0,false);
        assert!(app.views[0].comments.failed.is_some());
        assert_eq!(app.views[0].comments.pending,1);
        assert_eq!(app.views[0].comments.list.len(),1);
        assert!(app.guard_dirty(0,marker_edit::PendingTransition::CloseView{slot:0}));
        app.cancel_dirty_transition(&ctx);
        assert!(app.views[0].data.is_some());assert!(app.comments_unsaved(0));
        app.retry_comments_and_transition(&ctx,0);
        assert_eq!(app.views[0].comments.pending,1);
        assert!(app.comments.writer.is_none());
    }
    #[test]
    fn append_completion_resolves_a_close_waiting_on_the_last_document(){
        let ctx=egui::Context::default();let mut app=staged(&ctx);
        app.make_comment(&ctx,0);
        assert!(app.guard_primary_dirty(0,marker_edit::PendingTransition::CloseView{slot:0}));
        app.dirty_prompt.as_mut().unwrap().saving=true;
        let id=app.views[0].document_id().unwrap();
        app.views[0].comments.pending=0;
        app.remote.edits.get_mut(&id).unwrap().queued.clear();
        app.reconcile_remote_write_prompt(&ctx,id);
        assert!(app.dirty_prompt.is_none());
        assert!(app.views[0].data.is_none(),"the completed append must not leave Saving disabled forever");
    }
    #[test]
    fn closed_remote_alias_follows_server_save_location_from_shared_document(){
        let ctx=egui::Context::default();let mut app=staged(&ctx);
        let shared=app.views[0].shared_file().unwrap();
        let mut closed=View::default();closed.show_shared_file(shared,77,1.0,0.0);
        let next=RemoteLocation{host:"offline-test".into(),path:"/data/a.takm".into()};
        app.views[0].remote=Some(next.clone());
        app.views[0].publish_shared_file();
        closed.sync_shared();
        assert_eq!(closed.remote,Some(next));
    }
}

#[cfg(test)]
mod remote_append_marker_tests {
    use super::*;
    use tak_core::edit::{DocumentInput,PreparedInput,RawTrack,RawSample,RecordBytes};
    fn dirty_view()->View{
        let mut view=View::default();
        let (_tx,rx)=std::sync::mpsc::channel();
        view.show(views::sample_data("remote.takm",&["M"]),rx,1,1.0,0.0);
        let tracks=view.data.as_ref().unwrap().take.trajectories.iter().map(|track|RawTrack{uid:track.uid,name:track.name.clone(),label:None,
            records:RecordBytes{node:Arc::from([1]),translation_header:Arc::from([2]),serialization_verified:true},
            samples:track.frames.iter().zip(&track.xyz).map(|(&frame,&xyz)|RawSample::new(frame,xyz)).collect::<Vec<_>>().into()}).collect();
        let mut doc=view.edit_document.as_ref().unwrap().lock().unwrap();let revision=doc.revision();
        doc.install_prepared(revision,PreparedInput::new(DocumentInput{streams:Arc::from([]),nodes_prefix:Arc::from([]),channels_prefix:Arc::from([]),tracks,labels:vec![],first_frame:0,last_frame:9}).unwrap()).unwrap();
        let before=doc.snapshot();let uid=before.track_order()[0];
        let patch=tak_core::edit::delete::delete_samples(&before,&tak_core::edit::delete::DeleteRequest{selection:tak_core::edit::EditSelection{selected:std::collections::BTreeSet::from([uid]),..Default::default()},range:None,current_frame:0}).unwrap().patch.unwrap();
        doc.apply(&patch,true).unwrap();drop(doc);view
    }
    #[test]
    fn comment_append_keeps_unsaved_marker_revision_and_current_display(){
        let mut view=dirty_view();
        let before=view.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        let saved=view.edit_document.as_ref().unwrap().lock().unwrap().saved_revision();
        let shown=view.data.clone().unwrap();
        let stale=Arc::new(views::sample_data("remote.takm",&["older"]));
        apply_remote_saved_markers(&mut view,None,Path::new("remote.takm"),false,&mut None,&stale);
        assert!(view.marker_dirty());
        let doc=view.edit_document.as_ref().unwrap().lock().unwrap();
        assert_eq!(doc.revision(),before.revision());assert_eq!(doc.saved_revision(),saved);
        assert!(Arc::ptr_eq(view.data.as_ref().unwrap(),&shown));
    }
    #[test]
    fn explicit_marker_write_marks_only_written_revision_saved(){
        let mut view=dirty_view();let written=view.edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        let data=Arc::new(view.data.as_ref().unwrap().rebuild_markers(&written).unwrap());
        apply_remote_saved_markers(&mut view,Some(&written),Path::new("remote.takm"),false,&mut None,&data);
        assert!(!view.marker_dirty());assert!(Arc::ptr_eq(view.data.as_ref().unwrap(),&data));
    }
}

#[cfg(test)]
mod remote_comment_identity_tests {
    use super::*;
    #[test]
    fn remote_takm_comment_identity_stays_fixed_across_growing_tails_and_reopen(){
        let location=RemoteLocation{host:"lab".into(),path:r"E:\trials\sample.TAKM".into()};
        let fixed=14_830_691;
        let initial=remote_comment_label(&location,fixed,fixed+32);
        for tail in [455,487,4096,1_048_576] {
            let reopened=remote_comment_label(&location,fixed,fixed+32+tail);
            assert_eq!(reopened,initial,"tail size must not change Comment file_a");
            assert_eq!(reopened,"sample.TAKM|14830691");
        }
        let tak=RemoteLocation{host:"lab".into(),path:r"E:\trials\sample.tak".into()};
        assert_eq!(remote_comment_label(&tak,fixed,32_800_000),"sample.tak|32800000","TAK staging retains source identity");
    }
}
