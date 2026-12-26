//! `--shot-c3d-sample STATE`: the export window with the made-up folders of its draft, so that a
//! picture can lie beside Figma `1430:5794` and shows nobody's names. The window, its state and
//! its workers are the real ones; only the disk is a table.

use crate::model::c3d_export::{first_options, OpenTake};
use crate::model::folder_browser::{Browser, Group, Start};
use crate::storage::folder_reader::{Disk, Entry, Folder};
use crate::storage::workspace::RawEntry;
use crate::ui::{c3d_export, folder_browser};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State { One, Several, More, NotWritable, NotReadable, Empty, Hard, Search, NewFolder, StartList }

const STATES: [(&str, State); 10] = [("one", State::One), ("several", State::Several), ("more", State::More), ("not-writable", State::NotWritable),
    ("not-readable", State::NotReadable), ("empty", State::Empty), ("hard", State::Hard), ("search", State::Search), ("new-folder", State::NewFolder), ("start-list", State::StartList)];

static STATE: OnceLock<State> = OnceLock::new();

pub const USAGE: &str = "  --shot-c3d-sample STATE: the same window with made-up folders. States: one several more not-writable not-readable empty hard search new-folder start-list\n  --bench-c3d-export: with --bench, the window stays open while the file plays";

/// Take the two options out of `args`.
pub fn take(args: &mut Vec<String>, headless: bool) -> Result<(), String> {
    if let Some(i) = args.iter().position(|a| a == "--bench-c3d-export") {
        args.remove(i);
        let _ = STATE.set(State::Hard);
    }
    let Some(i) = args.iter().position(|a| a == "--shot-c3d-sample") else { return Ok(()) };
    if !headless || !args.iter().any(|a| a == "--screenshot") { return Err("--shot-c3d-sample는 --headless --screenshot과 함께 써 주세요.".into()); }
    let found = args.get(i + 1).and_then(|name| STATES.iter().find(|(known, _)| known == name));
    let Some((_, state)) = found else {
        return Err(format!("--shot-c3d-sample 뒤에 하나를 골라 써 주세요: {}", STATES.map(|(name, _)| name).join(", ")));
    };
    let _ = STATE.set(*state);
    args.drain(i..i + 2);
    Ok(())
}

pub fn window(ctx: &egui::Context) -> Option<c3d_export::Window> {
    let state = *STATE.get()?;
    // An opened list is caught fully drawn.
    ctx.style_mut(|style| style.animation_time = 0.0);
    let hard = state == State::Hard;
    let gait = if hard { "/hard/Gait" } else { "/sample/Gait" };
    let paths = |names: &[&str]| names.iter().map(|name| PathBuf::from(format!("{gait}{name}"))).collect::<Vec<_>>();
    let several = matches!(state, State::Several | State::More | State::Hard);
    let start = Start {
        workspace: [gait, "/sample/Balance", "/sample/Running"].map(|path| (PathBuf::from(path), path.rsplit('/').next().unwrap_or("").to_owned())).to_vec(),
        recent: if hard { paths(&["/Project_2026/Group_A/Session_03/Overground", "/Walk", "/Jump"]) } else { paths(&["/Walk", "/Jump", "/Walk/Day 1"]) },
        here: gait.into(),
        fallback: None,
        wanted: match (several, hard) {
            (false, _) => vec!["walk_01.c3d".into()],
            (true, false) => (1..=12).map(|k| format!("walk_{k:02}.c3d")).collect(),
            (true, true) => (1..=12).map(|k| format!("overground_walk_self_paced_speed_trial_{k:02}.c3d")).collect(),
        },
    };
    let mut browser = Browser::new(Arc::new(Table { closed: state == State::NotWritable }), ctx.clone(), start);
    if matches!(state, State::NotReadable | State::Empty) { browser.go(Some(Group::Workspace), format!("{gait}/Walk").into()); }
    let here = match state {
        State::NotReadable => "/sample/Running".into(),
        State::Empty => format!("{gait}/Static"),
        State::Hard => format!("{gait}/Project_2026/Group_A/Session_03/Overground"),
        _ => format!("{gait}/Walk"),
    };
    browser.go(Some(Group::Workspace), here.into());
    match state {
        State::Search => browser.search = "walk".into(),
        State::NewFolder => browser.start_draft(),
        State::More => ctx.memory_mut(|m| m.open_popup(c3d_export::more_list())),
        State::StartList => ctx.memory_mut(|m| m.open_popup(c3d_export::choice_list("Start Frame"))),
        _ => {}
    }
    let open = (!several).then_some(OpenTake { whole: (0, 1965), working: (0, 1965), rate: 100.0 });
    Some(c3d_export::Window::new(browser, first_options(), open))
}

/// Somebody is typing in the search box: each frame, as nothing else holds the focus in a picture.
pub fn keep_focus(ctx: &egui::Context) {
    if STATE.get() == Some(&State::Search) { ctx.memory_mut(|m| m.request_focus(folder_browser::search_box())); }
}

struct Table { closed: bool }

/// Folders by path: `name|day and time|size in 0.1 MB`. A folder has no size.
const FOLDERS: &[(&str, &[&str])] = &[
    ("/sample/Gait", &["Jump|18 16:40", "Static|18 09:20", "Walk|22 09:15"]),
    ("/sample/Gait/Walk", &["Day 1|20 14:05", "Day 2|21 10:30", "run_01.c3d|19 10:02|11", "run_02.c3d|19 10:06|13", "run_03.c3d|19 10:11|12",
        "run_04.c3d|19 10:15|12", "squat_01.c3d|19 11:02|8", "squat_02.c3d|19 11:06|9", "squat_03.c3d|19 11:09|8", "stairs_01.c3d|19 13:20|16",
        "stairs_02.c3d|19 13:27|15", "stairs_03.c3d|19 13:33|17", "turn_01.c3d|21 16:01|10", "turn_02.c3d|21 16:04|11", "turn_03.c3d|21 16:09|10",
        "walk_01.c3d|22 09:12|12", "walk_02.c3d|22 09:15|14"]),
    ("/sample/Gait/Walk/Day 1", &["walk_a_01.c3d|20 14:01|12", "walk_a_02.c3d|20 14:05|13", "walk_old_01.c3d|20 13:48|14"]),
    ("/sample/Gait/Walk/Day 2", &["walk_b_01.c3d|21 10:26|11", "walk_b_02.c3d|21 10:30|12", "walk_fast_01.c3d|21 10:05|9", "walk_fast_02.c3d|21 10:12|9",
        "walk_slow_01.c3d|21 09:33|18", "walk_slow_02.c3d|21 09:40|19"]),
    ("/sample/Gait/Static", &[]),
    ("/sample/Balance", &["Old|15 11:02"]),
    ("/hard/Gait", &["Project_2025_follow_up|18 16:40", "Project_2026|21 13:40"]),
    ("/hard/Gait/Project_2026", &["Group_A|21 13:40", "Group_B|21 13:41"]),
    ("/hard/Gait/Project_2026/Group_A", &["Session_01|19 09:00", "Session_02|20 09:00", "Session_03|21 13:40"]),
    ("/hard/Gait/Project_2026/Group_A/Session_03", &["Overground|21 13:40", "Treadmill|21 15:10"]),
];

impl Disk for Table {
    fn read(&self, dir: &Path, _: &AtomicBool) -> Result<Folder, String> {
        let entry = |name: &str, time: &str, size: Option<u64>| {
            let minutes = |time: &str| -> Option<u64> { Some((time[..2].parse::<u64>().ok()? * 24 + time[3..5].parse::<u64>().ok()?) * 60 + time[6..].parse::<u64>().ok()?) };
            let modified = minutes(time).map(|minutes| UNIX_EPOCH + Duration::from_secs(minutes * 60));
            Entry::new(dir, RawEntry { name: name.into(), is_dir: size.is_none(), size: size.unwrap_or(0) * 104_858, modified }, format!("2026-12-{time}"))
        };
        if dir.ends_with("Overground") {
            return Ok(Folder::new((1..=40u64).map(|k| {
                let minutes = 9 * 60 + 7 * k;
                entry(&format!("overground_walk_self_paced_speed_trial_{k:02}.c3d"), &format!("21 {:02}:{:02}", minutes / 60, minutes % 60), Some(11 + k % 5))
            }).collect(), false));
        }
        let (_, rows) = FOLDERS.iter().find(|(path, _)| Path::new(path) == dir).ok_or("이 폴더를 읽을 수 없어요. 다른 폴더를 골라 주세요.")?;
        Ok(Folder::new(rows.iter().map(|row| {
            let mut parts = row.split('|');
            let (name, time) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            entry(name, time, parts.next().and_then(|size| size.parse().ok()))
        }).collect(), false))
    }

    fn search(&self, dir: &Path, needle: &str, stop: &AtomicBool) -> Result<Folder, String> {
        crate::storage::folder_reader::search_below(dir, needle, stop, std::time::Instant::now() + Duration::from_secs(1), |dir| self.read(dir, stop))
    }

    fn refuses(&self, _: &Path) -> Option<String> {
        self.closed.then(|| "이 폴더에는 파일을 쓸 권한이 없어요. 다른 폴더를 골라 주세요.".into())
    }

    fn free_names(&self, dir: &Path, wanted: &[String]) -> Vec<String> {
        let taken = self.read(dir, &AtomicBool::new(false)).unwrap_or_default();
        wanted.iter().map(|name| if taken.entries.iter().any(|entry| entry.name == *name) { name.replace(".c3d", " (1).c3d") } else { name.clone() }).collect()
    }

    fn this_pc(&self) -> Vec<(PathBuf, String)> {
        ["Desktop", "Documents", "Downloads", "Data (D:)"].map(|name| (PathBuf::from(format!("/pc/{name}")), name.to_owned())).to_vec()
    }
}
