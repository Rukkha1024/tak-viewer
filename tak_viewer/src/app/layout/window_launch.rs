//! Startup controls and path snapshots for interactive command windows.

use crate::app::*;
use crate::platform::instances::{LoadState, WindowLoadSnapshot, WindowOverlayLoad, WindowTab, WindowView};
use crate::command::window::{StartupFile, StartupView};

const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(250);

pub(in crate::app) struct LaunchProgress {
    tabs: Vec<LaunchTab>,
    /// The personal playback speed, when a span tab gives its own to the window.
    speed: Option<f64>,
    started: Instant,
    first_tab_draw_ms: Option<f64>,
    first_primary_frame_finished: bool,
    next_tab: usize,
    start_next: bool,
    overlays_pending: usize,
}

struct LaunchTab {
    id: layout_tabs::TabId,
    name: String,
    options: StartupView,
    files: Vec<LaunchFile>,
}

struct LaunchFile {
    source: StartupFile,
    entry: WindowView,
    markers_received: bool,
}

impl LaunchFile {
    fn fail(&mut self, reason: &str) {
        self.entry.state = Some(LoadState::Failed);
        self.entry.error = Some(reason.into());
    }

    fn markers_finished(&self) -> bool {
        self.markers_received || self.entry.state == Some(LoadState::Failed)
    }

    fn matches_view_path(&self, view: &View, path: &Path) -> bool {
        path == self.source.path || view.bound_identity(path).as_ref() == Some(&self.source.identity)
    }
}

impl TakViewerApp {
    pub(in crate::app) fn prepare_launch_tabs(
        &mut self,
        ctx: &egui::Context,
        tabs: Vec<StartupTab>,
        started: Instant,
    ) {
        self.layout_tabs = Default::default();
        let narrow = tabs.iter().map(|tab| &tab.options).find(|options| options.narrows());
        if let Some(options) = narrow { options.set_scene(&mut self.settings.scene); }
        let mut launch = LaunchProgress {
            tabs: Vec::with_capacity(tabs.len()),
            speed: narrow.map(|_| self.settings.speed),
            started,
            first_tab_draw_ms: None,
            first_primary_frame_finished: false,
            next_tab: 0,
            start_next: true,
            overlays_pending: 0,
        };
        for (
            index,
            StartupTab {
                name,
                files,
                overlays,
                options,
            },
        ) in tabs.into_iter().enumerate()
        {
            let slots: Vec<_> = (0..files.len() as u8).collect();
            let layout = dock::editor_layout(&dock::default_layout_for(&slots));
            let active = files.len() - 1;
            let mut runtime = LayoutRuntime {
                layout,
                active,
                ..Default::default()
            };
            let mut files: Vec<_> = files
                .into_iter()
                .enumerate()
                .map(|(slot, source)| {
                    let path = &source.path;
                    let restore = views::recall(&self.settings.file_memory, path).cloned();
                    runtime.views[slot].wait_for_shared(path.clone(), restore);
                    runtime.views[slot].set_pending_identity(source.identity.clone());
                    let entry = WindowView::new(slot, path.to_string_lossy().into_owned(), None)
                        .with_state(LoadState::Loading);
                    LaunchFile {
                        source,
                        entry,
                        markers_received: false,
                    }
                })
                .collect();

            launch.overlays_pending += overlays.len();
            for ((slot, index), source) in window_command::overlay_slots(files.len()).zip(overlays) {
                let view = &mut runtime.views[slot];
                let file = source.path.to_string_lossy().into_owned();
                view.wait_overlay_shared(index, source.path, true);
                view.set_overlay_pending_identity(index, source.identity);
                view.overlay_loads[index].as_mut().unwrap().launch_deferred = true;
                let entry = &mut files[slot].entry;
                if index == 0 {
                    entry.overlay = Some(file.clone());
                } else {
                    entry.overlay_3 = Some(file.clone());
                }
                entry.overlay_loads.push(WindowOverlayLoad {
                    slot: index + 2,
                    file,
                    state: LoadState::Loading,
                    error: None,
                    markers_ms: None,
                });
            }

            let id = if index == 0 {
                dock::set_editor_layout(&mut self.dock, &runtime.layout);
                self.views = runtime.views;
                self.activate(runtime.active);
                self.layout_tabs.add(None)
            } else {
                self.layout_tabs.add(Some(runtime))
            };
            self.layout_tabs
                .rename(id, &name)
                .expect("validated launch tab name");
            launch.tabs.push(LaunchTab {
                id,
                name,
                files,
                options,
            });
        }
        self.layout_tabs.activate(launch.tabs[0].id);
        self.window.launch = Some(launch);
        self.show_launch_comments();
        self.start_next_launch_tab(ctx);
    }

    /// Queued views already own their slots and canonical identities. Promote their reads
    /// through the same owner/waiter path as normal opens, without changing the active tab.
    pub(in crate::app) fn start_next_launch_tab(&mut self, ctx: &egui::Context) {
        let Some(launch) = &mut self.window.launch else {
            return;
        };
        if !launch.start_next {
            return;
        }
        let Some(tab) = launch.tabs.get(launch.next_tab) else {
            return;
        };
        launch.next_tab += 1;
        launch.start_next = false;
        let id = tab.id;
        let paths: Vec<_> = tab
            .files
            .iter()
            .map(|file| file.source.path.clone())
            .collect();
        self.explorer.progress.pause();
        for (slot, path) in paths.into_iter().enumerate() {
            if self
                .tab_views(id)
                .is_some_and(|views| views[slot].waiting_shared_path() == Some(&path))
            {
                self.promote_shared_waiter(ctx, &path);
                // --only starts without saved roots. Let PageUp/PageDown and live
                // navigation share the same background Explorer listing.
                if let Some(parent) = path.parent() { self.workspace.request(parent); }
            }
        }
    }

    fn tab_views(&self, id: layout_tabs::TabId) -> Option<&[View; MAX_VIEWS]> {
        if self.layout_tabs.active_id() == Some(id) {
            Some(&self.views)
        } else {
            self.layout_tabs
                .tab(id)?
                .layout
                .as_ref()
                .map(|runtime| &runtime.views)
        }
    }

    fn show_launch_comments(&mut self) {
        let Some(id) = self.layout_tabs.active_id() else {
            return;
        };
        let Some(launch) = &mut self.window.launch else {
            return;
        };
        if let Some(tab) = launch.tabs.iter_mut().find(|tab| tab.id == id) {
            if std::mem::take(&mut tab.options.comments) {
                self.show_pane(Pane::Comments);
                self.history.quiet_layout = true;
            }
        }
    }

    pub(in crate::app) fn apply_startup_views(&mut self, ctx: &egui::Context, now: f64) {
        self.show_launch_comments();
        let Some(launch) = &mut self.window.launch else {
            return;
        };
        let active = self.layout_tabs.active_id();
        for tab in &mut launch.tabs {
            if tab
                .files
                .iter()
                .all(|file| file.entry.state != Some(LoadState::Loading))
            {
                continue;
            }
            let mut views = if active == Some(tab.id) {
                Some(&mut self.views)
            } else {
                self.layout_tabs
                    .work_payload_mut(tab.id)
                    .and_then(|tab| tab.layout.as_mut())
                    .map(|runtime| &mut runtime.views)
            };
            for (slot, file) in tab.files.iter_mut().enumerate() {
                if file.entry.state != Some(LoadState::Loading) {
                    continue;
                }
                let view = views.as_deref_mut().map(|views| &mut views[slot]);
                let Some(view) = view else {
                    file.fail("탭을 닫아서 파일 읽기가 끝나지 않았어요.");
                    continue;
                };
                let matches_source = |path: &Path| file.matches_view_path(view, path);
                if !view.target().is_some_and(matches_source) {
                    file.fail("파일을 닫았거나 다른 파일로 바꿨어요.");
                    continue;
                }
                if !view.path().is_some_and(matches_source)
                    || view.loading.is_some()
                    || view.waiting_shared_path().is_some()
                {
                    continue;
                }
                file.markers_received = true;
                if tab.options.pick_comment.is_some() {
                    view.sync_shared();
                    if view.comments.target.is_none() {
                        continue;
                    }
                }
                let shown = tab.options.apply(view, now);
                match &shown {
                    Ok(Some(range)) => crate::app::graphs::pane::fit_graph_range(view, ctx, *range),
                    // Files open with the speed of the active view, here that of a span tab.
                    _ => if let Some(speed) = launch.speed { view.pb.set_speed(speed, now); },
                }
                if self.action_log.on() {
                    self.action_log.emit(crate::model::action_source::ActionSource::program(), "startup_view",
                        "Applied startup view", serde_json::json!({
                            "layout_tab":tab.id,"view":slot+1,"file_id":view.file_id,"frame":view.pb.frame,"range":view.range,
                        }));
                }
                file.entry.markers_ms = view.markers_ms;
                match shown {
                    Ok(_) => file.entry.state = Some(LoadState::Ready),
                    // The command that waits for this window ends with this reason.
                    Err(reason) => file.fail(&reason),
                }
            }
        }
    }

    /// Wait until the first tab has emitted its marker frame before scheduling hidden I/O.
    /// A user can switch tabs while loads run. Hidden marker completion still advances the queue.
    pub(in crate::app) fn finish_launch_frame(&mut self, ctx: &egui::Context) {
        let Some(launch) = &mut self.window.launch else {
            return;
        };
        // A discarded sizing pass cannot put markers on screen.
        if ctx.will_discard() {
            return;
        }
        let first = &launch.tabs[0];
        if launch.first_tab_draw_ms.is_none()
            && self.layout_tabs.active_id() == Some(first.id)
            && first.files.iter().enumerate().all(|(slot, file)| {
                file.markers_received
                    && self.views[slot].scene_rect.is_positive()
                    && self.views[slot].path().is_some_and(|path| {
                        path == file.source.path
                            || self.views[slot].bound_identity(path).as_ref()
                                == Some(&file.source.identity)
                    })
            })
        {
            launch.first_tab_draw_ms = Some(crate::platform::bench_timing::ms_since(launch.started));
        }
        if launch.next_tab < launch.tabs.len()
            && !launch.start_next
            && launch.tabs[launch.next_tab - 1]
                .files
                .iter()
                .all(LaunchFile::markers_finished)
        {
            launch.start_next = true;
            ctx.request_repaint();
        }
        // Let the first primary frame leave the app before starting any overlay reader.
        if launch.overlays_pending != 0 && first.files.iter().all(LaunchFile::markers_finished) {
            if launch.first_primary_frame_finished {
                self.advance_launch_overlays(ctx);
            } else {
                launch.first_primary_frame_finished = true;
                ctx.request_repaint();
            }
        }
    }

    fn advance_launch_overlays(&mut self, ctx: &egui::Context) {
        let Some(launch) = &mut self.window.launch else { return };
        let active = self.layout_tabs.active_id();
        let mut release = Vec::new();
        for tab in &mut launch.tabs {
            let mut views = if active == Some(tab.id) {
                Some(&mut self.views)
            } else {
                self.layout_tabs.work_payload_mut(tab.id)
                    .and_then(|tab| tab.layout.as_mut()).map(|runtime| &mut runtime.views)
            };
            for (slot, file) in tab.files.iter_mut().enumerate() {
                // A span outside the take fails the launch, but the file is open.
                let host_failed = file.entry.state == Some(LoadState::Failed) && !file.markers_received;
                for load in &mut file.entry.overlay_loads {
                    if load.state != LoadState::Loading { continue; }
                    let index = load.slot - 2;
                    let Some(view) = views.as_deref_mut().map(|views| &mut views[slot]) else {
                        load.failed("탭을 닫아서 파일을 얹지 못했어요.");
                        launch.overlays_pending -= 1;
                        continue;
                    };
                    let Some(pending) = view.overlay_loads[index].as_mut()
                        .filter(|pending| pending.path == Path::new(&load.file))
                    else {
                        load.failed("얹을 파일을 닫았거나 바꿨어요.");
                        launch.overlays_pending -= 1;
                        continue;
                    };
                    if host_failed {
                        load.failed("기본 파일을 열지 못해서 이 파일을 얹지 못했어요.");
                        launch.overlays_pending -= 1;
                        view.cancel_overlay_load(index);
                        self.history.quiet_layout = true;
                    } else if file.markers_received && std::mem::take(&mut pending.launch_deferred) {
                        pending.started = Instant::now();
                        release.push(pending.path.clone());
                    }
                }
            }
        }
        for path in release {
            self.promote_overlay_waiter(ctx, &path);
        }
    }

    pub(in crate::app) fn record_launch_overlay(
        &mut self,
        tab: layout_tabs::TabId,
        slot: usize,
        index: usize,
        path: &Path,
        result: Result<Option<f64>, String>,
    ) {
        let Some(launch) = &mut self.window.launch else { return };
        let Some(load) = launch.tabs.iter_mut().find(|item| item.id == tab)
            .and_then(|tab| tab.files.get_mut(slot))
            .and_then(|file| file.entry.overlay_loads.get_mut(index))
            .filter(|load| load.state == LoadState::Loading && Path::new(&load.file) == path)
        else { return };
        launch.overlays_pending -= 1;
        match result {
            Ok(ms) => {
                load.state = LoadState::Ready;
                load.markers_ms = ms;
            }
            Err(reason) => load.failed(&reason),
        }
    }

    pub(in crate::app) fn record_window_failure(
        &mut self,
        tab: layout_tabs::TabId,
        slot: usize,
        path: &Path,
        reason: &str,
    ) {
        if let Some(launch) = &mut self.window.launch {
            let source = launch
                .tabs
                .iter()
                .find(|item| item.id == tab)
                .and_then(|item| item.files.get(slot))
                .filter(|file| file.source.path == path);
            let identity = source.map(|file| &file.source.identity).cloned();
            for item in &mut launch.tabs {
                for file in &mut item.files {
                    if file.entry.state == Some(LoadState::Loading)
                        && (file.source.path == path
                            || identity.as_ref() == Some(&file.source.identity))
                    {
                        file.fail(reason);
                    }
                }
            }
        } else if self.window.registration.is_some() {
            let mut failure = WindowView::new(slot, path.to_string_lossy().into_owned(), None)
                .with_state(LoadState::Failed);
            failure.error = Some(reason.into());
            self.window.failures.insert((tab, slot), failure);
        }
    }

    pub(in crate::app) fn publish_window(&mut self, ctx: &egui::Context) {
        let Some(registration) = &self.window.registration else {
            return;
        };
        let now = Instant::now();
        if let Some(remaining) = self
            .window.registry_checked
            .and_then(|t| SNAPSHOT_INTERVAL.checked_sub(now.duration_since(t)))
        {
            ctx.request_repaint_after(remaining);
            return;
        }
        self.window.registry_checked = Some(now);
        self.window.failures
            .retain(|(tab, _), _| self.layout_tabs.tab(*tab).is_some());
        registration.publish(self.window_tabs(), self.window_loads());
    }

    pub(in crate::app) fn window_tabs(&self) -> Vec<WindowTab> {
        self.layout_tabs
            .tabs()
            .iter()
            .filter_map(|tab| {
                let launch = self.window.launch.as_ref()
                    .and_then(|launch| launch.tabs.iter().find(|item| item.id == tab.id));
                let views = self
                    .tab_views(tab.id)?
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, view)| {
                        let file = view
                            .remote
                            .as_ref()
                            .map(|r| format!("{}:{}", r.host, r.path))
                            .or_else(|| view.path().map(|p| p.to_string_lossy().into_owned()))?;
                        let overlay = view
                            .overlay_path_at(0)
                            .map(|p| p.to_string_lossy().into_owned());
                        let mut entry = WindowView::new(slot, file, overlay)
                            .with_third(view.overlay_path_at(1).map(|p| p.to_string_lossy().into_owned()));
                        if let Some(request) = launch.and_then(|tab| tab.files.get(slot))
                            .filter(|request| view.path().is_some_and(|path| request.matches_view_path(view, path)))
                        {
                            entry.overlay_loads.clone_from(&request.entry.overlay_loads);
                        }
                        Some(entry)
                    })
                    .collect();
                Some(WindowTab {
                    name: tab.name.clone(),
                    views,
                })
            })
            .collect()
    }

    pub(in crate::app) fn window_loads(&self) -> WindowLoadSnapshot {
        if let Some(launch) = &self.window.launch {
            return WindowLoadSnapshot {
                first_tab_draw_ms: launch.first_tab_draw_ms,
                tabs: launch
                    .tabs
                    .iter()
                    .map(|tab| WindowTab {
                        name: tab.name.clone(),
                        views: tab.files.iter().map(|file| file.entry.clone()).collect(),
                    })
                    .collect(),
            };
        }
        let tabs = self
            .layout_tabs
            .tabs()
            .iter()
            .filter_map(|tab| {
                let views = self
                    .tab_views(tab.id)?
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, view)| {
                        if let Some(failure) = self.window.failures.get(&(tab.id, slot)) {
                            return Some(failure.clone());
                        }
                        let remote = view
                            .remote_loading
                            .as_ref()
                            .map(|(_, location, _)| location)
                            .or(view.remote.as_ref());
                        let file = remote
                            .map(|r| format!("{}:{}", r.host, r.path))
                            .or_else(|| view.target().map(|p| p.to_string_lossy().into_owned()))?;
                        let overlay = view
                            .overlay_path_at(0)
                            .map(|p| p.to_string_lossy().into_owned());
                        let ready = view.data.is_some()
                            && view.loading.is_none()
                            && view.remote_loading.is_none()
                            && view.waiting_shared_path().is_none();
                        let state = if ready {
                            LoadState::Ready
                        } else {
                            LoadState::Loading
                        };
                        Some(WindowView::new(slot, file, overlay).with_third(view.overlay_path_at(1).map(|p| p.to_string_lossy().into_owned())).with_state(state))
                    })
                    .collect();
                Some(WindowTab {
                    name: tab.name.clone(),
                    views,
                })
            })
            .collect();
        WindowLoadSnapshot {
            tabs,
            first_tab_draw_ms: None,
        }
    }
}
