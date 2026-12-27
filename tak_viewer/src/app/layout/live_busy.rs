//! Human input has priority over every live change. Read requests report the same reason.
use crate::app::{egui, TakViewerApp};

impl TakViewerApp {
    pub(in crate::app) fn live_busy(&self, ctx: &egui::Context) -> Option<String> {
        let reason = if self.window.live_open.is_some() {
            "파일 경로를 확인하고 있어요."
        } else if self.dirty_prompt.is_some() || self.overlay_prompt().is_some() {
            "저장할지 선택을 기다리고 있어요."
        } else if self.marker_edit().is_some() || self.views.iter().any(|v| v.comment_marker_draft) {
            "댓글에 넣을 마커를 고르고 있어요."
        } else if self.comment_edit.is_some()
            || self.hold.is_some()
            || self.type_strip.is_some()
            || ctx.input(|i| i.key_down(egui::Key::M))
        {
            "댓글을 입력하고 있어요."
        } else if self.typing(ctx) || self.explorer.is_renaming(ctx.cumulative_pass_nr()) {
            "글자나 숫자를 입력하고 있어요."
        } else if ctx.dragged_id().is_some()
            || ctx.input(|i| i.pointer.any_down() || !i.raw.hovered_files.is_empty())
            || egui::DragAndDrop::has_any_payload(ctx)
            || self.dock_drag.is_some()
            || self.orbit.is_some()
            || self.file_drop.is_some()
            || !self.desktop_hover.paths.is_empty()
        {
            "마우스로 누르거나 끌고 있어요."
        } else if self.view().edit_document.as_ref().is_some_and(|session| session.try_lock().is_err()) {
            "편집 문서를 사용 중이에요. 잠시 뒤 다시 시도해 주세요."
        } else if self.views.iter().any(|v| v.edit_refresh.is_some())
            || self
                .marker_ui
                .iter()
                .chain(self.overlay_marker_ui.values())
                .any(|ui| ui.has_pending_work())
            || self
                .layout_tabs
                .tabs()
                .iter()
                .filter_map(|tab| tab.layout.as_ref())
                .any(|runtime| {
                    runtime.marker_ui.iter().any(|ui| ui.has_pending_work())
                        || runtime.views.iter().any(|v| v.edit_refresh.is_some())
                })
        {
            "마커 편집이나 저장이 끝나기를 기다리고 있어요."
        } else if self.capture.is_some() {
            "화면을 캡처하고 있어요."
        } else if self.scene_marker_menu.is_open()
            || crate::ui::explorer::menu::is_open(ctx)
            || ctx.memory(|m| m.any_popup_open())
        {
            "메뉴에서 선택을 기다리고 있어요."
        } else if self.error.is_some() || self.notice.is_some()
            || self.show_warnings || self.path_input.is_some() || self.capture_done.is_some()
            || self.hotkey_window.open || self.show_settings || self.show_help || self.updater.is_open()
            || self.anatomy.show_about || self.c3d_window.is_some()
            // Catch new dialogs by default. Only the ordinary dock and permanent strip
            // are part of the workspace. egui_dock 0.14 names each floating surface by index.
            || ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|layer| match layer.order {
                egui::Order::Background => false,
                egui::Order::Middle => !self.dock.iter_surfaces().enumerate().any(|(i, surface)| {
                    matches!(surface, egui_dock::Surface::Window(..))
                        && layer.id == egui::Id::new(format!("window {:?}", egui_dock::SurfaceIndex(i)))
                }),
                _ => true,
            }))
        {
            "열린 대화상자에서 확인을 기다리고 있어요."
        } else {
            return None;
        };
        Some(reason.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{comment_list, dock, views, Comment, Event, EventKind};
    use crate::platform::control::Request;

    fn setup(ctx: &egui::Context) -> TakViewerApp {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        for tab in 0..2 {
            if tab == 1 {
                app.new_layout_tab();
            }
            app.dock = dock::default_layout_for(&[0, 2]);
            for slot in [0, 2] {
                let (_, rx) = std::sync::mpsc::channel();
                let path = format!("test-{tab}-{slot}.takm");
                app.views[slot].show(views::sample_data(&path, &["A", "B"]), rx, 10 * tab + slot + 1, 1., 0.);
            }
        }
        app
    }

    /// The skipped parts of an edit are a text on hover of its note, not a question.
    #[test]
    fn a_long_note_is_no_dialog() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.takm_note = Some(("Smooth · 1 skipped".into(), 0.));
        app.note_detail = Some(("Smooth · 1 skipped".into(), "A 0–1".into()));
        assert_eq!(app.live_busy(&ctx), None);
        app.takm_note = None;
        assert_eq!(app.live_busy(&ctx), None);
        app.notice = Some("x".into());
        refused(&mut app, &ctx, "대화상자");
    }

    fn refused(app: &mut TakViewerApp, ctx: &egui::Context, expected: &str) {
        let read = app.live_view(&Request::default(), 1., ctx).unwrap();
        let busy = read["busy"].as_str().unwrap();
        assert!(busy.contains(expected), "{busy}");
        for req in [
            Request {
                tab: Some(1),
                ..Default::default()
            },
            Request {
                select: Some("B".into()),
                ..Default::default()
            },
            Request {
                frame: Some(4),
                ..Default::default()
            },
            Request {
                view: Some(3),
                ..Default::default()
            },
            Request {
                range: Some([1, 3]),
                ..Default::default()
            },
            Request {
                clear_range: true,
                ..Default::default()
            },
        ] {
            assert_eq!(app.live_view(&req, 2., ctx).unwrap_err(), busy);
        }
        assert_eq!(app.live_view(&Request::default(), 3., ctx).unwrap(), read);
    }

    #[test]
    fn idle_dock_allows_live_changes_after_two_frames() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        for _ in 0..2 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.))),
                focused: true,
                ..Default::default()
            };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            let _ = ctx.run(input, |ctx| app.frame(ctx));
        }
        assert_eq!(
            app.live_busy(&ctx),
            None,
            "{:?}",
            ctx.memory(|m| m.areas().visible_layer_ids())
        );
        let seek = Request {
            frame: Some(4),
            view: Some(1),
            ..Default::default()
        };
        assert_eq!(app.live_view(&seek, 1., &ctx).unwrap()["frame"], 4);
    }

    #[test]
    fn pending_marker_refresh_and_job_refuse_changes() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
        app.views[0].edit_refresh = Some(revision);
        refused(&mut app, &ctx, "마커");
        app.views[0].edit_refresh = None;
        app.views[0].select(0, false);
        app.request_marker_delete(&ctx, 0);
        assert!(app.marker_job_running(0));
        refused(&mut app, &ctx, "마커");
    }

    #[test]
    fn pending_discard_stays_on_the_original_file() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        app.views[0].comments.failed = Some("unsaved B".into());
        app.close_view(0);
        assert!(app.dirty_prompt.is_some());
        refused(&mut app, &ctx, "저장");
        app.discard_pending_transition(&ctx);
        assert_eq!(app.open_views(), vec![2]);
        let tab = Request {
            tab: Some(1),
            ..Default::default()
        };
        app.live_view(&tab, 4., &ctx).unwrap();
        assert_eq!(app.views[0].file_id, 1);
    }

    #[test]
    fn keep_unsaved_comment_and_marker_draft() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        let v = &mut app.views[0];
        let c = Comment {
            id: 1,
            markers: vec![],
            start: 1,
            end: 2,
            comment_type: String::new(),
            type_meaning: None,
            text: "old".into(),
        };
        v.comments
            .list
            .apply(&Event::of(EventKind::Add, &c, "t".into(), "test-1-0.takm|0".into()));
        let mut edit = comment_list::Edit::new(0, v.file_id, &c, 1, comment_list::Field::Text, v.selection());
        edit.text = "unsaved".into();
        app.comment_edit = Some(edit);
        refused(&mut app, &ctx, "댓글");
        assert_eq!(app.comment_edit.as_ref().unwrap().text, "unsaved");
        app.comment_edit.as_mut().unwrap().field = comment_list::Field::Markers;
        app.views[0].comment_marker_draft = true;
        refused(&mut app, &ctx, "마커");
    }

    #[test]
    fn unknown_dialog_and_drag_block_changes() {
        let ctx = egui::Context::default();
        let mut app = setup(&ctx);
        egui::DragAndDrop::set_payload(&ctx, 1usize);
        refused(&mut app, &ctx, "끌고");
        egui::DragAndDrop::clear_payload(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::Window::new("future question").show(ctx, |ui| {
                ui.label("Continue?");
            });
        });
        refused(&mut app, &ctx, "대화상자");
    }
}
