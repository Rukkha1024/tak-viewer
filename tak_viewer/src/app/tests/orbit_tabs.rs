use crate::app::*;
use super::support::*;

#[test]
fn orbit_keeps_floating_window_above_strip_without_restarting_fade() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let at = app.views[0].scene_rect.center();
    let strip = frame::layout_strip_layer();
    let window = egui::LayerId::new(strip.order, egui::Id::new("floating test"));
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
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("whole_layout_strip"));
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
