//! Alternating blocks on one fitted take. Finish UI and device work before
//! stopping the timer. The playback clock advances by 10 ms per frame.
use super::*;
use eframe::{
    glow::{self, HasContext},
    App,
};
use egui::{Event, PointerButton};
use serde_json::json;

pub(in crate::anatomy) static FRESH: AtomicBool = AtomicBool::new(false);
pub(in crate::anatomy) static ISSUED: AtomicBool = AtomicBool::new(false);

// The lead-in and the last draw both use the first method. In every
// four-frame bracket each current × previous combination occurs once.
fn other_arm(index: usize) -> bool {
    matches!(index % 4, 1 | 2)
}

#[test]
fn previous_and_current_methods_are_balanced_per_pass() {
    let mut previous = 0;
    let mut pairs = [[0; 2]; 2];
    for i in 0..20 {
        let current = usize::from(other_arm(i));
        pairs[previous][current] += 1;
        previous = current;
    }
    assert_eq!(pairs, [[5; 2]; 2]);
}

pub(super) fn run(out: &Path, args: &[String]) -> Result<(), String> {
    if !(2..=3).contains(&args.len()) {
        return Err("paired STATIC TAKE [drag|play|both|rule]".into());
    }
    let actions = ["drag", "play", "both"];
    if args.get(2).is_some_and(|v| v == "rule") {
        // Independent GL contexts, startup caches and process clocks.
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        for n in 1..=5 {
            let status = std::process::Command::new(&exe)
                .args(["--headless", "--anatomy-probe"]).arg(out.join(format!("start{n}")))
                .arg("paired").args(&args[..2]).arg("trial")
                .status().map_err(|e| e.to_string())?;
            if !status.success() { return Err(format!("start {n} failed ({status})")); }
        }
        return Ok(());
    }
    let quick = args.get(2).is_some_and(|v| v == "trial");
    if !quick && args.get(2).is_some_and(|v| !actions.contains(&v.as_str())) {
        return Err("Unknown motion".into());
    }
    let paths = args[..2]
        .iter()
        .map(|p| crate::storage::workspace::resolve_path(p))
        .collect::<Vec<_>>();
    #[cfg(any(windows, target_os = "macos"))]
    DIRECT.store(true, Ordering::Relaxed);
    for size in [[1600, 960], [3440, 1440]] {
        if quick && size[0] != 1600 { continue; }
        let mut gl = offscreen::Context::new(size)?;
        let device = unsafe { gl.gl.get_parameter_string(glow::RENDERER) };
        println!("paired {device} {size:?}");
        let window = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
        for panes in [1, 4] {
            if quick && panes != 1 { continue; }
            for mode in ["solid", "xray"] {
                let ctx = egui::Context::default();
                let mut app = paired_app(&ctx);
                app.set_command_run();
                let mut time = 0.;
                let draw = |gl: &mut offscreen::Context, app: &mut PairedApp, events: Vec<Event>, now: f64| {
                    let start = Instant::now();
                    let mut input = raw(window, 1.);
                    input.time = Some(now);
                    input.events = events;
                    app.raw_input_hook(&ctx, &mut input);
                    let output = ctx.run(input, |ctx| {
                        app.frame(ctx);
                        retire_gpu(ctx);
                    });
                    let ui = ms_since(start);
                    gl.draw(&ctx, output);
                    (ms_since(start), ui)
                };
                PROBE_SAMPLES.store(1, Ordering::Relaxed);
                for _ in 0..3 {
                    time += 0.01;
                    draw(&mut gl, &mut app, vec![], time);
                }
                let start = Instant::now();
                app.bench_open(&ctx, &vec![paths[1].clone(); panes]);
                let mut open = None;
                loop {
                    time += 0.01;
                    draw(&mut gl, &mut app, vec![], time);
                    let state = app.bench_state();
                    if let Some(e) = state.error {
                        return Err(e);
                    }
                    if state.markers_shown && state.views.len() == panes {
                        open.get_or_insert(start.elapsed().as_secs_f64() * 1000.);
                        if state.loaded && !state.analog_pending {
                            break;
                        }
                    }
                    if start.elapsed().as_secs() > 60 {
                        return Err("Open timeout".into());
                    }
                }
                app.bench_drag_panels(paths[0].clone(), mode == "xray");
                app.bench_anatomy_graph(time);
                let begin = Instant::now();
                loop {
                    time += 0.01;
                    draw(&mut gl, &mut app, vec![], time);
                    if app.bench_anatomy_frame()?.2.exact && begin.elapsed().as_secs_f64() > 1. {
                        break;
                    }
                    if begin.elapsed().as_secs() > 60 {
                        return Err("Missing first exact pose".into());
                    }
                }
                let (rect, camera, _) = app.bench_anatomy_frame()?;
                let from = rect.center();
                // Same calibration as the live worker. Do not use the forced diagnostic arm.
                if mode == "solid" && cfg!(any(windows, target_os="macos")) {
                    let view = camera.view(rect);
                    let close = View { focal_px: view.focal_px * 3., ..view };
                    let projections = [view, close].map(|v| Projection::new(&v, rect));
                    let pane = [rect.width(),rect.height()].map(|v|v.round() as usize);
                    let scene = app.bench_body().ok_or("missing pose")?;
                    let model = &scene.renderer.model;
                    PROBE_SAMPLES.store(0, Ordering::Relaxed);
                    // SAFETY: all trial objects are local to this private context.
                    let (costs, mut result) = unsafe {
                        let mut trial = gpu::Gpu::new(&gl.gl, model, gpu::Stage::Complete)?;
                        let data = trial.calibrate(&gl.gl,model,scene.frame.clone(),projections,pane,None,||false);
                        trial.destroy(&gl.gl);
                        data.unwrap()
                    };
                    PROBE_SAMPLES.store(1, Ordering::Relaxed);
                    // Exercise full redraws, even when the frame cursor has not advanced.
                    let mut frames = Vec::new();
                    for i in 0..(gpu::budget::FRAMES + 8) {
                        time += 0.01;
                        let mut cam = camera;
                        cam.orbit((i%2) as f32 * 2.,0.);
                        app.bench_camera(cam);
                        FRESH.store(false, Ordering::Relaxed);
                        let (ms, _) = draw(&mut gl, &mut app, vec![], time);
                        if i>=8 {
                            if !FRESH.load(Ordering::Relaxed) { return Err("cached plain frame".into()); }
                            frames.push(ms);
                        }
                    }
                    let complete = frames.iter().sum::<f64>() / frames.len() as f64;
                    result["complete_ms"]=json!(complete);
                    let plan = costs.each_ref().map(|b| b.choose(complete));
                    result["choice"]=json!(plan);
                    result["modes"]=json!(["Solid","Xray"]);
                    println!("choice {} {} {plan:?} {complete:.3}",size[0],panes);
                    std::fs::write(out.join(format!("choice-{}-{panes}.json",size[0])),result.to_string())
                        .map_err(|e|e.to_string())?;
                }
                let button = |pos, pressed| Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Secondary,
                    modifiers: Default::default(),
                };
                for action in actions {
                    if !quick && args.get(2).is_some_and(|s| s != action) {
                        continue;
                    }
                    let turns = action != "play";
                    let plays = action != "drag";
                    for candidate in [2u8, 4, 8] {
                        if quick && candidate == 8 { continue; }
                        let mut pairs = vec![];
                        let mut actual = candidate;
                        for pair in 0..if quick {8} else {18} {
                            let mut blocks = vec![];
                            for count in if pair % 2 == 0 {
                                [1, candidate]
                            } else {
                                [candidate, 1]
                            } {
                                PROBE_SAMPLES.store(count, Ordering::Relaxed);
                                SERVED.store(0, Ordering::Relaxed);
                                app.bench_anatomy_play(false, time);
                                app.bench_camera(camera);
                                app.bench_anatomy_graph(time);
                                time += 0.01;
                                draw(&mut gl, &mut app, vec![], time);
                                let pos = |i: i32| from + vec2((8 + 2 * (10 - (i - 10).abs())) as f32, 0.);
                                if turns {
                                    time += 0.01;
                                    draw(
                                        &mut gl, &mut app,
                                        vec![Event::PointerMoved(from), button(from, true)],
                                        time,
                                    );
                                    time += 0.01;
                                    draw(&mut gl, &mut app, vec![Event::PointerMoved(pos(0))], time);
                                }
                                // Same lead-in for both arms. Do not time method switches.
                                for _ in 0..3 {
                                    time += 0.01;
                                    draw(&mut gl, &mut app, vec![], time);
                                }
                                let (_, mut cam, _) = app.bench_anatomy_frame()?;
                                if plays {
                                    // Stay clear of floor() boundaries in the playback clock.
                                    app.bench_anatomy_play(true, time - 0.000_001);
                                }
                                let mut times = Vec::with_capacity(20);
                                let (mut fresh,mut draws)=(0,0);
                                let mut ui=vec![];
                                let mut render=vec![];
                                let mut ids=vec![];
                                let mut age=0;
                                let mut workers = vec![];
                                let mut shown = 0;
                                let mut direct = 0;
                                let mut misses = 0;
                                let mut last = 0;
                                let first = app.bench_frame_index();
                                for i in 1..=20 {
                                    time += 0.01;
                                    let events = if turns {
                                        vec![Event::PointerMoved(pos(i))]
                                    } else {
                                        vec![]
                                    };
                                    let arm = if other_arm(i as usize - 1) && cfg!(any(windows,target_os="macos")) {
                                        if count == 1 { candidate } else { 1 }
                                    } else { count };
                                    PROBE_SAMPLES.store(arm, Ordering::Relaxed);
                                    FRESH.store(false, Ordering::Relaxed);
                                    ISSUED.store(false, Ordering::Relaxed);
                                    let (ms, cpu) = draw(&mut gl, &mut app, events, time);
                                    if ISSUED.load(Ordering::Relaxed) && SERVED.load(Ordering::Relaxed) != arm {
                                        if arm == 1 { return Err("plain arm substituted".into()); }
                                        actual = SERVED.load(Ordering::Relaxed);
                                    }
                                    times.push(ms);
                                    ui.push(cpu);
                                    render.push(ms-cpu);
                                    ids.push(app.bench_frame_index());
                                    fresh += FRESH.load(Ordering::Relaxed) as usize;
                                    draws += ISSUED.load(Ordering::Relaxed) as usize;
                                    let (_, camera, status) = app.bench_anatomy_frame()?;
                                    age = age.max(status.age_frames);
                                    if turns {
                                        cam.orbit(pos(i).x - pos(i - 1).x, 0.);
                                    }
                                    misses += usize::from((camera.yaw - cam.yaw).abs() > 0.00001);
                                    cam = camera;
                                    shown += usize::from(status.shown);
                                    direct += usize::from(status.direct);
                                    if status.shown && status.sequence != last && status.worker_ms > 0. {
                                        workers.push(status.worker_ms);
                                        last = status.sequence;
                                    }
                                }
                                let advances = app.bench_frame_index() - first;
                                if pair >= 2 && cfg!(any(windows, target_os="macos")) && (draws != 20 || direct != 20 || shown != 20 || misses != 0 || fresh != 20 || age != 0) {
                                    return Err(format!("incomplete {action} block {draws} {direct} {shown} {misses} fresh={fresh} age={age}"));
                                }
                                if turns {
                                    time += 0.01;
                                    draw(&mut gl, &mut app, vec![button(pos(20), false)], time);
                                }
                                app.bench_anatomy_play(false, time);
                                blocks.push(json!({"samples":count,"ms":times,"ui_ms":ui,"render_ms":render,"frames":ids,"age":age,"fresh":fresh,"draws":draws,"yaw":cam.yaw,"shown":shown,"direct":direct,
                                    "misses":misses,"advance":advances,"worker_ms":workers}));
                            }
                            if pair >= 2 {
                                if blocks[0]["frames"] != blocks[1]["frames"] || blocks[0]["yaw"] != blocks[1]["yaw"] {
                                    return Err(format!("mismatched {action} pair {pair}"));
                                }
                                if cfg!(any(windows, target_os="macos")) {
                                    let (a,b) = blocks.split_at_mut(1);
                                    for field in ["ms","ui_ms","render_ms"] {
                                        for i in (0usize..20).filter(|&i| other_arm(i)) {
                                            std::mem::swap(&mut a[0][field][i], &mut b[0][field][i]);
                                        }
                                    }
                                }
                                pairs.push(blocks);
                            }
                            if actual != candidate {
                                break;
                            }
                        }
                        let key = format!("{}-{panes}-{mode}-{action}-{candidate}", size[0]);
                        let data = json!({"size":size,"device":device,"open_ms":open,"case":key,
                                          "actual":actual,"abba":cfg!(any(windows,target_os="macos")),"pairs":pairs});
                        std::fs::write(
                            out.join(format!("{key}.json")),
                            serde_json::to_vec(&data).unwrap(),
                        )
                        .map_err(|e| e.to_string())?;
                        println!("{key} actual {actual} pairs {}", pairs.len());
                    }
                }
                drop(app);
                time += 0.01;
                gl.draw(&ctx, ctx.run(raw(window, 1.), retire_gpu));
            }
        }
    }
    PROBE_SAMPLES.store(0, Ordering::Relaxed);
    #[cfg(any(windows, target_os = "macos"))]
    DIRECT.store(false, Ordering::Relaxed);
    Ok(())
}
