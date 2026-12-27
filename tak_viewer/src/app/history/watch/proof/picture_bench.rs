//! Compare finished frames with the same take and model on both routes.
use super::*;
use crate::anatomy::{offscreen, Frame, Renderer};
use std::sync::Arc;
use tak_core::anatomy::{Model, Pose};

#[test]
#[ignore = "pass a test TAKM and {out}/picture"]
fn replay_picture_speed() {
    let args = || std::env::args_os().map(PathBuf::from);
    let take = args().find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    let out = args()
        .find(|p| p.is_absolute() && p.ends_with("picture"))
        .unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![take.clone()], None, None);
    let start = Instant::now();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200., 760.));
    let step = |app: &mut TakViewerApp| {
        let _ = ctx.run(headless::frame_input(screen, start, vec![]), |c| {
            app.frame(c)
        });
    };
    while app.view().data.is_none() || app.view().busy() {
        assert!(start.elapsed().as_secs() < 20);
        step(&mut app);
    }
    app.start_test_action_log(&ctx, out.join("script"));
    for _ in 0..6 {
        app.view_mut().cam.orbit(4., 1.);
        step(&mut app);
    }
    let log = app.finish_action_log().unwrap().unwrap();
    let model = Arc::new(Model::bundled().unwrap());
    let body = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let mut sheet = egui::ColorImage::new([1200, 1724], egui::Color32::BLACK);
    for n in [1, 4] {
        for anatomy in [false, true] {
            for separate in [false, true] {
                let mut window = offscreen::Context::new([1200, 862]).unwrap();
                let renderer = Renderer::new(model.clone());
                let outer = egui::Context::default();
                theme::install_fonts(&outer);
                theme::apply(&outer);
                let mut pic = picture::Picture::new(&outer, window.gl.clone(), |t| {
                    window.painter.register_native_texture(t)
                })
                .unwrap();
                let inner = if separate { &pic.ctx } else { &outer };
                let mut player =
                    Player::new(inner, Recording::load(&log, Some(take.clone())).unwrap());
                player.playing = false;
                let mut times = Vec::new();
                let mut step = |i: usize| {
                    let before = Instant::now();
                    let raw = headless::frame_input(
                        Rect::from_min_size(Pos2::ZERO, Vec2::new(1200., 862.)),
                        start,
                        vec![],
                    );
                    let output = outer.run(raw, |c| {
                        egui::TopBottomPanel::bottom("watch")
                            .exact_height(70.)
                            .show(c, |ui| ui.label("Replay"));
                        egui::TopBottomPanel::bottom("caption")
                            .exact_height(32.)
                            .show(c, |ui| ui.label("Caption"));
                        let phase = match i {
                            0 => 0.,
                            1 => 1000.,
                            _ => 1. + (i % 150) as f64 * 3.,
                        };
                        let view = pic.view(&player.film.seek(0)["inner"], phase);
                        let mut draw = |c: &egui::Context| {
                            let ready = player.app.views.iter().all(|v| !v.busy());
                            player.scene(c, ready);
                            if anatomy {
                                let v = player.app.view();
                                let r = v.scene_rect;
                                if r.is_positive() && r.is_finite() {
                                    renderer.paint(
                                        &c.layer_painter(egui::LayerId::new(
                                            egui::Order::Foreground,
                                            "model".into(),
                                        ))
                                        .with_clip_rect(r),
                                        &body,
                                        &v.cam.view(r),
                                        r,
                                    );
                                }
                            }
                        };
                        if separate {
                            pic.paint(c, view, anatomy, draw).unwrap();
                        } else {
                            draw(c);
                        }
                    });
                    window.draw(&outer, output);
                    let ms = before.elapsed().as_secs_f64() * 1000.;
                    if i >= 10 {
                        times.push(ms);
                    }
                    if i == 0 && player.app.view().data.is_some() && n == 4 {
                        let a = &mut player.app;
                        a.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
                        let tree = a.dock.main_surface_mut();
                        let [l, r] = tree.split_right(
                            egui_dock::NodeIndex::root(),
                            0.5,
                            vec![Pane::View(1)],
                        );
                        tree.split_below(l, 0.5, vec![Pane::View(2)]);
                        tree.split_below(r, 0.5, vec![Pane::View(3)]);
                        for k in 1..4 {
                            a.views[k].data = a.views[0].data.clone();
                            a.views[k].cam = a.views[0].cam;
                        }
                    }
                    if i <= 1 && separate && !anatomy && n == 1 {
                        sheet.pixels[i * 1200 * 862..(i + 1) * 1200 * 862]
                            .copy_from_slice(&window.image().pixels);
                    }
                    player.app.view().data.is_some() && !player.app.view().busy()
                };
                let wait = Instant::now();
                while !step(0) {
                    assert!(wait.elapsed().as_secs() < 20);
                }
                for i in [0, 0, 1, 1] {
                    step(i);
                }
                for i in 2..310 {
                    step(i);
                }
                assert_eq!(times.len(), 300);
                assert!(player.app.views[..n]
                    .iter()
                    .all(|v| v.scene_rect.is_positive() && v.data.is_some()));
                if anatomy {
                    assert!(player.app.view().scene_rect.is_finite());
                }
                println!(
                    "PICTURE views={n} model={anatomy} separate={separate} mean={:.3} worst={:.3}",
                    times.iter().sum::<f64>() / 300.,
                    times.into_iter().fold(0., f64::max)
                );
                pic.destroy();
            }
        }
    }
    save(&out.join("picture.png"), &sheet);
}
