use crate::app::*;
use super::support::*;

#[test]
fn layout_strip_below_updates() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    for _ in 0..4 {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            app.frame(ctx);
            app.updater.show(ctx, false, false, Some(crate::platform::update::Preview::Ready));
        });
    }
    assert_window_above_strip(&ctx, "Updates");
}

#[test]
fn layout_strip_below_window_close_buttons() {
    let mut failures = Vec::new();
    for (title, key) in [
        ("Settings", "설정"),
        ("Hotkey", "Hotkey"), ("Open by Path", "경로로 열기"),
        ("Captures Saved", "캡처를 저장했어요"), ("Read Warnings", "읽기 경고"),
        ("About TAK Viewer", "About TAK Viewer"), ("Controls", "Controls"),
    ] {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
        let strip = dock::layout_strip_rect(&app.dock).unwrap();
        let id = egui::Id::new(key);
        // Restore the window at the row, as if dragged there on the last visit.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::Window::new(title).id(id).fixed_pos(strip.min - egui::vec2(0., 6.)).show(ctx, |_| {});
        });
        match title {
            "Settings" => app.show_settings = true,
            "Controls" => app.show_help = true,
            "Hotkey" => app.hotkey_window.open = true,
            "Open by Path" => app.path_input = Some(String::new()),
            "Captures Saved" => app.capture_done = Some((None, vec![])),
            "Read Warnings" => app.show_warnings = true,
            "About TAK Viewer" => app.anatomy.show_about = true,
            _ => unreachable!(),
        }
        for _ in 0..16 { frame_with(&ctx, &mut app, vec![]); }
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        let rect = ctx.memory(|m| m.area_rect(id)).unwrap();
        let at = frame_with(&ctx, &mut app, vec![]);
        let close = if title == "Hotkey" {
            rect.right_top() + egui::vec2(-21., 20.)
        } else { at.shapes.iter().find_map(|s| {
            let egui::Shape::LineSegment { points: [a,b], .. } = &s.shape else { return None };
            let p = a.lerp(*b, 0.5);
            (a.x < b.x && a.y < b.y && rect.contains(p) && rect.right()-p.x < 32.
                && p.y-rect.top() < 32.).then_some(p)
        }).unwrap_or_else(|| panic!("missing close button for {title} {rect:?}")) };
        assert_window_above_strip(&ctx, key);
        let above = ctx.layer_id_at(close) == Some(layer);
        click_at(&ctx, &mut app, close);
        for _ in 0..12 { frame_with(&ctx, &mut app, vec![]); }
        let closed = !ctx.memory(|m| m.areas().visible_layer_ids().contains(&layer));
        if !above || !closed || !strip.contains(close) {
            failures.push((title, close, strip, above, closed));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn orbit_keeps_floating_window_above_strip_without_restarting_fade() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let at = app.views[0].scene_rect.center();
    let strip = frame::layout_strip_layer();
    let window = egui::LayerId::new(egui::Order::Middle, egui::Id::new("floating test"));
    let pos = dock::layout_strip_rect(&app.dock).unwrap().min;
    let mut draw = |events| {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.))),
            events, ..Default::default()
        };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
        let mut replay = false;
        let _ = ctx.run(raw, |ctx| {
            replay = app.orbit_frame(ctx);
            if !replay {
                egui::Window::new("Floating").id(window.id).order(window.order)
                    .fixed_pos(pos).show(ctx, |ui| ui.label("Above the tabs"));
                app.frame(ctx);
            }
        });
        replay
    };
    let above = || ctx.memory(|m| m.layer_ids().filter(|l| *l == strip || *l == window)
        .eq([strip, window]));
    let since = || egui::AreaState::load(&ctx, window.id).unwrap().last_became_visible_at;
    for _ in 0..20 { draw(vec![]); }
    assert!(above());
    let original = since();
    draw(vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE,
    }]);
    let moved = |dx| vec![egui::Event::PointerMoved(at + egui::vec2(dx, 0.))];
    draw(moved(8.));
    assert!(draw(moved(16.)));
    let kept_order = above();
    assert!(!draw(vec![]));
    assert_eq!((since(), kept_order, above()), (original, true, true));
}

#[test]
fn orbit_keeps_layout_tabs_opaque_between_moves() {
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(scale);
        let mut app = two_views(&ctx);
        for _ in 0..20 { frame_with(&ctx, &mut app, vec![]); }
        let at = app.views[0].scene_rect.center();
        let layer = frame::layout_strip_layer();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
        };
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at), button(at, true)]);
        for dx in [8., 16., 24., 0., 32., 40., 0., 48.] {
            let events = if dx == 0. { vec![] } else {
                vec![egui::Event::PointerMoved(at + egui::vec2(dx, 0.))]
            };
            let mut color = None;
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.))),
                events, ..Default::default()
            };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
            let _ = ctx.run(raw, |ctx| {
                app.frame(ctx);
                color = ctx.graphics(|g| g.get(layer)?.all_entries().find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.rect.height() == theme::TAB_UNDERLINE_W => Some(r.fill),
                    _ => None,
                }));
            });
            assert!(app.orbit.is_some());
            assert_eq!(color, Some(theme::TAB_UNDERLINE), "scale {scale}, dx {dx}");
        }
        frame_with(&ctx, &mut app, vec![button(at + egui::vec2(48., 0.), false)]);
    }
}
