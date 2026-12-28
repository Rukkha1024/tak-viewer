//! Live window control. Validate against the destination before moving focus.

use crate::app::{egui, TakViewerApp, View, MAX_VIEWS};
use crate::platform::control::Request;
use crate::ui::dock::EditorLayout;
use serde_json::{json, Value};
use tak_core::view_data::ViewData;

pub(in crate::app) fn unique_marker(data: &ViewData, name: &str) -> Result<usize, String> {
    let uid = name.strip_prefix("uid:");
    let literal = name.strip_prefix("name:").unwrap_or(name);
    let mut matches = data.markers.iter().enumerate().filter(|(_, m)| match uid {
        Some(hex) => tak_core::tak::uid_hex(&m.uid).eq_ignore_ascii_case(hex),
        None => m.name == literal,
    });
    let (index, first) = matches.next().ok_or_else(|| format!("마커 '{name}'을 찾을 수 없어요. --dump FILE OUT.json에서 trajectories[].name을 확인해 주세요."))?;
    if let Some((_, second)) = matches.next() {
        let choices = [first, second].into_iter().chain(matches.map(|(_, m)| m))
            .map(|m| tak_core::tak::uid_hex(&m.uid)).collect::<Vec<_>>().join(", ");
        return Err(format!("'{name}' 이름이 여러 개예요. 마커 번호는 {choices}예요."));
    }
    Ok(index)
}

fn contains(layout: &EditorLayout, slot: u8) -> bool {
    match layout {
        EditorLayout::Empty => false,
        EditorLayout::Leaf { slots, .. } => slots.contains(&slot),
        EditorLayout::Horizontal { left, right, .. } => contains(left, slot) || contains(right, slot),
        EditorLayout::Vertical { top, bottom, .. } => contains(top, slot) || contains(bottom, slot),
    }
}

pub(in crate::app) fn ready(view: &View) -> bool {
    view.loading.is_none()
        && view.remote_loading.is_none()
        && view.waiting_shared_path().is_none()
        && view
            .data
            .as_ref()
            .is_some_and(|data| !data.is_first_pose() && !data.is_preview())
}

fn validate(view: &View, request: &Request) -> Result<Option<Vec<usize>>, String> {
    if !ready(view) {
        return Err("이 화면의 파일 읽기가 끝나지 않았어요.".into());
    }
    let pb = &view.pb;
    for frame in request.frame.into_iter().chain(request.range.into_iter().flatten()) {
        if !(pb.first..=pb.last).contains(&frame) {
            return Err(format!(
                "프레임 {frame}은 파일 범위({}~{}) 밖이에요.",
                pb.first, pb.last
            ));
        }
    }
    let Some(names) = &request.select else { return Ok(None) };
    if names.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut selected = Vec::new();
    for name in names.split(',').map(str::trim) {
        selected.push(unique_marker(view.data.as_ref().unwrap(), name)?);
    }
    Ok(Some(selected))
}

impl TakViewerApp {
    fn live_layout(&self, id: u64) -> Option<(&[View; MAX_VIEWS], usize, Vec<usize>)> {
        if self.layout_tabs.active_id() == Some(id) {
            return Some((&self.views, self.active, self.open_views()));
        }
        let runtime = self.layout_tabs.tab(id)?.layout.as_ref()?;
        let slots = (0..MAX_VIEWS).filter(|&k| contains(&runtime.layout, k as u8)).collect();
        Some((&runtime.views, runtime.active, slots))
    }

    fn live_state(&self, ctx: &egui::Context) -> Value {
        let active = self.layout_tabs.active_id();
        let tabs = self.layout_tabs.tabs();
        let tab = tabs.iter().position(|t| Some(t.id) == active).map(|i| i + 1);
        let summaries: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let views: Vec<_> = self
                    .live_layout(t.id)
                    .into_iter()
                    .flat_map(|(views, _, slots)| {
                        slots.into_iter().map(move |k| {
                            let v = &views[k];
                            let file = v
                                .remote
                                .as_ref()
                                .map(|r| format!("{}:{}", r.host, r.path))
                                .or_else(|| {
                                    // Hidden mirrors can still display the pre-save snapshot.
                                    let doc = v.edit_document.as_ref().and_then(|d| d.try_lock().ok());
                                    let saved = doc.as_ref().and_then(|d| d.save_path()).filter(|_| ready(v));
                                    saved.or_else(|| v.target()).map(|p| p.to_string_lossy().into_owned())
                                });
                            let (token, unsaved) = self.view_discard_state(Some(t.id), k, v);
                            json!({"view": k + 1, "file": file, "ready": ready(v),
                           "discard_token": token, "unsaved": unsaved,
                           "file_id": v.data.as_ref().map(|_| v.live_file_id())})
                        })
                    })
                    .collect();
                json!({"tab": i + 1, "tab_id": t.id, "name": t.name, "views": views})
            })
            .collect();
        let slot = self.open_views().contains(&self.active).then_some(self.active + 1);
        let v = self.view();
        let loaded = slot.is_some() && ready(v);
        let pivot = v.display_follow_target().unwrap_or(v.cam.pivot);
        let (token, unsaved) = self.view_discard_state(active, self.active, v);
        // Keep the same conservative flag as marker_dirty when the lock is unavailable.
        let dirty = v.edit_document.as_ref().is_some_and(|session|
            session.try_lock().map_or(true, |doc| doc.is_dirty()));
        json!({
            "tab": tab, "tab_id": active, "view": slot, "tabs": summaries,
            "file_id": loaded.then_some(v.live_file_id()), "busy": self.live_busy(ctx),
            "recording": {"on": self.action_log.on(), "converting": self.action_log.converting.is_some(),
                "closing": !self.action_log.on() && self.action_log.pending(),
                "restoring": self.recording_replaying(),
                "deleted": self.deleted_rows().0.iter().map(|r| r.number).collect::<Vec<_>>()},
            "recording_list": {"open": self.action_log.recordings.list.open,
                "old_logs_open": self.action_log.recordings.list.open && self.action_log.recordings.list.old_open},
            "recordings": self.active_recordings().map(|items| json!({"count": items.len(), "items": items})),
            "dirty": dirty, "comments_unsaved": self.comments_unsaved(self.active),
            "discard_token": token, "unsaved": unsaved,
            "exit_discard_token": self.exit_discard_token(),
            "close_tokens": self.close_tokens(), "overlay_tokens": self.overlay_tokens(),
            "ready": loaded, "frame": loaded.then_some(v.pb.frame),
            "first": loaded.then_some(v.pb.first), "last": loaded.then_some(v.pb.last),
            "playing": loaded && v.pb.playing,
            "speed": v.pb.speed, "reverse": v.pb.reverse(),
            "working_range": loaded.then(|| v.pb.working_range()),
            "camera": loaded.then(|| json!({"preset": v.cam.preset.label(), "follow": v.cam.follow,
                "pivot": [pivot.x,pivot.y,pivot.z], "yaw": v.cam.yaw,
                "pitch": v.cam.pitch, "distance": v.cam.distance, "fov_y": v.cam.fov_y})),
            "display": self.control_display(ctx),
            "tab_discard_token": self.tab_discard_token(),
            "selected": if loaded { v.selected_names() } else { Vec::new() },
            "selected_uids": if loaded {
                v.selected.iter().filter_map(|&i| v.data.as_ref()?.markers.get(i))
                    .map(|m| tak_core::tak::uid_hex(&m.uid)).collect::<Vec<_>>()
            } else { Vec::new() },
            "range": loaded.then_some(v.range).flatten()
        })
    }

    pub(in crate::app) fn check_live_guards(&self, request: &Request) -> Result<(), String> {
        let active = self.layout_tabs.active_id();
        if request.if_tab.is_some() && request.if_tab != active {
            return Err("현재 탭이 바뀌었어요.".into());
        }
        let target = match request.tab {
            Some(n) => n.checked_sub(1).and_then(|k| self.layout_tabs.tabs().get(k)).map(|t| t.id),
            None => request.tab_id.or(active),
        };
        if request.if_target.is_some() && (request.if_target != target
            || target.and_then(|id| self.layout_tabs.tab(id)).is_none()) {
            return Err("대상 탭이 바뀌었어요.".into());
        }
        if let Some(expected) = request.if_file {
            let (views, current, slots) = target.and_then(|id| self.live_layout(id)).ok_or("열린 탭이 없어요.")?;
            let slot = request.view.map_or(current, |v| v.saturating_sub(1));
            if !slots.contains(&slot) || !ready(&views[slot]) || views[slot].live_file_id() != expected {
                return Err(format!("대상 파일이 바뀌었어요. 예상한 파일 번호는 {expected}예요."));
            }
        }
        Ok(())
    }

    pub(in crate::app) fn live_view(
        &mut self,
        request: &Request,
        now: f64,
        ctx: &egui::Context,
    ) -> Result<Value, String> {
        request.validate()?;
        let active = self.layout_tabs.active_id();
        if let Some(expected) = request.if_tab {
            if Some(expected) != active {
                return Err(format!("현재 탭이 바뀌었어요. 예상한 탭 번호는 {expected}예요."));
            }
        }
        if request.is_state() {
            self.check_live_guards(request)?;
            return Ok(self.live_state(ctx));
        }
        if let Some(reason) = self.live_busy(ctx) {
            return Err(reason);
        }
        let id = match request.tab {
            Some(n) => {
                n.checked_sub(1)
                    .and_then(|i| self.layout_tabs.tabs().get(i))
                    .ok_or_else(|| format!("{n}번째 탭이 없어요."))?
                    .id
            }
            None => request.tab_id.or(active).ok_or("열린 탭이 없어요.")?,
        };
        if let Some(expected) = request.if_target {
            if expected != id {
                return Err(format!("대상 탭이 바뀌었어요. 예상한 탭 번호는 {expected}예요."));
            }
        }
        let (_, current, slots) = self
            .live_layout(id)
            .ok_or_else(|| format!("이미 닫힌 탭이에요. {id}"))?;
        let slot = match request.view {
            Some(n) => n
                .checked_sub(1)
                .filter(|k| slots.contains(k))
                .ok_or_else(|| format!("{n}번 화면이 없어요."))?,
            None => current,
        };
        let change =
            request.frame.is_some() || request.select.is_some() || request.range.is_some() || request.clear_range;
        if change || request.if_file.is_some() {
            if !slots.contains(&slot) {
                return Err("탭에 열린 화면이 없어요.".into());
            }
            request.check_deadline()?;
            let target = if active == Some(id) {
                &mut self.views[slot]
            } else {
                let runtime = self
                    .layout_tabs
                    .work_payload_mut(id)
                    .and_then(|tab| tab.layout.as_mut())
                    .ok_or("이미 닫힌 탭이에요.")?;
                &mut runtime.views[slot]
            };
            target.sync_shared();
            if let Some(expected) = request.if_file {
                if !ready(target) || target.live_file_id() != expected {
                    return Err(format!("대상 파일이 바뀌었어요. 예상한 파일 번호는 {expected}예요."));
                }
            }
            // Preflight hidden views without moving focus. Never carry a marker index across a switch.
            if active != Some(id) {
                validate(target, request)?;
            }
        }
        request.check_deadline()?;
        if active != Some(id) {
            if !self.switch_layout_tab_internal(id) {
                return Err(format!("이미 닫힌 탭이에요. {id}"));
            }
            self.observe(false);
        }
        // install_layout_runtime refreshes shared files again on activation.
        let selection = if change {
            validate(&self.views[slot], request)
        } else {
            Ok(None)
        };
        let selection = match selection.and_then(|indices| request.check_deadline().map(|_| indices)) {
            Ok(indices) => indices,
            Err(error) => {
                if let Some(previous) = active.filter(|&previous| previous != id) {
                    self.switch_layout_tab_internal(previous);
                    self.observe(false);
                }
                return Err(error);
            }
        };
        if request.view.is_some() {
            self.activate(slot);
        }
        let view = &mut self.views[slot];
        if let Some(frame) = request.frame {
            view.pb.set_frame(frame, now);
            // A timeline click keeps playing. Apply this update's working-range step before reporting.
            view.pb.tick(now);
        }
        if let Some(markers) = selection {
            let primary = markers.last().copied();
            view.select_many(markers, primary, false);
        }
        if let Some([a, b]) = request.range {
            view.set_range(a, b);
        } else if request.clear_range {
            view.range = None;
        }
        Ok(self.live_state(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{dock, views};

    fn two_tabs() -> TakViewerApp {
        let mut app = TakViewerApp::build(&egui::Context::default(), None, vec![], None, None);
        app.dock = dock::default_layout_for(&[0, 2]);
        for slot in [0, 2] {
            let (_, rx) = std::sync::mpsc::channel();
            let path = format!("sample-{slot}.takm");
            app.views[slot].show(views::sample_data(&path, &["A", "B"]), rx, slot + 1, 1.0, 0.0);
        }
        app.new_layout_tab();
        app
    }

    #[test]
    fn d7b_state_checks_target_and_file_even_without_a_view_change() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        app.live_view(&Request { tab: Some(1), view: Some(1), ..Default::default() }, 0., &ctx).unwrap();
        for r in [
            Request { if_target: Some(999), ..Default::default() },
            Request { if_file: Some(999), ..Default::default() },
        ] {
            assert!(app.live_view(&r, 0., &ctx).is_err());
        }
        let ok = Request { if_file: Some(1), if_target: app.layout_tabs.active_id(), ..Default::default() };
        assert_eq!(app.live_view(&ok, 0., &ctx).unwrap()["file_id"], 1);
    }

    #[test]
    fn renamed_shared_marker_is_resolved_after_refresh() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        let mut request = Request {
            tab: Some(1),
            view: Some(1),
            ..Default::default()
        };
        app.live_view(&request, 0.0, &ctx).unwrap();
        let shared = app.views[0].shared_file().unwrap();
        app.live_view(
            &Request {
                tab: Some(2),
                ..Default::default()
            },
            1.0,
            &ctx,
        )
        .unwrap();
        app.dock = dock::default_layout_for(&[0]);
        app.views[0].show_shared_file(shared, 77, 1.0, 1.0);
        app.views[0].data = Some(std::sync::Arc::new(views::sample_data(
            "sample-0.takm",
            &["Renamed", "B"],
        )));
        assert!(app.views[0].publish_shared_file());
        request.select = Some("A".into());
        assert!(app.live_view(&request, 2.0, &ctx).unwrap_err().contains("A"));
        assert_eq!(app.live_state(&ctx)["tab"], 2);
        request.select = Some("Renamed".into());
        let state = app.live_view(&request, 3.0, &ctx).unwrap();
        assert_eq!(state["selected"], json!(["Renamed"]));
    }

    #[test]
    fn playing_seek_reports_the_timeline_frame_after_tick() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        app.live_view(
            &Request {
                tab: Some(1),
                view: Some(1),
                ..Default::default()
            },
            0.0,
            &ctx,
        )
        .unwrap();
        app.views[0].pb.set_working_range(3, 7, 0.0);
        app.views[0].pb.playing = true;
        for (frame, expected) in [(1, 3), (5, 5)] {
            let request = Request {
                frame: Some(frame),
                ..Default::default()
            };
            let state = app.live_view(&request, 1.0, &ctx).unwrap();
            assert_eq!(state["frame"], expected);
            assert_eq!(state["playing"], true);
            app.views[0].pb.tick(1.0);
            assert_eq!(state["frame"], app.views[0].pb.frame);
        }
    }

    #[test]
    fn expired_change_never_switches_tab() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        let before = app.live_state(&ctx);
        let request = Request {
            tab: Some(1),
            deadline_ms: Some(0),
            ..Default::default()
        };
        assert!(app.live_view(&request, 1.0, &ctx).unwrap_err().contains("시간"));
        assert_eq!(app.live_state(&ctx), before);
    }

    #[test]
    fn stale_target_or_file_refused_before_focusing_tab() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        let before = app.live_state(&ctx);
        let target = before["tabs"][0]["tab_id"].as_u64().unwrap();
        let mut request = Request {
            tab: Some(1),
            view: Some(3),
            frame: Some(6),
            if_target: app.layout_tabs.active_id(),
            ..Default::default()
        };
        assert!(app.live_view(&request, 1.0, &ctx).unwrap_err().contains("대상 탭"));
        request.if_target = Some(target);
        request.if_file = Some(1);
        assert!(app.live_view(&request, 1.0, &ctx).unwrap_err().contains("대상 파일"));
        assert_eq!(app.live_state(&ctx), before);
        request.tab = None;
        request.tab_id = Some(target);
        request.if_file = Some(3);
        let state = app.live_view(&request, 1.0, &ctx).unwrap();
        assert_eq!(state["tab_id"], target);
        assert_eq!(state["file_id"], 3);
        assert_eq!(state["frame"], 6);
    }

    #[test]
    fn live_uid_selects_one_duplicate_and_preserves_numeric_names() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let (_, rx) = std::sync::mpsc::channel();
        app.dock = dock::default_layout_for(&[0]);
        let data = views::sample_data("exact.takm", &["Heel", "Heel", "123", "uid:123"]);
        let uid = tak_core::tak::uid_hex(&data.markers[1].uid);
        assert_eq!(unique_marker(&data, "123"), Ok(2));
        assert_eq!(unique_marker(&data, "name:uid:123"), Ok(3));
        assert!(unique_marker(&data, "Heel").unwrap_err().contains(&uid));
        assert!(unique_marker(&data, "uid:123").is_err());
        app.views[0].show(data, rx, 1, 1.0, 0.0);
        let request = Request { select: Some(format!("uid:{uid}")), ..Default::default() };
        let state = app.live_view(&request, 1., &ctx).unwrap();
        assert_eq!(state["selected"], json!(["Heel"]));
        assert_eq!(state["selected_uids"], json!([uid]));
    }

    #[test]
    fn switch_and_update_without_history() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        let history = app.history.kinds();
        let request = Request {
            tab: Some(1),
            view: Some(3),
            if_tab: app.layout_tabs.active_id(),
            frame: Some(6),
            range: Some([7, 2]),
            select: Some("B,A,B".into()),
            ..Default::default()
        };
        let state = app.live_view(&request, 1.0, &ctx).unwrap();
        assert_eq!(state["tab"], 1);
        assert_eq!(state["view"], 3);
        assert_eq!(state["frame"], 6);
        assert_eq!(state["range"], json!([2, 7]));
        assert_eq!(state["selected"], json!(["A", "B"]));
        assert_eq!(app.live_view(&Request::default(), 2.0, &ctx).unwrap(), state);
        let clear = Request {
            select: Some(String::new()),
            clear_range: true,
            ..Default::default()
        };
        let state = app.live_view(&clear, 3.0, &ctx).unwrap();
        assert_eq!(state["range"], Value::Null);
        assert_eq!(state["selected"], json!([]));
        app.observe(true);
        assert_eq!(app.history.kinds(), history);
    }

    #[test]
    fn invalid_request_never_switches_or_partially_applies() {
        let ctx = egui::Context::default();
        let mut app = two_tabs();
        let base = Request {
            tab: Some(1),
            view: Some(3),
            frame: Some(6),
            ..Default::default()
        };
        let before = app.live_state(&ctx);
        for (request, reason) in [
            (
                Request {
                    if_tab: Some(99),
                    ..base.clone()
                },
                "99",
            ),
            (
                Request {
                    tab: Some(9),
                    ..base.clone()
                },
                "9번째",
            ),
            (
                Request {
                    view: Some(2),
                    ..base.clone()
                },
                "2번",
            ),
            (
                Request {
                    frame: Some(-1),
                    ..base.clone()
                },
                "-1",
            ),
            (
                Request {
                    range: Some([0, 10]),
                    ..base.clone()
                },
                "10",
            ),
            (
                Request {
                    select: Some("A,missing".into()),
                    ..base.clone()
                },
                "missing",
            ),
        ] {
            assert!(app.live_view(&request, 1.0, &ctx).unwrap_err().contains(reason));
            assert_eq!(app.live_state(&ctx), before);
        }
        let read = Request { frame: None, ..base };
        let state = app.live_view(&read, 1.0, &ctx).unwrap();
        assert_eq!(state["frame"], 0);
        assert_eq!(state["selected"], json!([]));
    }
}
