//! Opt-in headless save measurements. Pass TAKM copies as additional libtest
//! filters so viewer_run uploads them and rewrites the paths for this host.
use super::*;
use crate::platform::bench_timing::ms_since;
use tak_core::test_support::TempDir;

#[test]
#[ignore = "needs the eight staged TAKM copies and an exclusive timing slot"]
fn ctrl_s_frames() {
    let inputs: Vec<_> = std::env::args_os().map(PathBuf::from)
        .filter(|p| p.extension().is_some_and(|ext| ext == "takm"))
        .collect();
    assert_eq!(inputs.len(), 8, "pass the eight timing copies after --");
    let scratch = TempDir::new("save_timing");
    let failed = measure_disk(&inputs, "local", &scratch);
    #[cfg(windows)]
    let failed = {
        let mut failed = failed;
        // No drive mappings in a noninteractive login. Only use the requested
        // WSL scratch folder. Never substitute another local disk for the share.
        let mut found = false;
        for path in std::env::args_os().map(PathBuf::from).filter(|p| is_wsl_share(p) && p.extension().is_none()) {
            assert!(matches!(path.file_name().and_then(|s| s.to_str()), Some("V3_final" | "V3_check" | "V3_save")));
            let created = match std::fs::create_dir(&path) {
                Ok(()) => true,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => false,
                Err(e) => {
                    println!("V3_WSL_ERROR,{},{}", path.display(), e);
                    continue;
                }
            };
            println!("V3_WSL,{}", path.display());
            failed += measure_disk(&inputs, "wsl", &path);
            if created {
                std::fs::remove_dir(path).unwrap();
            }
            found = true;
            break;
        }
        if !found {
            println!("V3_UNAVAILABLE,wsl");
        }
        failed
    };
    assert_eq!(failed, 0, "incomplete save measurements");
}

fn measure_disk(inputs: &[PathBuf], disk: &str, root: &Path) -> usize {
    let mut failed = 0;
    // A generated first save has the previous file's byte length but different
    // data. Do not stage or read a recording to run this case.
    let mut synthetic = tak_core::sample_tak::sample_full_body_tak(10_000, |name, frame| {
        (name != "C7" || !(50..55).contains(&frame))
            .then(|| tak_core::sample_tak::standing_marker(name, frame as f32 * 0.01))
    });
    synthetic.resize(68_579_715, 0);
    for source in inputs.iter().map(Some).chain([None]) {
        let name = source.map_or("synthetic-first.tak", |p| p.file_name().unwrap().to_str().unwrap());
        for case in ["gap", "rename", "ten"] {
            // Measure one real write separately from the four-press queue.
            for action in ["single", "burst"] {
                let result = std::panic::catch_unwind(|| {
                    let dir = TempDir::new_in(root, "ui");
                    let path = dir.join(name);
                    if let Some(src) = source {
                        std::fs::copy(src, &path).unwrap();
                    } else {
                        std::fs::write(&path, &synthetic).unwrap();
                    }
                    let bytes = path.metadata().unwrap().len();
                    let ctx = egui::Context::default();
                    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
                    app.open_in(&ctx, 0, path);
                    wait_for(&ctx, &mut app, |a| {
                        a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
                            && a.views[0].analog_rx.is_none()
                    });
                    prepare(&ctx, &mut app, case);
                    let label = format!("{disk},{name},{bytes},{case},{action}");
                    next_frame(&ctx, &mut app, &label, action == "burst");
                });
                if result.is_err() {
                    failed += 1;
                    println!("V3_FAILED,{disk},{name},{case},{action}");
                }
            }
        }
    }
    failed
}

fn prepare(ctx: &egui::Context, app: &mut TakViewerApp, case: &str) {
    let data = app.views[0].data.as_ref().unwrap();
    if case == "gap" {
        let (i, a, b) = data
            .markers
            .iter()
            .enumerate()
            .find_map(|(i, m)| {
                m.segments
                    .windows(2)
                    .find(|w| (2..=31).contains(&(w[1].0 - w[0].1)))
                    .map(|w| (i, w[0].1 + 1, w[1].0 - 1))
            })
            .unwrap();
        app.views[0].select(i, false);
        app.views[0].range = Some((a, b));
        app.views[0].pb.frame = a;
        app.fill_markers(
            ctx,
            0,
            edit_tools::FillScope::SelectedRange,
            FillMethod::Linear,
        );
    } else {
        let mut tracks: Vec<_> = data
            .markers
            .iter()
            .enumerate()
            .filter(|(_, m)| m.n_samples > 0 && m.parent.is_some() && m.slot.is_some())
            .collect();
        tracks.sort_by_key(|(_, m)| std::cmp::Reverse(m.n_samples));
        let (i, m) = tracks[0];
        let a = m.segments[0].0;
        if case == "rename" {
            let target = tracks
                .iter()
                .map(|(_, m)| m)
                .find(|t| t.parent != m.parent || t.slot != m.slot)
                .unwrap();
            let key = LabelKey {
                parent: target.parent.unwrap(),
                slot: target.slot.unwrap(),
            };
            let uid = m.uid;
            app.views[0].select(i, false);
            app.views[0].pb.frame = a;
            app.assign_label_to_point(ctx, 0, uid, key);
        } else {
            let range = (data.take.start_frame, data.take.end_frame);
            let ids: Vec<_> = tracks.iter().take(10).map(|(i, _)| *i).collect();
            assert_eq!(ids.len(), 10);
            for (j, k) in ids.into_iter().enumerate() {
                app.views[0].select(k, j != 0);
            }
            app.views[0].range = Some(range);
            app.views[0].pb.frame = a;
            app.delete_selected(ctx, 0);
        }
    }
    wait_for(ctx, app, settled);
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
}

type FrameSample = (usize, Option<Key>, bool, bool, f64, Option<f64>, String);

#[derive(Default)]
struct Frames {
    count: usize,
    over_16: usize,
    peak: f64,
    clock: Option<crate::platform::bench_timing::BenchTrace>,
    trace: Vec<FrameSample>,
}

impl Frames {
    fn draw(&mut self, ctx: &egui::Context, app: &mut TakViewerApp, key: Option<Key>) -> f64 {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.))),
            focused: true,
            ..Default::default()
        };
        if let Some(key) = key {
            input.modifiers = Modifiers::CTRL | Modifiers::COMMAND;
            for pressed in [true, false] {
                input.events.push(egui::Event::Key {
                    key, physical_key: None, pressed, repeat: false, modifiers: input.modifiers,
                });
            }
        }
        use crate::platform::bench_timing::{begin_details, take_details, BenchTrace};
        let clock = self.clock.get_or_insert_with(|| BenchTrace::new(true, 0));
        let saving = app.marker_saving(0);
        begin_details(true);
        let cpu = clock.cpu_mark();
        let start = Instant::now();
        let _ = ctx.run(input, |ctx| app.frame(ctx));
        let dt = ms_since(start);
        let work = cpu.zip(clock.cpu_mark()).map(|(a,b)| b.saturating_sub(a) as f64 / 1e6);
        let details = take_details();
        if dt > 8. || dt > self.peak {
            let largest = details.iter().filter(|s| !s.background)
                .max_by(|a,b| a.self_ms.total_cmp(&b.self_ms))
                .map(|s| format!("{}@{:.3}", s.name, s.self_ms)).unwrap_or_default();
            let poll: f64 = details.iter().filter(|s| s.name == "save_poll").map(|s| s.wall_ms).sum();
            self.trace.push((self.count, key, saving, app.marker_saving(0), dt, work,
                format!("{largest} poll={poll:.4}")));
        }
        self.count += 1;
        self.over_16 += usize::from(dt > 16.0);
        self.peak = self.peak.max(dt);
        dt
    }
}

// Send Ctrl+S, then Undo or Redo in the very next frame. A refused gesture is
// a miss. Keep logging and file metadata reads outside the measurement window.
fn next_frame(ctx: &egui::Context, app: &mut TakViewerApp, label: &str, burst: bool) {
    let document = app.views[0].edit_document.clone().unwrap();
    let revision = || document.lock().unwrap().revision();
    let mut frames = Frames::default();
    let mut presses = Vec::with_capacity(4);
    let mut requested = revision();
    let count = if burst { 4 } else { 1 };
    let first = Instant::now();
    for i in 0..count {
        requested = revision();
        let start = Instant::now();
        let save_ms = frames.draw(ctx, app, Some(Key::S));
        assert!(app.marker_saving(0), "{label} press {i} {:?}", app.takm_note);
        if burst {
            let key = if i % 2 == 0 { Key::Z } else { Key::Y };
            let edit_ms = frames.draw(ctx, app, Some(key));
            let elapsed = ms_since(start);
            presses.push((i, save_ms, edit_ms, elapsed, revision() != requested));
            while !settled(app) {
                assert!(first.elapsed() < Duration::from_secs(180));
                std::thread::sleep(Duration::from_millis(1));
                frames.draw(ctx, app, None);
            }
        } else {
            presses.push((i, save_ms, 0., 0., false));
        }
    }
    while app.marker_saving(0) {
        assert!(first.elapsed() < Duration::from_secs(180));
        std::thread::sleep(Duration::from_millis(1));
        frames.draw(ctx, app, None);
    }
    let done_ms = ms_since(first);
    for (index, key, saving, remains, wall, cpu, span) in frames.trace {
        if wall > 8. || wall == frames.peak {
            println!("FRAME_TRACE,{label},{index},{key:?},{saving},{remains},{wall},{cpu:?},{span}");
        }
    }
    assert!(app.notice.is_none(), "{:?}", app.notice);
    let saved = document.lock().unwrap();
    assert_eq!(saved.saved_revision(), requested, "{label} {:?}", app.takm_note);
    assert!(saved.save_path().is_some_and(|path| path.is_file()));
    for (i, save_ms, edit_ms, elapsed, accepted) in presses {
        println!("V3_PRESS,{label},{i},{save_ms},{edit_ms},{elapsed},{accepted}");
    }
    println!("V3_DONE,{label},{done_ms},{},{},{}", frames.count, frames.over_16, frames.peak);
}

#[test]
#[ignore = "repeat the ten-track outlier with an idle control on the same recording"]
fn save_frame_control() {
    let source = std::env::args_os().map(PathBuf::from)
        .find(|p| p.extension().is_some_and(|x| x == "takm")).unwrap();
    assert_eq!(source.metadata().unwrap().len(), 23_070_208);
    for round in 0..16 {
        let dir = TempDir::new("frame_probe");
        let path = dir.join("large2.takm");
        std::fs::copy(&source, &path).unwrap();
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.open_in(&ctx, 0, path);
        wait_for(&ctx, &mut app, |a| {
            a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
                && a.views[0].analog_rx.is_none()
        });
        prepare(&ctx, &mut app, "ten");
        let idle = |app: &mut TakViewerApp| {
            let mut frames = Frames::default();
            for _ in 0..400 {
                std::thread::sleep(Duration::from_millis(1));
                frames.draw(&ctx, app, None);
            }
            for (index, _, _, _, wall, cpu, span) in frames.trace {
                if wall > 8. || wall == frames.peak {
                    println!("IDLE_TRACE,{round},{index},{wall},{cpu:?},{span}");
                }
            }
            println!("IDLE_DONE,{round},{},{},{}", frames.count, frames.over_16, frames.peak);
        };
        if round % 2 == 0 { idle(&mut app); }
        next_frame(&ctx, &mut app, &format!("repeat,{round},23070208,ten,single"), false);
        if round % 2 == 1 { idle(&mut app); }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "return this headless probe through viewer_run --out"]
fn export_save_probe() {
    let out = std::env::args_os().map(PathBuf::from).skip(1)
        .find(|p| p.file_name().is_some_and(|s| s == "save_probe.exe")).unwrap();
    let mut file = std::fs::File::create_new(out).unwrap();
    std::io::copy(&mut std::fs::File::open(std::env::current_exe().unwrap()).unwrap(), &mut file).unwrap();
}
