//! Read-only sample run using the normal frame, capture and edit paths in a software-rendered window.

use crate::app::*;
use crate::model::action_source::ActionSource;
use crate::{headless, soft_render};
use egui::{
    Event, FullOutput, PointerButton, Pos2, Rect, Shape, Vec2, ViewportCommand, ViewportId,
};
use std::sync::Arc;
use tak_core::{edit::LabelKey, tak::MarkerKind};

pub(crate) fn run(take: PathBuf, out: PathBuf) -> Result<PathBuf, String> {
    capture::check_out_dir(&out, &take)?;
    std::fs::create_dir(&out).map_err(|error| format!("새 그림 폴더를 만들 수 없어요. {error}"))?;
    let before = capture::stat_key(&take).ok_or("파일을 찾지 못했어요.")?;
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![take.clone()], None, None);
    let mut demo = Demo {
        ctx,
        app,
        screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 840.0)),
        start: Instant::now(),
        textures: Default::default(),
        screenshot: None,
    };
    demo.wait(|app| app.view().data.is_some() && !app.view().busy())?;
    let ready = demo.frame(vec![], None)?;
    let view_menu = label(&ready, "View").ok_or("View menu is missing")?;
    demo.click(view_menu)?;
    let menu = demo.frame(vec![], None)?;
    let toggle = label(&menu, action_log_writer::LABEL).ok_or("Recording menu item is missing")?;
    demo.click(toggle)?;
    demo.wait(|app| app.action_log.elapsed().is_some() || (!app.action_log.on() && app.action_log.converting.is_none()))?;
    if demo.app.action_log.elapsed().is_none() {
        return Err(demo.app.action_log.note.as_ref()
            .map_or_else(|| "Recording did not start".into(), |(note, _)| note.clone()));
    }
    // Allow the menu fade to finish before checking its open state and painting it.
    std::thread::sleep(Duration::from_millis(200));
    let open = demo.frame(vec![], None)?;
    if label(&open, action_log_writer::LABEL).is_none() {
        demo.click(view_menu)?;
        std::thread::sleep(Duration::from_millis(200));
    }
    let menu = demo.frame(vec![], Some(&out.join("recording-menu.png")))?;
    if label(&menu, action_log_writer::LABEL).is_none() || !has_text(&menu, "● Recording ") {
        return Err("The checked menu or recording sign is missing".into());
    }
    demo.key(Key::Escape, Modifiers::NONE)?;
    if label(&demo.frame(vec![], None)?, action_log_writer::LABEL).is_some() {
        demo.click(view_menu)?;
    }
    demo.key(Key::ArrowUp, Modifiers::NONE)?;
    demo.key(Key::ArrowUp, Modifiers::NONE)?;
    demo.key(Key::ArrowRight, Modifiers::NONE)?;
    let slot = demo.app.active;
    let view = demo.app.view();
    let frame = view.pb.frame;
    let data = view.data.as_ref().ok_or("No loaded take")?;
    let named = |marker: &tak_core::view_data::MarkerView| {
        if marker.kind == MarkerKind::Unlabeled {
            return None;
        }
        Some(LabelKey {
            parent: marker.parent?,
            slot: marker.slot?,
        })
    };
    let (source_index, source) = data
        .markers
        .iter()
        .enumerate()
        .find(|(_, marker)| named(marker).is_some() && marker.present(frame))
        .ok_or_else(|| format!("{frame}프레임에 라벨이 지정된 점이 없어요. 두 라벨이 있는 다른 복사본을 쓰거나 --only 창에서 --send PID --start-recording으로 직접 녹화해 주세요."))?;
    let target = data
        .markers
        .iter()
        .filter_map(named)
        .find(|key| Some(*key) != named(source))
        .ok_or("대상 라벨이 하나 더 필요해요. 서로 다른 라벨이 두 개 있는 복사본을 골라 주세요.")?;
    let uid = source.uid;
    demo.app.remember_view_source(slot, "selection", ActionSource::program());
    demo.app.view_mut().select(source_index, false);
    demo.frame(vec![], None)?;
    let revision = |app: &TakViewerApp| {
        app.view()
            .edit_document
            .as_ref()
            .and_then(|document| document.lock().ok())
            .map(|doc| doc.snapshot().revision())
    };
    let previous = revision(&demo.app);
    demo.app
        .assign_point_label(&demo.ctx, slot, uid, target, true);
    demo.wait(|app| !app.marker_job_running(slot) && app.view().edit_refresh.is_none())?;
    let edited = revision(&demo.app);
    if previous == edited {
        return Err(demo
            .app
            .takm_note
            .as_ref()
            .map_or("Label job did not change the document".into(), |(s, _)| {
                s.clone()
            }));
    }
    let command = Modifiers {
        ctrl: !cfg!(target_os = "macos"),
        mac_cmd: cfg!(target_os = "macos"),
        command: true,
        ..Modifiers::NONE
    };
    demo.key(Key::Z, command)?;
    demo.wait(|app| revision(app) == previous && app.view().edit_refresh.is_none())?;
    demo.key(Key::Y, command)?;
    demo.wait(|app| revision(app) == edited && app.view().edit_refresh.is_none())?;

    let capture_keys = Modifiers { shift: true, ..command };
    demo.frame(vec![key_event(Key::S, capture_keys, true)], None)?;
    let capture_dir = out.join("capture");
    demo.app
        .capture
        .as_mut()
        .ok_or("Capture shortcut did not start")?
        .plan
        .out = Some(capture_dir.clone());
    demo.frame(vec![key_event(Key::S, capture_keys, false)], None)?;
    demo.wait(|app| app.capture_done.is_some())?;
    if !capture_dir.join("captures.json").is_file() {
        return Err("Capture receipt is missing".into());
    }
    // The capture completion dialog is outside the scene action.
    demo.app.capture_done = None;
    demo.frame(vec![], None)?;
    let from = demo.app.view().scene_rect.center();
    demo.frame(
        vec![
            Event::PointerMoved(from),
            pointer(from, PointerButton::Secondary, true),
        ],
        None,
    )?;
    let to = from + Vec2::new(80.0, 26.0);
    demo.frame(vec![Event::PointerMoved(to)], None)?;
    demo.frame(vec![pointer(to, PointerButton::Secondary, false)], None)?;

    demo.key(Key::Space, Modifiers::NONE)?;
    let scene = demo.app.view().scene_rect;
    let seek = Pos2::new(scene.left() + scene.width() * 0.25, scene.bottom() + 4.0 + playback::SEEK_H / 2.0);
    demo.click(seek)?;
    if !demo.app.view().pb.playing {
        return Err("Timeline click interrupted playback".into());
    }
    demo.frame(vec![key_event(Key::ArrowRight, Modifiers::NONE, true)], None)?;
    for _ in 0..3 {
        demo.frame(vec![Event::Key {
            key: Key::ArrowRight, physical_key: None, modifiers: Modifiers::NONE,
            pressed: true, repeat: true,
        }], None)?;
    }
    demo.frame(vec![key_event(Key::ArrowRight, Modifiers::NONE, false)], None)?;
    demo.app.remember_app_source("folders", ActionSource::program());
    demo.app.workspace.add_root(out.clone());
    demo.app.explorer.set_folds(&mut demo.app.workspace, Default::default(), false);
    let ui = demo.frame(vec![], None)?;
    let search = label(&ui, "Find Files").ok_or("Find Files is missing")?;
    demo.click(search)?;
    demo.frame(vec![Event::Paste("action log demo".into())], None)?;
    demo.key(Key::Enter, Modifiers::NONE)?;

    demo.app.toggle_action_log(&demo.ctx);
    let path = demo
        .app
        .finish_action_log()?
        .ok_or("행동 기록을 저장하지 못했어요.")?;
    if take != path && capture::stat_key(&take) != Some(before) {
        return Err("The sample take changed".into());
    }
    Ok(path)
}

struct Demo {
    ctx: egui::Context,
    app: TakViewerApp,
    screen: Rect,
    start: Instant,
    textures: soft_render::Textures,
    screenshot: Option<Event>,
}

impl Demo {
    fn frame(
        &mut self,
        mut events: Vec<Event>,
        picture: Option<&Path>,
    ) -> Result<FullOutput, String> {
        events.extend(self.screenshot.take());
        let mut raw = headless::frame_input(self.screen, self.start, events);
        raw.modifiers = raw
            .events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        eframe::App::raw_input_hook(&mut self.app, &self.ctx, &mut raw);
        let output = self.ctx.run(raw, |ctx| self.app.frame(ctx));
        self.textures.set(&output.textures_delta);
        let capture = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .is_some_and(|view| {
                view.commands
                    .iter()
                    .any(|c| matches!(c, ViewportCommand::Screenshot))
            });
        if picture.is_some() || capture {
            let ppp = output.pixels_per_point;
            let size = [
                (self.screen.width() * ppp).round() as usize,
                (self.screen.height() * ppp).round() as usize,
            ];
            let primitives = self.ctx.tessellate(output.shapes.clone(), ppp);
            let image = soft_render::paint(&primitives, &self.textures, size, ppp, headless::CLEAR);
            if let Some(path) = picture {
                let bytes: Vec<_> = image
                    .pixels
                    .iter()
                    .flat_map(|color| color.to_array())
                    .collect();
                capture::write_png(path, size, png::ColorType::Rgba, &bytes)
                    .map_err(|e| e.to_string())?;
            }
            if capture {
                self.screenshot = Some(Event::Screenshot {
                    viewport_id: ViewportId::ROOT,
                    image: Arc::new(image),
                });
            }
        }
        self.textures.free(&output.textures_delta);
        Ok(output)
    }

    fn wait(&mut self, ready: impl Fn(&TakViewerApp) -> bool) -> Result<(), String> {
        let start = Instant::now();
        loop {
            self.frame(vec![], None)?;
            if let Some(error) = &self.app.error {
                return Err(error.clone());
            }
            if ready(&self.app) {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(30) {
                return Err(format!("Demo step timed out. {:?}", self.app.takm_note));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn click(&mut self, pos: Pos2) -> Result<(), String> {
        self.frame(vec![Event::PointerMoved(pos)], None)?;
        self.frame(vec![pointer(pos, PointerButton::Primary, true)], None)?;
        self.frame(vec![pointer(pos, PointerButton::Primary, false)], None)?;
        Ok(())
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> Result<(), String> {
        for pressed in [true, false] {
            self.frame(vec![key_event(key, modifiers, pressed)], None)?;
        }
        Ok(())
    }
}

fn key_event(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, modifiers, pressed, repeat: false }
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn text_position(output: &FullOutput, matches: impl Fn(&str) -> bool) -> Option<Pos2> {
    fn find(shape: &Shape, matches: &impl Fn(&str) -> bool) -> Option<Pos2> {
        match shape {
            Shape::Text(text) if matches(text.galley.text()) => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            Shape::Vec(items) => items.iter().find_map(|shape| find(shape, matches)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| find(&shape.shape, &matches))
}

fn label(output: &FullOutput, text: &str) -> Option<Pos2> {
    text_position(output, |name| name == text)
}
fn has_text(output: &FullOutput, prefix: &str) -> bool {
    text_position(output, |name| name.starts_with(prefix)).is_some()
}
