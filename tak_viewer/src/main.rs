//! Motive-style read-only TAK marker viewer.
//! `tak_viewer [file.tak …]` opens the GUI (up to 4 files side by side, `views.rs`);
//! `tak_viewer --dump <file.tak> <out.json>` writes the reader comparison dump (no window; a `.takm`
//! gives the same numbers); `--to-takm <a.tak> … [--out-dir <dir>]` writes `<stem>.takm` files
//! (`tak_core::takm`, no window);
//! `--screenshot out.png [--frame N] [--select NAME[,NAME…]] [--plate N|NAME] [--range A-B] [--comments] <file.tak …>`
//! renders one frame to PNG and exits (verification; several files = views side by side; `--plate`
//! = a force plate's graph over the 3D, `--range` = a frame range in the playback bars, `shot.rs`;
//! `--overlay <b.tak>` = that file laid over the first view, again for the next view, `--hide 1|2`
//! = that file's markers hidden there; `--hover NAME` = the marker graph drawn as if
//! the mouse were on that marker's curve, v0.29.0); `--capture <file.tak> [options]` saves
//! frames x angles as PNG + sheet + JSON in the repo for visual checks (`capture.rs`).
//! `--headless` (with `--capture` or `--screenshot`) runs the same app without a window and paints
//! the pictures on the CPU (`headless.rs`, `soft_render.rs`): works without a desktop.
//! `--version` prints the program version (`version.rs`) and exits.
//! `--bench-load <file.tak|file.takm>…` retains marker/forceplate display models up to the app cap
//! without rendering; reports phase times and native process memory (`bench_load.rs`).
//! Several copies may run at once (the user's windows next to agent runs, `instances.rs`).
//! Where no window can be shown (Windows session 0), `--capture`/`--screenshot` run headless by
//! themselves and a plain window run stops with exit 2 instead of waiting forever unseen.
//! TAK reading and calculations live in the `tak_core` crate (no GUI); this program only draws.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// For static help and notes only. Never rewrite a file name, user binding or recorded stroke.
#[cfg(target_os = "macos")]
macro_rules! command_key { () => { "Cmd" }; }
#[cfg(not(target_os = "macos"))]
macro_rules! command_key { () => { "Ctrl" }; }

pub(crate) mod command;
pub(crate) mod model;
pub(crate) mod pictures;
pub(crate) mod platform;
pub(crate) mod storage;

mod anatomy;
mod app;
use self::command::bench_load;
use self::model::body::angles as angle_display;
use self::model::body::curves as body_curves;
use self::model::body::worker as body_worker;
#[cfg(windows)]
use self::platform::cpu_graphics;
use self::model::device_filter;
use self::model::body::com as com_display;
use self::platform::desktop_drop;
use self::model::comment_types;
use self::pictures::capture;
use self::command::check as check_command;
#[cfg(test)]
mod cli_docs_tests;
#[cfg(test)]
mod layout_tests;
use self::model::graph_cells;
use self::command::headless;
use self::command::help_shot;
use self::platform::instances;
use self::pictures::shot;
use self::pictures::shot_output;
use self::storage::ssh;
use self::command::ssh_probe;
use self::command::ssh_progress_probe;
use self::pictures::soft_render;
use self::storage::take_progress;
mod ui;
use self::platform::version;
use self::model::views::{self, MAX_OPEN_FILES};
use self::command::window as window_command;
use self::storage::workspace;

use std::path::PathBuf;
use tak_core::biomech_command;
use tak_core::comment_command;
use tak_core::summary_command;

const BENCH_USAGE: &str = "tak_viewer --bench [frames] <file.tak|file.takm|file.c3d> [more files …] [--overlay FILE …] [--bench-select N] [--bench-hover] [--bench-emg] [--bench-trace] [--bench-workspace DIR] [--bench-record-actions] (up to 4 views, two overlays per view)";

fn demo_args(args: &[String]) -> Option<(&str,&str)> {
    let [take, out] = args else { return None };
    Some((take,out))
}

fn bench_inputs(args: &[String], overlays: usize) -> Result<(Vec<PathBuf>,usize),String> {
    let rest: Vec<_> = args.iter().filter(|a| *a != "--bench" && *a != "--bench-record-actions").collect();
    let frames = rest.first().and_then(|a| a.parse::<usize>().ok());
    let files: Vec<_> = rest.iter().skip(usize::from(frames.is_some())).map(|a| workspace::resolve_path(a)).collect();
    if files.is_empty() { return Err(format!("usage: {BENCH_USAGE}")); }
    bench_load::validate_ui_count(files.len(), overlays)?;
    Ok((files,frames.unwrap_or(300)))
}

fn take_ssh_demo(args: &mut Vec<String>) -> Result<(), &'static str> {
    if let Some(i) = args.iter().position(|a| a == "--ssh-demo") {
        let state = args.get(i + 1).map(String::as_str).unwrap_or("");
        if !matches!(state, "off" | "connecting" | "connected" | "markers_ready" | "lost" | "top_windows" | "top_linux" | "progress") || !args.iter().any(|a| a == "--screenshot") {
            return Err("--ssh-demo는 --screenshot과 함께 off|connecting|connected|markers_ready|lost|top_windows|top_linux|progress를 써요.");
        }
        ssh::set_demo_state(state);
        args.drain(i..i + 2);
    }
    Ok(())
}

fn take_bench_options(args: &mut Vec<String>) -> Result<Option<PathBuf>, &'static str> {
    let mut folder = None;
    if let Some(i) = args.iter().position(|a| a == "--bench-workspace") {
        let Some(path) = args.get(i + 1) else {
            return Err("--bench-workspace 뒤에 폴더 경로를 넣으세요.");
        };
        folder = Some(workspace::resolve_path(path));
        args.drain(i..i + 2);
    }
    // `--bench-select N` (v0.27.0, agent-only): play with the first N markers selected.
    if let Some(i) = args.iter().position(|a| a == "--bench-select") {
        let n = args.get(i + 1).and_then(|a| a.parse::<usize>().ok()).unwrap_or(1);
        headless::BENCH_SELECT.store(n.max(1), std::sync::atomic::Ordering::Relaxed);
        args.drain(i..(i + 2).min(args.len()));
    }
    // `--bench-hover` (v0.29.0, agent-only): while playing, the marker graphs' hover moves from
    // curve to curve and off them (`headless::bench`).
    if let Some(i) = args.iter().position(|a| a == "--bench-hover") {
        headless::BENCH_HOVER.store(true, std::sync::atomic::Ordering::Relaxed);
        args.remove(i);
    }
    // Exercise real lazy non-forceplate/device graph access while frames keep running.
    if let Some(i) = args.iter().position(|a| a == "--bench-emg") {
        headless::BENCH_EMG.store(true, std::sync::atomic::Ordering::Relaxed);
        args.remove(i);
    }
    if let Some(i) = args.iter().position(|a| a == "--bench-trace") {
        headless::BENCH_TRACE.store(true, std::sync::atomic::Ordering::Relaxed);
        args.remove(i);
    }
    if let Some(i) = args.iter().position(|a| a == "--bench-prepare-pattern") {
        headless::BENCH_PREPARE_PATTERN.store(true, std::sync::atomic::Ordering::Relaxed);
        args.remove(i);
    }
    Ok(folder)
}

fn main() -> eframe::Result<()> {
    let mut args: Vec<String> = std::env::args_os().map(|arg| arg.into_string()
        .unwrap_or_else(|raw| cli_exit(2, &format!("명령에 글자로 표시할 수 없는 값이 있어요. ({raw:?})")))).collect();
    if args.get(1).map(String::as_str) == Some("--commands") {
        let output = command::catalogue::query(&usage(), &args[2..]).unwrap_or_else(|e| cli_exit(2, &e));
        println!("{output}");
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--send") {
        std::process::exit(command::send::run(&args[2..]));
    }
    let first = if args.get(1).is_some_and(|s| s == "--headless") { 2 } else { 1 };
    if let Some(code) = command::update::run(&args[first..]) { std::process::exit(code); }
    if matches!(args.get(1).map(String::as_str), Some("--version" | "-V")) {
        println!("{}", version::VERSION);
        std::process::exit(0);
    }
    #[cfg(windows)]
    if cpu_graphics::chosen() {
        cpu_graphics::load().unwrap_or_else(|error| cli_exit(1, &error));
    }
    if command::ssh_edit::matches(&args[first..]) {
        std::process::exit(command::ssh_edit::run(&args[first..]));
    }
    match args.get(first).map(String::as_str) {
        Some("--activity-numbers") => std::process::exit(command::activity::run(&args[first + 1..])),
        Some("--body-numbers") => std::process::exit(command::frames::run(&args[first + 1..], true)),
        Some("--overlay-numbers") => std::process::exit(command::frames::run(&args[first + 1..], false)),
        Some("--settings") => std::process::exit(command::settings::run(&args[first + 1..])),
        Some("--comment-types") => std::process::exit(command::types::run(&args[first + 1..])),
        Some("--numbers") => std::process::exit(tak_core::numbers_command::run(&args[first + 1..], workspace::literal_path)),
        Some("--list-takes") => {
            command::takes::run(&args[first + 1..]).unwrap_or_else(|(code, error)| cli_exit(code, &error));
            return Ok(());
        }
        Some("--edit") => std::process::exit(command::edit::run(&args[first + 1..])),
        Some("--update-takm") => std::process::exit(command::update_takm::run(&args[first + 1..])),
        Some("--reconstruct") => std::process::exit(command::reconstruct::run(&args[first + 1..])),
        _ => {}
    }
    if args.get(1).map(String::as_str) == Some("--headless") && args.get(2).map(String::as_str) == Some("--anatomy-probe") {
        let result = anatomy::probe::run(&args[3..]);
        if let Err(error) = result { cli_exit(1, &error); }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--anatomy-window") {
        return anatomy::probe::window(&args[2..]);
    }
    if matches!(args.get(1).map(String::as_str), Some("--help" | "-h"))
        || (args.iter().any(|arg| arg == "--screenshot")
            && args.iter().any(|arg| matches!(arg.as_str(), "--help" | "-h")))
    {
        println!("{}", usage());
        std::process::exit(0);
    }
    if let Some(request) = help_shot::parse(&args[1..]).unwrap_or_else(|error| cli_exit(2, error)) {
        std::process::exit(headless::run_help_shot(&request));
    }
    match window_command::parse(&args[1..]).unwrap_or_else(|error| cli_exit(2, &error)) {
        Some(window_command::Command::Only(tabs)) => {
            if instances::no_desktop() { cli_exit(2, window_command::NO_DESKTOP); }
            let tabs = window_command::resolve_tabs(tabs).unwrap_or_else(|(code, error)| cli_exit(code, &error));
            return run_window(Vec::new(), None, None, [1600.0, 960.0], Some(tabs));
        }
        Some(window_command::Command::List { envelope }) => {
            let data = instances::data_dir_override().unwrap_or_else(|error| cli_exit(2, &error));
            let dir = instances::registry_dir(data.as_deref());
            if let Err(error) = instances::write_list(dir.as_deref(), std::io::stdout().lock(), envelope) {
                cli_exit(1, &format!("뷰어 창 목록을 읽을 수 없어요. {error}"));
            }
            return Ok(());
        }
        Some(window_command::Command::Wait { pid, timeout }) => {
            let data = instances::data_dir_override().unwrap_or_else(|error| cli_exit(2, &error));
            let dir = instances::registry_dir(data.as_deref());
            let result = instances::write_wait(dir.as_deref(), pid, timeout, std::io::stdout().lock());
            match result {
                Ok(instances::Wait::Ready) => return Ok(()),
                Ok(instances::Wait::Failed) => cli_exit(1, "뷰어에서 파일을 읽지 못했거나 볼 구간이 촬영 밖이에요. 출력의 error를 확인해 주세요."),
                Ok(instances::Wait::Timeout) => cli_exit(1, "뷰어가 파일을 여는 동안 기다리는 시간이 지나갔어요."),
                Ok(instances::Wait::Missing) => cli_exit(2, "해당 PID의 뷰어 창을 찾을 수 없어요."),
                Err(error) => cli_exit(1, &format!("뷰어 창 목록을 읽을 수 없어요. {error}")),
            }
        }
        None => {}
    }
    if args.get(1).map(String::as_str) == Some("--verify-takm") {
        std::process::exit(tak_core::takm::verify::run(&args[2..], workspace::resolve_path));
    }
    if args.get(1).map(String::as_str) == Some("--list-comment-types") {
        if let Err((code, message)) = comment_types::run_list(&args[2..]) { cli_exit(code, &message); }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--convert-folder") {
        std::process::exit(tak_core::takm::convert_folder::run(&args[2..], workspace::resolve_path));
    }
    if args.get(1).map(String::as_str) == Some("--headless") && args.get(2).map(String::as_str) == Some("--export-c3d-batch") {
        std::process::exit(tak_core::c3d::command::run_batch(&args[3..], workspace::resolve_path));
    }
    if matches!(args.get(1).map(String::as_str), Some("--add-comments" | "--edit-comments" | "--delete-comments" | "--list-comments")) {
        let types = if matches!(args[1].as_str(), "--add-comments" | "--edit-comments") {
            let data = instances::data_dir_override().unwrap_or_else(|error| cli_exit(2, &error));
            let snapshot = comment_types::read(comment_types::path(data.as_deref()).as_deref());
            if let Some(message) = snapshot.message().filter(|_| snapshot.is_broken()) { eprintln!("{message}"); }
            snapshot.types
        } else {
            tak_core::comment_types::TypeList::default()
        };
        std::process::exit(comment_command::run_with_types(&args[1..], workspace::resolve_path, capture::local_iso_time, &types));
    }
    if args.get(1).map(String::as_str) == Some("--headless") && args.get(2).map(String::as_str) == Some("--save-c3d") {
        std::process::exit(tak_core::c3d::command::run_save(&args[3..], workspace::resolve_path));
    }
    if args.get(1).is_some_and(|a| a == "--watch-actions") {
        let opt = command::recording::parse(&args[2..], false).unwrap_or_else(|e| cli_exit(2, &e));
        return app::history::watch::window(opt.path, opt.choice, opt.links);
    }
    if args.get(1).is_some_and(|a| a == "--edit-recording") {
        std::process::exit(command::recording::run(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--read-actions") {
        std::process::exit(command::read_actions::run(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--remove-recording") {
        std::process::exit(command::remove_recording::run(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--summary") {
        std::process::exit(summary_command::run(&args[2..], workspace::resolve_path));
    }
    if args.get(1).map(String::as_str) == Some("--headless") && args.get(2).map(String::as_str) == Some("--export-c3d") {
        std::process::exit(tak_core::c3d::command::run(&args[3..], workspace::resolve_path));
    }
    if args.get(1).map(String::as_str) == Some("--biomech") {
        std::process::exit(biomech_command::run(&args[2..], workspace::resolve_path));
    }
    if args.get(1).map(String::as_str) == Some("--check") {
        std::process::exit(check_command::run(&args[2..]));
    }
    if let Err(error) = desktop_drop::take_preview(&mut args) { eprintln!("{error}"); std::process::exit(2); }
    if args.get(1).map(String::as_str)==Some("--dump-device-signal") {
        let result=device_filter::dump(&args[2..]);if let Err(error)=&result{eprintln!("{error}");}std::process::exit(if result.is_ok(){0}else{1});
    }
    if let Err(error)=graph_cells::take_probe(&mut args){eprintln!("{error}");std::process::exit(2);}
    match graph_cells::take_graph_probe(&mut args) {
        Ok(probe) => if let Some(probe) = probe { let _ = graph_cells::GRAPH_PROBE.set(probe); },
        Err(error) => cli_exit(2, &error),
    }
    if let Err(error)=device_filter::take_probe(&mut args){eprintln!("{error}");std::process::exit(2);}
    if let Err(error)=anatomy::driver::take_args(&mut args){cli_exit(2,&error);}
    if matches!(args.get(1).map(String::as_str), Some("--dump" | "--dump-fast")) {
        // WSL paths (/home/..., /mnt/c/...) -> Windows paths, like the other commands.
        // Without this, an output under /mnt/c/... was written via \\wsl.localhost\...\mnt\c and failed.
        let paths = args[2..].iter().map(|a| workspace::resolve_path(a).to_string_lossy().into_owned());
        let dump_args: Vec<String> = std::iter::once(args[1].clone()).chain(paths).collect();
        std::process::exit(tak_core::dump::run(&dump_args));
    }
    if args.get(1).map(String::as_str) == Some("--to-takm") {
        // `--to-takm <a.tak> … [--out-dir <dir>]`: TAK -> `.takm` (`tak_core::takm`, no window).
        let paths = args[2..].iter().map(|a| if a.starts_with("--") { a.clone() } else { workspace::resolve_path(a).to_string_lossy().into_owned() });
        let takm_args: Vec<String> = std::iter::once(args[1].clone()).chain(paths).collect();
        std::process::exit(tak_core::takm::run(&takm_args));
    }
    if args.iter().skip(1).find(|arg| *arg != "--headless").is_some_and(|arg| arg == "--ssh-test-progress") {
        if !args.iter().skip(1).any(|arg| arg == "--headless") {
            cli_exit(2, &format!("SSH 진행 상태 시험에는 --headless가 필요해요.\n{}", ssh_progress_probe::USAGE));
        }
        args.retain(|arg| arg != "--headless");
        std::process::exit(ssh_progress_probe::run(&args[2..]));
    }
    if args.iter().any(|a| a == "--ssh-workspace") {
        std::process::exit(ssh_probe::run_workspace(&args[1..]));
    }
    if args.iter().any(|a| matches!(a.as_str(), "--ssh-open" | "--ssh-list")) {
        std::process::exit(ssh_probe::run(&args[1..]));
    }
    take_ssh_demo(&mut args).unwrap_or_else(|error| cli_exit(2,error));
    let mut headless = args.iter().skip(1).any(|a| a == "--headless");
    if headless {
        args.retain(|a| a != "--headless");
    }
    // Before the gesture benches: they take cells of joint angles too.
    if let Err(error) = angle_display::take_command(&mut args) {
        cli_exit(2, error);
    }
    if let Some(gesture) = args.get(1).and_then(|a| command::headless::graph_gesture::Gesture::parse(a)) {
        std::process::exit(command::headless::graph_gesture::run(gesture, &args[2..]));
    }
    if let Err(error) = ui::explorer::progress_mark::take_demo(&mut args, headless) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    if let Err(error) = ui::explorer::menu::take_preview(&mut args, headless) {
        cli_exit(2, error);
    }
    if let Err(error) = com_display::take_command(&mut args) {
        cli_exit(2, error);
    }
    if let Err(error) = ui::graph::tracks::take_probe(&mut args) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    if args.iter().any(|a| a == "--bench-load") {
        let files = match bench_load::parse(&args[1..]) {
            Ok(files) => files.iter().map(|p| workspace::resolve_path(&p.to_string_lossy())).collect(),
            Err(error) => {
                eprintln!("{error}\n{}", bench_load::usage());
                std::process::exit(2);
            }
        };
        std::process::exit(bench_load::run(files));
    }
    if args.get(1).is_some_and(|a| a == "--bench-progress") {
        std::process::exit(take_progress::bench(&args[2..]));
    }
    if args.get(1).is_some_and(|a| a == "--bench-edit") {
        std::process::exit(app::edit_bench::run(&args[2..]));
    }
    if args.get(1).is_some_and(|a| a == "--action-log-demo") {
        let Some((take,out)) = demo_args(&args[2..]) else {
            cli_exit(2, "Use --action-log-demo TAKE OUT_DIR");
        };
        match app::history::action_log_demo::run(workspace::resolve_path(take), workspace::resolve_path(out)) {
            Ok(path) => println!("{}", path.display()),
            Err(error) => cli_exit(1, &error),
        }
        return Ok(());
    }
    if let Err(error) = pictures::c3d_sample::take(&mut args, headless) { cli_exit(2, &error); }
    if args.iter().any(|a| a == "--bench") {
        // `--bench [frames] <file.tak>…`: open speed and frame time, up to 4 files side by side
        // (`headless::bench`, never a window).
        // `--overlay <b.tak>` (may repeat): the n-th laid over the n-th view.
        let (overlays, mut args) = shot::take_overlays(&args);
        let folder = take_bench_options(&mut args).unwrap_or_else(|error| cli_exit(2,error));
        let record_actions = args.iter().any(|arg| arg == "--bench-record-actions");
        let (files, frames) = bench_inputs(&args[1..], overlays.len()).unwrap_or_else(|e| cli_exit(2,&e));
        std::process::exit(headless::bench(files, overlays, frames, [1600.0, 960.0], folder, record_actions));
    }
    if let Err(error) = app::edit::label_shot::take_probe(&mut args, headless) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    if let Err(error) = app::edit::scene_menu::take_probe(&mut args, headless) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    let tab_shot = app::layout::tab_shot::TabShot::take(&mut args, headless)
        .unwrap_or_else(|error| cli_exit(2, error));
    let no_desktop = !headless && instances::no_desktop();
    for flag in ["--shot-comment-types", "--shot-c3d-export"] {
        if args.iter().any(|a| a == flag) && !(args.iter().any(|a| a == "--screenshot") && (headless || no_desktop)) {
            cli_exit(2, &format!("{flag}는 --headless --screenshot과 함께 써 주세요."));
        }
    }
    if args.iter().any(|a| a == "--shot-marker-order")
        && (!headless || !args.iter().any(|a| a == "--screenshot"))
    {
        cli_exit(2, "--shot-marker-order는 --headless --screenshot과 함께 써 주세요.");
    }
    if args.iter().any(|a| a == "--settings-file")
        && (!headless || !args.iter().any(|a| a == "--screenshot") || args.iter().any(|a| a == "--capture"))
    {
        cli_exit(2, "--settings-file은 --headless --screenshot과 함께 써 주세요.");
    }
    if args.iter().any(|a| a == "--shot-update")
        && (!headless || !args.iter().any(|a| a == "--screenshot")
            || args.iter().any(|a| a == "--capture"))
    {
        cli_exit(2, "--shot-update는 --headless --screenshot과 함께 써 주세요.");
    }
    let capture = match capture::parse(&args[1..]) {
        Ok(c) => c,
        Err(e) if e.is_empty() => {
            println!("{}", usage());
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("capture: {e}\n\n{}", capture::USAGE);
            std::process::exit(2);
        }
    };
    let (auto, rest) = if capture.is_some() {
        (None, vec![])
    } else {
        shot::parse_command(&args[1..]).unwrap_or_else(|error| {
            eprintln!("{error}\n\n{}", shot_output::USAGE);
            std::process::exit(2);
        })
    };
    let initial: Vec<PathBuf> = match &capture {
        Some(c) => vec![c.tak.clone()],
        None => rest.iter().map(PathBuf::from).collect(),
    };
    if auto.as_ref().is_some_and(|shot| shot.pick_comment.is_some() || shot.edit_comment.is_some())
        && initial.iter().any(|path| tak_core::c3d::command::is_c3d(path)) {
        cli_exit(2, "C3D에서는 Comment를 선택하거나 편집할 수 없어요.");
    }
    if auto.as_ref().is_some_and(|shot| shot.output.overlay_picks)
        && (!headless || !(2..=views::MAX_VIEWS).contains(&initial.len()) || tab_shot.is_some()) {
        cli_exit(2, "--shot-overlay-picks는 --headless --screenshot에 파일을 2개부터 4개까지 넣어 써 주세요.");
    }
    if tab_shot.is_some() && (auto.is_none() || !(1..=MAX_OPEN_FILES).contains(&initial.len())
        || initial.iter().any(|p| !desktop_drop::supported(p))
        || auto.as_ref().is_some_and(|shot| !shot.overlays.is_empty())) {
        cli_exit(2, &format!("--shot-tabs에는 TAK, TAKM 또는 C3D 파일을 1개부터 {MAX_OPEN_FILES}개까지 넣어요. --overlay는 함께 쓸 수 없어요."));
    }
    if app::edit::label_shot::enabled() && (initial.len() != 1 || auto.is_none()) {
        eprintln!("--shot-label requires one local take and --screenshot");
        std::process::exit(2);
    }
    let size = capture.as_ref().map(|c| c.size)
        .or_else(|| auto.as_ref().and_then(|shot| shot.output.size))
        .unwrap_or([1600.0, 960.0]);
    let command_run = capture.is_some() || auto.is_some();
    if no_desktop {
        if !command_run {
            cli_exit(2, window_command::NO_DESKTOP);
        }
        eprintln!("화면이 없는 곳이라 --headless로 찍어요.");
        headless = true;
    }
    if headless {
        if capture.is_none() && auto.is_none() {
            eprintln!("--headless는 --capture나 --screenshot과 함께 써요.

{}\n{}", capture::USAGE, shot_output::USAGE);
            std::process::exit(2);
        }
        std::process::exit(headless::run(initial, auto, capture, size, tab_shot));
    }
    run_window(initial, auto, capture, size, None)
}

/// Usage of every command, one place (each new command adds its text here).
fn usage() -> String {
    let bench_load_usage = bench_load::usage();
    [
        "tak_viewer [file.tak|file.takm|file.c3d …]\ntak_viewer --help (-h)\ntak_viewer --version (-V)",
        "tak_viewer --commands [NAME ... | all]\n  JSON index, details by name (with or without dashes), or full catalogue with all.\nDevelopment only: --bench-prepare-pattern with --bench",
        "Anatomy diagnostic: tak_viewer --headless --anatomy-probe OUT [REFERENCE_DIR]",
        "Anatomy motion (macOS): tak_viewer --headless --anatomy-probe OUT motion WALK STATIC FIRST:LAST [--control=A=B] [--exchange=NAME:A=B]",
        "Anatomy window diagnostic: tak_viewer --anatomy-window OUT 1|4 off|solid|xray",
        capture::USAGE,
        shot_output::USAGE,
        "Headless label screenshot: tak_viewer --headless --screenshot out.png [--range A-B] --shot-label SOURCE=TARGET file.takm",
        "  With --range A-B use only A-B. Otherwise All is off. Label the whole Unlabeled track. Named tracks stop above 45 mm/frame or over 10 missing frames.",
        "  --shot-label =TARGET   Arm only. NAME=NAME confirms the same label.",
        "Headless view-tag menu: --shot-overlay-picks with --headless --screenshot and 2–4 local files",
        "Headless 3D marker menu: --shot-marker-menu menu|info|label with --select and --frame",
        help_shot::USAGE,
        "Headless layout tabs: --shot-tabs [N[:POINTS]] with --screenshot and 1–30 local TAK/TAKM/C3D files",
        "Headless Labeling link: --labeling-link with --select NAME",
        "Headless 3D selection: --select-visible or --select A,B[,C]",
        "Headless 3D camera: --scene-view perspective|front|back|left|right|top|bottom and --scene-follow",
        "Headless anatomy: --anatomy [--anatomy-static STATIC] [--anatomy-skeleton NAME_OR_UID]",
        "  --anatomy-panel --anatomy-layers muscles,bones,connective,head --anatomy-xray --anatomy-stretch",
        "  --anatomy-hide ID1,ID2 (omit _l or _r for both sides)",
        "  --anatomy-pick IDS --anatomy-search TEXT --anatomy-expand GROUP",
        "  --anatomy-joint REFERENCE,MOVING --anatomy-about --anatomy-view-menu",
        "Center of Mass for screenshot, capture or bench: --com\n  --com-auto-dir: GRAPH cell with auto dir on",
        "Saved progress benchmark: tak_viewer --bench-progress file.tak [file.takm …]",
        app::edit_bench::USAGE,
        "Headless Progress menu: --progress-menu NAME with --screenshot. Use --ssh-demo progress for fake SSH rows.",
        "Headless Explorer menu: --context-menu [workspace:|editors:|ssh:]ROW[,ROW…] with --headless --screenshot.",
        ssh_progress_probe::USAGE,
        "Workspace benchmark: tak_viewer --bench 600 file.tak --bench-workspace folder",
        "GRAPH screenshot or benchmark: --graph-layout channels|tracks|combined and --graph-zoom A-B",
        "Graph gestures:\n  tak_viewer --bench-value-zoom FRAMES FILE\n  tak_viewer --bench-time-zoom FRAMES FILE\n  tak_viewer --bench-pan FRAMES FILE\n  tak_viewer --bench-paging FRAMES FILE [--bench-window FRAMES] [--bench-play SPEED] [--bench-overlay FILE] [--bench-size WxH]",
        "Graph gesture options: choose Channels or Combined, then use --bench-select N, --bench-detached, --bench-trace, --bench-screenshot out.png",
        "Headless playback: --working-range A-B and --reverse-playing",
        "GRAPH cells, screenshot or benchmark: --graph-cells ROWSxCOLS:CELL,… --graph-list open --graph-enlarge N --graph-open shape|save|filter --combine N,N\n  Cells: sel[:xyz] marker:NAME[:xyz] com[:xyz] lhip lknee lankle rhip rknee rankle combined tracks plate:N[:LANE] plates[:LANE] cop[:N][:time|floor] ch:DEVICE:CHANNEL empty missing\n  --combine N,N: floor numbers of the force plates that plates and cop add up. cop:N and plate:N count plates from 0\n  --static FILE: the static for joint angles, instead of the one in the folder of the take",
        "GRAPH screenshot: --graph-fit-range, --graph-y-zoom N and --graph-lock NAME[,NAME…] with --graph-layout",
        "Headless drop preview: --drop-preview x,y <incoming files …> last, with --screenshot",
        BENCH_USAGE,
        &bench_load_usage,
        command::read_actions::USAGE,
        command::remove_recording::USAGE,
        command::recording::USAGE,
        "Action log demo: tak_viewer --action-log-demo TAKE OUT_DIR",
        "tak_viewer --dump-device-signal FILE DEVICE CHANNEL CHAIN OUT.json\nDevice screenshot or benchmark: --device-chain DEVICE=CHAIN (repeat) --device-open DEVICE --device-bypass\nDevice grid: --device-grid CxR --device-cells CELLS --device-list folded --device-fill DEVICE --channel-names NAMES --device-drag DEVICE:CELL --device-pane-size WxH",
        comment_types::LIST_USAGE,
        "Headless marker order screenshot: --shot-marker-order [PREFIX:]NAME[,NAME…] with --headless --screenshot and a take (prefix: menu, off or settings)",
        "Headless Settings screenshot: --shot-comment-types with --headless --screenshot",
        "Headless export window screenshot: --shot-c3d-export with --headless --screenshot and a take",
        pictures::c3d_sample::USAGE,
        tak_core::c3d::command::USAGE,
        tak_core::c3d::command::BATCH_USAGE,
        tak_core::takm::convert_folder::USAGE,
        tak_core::c3d::command::SAVE_USAGE,
        comment_command::USAGE,
        window_command::USAGE,
        tak_core::numbers_command::USAGE,
        command::settings::USAGE,
        command::types::USAGE,
        command::frames::USAGE,
        command::activity::USAGE,
        "  Anatomy display: --joint-bars --joint-bar-scale auto|100|200|400|800|1600 --emg-colors --emg-map MAP",
        command::update::USAGE,
        command::takes::USAGE,
        summary_command::USAGE,
        command::edit::USAGE,
        command::update_takm::USAGE,
        command::reconstruct::USAGE,
        command::ssh_edit::USAGE,
        biomech_command::USAGE,
        tak_core::takm::USAGE,
        tak_core::takm::verify::USAGE,
        check_command::USAGE,
        tak_core::dump::USAGE,
        "tak_viewer --headless --ssh-list ALIAS --ssh-path FOLDER [--ssh-platform linux|windows] [--ssh-python COMMAND]\ntak_viewer --headless --ssh-open ALIAS --ssh-path FILE --screenshot OUT.png [--ssh-platform linux|windows] [--ssh-python COMMAND] [--frame N] [--select A,B] [--plate N]\n  --ssh-timeline OUT.json   --ssh-milestone-shots NEW_DIR
  --ssh-cancel-after-ms N   --ssh-stall-cancel-after-ms N   --ssh-dump OUT.json\n  --ssh-markers-only   --ssh-comment TEXT   --ssh-label unlabel   --ssh-save\ntak_viewer --headless --ssh-workspace ALIAS --ssh-path FOLDER --screenshot OUT.png [--ssh-platform linux|windows] [--ssh-python COMMAND] [--ssh-workspace-expand]\nLocal SSH demo screenshot: --ssh-demo off|connecting|connected|markers_ready|lost|top_windows|top_linux|progress",
    ]
    .join("\n\n")
}

fn cli_exit(code: i32, message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(code);
}

fn personal_guard(root: Option<&std::path::Path>, options: &eframe::NativeOptions) -> Option<platform::FileLock> {
    // PID registration precedes this wait. Never change storage options on failure.
    if !options.persist_window { return None; }
    root.and_then(instances::shared_settings)
}

#[test]
fn personal_window_keeps_storage() {
    let root = tak_core::test_support::TempDir::new("window_guard");
    let path = root.join("app.ron");
    let options = eframe::NativeOptions { persistence_path: Some(path.clone()), persist_window: true, ..Default::default() };
    let start = std::time::Instant::now();
    let free = personal_guard(Some(&root), &options).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_millis(100));
    drop(free);
    let held = instances::exclusive(Some(&root)).unwrap();
    assert!(personal_guard(Some(&root), &options).is_none());
    assert!(options.persist_window && options.persistence_path.as_ref() == Some(&path));
    drop(held);
    std::fs::remove_file(root.join("maintenance.lock")).unwrap();
    std::fs::create_dir(root.join("maintenance.lock")).unwrap();
    assert!(personal_guard(Some(&root), &options).is_none());
    assert!(options.persist_window && options.persistence_path == Some(path));
}

fn run_window(
    initial: Vec<PathBuf>,
    auto: Option<shot::AutoShot>,
    capture: Option<capture::CapturePlan>,
    size: [f32; 2],
    startup: Option<Vec<window_command::StartupTab>>,
) -> eframe::Result<()> {
    let command_run = capture.is_some() || auto.is_some();
    let only = startup.is_some();
    let data = match instances::data_dir_override() {
        Ok(data) => Some(data),
        Err(error) if only || command_run => cli_exit(2, &error),
        Err(_) => None,
    };
    let types_path = data.as_ref().and_then(|dir| comment_types::path(dir.as_deref()));
    let (_settings_guard, registration) = if command_run {
        (None, None)
    } else {
        let dir = data.as_ref().and_then(|dir| instances::registry_dir(dir.as_deref()));
        instances::register(dir.as_deref(), only)
            .unwrap_or_else(|e| {
                let hint = if cfg!(windows) { " 설정 폴더(TAK_VIEWER_DATA_DIR)는 윈도우 드라이브에 두세요." } else { "" };
                cli_exit(1, &format!("설정 잠금이나 창 등록에 실패했어요. {e}{hint}"))
            })
    };
    let others_at_start = registration.as_ref().is_some_and(|r| r.others_alive());
    let min_size = auto.as_ref().and_then(|shot| shot.output.size)
        .map_or([900.0, 600.0], |[w, h]| [w.min(900.0), h.min(600.0)]);
    let command_result = command_run.then(|| std::rc::Rc::new(std::cell::Cell::new(None)));
    let app_result = command_result.clone();
    let mut options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(version::window_title(None))
            .with_inner_size(size)
            .with_min_inner_size(min_size)
            .with_drag_and_drop(true),
        persistence_path: if command_run && cfg!(target_os = "macos") {
            // None makes eframe load the normal app storage, including its saved window size.
            // Command windows already disable writes. Read an empty source for their geometry.
            Some(PathBuf::from("/dev/null"))
        } else if command_run {
            None
        } else if let Some(dir) = &data {
            dir.as_ref().map(|dir| dir.join("app.ron"))
        } else {
            // None selects personal storage. An empty path cannot read or create a file.
            Some(PathBuf::new())
        },
        persist_window: data.is_some() && !command_run && !only,
        #[cfg(windows)]
        event_loop_builder: Some(Box::new(app::install_keypad_message_hook)),
        #[cfg(windows)]
        hardware_acceleration: if cpu_graphics::pretend_none() {
            eframe::HardwareAcceleration::Off
        } else {
            eframe::HardwareAcceleration::Preferred
        },
        ..Default::default()
    };
    // Hold through eframe's final geometry and app flush, also without PID registration.
    let _personal_guard = if options.persist_window {
        let root = data.as_ref().and_then(|d| instances::storage_dir(d.as_deref()));
        personal_guard(root.as_deref(), &options)
    } else { None };
    let settings = app::TakViewerApp::prepare_settings_copy(&mut options);
    let opened = eframe::run_native(
        "tak_viewer",
        options,
        Box::new(move |cc| {
            let mut app = app::TakViewerApp::new(cc, initial, auto, capture, startup, settings);
            app.native_command_result = app_result;
            app.use_comment_types(types_path, &cc.egui_ctx, command_run);
            app.set_registration(registration, others_at_start);
            // WORKSPACE follows the disk in the user's window only; command runs
            // (`--screenshot`, `--capture`) never start the folder watcher.
            if !command_run {
                app.start_folder_watch();
            }
            if only {
                println!("{}", std::process::id());
            }
            Ok(Box::new(app))
        }),
    );
    #[cfg(windows)]
    if matches!(opened, Err(eframe::Error::OpenGL(_) | eframe::Error::Glutin(_) | eframe::Error::NoGlutinConfigs(..)))
        && !cpu_graphics::chosen()
    {
        match cpu_graphics::start_again() {
            Ok(code) => std::process::exit(code),
            Err(error) => eprintln!("CPU로 그리는 뷰어를 켤 수 없어요. {error}"),
        }
    }
    #[cfg(windows)]
    if let (Err(error), false) = (&opened, command_run || only) {
        // The program has no console of its own, so say it in a window.
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("TAK Viewer")
            .set_description(format!("이 컴퓨터에서 창을 그릴 수 없어요.\n{error}")).show();
    }
    opened?;
    if let Some(result) = command_result {
        match result.get() {
            Some(true) => {}
            Some(false) => std::process::exit(1),
            None => cli_exit(1, "그림 저장을 마치기 전에 창이 닫혔어요."),
        }
    }
    Ok(())
}
