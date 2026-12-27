//! Compare up to three versions of one recording. The primary owns edits and picking.
//! Explorer starts a worker only for a new source. File-tag picks reuse live documents.
//! Layout history stores both numbered slots and their visibility. Settings store neither.
pub(in crate::app) mod dirty;

use super::*;
use tak_core::take_paths::file_name;
use crate::model::action_source::Via;
use crate::ui::action_queue::widget_source;
use views::{FILE_SLOTS, OVERLAY_LIMIT};

pub(super) const VIEW_OVERLAY_MENU: &str = "겹쳐 보기";

#[derive(Default)]
pub(super) struct ViewPicks(Vec<(usize, usize)>);

impl ViewPicks {
    pub(super) fn clear(&mut self) { self.0.clear(); }
    pub(super) fn is_empty(&self) -> bool { self.0.is_empty() }
    fn toggle(&mut self, slot: usize, file: usize) {
        if let Some(index) = self.0.iter().position(|&(k, _)| k == slot) {
            self.0.remove(index);
        } else {
            self.0.push((slot, file));
        }
    }
}

/// Seconds the status bar keeps why a file could not be laid over a view.
pub(super) const NOTE_S: f64 = 8.0;
/// Overlay name tags: height, gap, inner margin, icon place, ✕ place (points).
const TAG_H: f32 = 22.0;
const GAP: f32 = 6.0;
const PAD: f32 = 8.0;
const ICON_W: f32 = 16.0;
const CLOSE_W: f32 = 20.0;
const TAG_FONT: f32 = 12.5;

#[cfg(test)]
mod shared_overlay_tests {
    use super::*;
    use std::sync::{Arc, mpsc::channel};

    fn show(view: &mut View, path: &str, id: usize) {
        let (_tx, rx) = channel();
        drop_later(view.show(views::sample_data(path, &["M"]), rx, id, 1.0, 0.0));
    }

    fn app(ctx: &egui::Context) -> TakViewerApp {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        app.set_command_run();
        app.hold_loads = true;
        show(&mut app.views[0], "overlay_host.tak", 1);
        app
    }

    #[test]
    fn view_picks_keep_order_toggle_and_clear() {
        let mut picks = ViewPicks::default();
        picks.toggle(2, 20);
        picks.toggle(0, 10);
        picks.toggle(1, 15);
        assert_eq!(picks.0, [(2, 20), (0, 10), (1, 15)]);
        picks.toggle(2, 20);
        picks.toggle(2, 20);
        assert_eq!(picks.0, [(0, 10), (1, 15), (2, 20)]);
        picks.clear();
        assert!(picks.0.is_empty());
    }

    #[test]
    fn batch_preflight_refuses_cap_duplicate_base_frame_count_and_rate_atomically() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        show(&mut app.views[1], "source_b.tak", 2);
        show(&mut app.views[2], "source_c.tak", 3);
        show(&mut app.views[3], "source_d.tak", 4);
        assert!(app.prepare_picked_overlays(0, &[1, 2, 3]).err().unwrap().contains("3개"));
        assert!(app.prepare_picked_overlays(0, &[1, 1]).err().unwrap().contains("두 번"));
        assert!(app.prepare_picked_overlays(0, &[0]).err().unwrap().contains("이 화면에 열린 파일"));
        let first = app.prepare_picked_overlays(0, &[1]).unwrap().pop().unwrap().1;
        app.views[0].overlays[0] = Some(first);
        assert!(app.prepare_picked_overlays(0, &[1]).err().unwrap().contains("이미"));
        assert!(app.prepare_picked_overlays(0, &[2, 3]).err().unwrap().contains("3개"));
        for (count, rate, message) in [(13, 100.0, "프레임 수"), (9, 120.0, "프레임 속도")] {
            let mut take = views::sample_take("source_c.tak", &["M"]);
            take.end_frame = count;
            take.frame_rate = rate;
            let (_tx, rx) = channel();
            drop_later(app.views[2].show(tak_core::view_data::ViewData::build(take), rx, 3, 1.0, 0.0));
            let reason = app.prepare_picked_overlays(0, &[2]).err().unwrap();
            assert!(reason.contains(message) && reason.contains("source_c.tak"));
            assert_eq!(app.views[0].overlay_path_at(0), Some(Path::new("source_b.tak")));
            assert!(app.views[0].overlay_target_at(1).is_none());
        }
    }

    #[test]
    fn hidden_primary_and_multiple_overlays_share_one_data_document_without_reading() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        show(&mut app.views[1], "overlay_shared.tak", 2);
        let document = app.views[1].document_id();
        let data = app.views[1].data.as_ref().unwrap().clone();
        app.new_layout_tab();
        show(&mut app.views[0], "another_host.tak", 3);
        app.overlay_on(&ctx, "overlay_shared.tak".into());
        assert!(app.views[0].overlay_reading_path().is_none(), "the hidden primary already owns the file");
        app.poll_overlays(&ctx);
        assert_eq!(app.views[0].overlay_document_id(), document);
        assert!(Arc::ptr_eq(&data, &app.views[0].overlays[0].as_ref().unwrap().data));
        show(&mut app.views[1], "third_host.tak", 4);
        app.active = 1;
        app.overlay_on(&ctx, "overlay_shared.tak".into());
        app.poll_overlays(&ctx);
        assert_eq!(app.views[1].overlay_document_id(), document);
        assert!(Arc::ptr_eq(&app.views[0].overlays[0].as_ref().unwrap().data, &app.views[1].overlays[0].as_ref().unwrap().data));
    }

    #[test]
    fn overlay_primary_of_same_view_is_still_refused_and_shared_mismatch_keeps_old_overlay() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.overlay_on(&ctx, "overlay_host.tak".into());
        assert!(app.views[0].overlay_loads[0].is_none());
        assert!(app.overlay_note.take().unwrap().0.contains("이 화면에 열린 파일"));
        app.error = None;
        app.views[0].overlays[0] = Some(views::Overlay::from_data("old_overlay.tak".into(), views::sample_data("old_overlay.tak", &["M"])));
        let mut incompatible = views::sample_take("different_rate.tak", &["M"]);
        incompatible.frame_rate = 120.0;
        let (_tx, rx) = channel();
        app.views[1].show(tak_core::view_data::ViewData::build(incompatible), rx, 2, 1.0, 0.0);
        app.overlay_on(&ctx, "different_rate.tak".into());
        app.poll_overlays(&ctx);
        assert_eq!(app.views[0].overlay_path(), Some(Path::new("old_overlay.tak")));
        assert!(app.views[0].overlays[1].is_none());
        let why = app.overlay_note.as_ref().unwrap().0.as_str();
        assert!(why.contains("100 Hz") && why.contains("120 Hz"));
    }

    #[test]
    fn overlay_reply_keeps_the_opening_click_during_a_shortcut() {
        use crate::model::action_source::{ActionSource, By};
        let dir = tak_core::test_support::TempDir::new("overlay_source");
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.start_test_action_log(&ctx, dir.join("record"));
        app.with_source(ActionSource::user(By::Mouse, Some(Via::ContextMenu)), |app|
            app.overlay_on(&ctx, "delayed.takm".into()));
        let sender = app.views[0].overlay_loads[0].as_mut().unwrap().held.take().unwrap();
        sender.send(views::LoadMsg::Markers(Ok((views::sample_data("delayed.takm", &["M"]), vec![])))).unwrap();
        app.with_source(ActionSource::shortcut("Space"), |app| app.poll_overlays(&ctx));
        let lines = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
        let rows = lines.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()).collect::<Vec<_>>();
        let request = rows.iter().find(|r| r["kind"] == "overlay_request").unwrap();
        let result = rows.iter().find(|r| r["kind"] == "overlay_result").unwrap();
        assert_eq!(result["source"]["cause"], request["seq"]);
        assert_eq!(result["source"]["by"], "mouse");
        assert_eq!(result["source"]["via"], "context_menu");
    }

    #[test]
    fn in_flight_overlay_is_one_reader_and_follower_waits_for_it() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        app.overlay_on(&ctx, "waiting_overlay.tak".into());
        assert_eq!(app.views[0].overlay_reading_path(), Some(Path::new("waiting_overlay.tak")));
        show(&mut app.views[1], "other_host.tak", 2);
        app.active = 1;
        app.overlay_on(&ctx, "waiting_overlay.tak".into());
        assert!(app.views[1].overlay_reading_path().is_none());
        assert_eq!(app.views[1].overlay_waiting_shared_path(), Some(Path::new("waiting_overlay.tak")));
        let sender = app.views[0].overlay_loads[0].as_mut().unwrap().held.take().unwrap();
        sender.send(views::LoadMsg::Markers(Ok((views::sample_data("waiting_overlay.tak", &["M"]), vec![])))).unwrap();
        app.poll_overlays(&ctx);
        app.poll_overlays(&ctx);
        assert!(Arc::ptr_eq(&app.views[0].overlays[0].as_ref().unwrap().data, &app.views[1].overlays[0].as_ref().unwrap().data));
    }

    #[test]
    fn same_view_primary_refusal_uses_live_saved_path_before_the_view_syncs() {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let shared = app.views[0].shared_file().unwrap();
        app.views[1].show_shared_file(shared, 2, 1.0, 0.0);
        let mut renamed = app.views[1].data.as_ref().unwrap().as_ref().clone();
        renamed.take.path = "renamed_host.takm".into();
        app.views[1].data = Some(Arc::new(renamed));
        assert!(app.views[1].publish_shared_file());
        assert_eq!(app.views[0].path(), Some(Path::new("overlay_host.tak")));
        app.overlay_on(&ctx, "renamed_host.takm".into());
        assert!(app.views[0].overlay_loads[0].is_none());
        assert!(app.overlay_note.as_ref().unwrap().0.contains("이 화면에 열린 파일"));
    }
}

pub(super) struct OverlayTags {
    pub(super) tags: [egui::Rect; FILE_SLOTS],
    pub(super) close: [egui::Rect; OVERLAY_LIMIT],
    pub(super) labels: [String; FILE_SLOTS],
    pub(super) shown: [bool; FILE_SLOTS],
}

impl OverlayTags {
    pub(super) fn area(&self) -> egui::Rect {
        self.tags.iter().fold(egui::Rect::NOTHING, |area, tag| area.union(*tag))
    }
}

impl TakViewerApp {
    pub(super) fn prune_view_picks(&mut self) {
        if self.view_picks.0.is_empty() { return; }
        let open = self.open_views();
        self.view_picks.0.retain(|&(slot, file)| {
            let view = &self.views[slot];
            open.contains(&slot) && view.file_id == file && view.data.is_some()
                && view.loading.is_none() && view.waiting_shared_path().is_none()
                && view.remote_loading.is_none()
        });
    }

    pub(super) fn view_pick_order(&self, slot: usize) -> Option<usize> {
        self.view_picks.0.iter().position(|&(picked, _)| picked == slot).map(|i| i + 1)
    }

    pub(super) fn view_tag_input(&mut self, slot: usize, response: &egui::Response) {
        if self.dirty_prompt.is_some() { return; }
        if response.clicked() {
            let modified = response.ctx.input(|i| i.modifiers.ctrl || i.modifiers.command || i.modifiers.shift);
            if modified {
                let view = &self.views[slot];
                if view.data.is_some() && view.loading.is_none() && view.waiting_shared_path().is_none()
                    && view.remote_loading.is_none() {
                    self.view_picks.toggle(slot, view.file_id);
                    self.log_action_from(widget_source(response, Via::Scene), "view_tag_pick", "Toggled view tag pick", || serde_json::json!({
                        "view": slot + 1, "picked": self.view_pick_order(slot),
                    }));
                }
            } else {
                if !self.view_picks.0.is_empty() {
                    self.log_action_from(widget_source(response, Via::Scene), "view_tag_pick", "Cleared view tag picks", || serde_json::Value::Null);
                }
                self.view_picks.clear();
            }
        }
    }

    fn can_lay_picks(&self, slot: usize) -> bool {
        self.dirty_prompt.is_none() && self.view_picks.0.len() >= 2 && self.view_pick_order(slot).is_some()
    }

    pub(super) fn view_overlay_menu(&mut self, ui: &mut egui::Ui, slot: usize) {
        if !self.can_lay_picks(slot) { return; }
        let item = ui.button(VIEW_OVERLAY_MENU);
        if item.clicked() {
            let source = widget_source(&item, Via::ContextMenu);
            self.with_source(source, |app| app.log_menu("3D view tag", VIEW_OVERLAY_MENU));
            self.apply_view_overlays = Some(source);
            ui.close_menu();
        }
    }

    pub(super) fn pick_views_for_shot(&mut self, open: &[usize]) {
        self.view_picks.clear();
        for &slot in open {
            self.view_picks.toggle(slot, self.views[slot].file_id);
        }
    }

    pub(super) fn record_overlay_menu_shot(&mut self, slot: usize, at: egui::Pos2) {
        if self.auto.as_ref().is_some_and(|shot| shot.output.overlay_picks && shot.stage == 2)
            && self.view_pick_order(slot) == Some(1) {
            self.overlay_menu_shot = Some(at);
        }
    }

    pub(crate) fn take_overlay_menu_shot(&mut self) -> Option<egui::Pos2> {
        self.overlay_menu_shot.take()
    }

    pub(super) fn lay_picked_views(&mut self, ctx: &egui::Context) {
        self.remember_app_source("layout", self.action_source());
        self.prune_view_picks();
        let Some((&(base, _), sources)) = self.view_picks.0.split_first() else { return };
        let sources: Vec<_> = sources.iter().map(|&(slot, _)| slot).collect();
        if sources.is_empty() { return; }
        match self.prepare_picked_overlays(base, &sources) {
            Ok(prepared) => {
                self.observe(true);
                for (index, overlay) in prepared {
                    self.views[base].overlays[index] = Some(overlay);
                    self.views[base].shown[index + 1] = true;
                }
                drop_later(Some(std::mem::take(&mut self.views[base].lanes)));
                self.activate(base);
                self.view_picks.clear();
                self.overlay_note = None;
                self.observe(true);
            }
            Err(why) => self.overlay_say(ctx, why),
        }
    }

    fn prepare_picked_overlays(&mut self, base: usize, sources: &[usize]) -> Result<Vec<(usize, views::Overlay)>, String> {
        let host = &self.views[base];
        let free: Vec<_> = (0..OVERLAY_LIMIT).filter(|&i| host.overlay_target_at(i).is_none()).collect();
        if let Some(&overflow) = sources.get(free.len()) {
            return Err(Self::overlay_full(self.views[overflow].path()));
        }
        let mut new = Vec::with_capacity(sources.len());
        let mut identities = BTreeSet::new();
        for &slot in sources {
            let view = &self.views[slot];
            let data = view.data.as_ref().expect("picked view has markers");
            let path = view.shared_target().expect("picked view has file");
            let identity = Self::bound_primary_identity(view, &path);
            self.overlay_allowed(base, &path, &identity)?;
            if !identities.insert(identity) {
                return Err(format!("얹을 수 없어요: {}을(를) 두 번 골랐어요.", file_name(&path)));
            }
            if let Some(why) = views::overlay_mismatch(host.data.as_ref().expect("base has markers"), data) { return Err(why); }
            new.push((slot, path));
        }
        for &(slot, ref path) in &new {
            if self.save_destination_reserved(path) || self.progress_writing(path) {
                return Err(format!("{}을(를) 저장 중이에요. 저장이 끝난 뒤 다시 눌러 주세요.", file_name(path)));
            }
            if self.views[slot].data.is_none() { return Err(format!("{}을(를) 먼저 열어 주세요.", file_name(path))); }
        }
        let mut prepared = Vec::with_capacity(new.len());
        for (index, (slot, path)) in free.into_iter().zip(new) {
            let shared = self.views[slot].shared_file().ok_or_else(|| format!("{}을(를) 먼저 열어 주세요.", file_name(&path)))?;
            prepared.push((index, views::Overlay::from_shared(shared)?));
        }
        Ok(prepared)
    }

    fn overlay_full(path: Option<&Path>) -> String {
        let reason = "얹을 수 없어요: 한 화면에 파일을 3개까지만 볼 수 있어요.";
        path.map_or_else(|| reason.into(), |path| format!("{reason} ({})", file_name(path)))
    }

    /// Files on screen or coming: each open view's file and the file laid over it (at most
    /// `MAX_VIEWS` together).
    #[cfg(test)]
    pub(super) fn file_count(&self) -> usize {
        self.open_views().iter().map(|&k| usize::from(self.views[k].target().is_some()) + (0..OVERLAY_LIMIT).filter(|&i| self.views[k].overlay_target_at(i).is_some()).count()).sum()
    }

    /// Why `path` cannot be laid over view `slot` now (plain Korean), else Ok.
    fn overlay_allowed(&self, slot: usize, path: &Path, wanted: &Path) -> Result<(), String> {
        let v = &self.views[slot];
        if v.remote.is_some() || v.remote_loading.is_some() || remote_ui::is_remote_key(path) {
            return Err("원격 파일의 겹쳐 보기는 아직 지원하지 않아요.".into());
        }
        let name = file_name(path);
        let Some(own) = v.shared_target() else { return Err("얹을 수 없어요: 이 화면에 먼저 파일을 여세요.".into()) };
        if Self::bound_primary_identity(v, &own) == wanted {
            return Err(format!("얹을 수 없어요: {name}은(는) 이 화면에 열린 파일이에요."));
        }
        if v.overlay_paths().any(|p| Self::bound_overlay_identity(v, p) == wanted)
            || v.overlay_owners().any(|owner| owner.shared_target().is_some_and(|p| Self::bound_primary_identity(owner, &p) == wanted)) {
            return Err(format!("{name}은(는) 이미 이 화면에 얹혀 있어요."));
        }
        Ok(())
    }

    /// Say why a file could not be laid over a view: the status bar for a few seconds; a command
    /// run (`--screenshot`, `--bench`) stops with it.
    fn overlay_say(&mut self, ctx: &egui::Context, why: String) {
        if self.no_persist {
            eprintln!("overlay: {why}");
            self.error = Some(why.clone());
        }
        self.overlay_note = Some((why, ctx.input(|i| i.time)));
    }

    /// Explorer adds the file in the first free slot.
    /// Read on a background thread; it is checked and shown when its markers are in.
    pub(super) fn overlay_on(&mut self, ctx: &egui::Context, path: PathBuf) {
        let slot = self.active;
        let file = self.views[slot].live_file_id();
        if self.defer_open(ctx, &path, move |app, ctx, p| {
            if app.active == slot && app.views[slot].live_file_id() == file { app.overlay_on(ctx, p); }
        }) { return; }
        if self.progress_writing(&path) {
            self.overlay_say(ctx, "진행 상태를 저장 중이에요. 저장이 끝난 뒤 열어 주세요.".into());
            return;
        }
        // An explicit open rechecks a symlink; previously admitted aliases stay bound.
        let identity = self.admit_identity(&path);
        let allowed = self.overlay_allowed(slot, &path, &identity).and_then(|()| {
            (0..OVERLAY_LIMIT).find(|&i| self.views[slot].overlay_target_at(i).is_none()).ok_or_else(|| Self::overlay_full(Some(&path)))
        });
        match allowed {
            Ok(index) => {
                self.overlay_note = None;
                self.start_overlay_at(ctx, slot, index, path, false);
            }
            Err(why) => { self.discard_identity_candidate(); self.overlay_say(ctx, why); }
        }
    }

    #[cfg(test)]
    pub(super) fn start_overlay(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, quiet: bool) {
        self.start_overlay_at(ctx, slot, 0, path, quiet);
    }

    pub(super) fn start_overlay_at(&mut self, ctx: &egui::Context, slot: usize, index: usize, path: PathBuf, quiet: bool) {
        if self.defer_open(ctx, &path, move |app, ctx, p| app.start_overlay_at(ctx, slot, index, p, quiet)) { return; }
        if !self.allow_replace_overlay(&path, slot) { return; }
        let identity = self.known_identity(&path);
        if self.views[slot].shared_target().is_some_and(|own| Self::bound_primary_identity(&self.views[slot], &own) == identity) {
            self.discard_identity_candidate();
            self.overlay_say(ctx, format!("얹을 수 없어요: {}은(는) 이 화면에 열린 파일이에요.", file_name(&path)));
            return;
        }
        if self.save_destination_reserved(&path) {
            self.discard_identity_candidate();
            self.overlay_say(ctx, "파일을 저장 중이에요. 저장이 끝난 뒤 다시 눌러 주세요.".into());
            return;
        }
        if !self.restoring_layout && self.guard_overlay_slot_removal(slot, index, marker_edit::PendingTransition::ReplaceOverlay { slot, index, path: path.clone(), quiet }) {
            self.discard_identity_candidate();
            return;
        }
        self.cancel_overlay_reader(slot, index);
        let request = self.action_request("overlay_request", "Load overlay", || serde_json::json!({
            "view":slot + 1, "index":index, "path":action_queue::path_text(&path),
        }));
        self.begin_overlay_read(ctx, slot, index, path, quiet, identity);
        if let Some(load) = &mut self.views[slot].overlay_loads[index] { load.request = Some(request); }
    }

    fn begin_overlay_read(&mut self, ctx: &egui::Context, slot: usize, index: usize, path: PathBuf, quiet: bool, identity: PathBuf) {
        if let Some(shared) = self.find_shared_file(&path, usize::MAX).or_else(|| self.find_shared_overlay_file(&path)) {
            self.views[slot].start_shared_overlay(index, path, shared, quiet);
            self.views[slot].set_overlay_pending_identity(index, identity);
            ctx.request_repaint();
            return;
        }
        if self.file_is_loading_elsewhere(&path, usize::MAX) || self.overlay_file_is_loading(&path) {
            self.views[slot].wait_overlay_shared(index, path, quiet);
            self.views[slot].set_overlay_pending_identity(index, identity);
            return;
        }
        let retained = self.find_retained_document(&path);
        #[cfg(test)]
        if self.hold_loads {
            self.views[slot].hold_overlay(index, path, quiet);
            self.views[slot].set_overlay_pending_identity(index, identity);
            self.views[slot].set_overlay_fresh_open_candidate(index, retained);
            return;
        }
        self.explorer.progress.pause();
        let checked = self.moving_batch().map(|_| identity.clone());
        self.views[slot].start_overlay(index, ctx, path, quiet, checked);
        self.views[slot].set_overlay_pending_identity(index, identity);
        self.views[slot].set_overlay_fresh_open_candidate(index, retained);
    }

    pub(super) fn overlay_off(&mut self, slot: usize) {
        if !self.restoring_layout && self.guard_overlay_removal(slot, marker_edit::PendingTransition::OverlayOff { slot, index: None }) { return; }
        self.handoff_overlay_file_work(slot);
        self.remember_app_source("layout", self.action_source());
        self.remove_view_overlays(slot);
    }

    pub(super) fn overlay_off_at(&mut self, slot: usize, index: usize) {
        if !self.restoring_layout && self.guard_overlay_slot_removal(slot, index, marker_edit::PendingTransition::OverlayOff { slot, index: Some(index) }) { return; }
        self.handoff_overlay_slot_work(slot, index);
        self.remember_app_source("layout", self.action_source());
        self.cancel_overlay_reader(slot, index);
        drop_later(self.views[slot].take_overlay_at(index));
    }

    pub(super) fn remove_view_overlays(&mut self, slot: usize) {
        for index in 0..OVERLAY_LIMIT { self.cancel_overlay_reader(slot, index); }
        drop_later(Some(self.views[slot].take_overlays()));
    }

    pub(super) fn cancel_overlay_reader(&mut self, slot: usize, index: usize) {
        let view = &mut self.views[slot];
        if let Some(path) = view.overlay_reading_path_at(index) {
            self.pending_shared_promotions.push(Self::bound_overlay_identity(view, path));
        }
        view.cancel_overlay_load(index);
    }

    /// Closed history may keep the request, but it cannot own a reader for live waiters.
    pub(super) fn park_overlay_readers(view: &mut View, promotions: &mut Vec<PathBuf>) {
        for index in 0..OVERLAY_LIMIT {
            let Some(path) = view.overlay_reading_path_at(index).map(Path::to_path_buf) else { continue };
            let identity = Self::bound_overlay_identity(view, &path);
            let quiet = view.overlay_loads[index].as_ref().is_some_and(|load| load.quiet);
            let request = view.overlay_loads[index].as_mut().and_then(|load| load.request.take());
            view.wait_overlay_shared(index, path, quiet);
            view.overlay_loads[index].as_mut().unwrap().request = request;
            view.set_overlay_pending_identity(index, identity.clone());
            promotions.push(identity);
        }
    }

    pub(super) fn find_shared_overlay_file(&mut self, path: &Path) -> Option<views::SharedFile> {
        let wanted = self.known_identity(path);
        for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            let existing = view.overlays.iter().flatten().find_map(|overlay| {
                let owner = overlay.owner();
                owner.shared_target().filter(|p| Self::bound_primary_identity(owner, p) == wanted)
                    .or_else(|| (Self::bound_overlay_identity(view, &overlay.path) == wanted).then(|| overlay.path.clone()))
            });
            if let Some(existing) = existing {
                if let Some(shared) = view.shared_overlay_file(&existing) { return Some(shared); }
            }
        }
        None
    }

    pub(super) fn overlay_file_is_loading(&self, path: &Path) -> bool {
        let wanted = self.known_identity(path);
        self.live_views().any(|view| view.overlay_reading_paths().any(|path| Self::bound_overlay_identity(view, path) == wanted))
    }

    pub(super) fn handoff_overlay_file_work(&mut self, slot: usize) -> bool {
        let mut moved = false;
        for index in 0..OVERLAY_LIMIT {
            moved |= self.handoff_overlay_slot_work(slot, index);
        }
        moved
    }

    fn handoff_overlay_slot_work(&mut self, slot: usize, index: usize) -> bool {
        let Some(mut source) = self.views[slot].overlays[index].take() else { return false };
        let own = self.view_place(slot);
        let moved = view_walk::live_mut(&mut self.views, &mut self.layout_tabs)
            .any(|(place, target)| place != own && source.transfer_work_to(target));
        self.views[slot].overlays[index] = Some(source);
        moved
    }

    /// Name tag 1 / 2, key 1 / 2: hide or show the markers of view `slot`'s own file (0) or of
    /// the file laid over it (1). Nothing without an overlay.
    pub(super) fn toggle_shown(&mut self, slot: usize, which: usize) {
        let v = &mut self.views[slot];
        if v.has_overlays() && (which == 0 || v.overlays[which - 1].is_some()) {
            v.shown[which] = !v.shown[which];
            self.remember_app_source("layout", self.action_source());
        }
    }

    /// A click on view `slot`'s name tag `which + 1` (`close` = the ✕ of tag 2), applied after
    /// drawing. An OPEN EDITORS row of a view with a file laid over it comes here too
    /// (`app/files/editors.rs`), so both are the same undo action with the same notes.
    pub(super) fn name_tag_click(&mut self, slot: usize, which: usize, close: bool) {
        if close {
            self.overlay_off_at(slot, which - 1);
        } else {
            self.toggle_shown(slot, which);
        }
    }

    /// Overlays whose markers arrived: shown when they fit the view's file (same frame count and
    /// frame rate), else refused with the reason. One put back by undo / redo is no action.
    pub(super) fn poll_overlays(&mut self, ctx: &egui::Context) {
        let mut rebuild = Vec::new();
        let saving_documents = self.saving_documents();
        let mut notes = Vec::new();
        let mut arrived = Vec::new();
        let mut launch_results = Vec::new();
        let mut retired = Vec::new();
        let mut quiet_layout = false;
        let report_launch = self.window.launch.is_some();
        let mut poll = |tab, slot, v: &mut View| {
            v.poll_overlay_file_work_gated(ctx, |document| !document.is_some_and(|id| saving_documents.contains(&id)));
            for index in 0..OVERLAY_LIMIT {
                let identity = v.overlay_loads[index].as_ref().and_then(|load| load.identity.clone());
                let request = v.overlay_loads[index].as_ref().and_then(|load| load.request.clone());
                let Some((path, result, quiet)) = v.poll_overlay_at(index) else { continue };
                let result = result.map_err(|e| format!("얹을 수 없어요: {}을(를) 읽지 못했어요 ({e})", file_name(&path)))
                    .and_then(|overlay| {
                        let own = v.data.as_ref().expect("overlay poll requires a primary");
                        if let Some(why) = views::overlay_mismatch(own, &overlay.data) {
                            drop_later(Some(overlay));
                            Err(why)
                        } else {
                            Ok(overlay)
                        }
                    });
                quiet_layout |= quiet;
                let status = match result {
                    Ok(overlay) => {
                        if overlay.data.c3d.is_some() && overlay.owner().edit_refresh.is_some() {
                            if let Some(id) = overlay.document_id() { rebuild.push(id); }
                        }
                        if let Some(old) = v.overlays[index].replace(overlay) { retired.push(old); }
                        drop_later(Some(std::mem::take(&mut v.lanes)));
                        if !quiet { v.shown[index + 1] = true; }
                        Ok(v.overlay_ms[index])
                    }
                    Err(e) => {
                        notes.push(e.clone());
                        Err(e)
                    }
                };
                let accepted = status.is_ok();
                if report_launch && quiet {
                    if let Some(tab) = tab {
                        launch_results.push((tab, slot, index, path.clone(), status));
                    }
                }
                arrived.push((path, identity, request, slot, index, accepted, tab));
            }
        };
        let hidden = self.hidden_overlay_locations();
        let active = self.layout_tabs.active_id();
        for (slot, v) in self.views.iter_mut().enumerate() { poll(active, slot, v); }
        for (tab, slot) in hidden {
            if let Some(runtime) = self.layout_tabs.work_payload_mut(tab).and_then(|tab| tab.layout.as_mut()) {
                poll(Some(tab), slot, &mut runtime.views[slot]);
            }
            self.reindex_hidden_slot(tab, slot);
        }
        // The overlay worker polls only registered documents, including hidden tabs.
        for id in rebuild {
            self.overlay_marker_ui.entry(id).or_default();
            ctx.request_repaint();
        }
        for (tab, slot, index, path, result) in launch_results {
            self.record_launch_overlay(tab, slot, index, &path, result);
        }
        self.history.quiet_layout |= quiet_layout;
        for mut old in retired {
            view_walk::live_mut(&mut self.views, &mut self.layout_tabs).any(|(_, view)| old.transfer_work_to(view));
            drop_later(Some(old));
        }
        for why in notes { self.overlay_say(ctx, why); }
        for (path, identity, request, slot, index, accepted, tab) in arrived {
            if let Some(request) = request {
                self.action_log.result(&request, "overlay_result", "Finished loading overlay", ||
                    serde_json::json!({"view":slot + 1, "index":index, "accepted":accepted, "tab":tab, "path":action_queue::path_text(&path)}));
                if accepted && tab == active { self.remember_app_source("layout", self.result_source(&request)); }
            }
            if let Some(identity) = identity {
                *self.identity_candidate.borrow_mut() = Some((path.clone(), identity));
            }
            if self.find_shared_file(&path, usize::MAX).or_else(|| self.find_shared_overlay_file(&path)).is_some() {
                self.attach_shared_waiters(ctx, &path);
            } else {
                self.promote_shared_waiter(ctx, &path);
            }
            self.discard_identity_candidate_for(&path);
        }
        for path in self.changed_overlay_wait_paths() { self.promote_overlay_waiter(ctx, &path); }
        if self.views.iter().any(View::overlay_loading) || !self.hidden_overlay_locations().is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    pub(super) fn promote_overlay_waiter(&mut self, ctx: &egui::Context, path: &Path) {
        let wanted = self.known_identity(path);
        let checking = self.moving_batch().is_some();
        let shared = self.find_shared_file(path, usize::MAX);
        if shared.is_none() && self.file_is_loading_elsewhere(path, usize::MAX) { return; }
        for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            for index in 0..OVERLAY_LIMIT {
                let Some(requested) = view.overlay_waiting_path_at(index) else { continue };
                if Self::bound_overlay_identity(view, requested) != wanted { continue; }
                if let Some(shared) = &shared {
                    view.attach_overlay_shared(index, shared.clone());
                    ctx.request_repaint();
                    continue;
                }
                let path = requested.to_path_buf();
                let quiet = view.overlay_loads[index].as_ref().is_some_and(|load| load.quiet);
                let request = view.overlay_loads[index].as_mut().and_then(|load| load.request.take());
                #[cfg(test)]
                if self.hold_loads {
                    view.hold_overlay(index, path, quiet);
                    view.overlay_loads[index].as_mut().unwrap().request = request;
                    view.set_overlay_pending_identity(index, wanted);
                    return;
                }
                view.start_overlay(index, ctx, path, quiet, checking.then(|| wanted.clone()));
                view.overlay_loads[index].as_mut().unwrap().request = request;
                view.set_overlay_pending_identity(index, wanted);
                return;
            }
        }
    }

    pub(super) fn resume_reopened_overlay_reads(&mut self, ctx: &egui::Context, slot: usize) {
        let paths: Vec<_> = (0..OVERLAY_LIMIT).filter_map(|i| self.views[slot].overlay_waiting_path_at(i).map(Path::to_path_buf)).collect();
        for path in paths { self.promote_shared_waiter(ctx, &path); }
    }

    /// First pass adds one file per view. A second pass fills the remaining slots.
    pub fn overlay_args(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        let active = self.active;
        let slots = self.open_views();
        if files.len() > slots.len() * OVERLAY_LIMIT {
            self.overlay_say(ctx, Self::overlay_full(files.get(slots.len() * OVERLAY_LIMIT).map(PathBuf::as_path)));
            return;
        }
        for ((view, _), file) in window_command::overlay_slots(slots.len()).zip(files) {
            self.activate(slots[view]);
            self.overlay_on(ctx, workspace::resolve_path(&file.to_string_lossy()));
            if self.error.is_some() { break; }
        }
        self.activate(active);
    }

    pub(super) fn overlay_tags(&self, ctx: &egui::Context, slot: usize, rect: egui::Rect, name_tag: Option<egui::Rect>) -> Option<OverlayTags> {
        let v = &self.views[slot];
        if !v.has_overlays() { return None; }
        let paths = [v.path(), v.overlay_path_at(0), v.overlay_path_at(1)];
        let names = paths.map(|p| p.map(file_name).unwrap_or_default());
        let width = |s: &str| ctx.fonts(|f| f.layout_no_wrap(s.to_owned(), egui::FontId::proportional(TAG_FONT), egui::Color32::WHITE).size().x);
        let mut x = name_tag.map_or(rect.left() + GAP, |tag| tag.right() + GAP);
        let mut top = name_tag.map_or(rect.top() + 4.0, |tag| tag.center().y - TAG_H / 2.0);
        let count = paths.iter().flatten().count();
        let fixed = PAD + ICON_W + CLOSE_W + 4.0;
        let min_chip_width = fixed + 42.0;
        if rect.right() - x < count as f32 * (min_chip_width + GAP) {
            x = rect.left() + GAP;
            if let Some(tag) = name_tag { top = tag.bottom() + 2.0; }
        }
        let columns = (((rect.right() - x) / (min_chip_width + GAP)) as usize).clamp(1, count);
        let room = ((rect.right() - GAP - x) / columns as f32 - fixed - GAP).max(24.0);
        let origin_x = x;
        let mut placed = 0;

        let mut tags = [egui::Rect::NOTHING; FILE_SLOTS];
        let mut close = [egui::Rect::NOTHING; OVERLAY_LIMIT];
        let labels = std::array::from_fn(|i| {
            let Some(path) = paths[i] else { return String::new() };
            if placed > 0 && placed % columns == 0 {
                x = origin_x;
                top += TAG_H + 2.0;
            }
            placed += 1;
            let duplicate = names.iter().enumerate().any(|(j, name)| j != i && *name == names[i]);
            let folder = if duplicate { format!(" · {}", path.parent().map(file_name).unwrap_or_default()) } else { String::new() };
            let hidden = if v.shown[i] { "" } else { " · Hidden" };
            let dirty = if if i == 0 { v.marker_dirty() } else { v.overlays[i - 1].as_ref().is_some_and(views::Overlay::marker_dirty) } { " *" } else { "" };
            let label = |name: &str| format!("{} {name}{folder}{dirty}{hidden}", i + 1);
            let (stem, extension) = names[i].rsplit_once('.').map_or((names[i].as_str(), String::new()),
                |(stem, ext)| (stem, format!(".{ext}")));
            let chars: Vec<_> = stem.chars().collect();
            let mut text = label(&names[i]);
            for keep in (2..chars.len()).rev() {
                if width(&text) <= room { break; }
                let short: String = chars[..keep / 2].iter().chain(std::iter::once(&'…')).chain(&chars[chars.len() - (keep - keep / 2)..]).collect();
                text = label(&(short + &extension));
            }
            let tag = egui::Rect::from_min_size(egui::pos2(x, top),
                egui::vec2(PAD + ICON_W + width(&text) + if i == 0 { PAD } else { CLOSE_W + 4.0 }, TAG_H));
            tags[i] = tag;
            x = tag.right() + GAP;
            if i > 0 {
                close[i - 1] = egui::Rect::from_min_max(egui::pos2(tag.right() - CLOSE_W, tag.top()), tag.max);
            }
            text
        });
        Some(OverlayTags { tags, close, labels, shown: v.shown })
    }

    pub(super) fn overlay_tags_ui(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, slot: usize, rect: egui::Rect, t: &OverlayTags) {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("overlay_tags", slot)).max_rect(rect));
        child.set_clip_rect(rect);
        let font = egui::FontId::proportional(TAG_FONT);
        for (i, &tag) in t.tags.iter().enumerate() {
            if !tag.is_positive() { continue; }
            let text_end = if i == 0 { tag.right() } else { t.close[i - 1].left() };
            let body = egui::Rect::from_min_max(tag.min, egui::pos2(text_end, tag.bottom()));
            let response = child.interact(body, child.id().with(("tag", i)), egui::Sense::click());
            if i == 0 {
                self.view_tag_input(slot, &response);
                if self.can_lay_picks(slot) { response.context_menu(|ui| self.view_overlay_menu(ui, slot)); }
            }
            let modified = ui.input(|input| input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift);
            if response.clicked() && (i != 0 || !modified) { self.overlay_click = Some((slot, i, false, widget_source(&response, Via::Scene))); }
            let fill = egui::Color32::from_black_alpha(if response.hovered() { 210 } else { 160 });
            painter.rect_filled(tag, 4.0, fill);
            let dim = |color: egui::Color32| if t.shown[i] { color } else { color.gamma_multiply(0.35) };
            let icon = egui::pos2(tag.left() + PAD + 5.0, tag.center().y);
            let color = if i == 0 { theme::TEXT } else { theme::OVERLAY_COLORS[i - 1] };
            if i == 0 {
                painter.circle_filled(icon, 4.5, dim(theme::ASSET_COLORS[0]));
            } else {
                painter.circle_stroke(icon, 4.5, egui::Stroke::new(scene::OVERLAY_RING_W, dim(color)));
            }
            painter.text(egui::pos2(tag.left() + PAD + ICON_W, tag.center().y),
                egui::Align2::LEFT_CENTER, &t.labels[i], font.clone(), dim(color));
            if i == 0 {
                if let Some(order) = self.view_pick_order(slot) { dock::paint_view_pick(painter, tag, order); }
            } else {
                let bounds = t.close[i - 1];
                let close = child.interact(bounds, child.id().with(("close", i)), egui::Sense::click());
                if close.clicked() { self.overlay_click = Some((slot, i, true, widget_source(&close, Via::Button))); }
                if close.hovered() { painter.rect_filled(bounds.shrink(3.0), 3.0, egui::Color32::from_white_alpha(28)); }
                theme::paint_cross(painter, bounds.center(), 4.0, true, egui::Stroke::new(1.0_f32, theme::TEXT));
            }
        }
    }

}
