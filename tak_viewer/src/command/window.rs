//! Interactive launch arguments and startup view options.

use crate::model::camera::Camera;
use crate::model::views::{FitTo, View, MAX_OPEN_FILES, MAX_VIEWS, OVERLAY_LIMIT};
use crate::ui::scene::SceneOptions;
use crate::storage::workspace;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tak_core::{frame_ranges, tak, takm};

pub const USAGE: &str = "tak_viewer --only --span A-B|all [--frame N] [--select A,B] [--comments | --no-comments] [--pick-comment K] <file> [<file2> …] [--overlay FILE …]
tak_viewer --only [공통 옵션] [file …] [--overlay FILE …] --tab [--name 이름] [탭 옵션] <file> … [--overlay FILE …] [--tab …] (탭마다 기본 파일 최대 4개, 전체에서 서로 다른 파일 최대 30개)
tak_viewer --only --from <tabs.json>
  --span: 탭마다 꼭 써요. A-B는 그 프레임을 가까이 보여 줘요. all은 촬영 전체를 보여 줘요. 여는 방법은 --commands only로 보세요.
  --overlay FILE: 화면 순서대로 파일을 하나씩 얹어요. 한 번 더 쓰면 각 화면의 3번 파일이 돼요.
tak_viewer --list-windows [--envelope]
tak_viewer --list-windows --wait <pid> [--timeout 초]
tak_viewer --send PID [--state] [--id ID | --lookup ID]
tak_viewer --send PID [--id ID] [--tab id:ID] [--if-target ID] [--if-file ID] [--frame N]
tak_viewer --send PID [--if-window TOKEN] [--if-tab ID] [--tab N] [--view N] [--frame N] [--select A,B] [--range FIRST LAST | --clear-range]
tak_viewer --send PID [--open FILE | --next | --previous | --close | --exit] [--discard TOKEN]
tak_viewer --send PID [--edit EDITS.json | --save | --save-as FILE] [--dry-run]
tak_viewer --send PID [--undo | --redo]
tak_viewer --send PID [--id ID] [--picture OUT.png | --picture-view OUT.png] [--dry-run]
  Only --only windows. New PNG of the whole window or active 3D view with unsaved edits. Poll --lookup ID.
  For other panel crops use --screenshot on a saved file.
tak_viewer --send PID [--id ID] --export-c3d OUT.c3d [OPTIONS] FILE
tak_viewer --send PID [--id ID] --export-c3d-batch DIR [OPTIONS] FILE...
  Includes open edits. Use --lookup ID. Select by uid:HEX or name:TEXT.
tak_viewer --send PID [--list-settings | --set NAME=VALUE] [--discard TOKEN]
  --set plates=on|off, plate-light=on|off, force-arrow=on|off or plate-numbers=on|off (one per call)
  --set arrow-size=NUMBER|file or minimum-force=NUMBER|file (size 0..1000, minimum >=0, empty restores file)
tak_viewer --send PID --from actions.json";

pub const NO_DESKTOP: &str =
    "지금 실행한 곳은 Windows 0번 세션이에요. 화면이 없어 뷰어 창을 열 수 없어요.";

/// The frames a tab is opened to show.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(try_from = "String")]
pub enum Span {
    /// The whole take, without any of the span defaults.
    #[default]
    All,
    /// First and last frame, both counted.
    Frames(i64, i64),
}

impl TryFrom<String> for Span {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        if text == "all" {
            return Ok(Self::All);
        }
        match frame_ranges::parse_dashed(&text) {
            Some((first, last)) if first <= last => Ok(Self::Frames(first, last)),
            Some(_) => Err(format!("--span은 앞 프레임부터 써 주세요. {text}")),
            None => Err(format!("--span 뒤에 A-B나 all을 써 주세요. {text}")),
        }
    }
}

/// Defaults of a tab opened on a span, and of the window around it.
const SPAN_MARGIN: i64 = 100;
const SPAN_SPEED: f64 = 0.5;

#[derive(Clone, Debug, Default)]
pub struct StartupView {
    pub span: Span,
    pub frame: Option<i64>,
    pub select: Option<String>,
    pub comments: bool,
    pub pick_comment: Option<u64>,
}

impl StartupView {
    /// Does this tab show a part of the take?
    pub fn narrows(&self) -> bool {
        self.span != Span::All
    }

    /// The scene switches belong to the whole window: one span tab sets them for every tab.
    pub fn set_scene(&self, scene: &mut SceneOptions) {
        if self.narrows() {
            scene.names = false;
            scene.sticks = true;
            scene.history = false;
            scene.anatomy = false;
            scene.measurements = false;
        }
    }

    /// The frames GRAPH and playback take for a span, None for the whole take.
    /// Err: the span is not inside the take, and the view shows the whole take.
    pub fn apply(&self, view: &mut View, now: f64) -> Result<Option<(i64, i64)>, String> {
        let picked = self
            .pick_comment
            .filter(|id| view.comments.list.get(*id).is_some());
        if let Some(id) = picked {
            view.goto_comment(id, now);
        }
        let (first, last) = (view.pb.first, view.pb.last);
        let inside = |(a, b): &(i64, i64)| first <= *a && *b <= last;
        let asked = match self.span {
            Span::All => None,
            Span::Frames(a, b) => Some((a, b)),
        };
        let span = asked.filter(inside);
        if let Some(frame) = self.frame.or(span.map(|(a, b)| a + (b - a) / 2)) {
            if !(view.pb.first..=view.pb.last).contains(&frame) {
                eprintln!("--frame {frame}: {}~{} 안에서 골라 주세요.", view.pb.first, view.pb.last);
            }
            view.pb.set_frame(frame, now);
        }
        select_markers(view, self.select.as_deref());
        // Explicit markers override the Comment's markers and keep its row selected.
        if let Some(id) = picked {
            view.picked = Some(id);
            view.comment_selection.single(id);
        }
        let Some((a, b)) = asked else { return Ok(None) };
        if span.is_none() {
            return Err(format!("--span {a}-{b} 구간이 촬영 밖이에요. 이 촬영은 {first}~{last}프레임이에요. 촬영 전체를 보여 주고 있어요. 구간을 고쳐 다시 열어 주세요."));
        }
        view.pb.pause();
        view.pb.set_speed(SPAN_SPEED, now);
        view.set_range(a, b);
        // A remembered camera can follow a marker or look along an axis.
        view.cam = Camera::default();
        view.request_fit(FitTo::Segment);
        Ok(Some(frame_ranges::ordered_range(a.saturating_sub(SPAN_MARGIN), b.saturating_add(SPAN_MARGIN), first, last)))
    }
}

/// Use the same multi-selection order for window launches and screenshots.
pub fn select_markers(view: &mut View, names: Option<&str>) {
    let Some(names) = names else { return };
    let picks = view.named_picks(names);
    if picks.is_empty() && view.pick_warning {
        view.clear_selection();
        view.labels.linked_pick = Default::default();
    }
    for (n, index) in picks.into_iter().enumerate() {
        view.select(index, n != 0);
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabSpec {
    name: Option<String>,
    files: Vec<PathBuf>,
    #[serde(default)]
    overlays: Vec<PathBuf>,
    /// Required. Optional here so that the refusal can say what to write.
    span: Option<Span>,
    frame: Option<i64>,
    select: Option<String>,
    comments: Option<bool>,
    pick_comment: Option<u64>,
}

#[derive(Debug)]
pub struct StartupFile {
    pub path: PathBuf,
    pub identity: PathBuf,
}

#[derive(Debug)]
pub struct StartupTab {
    pub name: String,
    pub files: Vec<StartupFile>,
    pub overlays: Vec<StartupFile>,
    pub options: StartupView,
}

/// One overlay per view in each pass, starting at file slot 2.
pub fn overlay_slots(views: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..OVERLAY_LIMIT).flat_map(move |index| (0..views).map(move |view| (view, index)))
}

pub enum Command {
    Only(Vec<TabSpec>),
    List {
        envelope: bool,
    },
    Wait { pid: u32, timeout: Duration },
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Command) = |action| match action {
    Command::Only { .. } | Command::List { .. } | Command::Wait { .. } => (),
};

pub fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(None);
    };
    match first.as_str() {
        "--list-windows" => parse_list(rest).map(Some),
        "--only" => parse_tabs(rest).map(|tabs| Some(Command::Only(tabs))),
        _ => Ok(None),
    }
}

fn parse_list(rest: &[String]) -> Result<Command, String> {
    match rest {
        [] => return Ok(Command::List { envelope: false }),
        [flag] if flag == "--envelope" => return Ok(Command::List { envelope: true }),
        _ => {}
    }
    let (pid, timeout) = match rest {
        [wait, pid] if wait == "--wait" => (pid, 120),
        [wait, pid, flag, seconds] if wait == "--wait" && flag == "--timeout" => {
            let timeout = seconds
                .parse()
                .map_err(|_| "--timeout 뒤에 초를 정수로 써 주세요.")?;
            (pid, timeout)
        }
        _ => {
            return Err("--list-windows 뒤에는 --envelope 또는 --wait <pid> [--timeout 초]만 쓸 수 있어요.".into())
        }
    };
    let pid = pid
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid != 0)
        .ok_or("--wait 뒤에 0보다 큰 뷰어 PID를 써 주세요.")?;
    Ok(Command::Wait {
        pid,
        timeout: Duration::from_secs(timeout),
    })
}

fn parse_tabs(rest: &[String]) -> Result<Vec<TabSpec>, String> {
    if rest.iter().any(|arg| arg == "--from") {
        return match rest {
            [flag, path] if flag == "--from" && !path.is_empty() && !path.starts_with('-') => {
                read_tabs(&workspace::resolve_path(path))
            }
            _ => Err("--only --from 뒤에는 탭 목록 JSON 파일 하나만 써 주세요.".into()),
        };
    }

    let mut defaults = TabSpec::default();
    let mut groups = Vec::new();
    let mut args = rest.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("{arg} 뒤에 값을 써 주세요."))
        };
        if arg == "--tab" {
            groups.push(TabSpec::default());
            continue;
        }
        let named_group = !groups.is_empty();
        let tab = groups.last_mut().unwrap_or(&mut defaults);
        match arg {
            "--name" if named_group && tab.name.is_none() => tab.name = Some(value()?.into()),
            "--overlay" => tab.overlays.push(value()?.into()),
            "--frame" => {
                tab.frame = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--frame 뒤에 프레임 번호를 써 주세요.")?,
                );
            }
            "--span" => tab.span = Some(Span::try_from(value()?.to_owned())?),
            "--select" => {
                let names = value()?;
                validate_selection(names)?;
                tab.select = Some(names.into());
            }
            "--comments" => tab.comments = Some(true),
            "--no-comments" => tab.comments = Some(false),
            "--pick-comment" => {
                tab.pick_comment = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--pick-comment 뒤에 Comment 번호를 써 주세요.")?,
                );
            }
            flag if flag.starts_with('-') => {
                return Err(format!("--only에서 쓸 수 없는 옵션이에요. {flag}"));
            }
            file => tab.files.push(PathBuf::from(file)),
        }
    }

    for group in &mut groups {
        group.span = group.span.or(defaults.span);
        group.frame = group.frame.or(defaults.frame);
        group.select = group.select.take().or_else(|| defaults.select.clone());
        group.comments = group.comments.or(defaults.comments);
        group.pick_comment = group.pick_comment.or(defaults.pick_comment);
    }
    if !defaults.files.is_empty() || !defaults.overlays.is_empty() || groups.is_empty() {
        groups.insert(0, defaults);
    }
    validate_tabs(groups)
}

fn read_tabs(path: &Path) -> Result<Vec<TabSpec>, String> {
    let read_error = |err: &dyn std::fmt::Display| {
        format!("탭 목록을 읽을 수 없어요. {} ({err})", path.display())
    };
    let bytes = std::fs::read(path).map_err(|err| read_error(&err))?;
    let mut tabs = validate_tabs(serde_json::from_slice(&bytes).map_err(|err| read_error(&err))?)?;
    let folder = path.parent().unwrap_or_else(|| Path::new(""));
    for tab in &mut tabs {
        for file in tab.files.iter_mut().chain(&mut tab.overlays) {
            *file = workspace::resolve_path(&file.to_string_lossy());
            // On Windows a fully qualified drive/UNC path is left intact by join.
            *file = folder.join(&*file);
        }
    }
    Ok(tabs)
}

fn validate_selection(names: &str) -> Result<(), String> {
    if names.split(',').any(|n| n.trim().is_empty()) {
        return Err("--select 뒤에 마커 이름을 쉼표로 나눠 써 주세요.".into());
    }
    Ok(())
}

fn validate_tabs(mut tabs: Vec<TabSpec>) -> Result<Vec<TabSpec>, String> {
    if tabs.is_empty() {
        return Err("열 탭을 하나 이상 써 주세요.".into());
    }
    let mut names = HashSet::new();
    for tab in &tabs {
        if let Some(name) = &tab.name {
            if name.trim().is_empty() {
                return Err("탭 이름을 써 주세요.".into());
            }
            if !names.insert(name.clone()) {
                return Err(format!("같은 탭 이름을 두 번 쓸 수 없어요. {name}"));
            }
        }
        if tab.files.is_empty() && !tab.overlays.is_empty() {
            return Err("파일을 얹으려면 같은 탭에 기본 파일을 먼저 써 주세요.".into());
        }
        if !(1..=MAX_VIEWS).contains(&tab.files.len()) {
            return Err(format!(
                "한 탭에는 파일을 1개부터 {MAX_VIEWS}개까지 써 주세요."
            ));
        }
        if tab.overlays.len() > tab.files.len() * OVERLAY_LIMIT {
            return Err("한 화면에 파일을 두 개까지만 얹을 수 있어요.".into());
        }
        if let Some(select) = &tab.select {
            validate_selection(select)?;
        }
        if tab.pick_comment.is_some() && tab.files.iter().any(|p| tak_core::c3d::command::is_c3d(p)) {
            return Err("C3D에는 선택할 Comment가 없어요. 같은 촬영의 TAKM을 열어 주세요.".into());
        }
        for file in tab.files.iter().chain(&tab.overlays) {
            let file_text = file.to_string_lossy();
            let path = Path::new(file_text.trim().trim_matches(['"', '\'']).trim());
            if !tak::is_take_path(path) && !takm::is_takm_path(path) && !tak_core::c3d::command::is_c3d(path) {
                return Err(format!(
                    ".tak, .takm 또는 .c3d 파일을 써 주세요. {}",
                    file.display()
                ));
            }
        }
    }
    let mut number = 1;
    for tab in &mut tabs {
        if tab.name.is_none() {
            loop {
                let name = format!("tab{number}");
                number += 1;
                if names.insert(name.clone()) {
                    tab.name = Some(name);
                    break;
                }
            }
        }
    }
    if let Some(tab) = tabs.iter().find(|tab| tab.span.is_none()) {
        return Err(format!(
            "{} 탭에 볼 구간이 없어요. 볼 프레임을 --span A-B로 써 주세요. 촬영 전체를 봐야 하면 --span all을 써 주세요. 탭 목록 파일에서는 \"span\":\"A-B\"예요. 여는 방법은 tak_viewer --commands only에 있어요.",
            tab.name.as_deref().unwrap_or_default()
        ));
    }
    Ok(tabs)
}

/// Resolve all paths and enforce the app-wide cap before creating a window.
pub fn resolve_tabs(tabs: Vec<TabSpec>) -> Result<Vec<StartupTab>, (i32, String)> {
    let mut distinct = HashSet::new();
    tabs.into_iter()
        .map(|tab| {
            let mut resolve = |path: &Path, primary: bool| {
                let path = workspace::resolve_path(&path.to_string_lossy());
                let path = std::path::absolute(&path).map_err(|err| {
                    (1, format!("파일 경로를 확인할 수 없어요. {} ({err})", path.display()))
                })?;
                if primary && !path.is_file() {
                    return Err((1, format!("파일을 찾을 수 없어요. {}", path.display())));
                }
                let identity = match takm::canonical_target(&path) {
                    Ok(identity) => identity,
                    // Let the background reader report an inaccessible overlay in its slot.
                    Err(_) if !primary => path.clone(),
                    Err(err) => return Err((
                        1,
                        format!("파일 경로를 확인할 수 없어요. {} ({err})", path.display()),
                    )),
                };
                distinct.insert(identity.clone());
                if distinct.len() > MAX_OPEN_FILES {
                    return Err((
                        2,
                        format!("서로 다른 파일은 전체에서 {MAX_OPEN_FILES}개까지 열 수 있어요."),
                    ));
                }
                Ok(StartupFile { path, identity })
            };
            let files: Vec<_> = tab.files.iter().map(|path| resolve(path, true)).collect::<Result<_, _>>()?;
            let overlays: Vec<_> = tab.overlays.iter().map(|path| resolve(path, false)).collect::<Result<_, _>>()?;
            let mut sources: Vec<_> = files.iter().map(|file| HashSet::from([&file.identity])).collect();
            for ((view, _), overlay) in overlay_slots(files.len()).zip(&overlays) {
                if !sources[view].insert(&overlay.identity) {
                    return Err((2, format!("같은 화면에 같은 파일을 두 번 열 수 없어요. {}", overlay.path.display())));
                }
            }
            Ok(StartupTab {
                name: tab.name.expect("validated tab has a name"),
                files,
                overlays,
                options: StartupView {
                    span: tab.span.unwrap_or_default(),
                    frame: tab.frame,
                    select: tab.select,
                    comments: tab.comments.unwrap_or_default(),
                    pick_comment: tab.pick_comment,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
