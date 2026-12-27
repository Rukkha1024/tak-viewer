//! Use the same document, worker, reservation and history as Save and Save As.
use crate::app::{egui, TakViewerApp};
use crate::platform::control::Ticket;
use std::path::{Path, PathBuf};
use tak_core::{edit::save, takm};

fn check_name(path: &Path) -> Result<(), String> {
    if path.to_str().is_none() {
        return Err(format!("저장 경로를 글자로 표시할 수 없어요. {path:?}"));
    }
    if !takm::is_takm_path(path)
        || path.to_string_lossy().contains("://")
        || path.components().any(|part| part.as_os_str().eq_ignore_ascii_case("input"))
    {
        return Err(format!("input/ 밖의 로컬 TAKM으로 저장해 주세요. {}", path.display()));
    }
    Ok(())
}

impl TakViewerApp {
    fn preview_recorder(&mut self, ctx: &egui::Context) -> impl FnOnce(bool) + Send + 'static {
        let (tx, wake) = if self.action_log.on() {
            let (tx, rx) = std::sync::mpsc::channel();
            let origin = self.live_command_origin();
            self.action_log.save_previews.push((origin, rx));
            (Some(tx), Some(ctx.clone()))
        } else {
            (None, None)
        };
        move |ok| {
            if let (Some(tx), Some(wake)) = (tx, wake) {
                let _ = tx.send(ok);
                wake.request_repaint();
            }
        }
    }

    pub(super) fn poll_save_previews(&mut self) {
        if self.action_log.save_previews.is_empty() { return; }
        let mut pending = std::mem::take(&mut self.action_log.save_previews);
        pending.retain(|(origin, rx)| {
            let ok = match rx.try_recv() {
                Ok(ok) => ok,
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            };
            self.action_log.result(origin, "agent_result", "Finished save preview", ||
                serde_json::json!({"command":"save","dry_run":true,"ok":ok}));
            false
        });
        self.action_log.save_previews = pending;
    }

    pub(in crate::app) fn refresh_live_file_ids(&mut self, slot: usize) {
        let Some(document) = self.views[slot].edit_document.clone() else { return };
        let next = &mut self.next_file_id;
        let mut rotate = |view: &mut crate::app::View| {
            if view.edit_document.as_ref().is_some_and(|d| std::sync::Arc::ptr_eq(d, &document)) {
                *next += 1;
                view.live_binding = Some((view.file_id, *next));
            }
        };
        for (_, host) in crate::app::layout::view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            rotate(host);
            host.overlay_owners_mut().for_each(&mut rotate);
        }
    }

    pub(in crate::app) fn check_live_reservation(
        path: PathBuf, others: Vec<PathBuf>, reply: std::sync::mpsc::Sender<bool>,
    ) -> bool {
        std::thread::Builder::new().name("save-paths".into()).spawn(move || {
            let allowed = !others.iter().any(|other| Self::same_local_path(other, &path));
            let _ = reply.send(allowed);
        }).is_ok()
    }

    /// Worker only. A Save As must remain create-only through publication.
    pub(in crate::app) fn check_agent_destination(path: &Path) -> Result<save::FileVersion, String> {
        check_name(path)?;
        let vacant = save::FileVersion::vacant(path).map_err(|e| format!("{} {e}", path.display()))?;
        check_name(vacant.path())?;
        if takm::in_input(path) || !vacant.path().parent().is_some_and(Path::is_dir) {
            return Err(format!("저장할 경로를 확인해 주세요. {}", path.display()));
        }
        Ok(vacant)
    }

    pub(in crate::app) fn live_destination_version(
        path: &Path, replace_own: bool, original: &save::FileVersion,
    ) -> Result<save::FileVersion, String> {
        #[cfg(unix)]
        if path.parent().and_then(|p| p.metadata().ok()).is_some_and(|m| m.permissions().readonly()) {
            return Err(format!("읽기 전용 폴더에는 저장할 수 없어요. {}", path.display()));
        }
        if !replace_own { return Self::check_agent_destination(path); }
        check_name(path)?;
        if path != original.path() || !original.exists() || takm::in_input(path) {
            return Err(format!("이 화면의 TAKM만 바꿀 수 있어요. {}", path.display()));
        }
        Ok(original.clone())
    }

    pub(in crate::app) fn agent_save(
        &mut self,
        ctx: &egui::Context,
        ticket: Ticket,
        path: Option<&str>,
        dry_run: bool,
    ) -> Result<(), String> {
        let slot = self.active;
        self.views[slot].sync_shared();
        let view = &self.views[slot];
        if view.remote.is_some() || self.no_persist {
            return Err("로컬 파일을 연 창에서 저장해 주세요.".into());
        }
        if view.edit_refresh.is_some() || self.comment_edit.is_some() || self.hold.is_some()
            || view.loading.is_some() || view.waiting_shared_path().is_some()
            || view.data.is_none() || self.marker_saving(slot) || self.marker_job_running(slot)
            || view.path().is_some_and(|p| self.progress_writing(p))
        {
            return Err("파일 작업을 마친 뒤에 저장해 주세요.".into());
        }
        if view.comments.pending > 0 {
            return Err("Comment 저장이 끝난 뒤 다시 저장해 주세요.".into());
        }
        if let Some(reason) = self.save_comment_conflict(slot, path.is_some()) {
            return Err(reason.into());
        }
        let c3d = view.data.as_ref().and_then(|data| data.c3d.clone());
        let (source, id) = {
            let document = view.edit_document.as_ref().ok_or("저장할 마커 편집이 없어요.")?;
            let doc = document.try_lock().map_err(|_| "마커 편집 중이에요.")?;
            if c3d.is_none() && !doc.snapshot().is_loaded() { return Err("저장할 마커 편집이 없어요.".into()); }
            (doc.save_path().unwrap_or(doc.source_path()).to_owned(), doc.id())
        };
        let destination = path.map(PathBuf::from);
        if let Some(path) = destination.as_ref().filter(|_| c3d.is_none()) {
            check_name(path)?;
        }
        if let Some(handle) = c3d.filter(|_| dry_run) {
            let record = self.preview_recorder(ctx);
            let conflicts = self.live_save_conflicts(slot);
            std::thread::Builder::new().name("c3d-save-preview".into()).spawn(move || {
                let preview = || {
                    let plan = handle.lock().map_err(|e| e.to_string())?
                        .live_target(destination.as_deref()).map_err(|e| e.to_string())?;
                    let path = plan.path();
                    if conflicts.iter().any(|other| Self::same_local_path(other, path)) {
                        return Err(format!("다른 화면에서 사용 중이에요. {}", path.display()));
                    }
                    let path = path.to_str().ok_or("저장 경로를 글자로 표시할 수 없어요.")?;
                    Ok(serde_json::json!({"dry_run": true, "saved": false, "path": path}))
                };
                let result = preview();
                record(result.is_ok());
                ticket.finish(result);
            }).map_err(|e| e.to_string())?;
            return Ok(());
        }
        if dry_run {
            let original = self.marker_sessions.get(&id).and_then(|s| s.current_version.clone())
                .ok_or("원본 편집 정보를 찾을 수 없어요.")?;
            let record = self.preview_recorder(ctx);
            let conflicts = self.live_save_conflicts(slot);
            let views = &self.views;
            let others: Vec<_> = self.open_views().into_iter().filter(|&k| k != slot)
                .flat_map(|k| views[k].target().into_iter().chain(views[k].overlay_paths()))
                .map(Path::to_owned).collect();
            std::thread::Builder::new().name("save-preview".into()).spawn(move || {
                let preview = || {
                    let replace_own = destination.is_none() && takm::is_takm_path(&source);
                    let path = match destination {
                        Some(path) => path,
                        None => save::default_destination(&source, &others).map_err(|e| e.to_string())?,
                    };
                    Self::live_destination_version(&path, replace_own, &original)?;
                    if conflicts.iter().any(|other| Self::same_local_path(other, &path)) {
                        return Err(format!("다른 화면에서 사용 중이에요. {}", path.display()));
                    }
                    if replace_own && save::FileVersion::capture(&source).ok().as_ref() != Some(&original) {
                        return Err(format!("원본이 바뀌었어요. {}", source.display()));
                    }
                    Ok(serde_json::json!({"dry_run": true, "saved": false, "path": path}))
                };
                let result = preview();
                record(result.is_ok());
                ticket.finish(result);
            }).map_err(|e| e.to_string())?;
            return Ok(());
        }
        if let Some(path) = destination {
            self.queue_marker_save(ctx, slot, Some(move |_: &Self, _: usize| Some(path)), false, true);
        } else {
            self.save_markers(ctx, slot, false, false);
        }
        if !self.marker_ui[slot].has_save() {
            return Err("저장을 시작하지 못했어요.".into());
        }
        self.marker_ui[slot].save_ticket = Some(ticket);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_save_requires_local_takm_outside_input() {
        for bad in ["example.TAK", "input/file.takm", "dir/Input/a.takm", "ssh://host/a.takm"] {
            assert!(check_name(Path::new(bad)).is_err(), "{bad}");
        }
        check_name(Path::new("my-input/a.TAKM")).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn d7_save_as_never_follows_final_symlink() {
        let dir = tak_core::test_support::TempDir::new("agent_link");
        let target = dir.join("other.takm");
        std::fs::write(&target, b"unchanged").unwrap();
        let alias = dir.join("link.takm");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        assert!(TakViewerApp::check_agent_destination(&alias).unwrap_err().contains("link.takm"));
        std::fs::remove_file(&target).unwrap();
        assert!(TakViewerApp::check_agent_destination(&alias).unwrap_err().contains("link.takm"));
    }

    #[cfg(unix)]
    #[test]
    fn live_save_checks_aliases_before_writing() {
        let dir = tak_core::test_support::TempDir::new("agent_save");
        let input = dir.join("input");
        std::fs::create_dir(&input).unwrap();
        let alias = dir.join("alias");
        std::os::unix::fs::symlink(&input, &alias).unwrap();
        assert!(TakViewerApp::check_agent_destination(&alias.join("save.takm")).is_err());
        let allowed = dir.join("save.takm");
        TakViewerApp::check_agent_destination(&allowed).unwrap();
        assert!(!allowed.exists());
        assert_eq!(std::fs::read_dir(&input).unwrap().count(), 0);
    }
}
