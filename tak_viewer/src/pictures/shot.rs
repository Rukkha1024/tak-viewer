//! Verification helper: `tak_viewer --screenshot out.png [--frame N] [--select NAME]
//! [--plate N|NAME] [--range A-B] file.tak` renders one frame, saves the window as PNG and exits.
//! `--plate` chooses a force plate (by name, else by number from 0), so
//! its graph floats over the 3D (the lanes of the first choice, Fx · Fy · Fz). `--frame` /
//! `--select` / `--plate` apply to every view. `--range <a>-<b>` picks that frame range in every
//! view's playback bar (band strip), so a range can be checked without a window.
//! `--menu-capture` first runs the menu "화면 캡처 저장" and shoots the window when it is done.
//! `--comments` brings the COMMENTS pane to the front (opens it next to the selected marker when
//! it is closed) before the shot (v0.17.0). Commands only, for pictures (v0.17.1):
//! `--edit-tools` brings Edit Tools forward; `--edit-pattern` selects Pattern Based for the shot;
//! `--edit-split` and `--edit-bottom` arrange it
//! below Labeling or above the graph for screenshots of the other two layouts.
//! `--pick-comment <id>` selects that comment in every view (as a click on its band block, or
//! since v0.27.3 a double click on the `#` of its row: its first frame and markers; `--frame`
//! still wins), `--edit-comment <id>[:markers|frames|comment|type]`
//! also shows the edit of that cell (markers when not said). A command run writes nothing, so
//! that edit can only be looked at. `--type-strip <id>` (v0.18.0) shows the type strip of that
//! comment next to the `Comment` button, as right after it was made (looked at only, too).
//! `--select A,B,C` (v0.27.0, commands only): several markers selected, as Ctrl+click one after
//! another (the last one found is the primary), for pictures of the graph of several markers.
//! `--hover <NAME>` (v0.29.0, commands only): every view's marker graph drawn as if the mouse were on
//! that marker's curve (its own file's) in the Y lane, a little right of the current-frame line:
//! the curve thick and the name next to the pointer, for pictures of the hover without a mouse.
//! (`--capture` pictures have no graph, so it has no `--hover`.)

use std::path::{Path, PathBuf};
use crate::model::camera::Preset;
use crate::ui::comment_list::Field;
use tak_core::frame_ranges::parse_dashed;
use tak_core::view_data::PlateView;
use crate::ui::scene::SceneOptions;

/// Explicit overrides only. Leave unspecified settings from a settings copy alone.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PlateChange {
    Show(bool), Light(bool), Arrow(bool), Numbers(bool),
    Size(Option<f32>), Minimum(Option<f32>),
}

impl PlateChange {
    pub(crate) const SWITCHES: [&'static str; 4] = ["plates", "plate-light", "force-arrow", "plate-numbers"];
    pub(crate) fn matches(key: &str) -> bool {
        Self::SWITCHES.contains(&key) || matches!(key, "arrow-size" | "minimum-force")
    }

    pub(crate) fn parse(key: &str, value: &str) -> Result<Self, String> {
        let flag = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("{key}에는 on 또는 off를 써 주세요.")),
        };
        let number = || SceneOptions::parse_plate_value(if value == "file" { "" } else { value }, key == "arrow-size");
        Ok(match key {
            "plates" => Self::Show(flag()?),
            "plate-light" => Self::Light(flag()?),
            "force-arrow" => Self::Arrow(flag()?),
            "plate-numbers" => Self::Numbers(flag()?),
            "arrow-size" => Self::Size(number()?),
            "minimum-force" => Self::Minimum(number()?),
            _ => return Err(format!("알 수 없는 항목이에요. {key}")),
        })
    }

    pub(crate) fn apply(self, scene: &mut SceneOptions) {
        match self {
            Self::Show(v) => scene.plates = v,
            Self::Light(v) => scene.plate_light = v,
            Self::Arrow(v) => scene.force_arrow = v,
            Self::Numbers(v) => scene.plate_numbers = v,
            Self::Size(v) => scene.arrow_size = v,
            Self::Minimum(v) => scene.minimum_force = v,
        }
    }
}

/// `--edit-comment` value: `<id>` (markers) or `<id>:markers|frames|comment`.
pub fn parse_edit(s: &str) -> Option<(u64, Field)> {
    let (id, cell) = s.split_once(':').unwrap_or((s, "markers"));
    let field = match cell {
        "markers" => Field::Markers,
        "frames" => Field::Frames,
        "comment" => Field::Text,
        "type" => Field::Type,
        _ => return None,
    };
    Some((id.trim().parse().ok()?, field))
}

#[derive(Clone, Debug)]
pub struct AutoShot {
    pub out: PathBuf,
    pub output: crate::pictures::shot_output::Options,
    pub frame: Option<i64>,
    pub select: Option<ShotSelection>,
    /// `--plate`: plate name or number (from 0).
    pub plate: Option<String>,
    /// `--range <a>-<b>`: frame range for every view (ordered and clamped when applied).
    pub range: Option<(i64, i64)>,
    pub working_range: Option<(i64, i64)>,
    pub reverse_playing: bool,
    pub menu_capture: bool,
    pub edit_tools: bool,
    pub edit_pattern: bool,
    pub edit_layout: u8,
    pub labeling_link: bool,
    /// `--comments`: the COMMENTS pane in front.
    pub comments: bool,
    /// `--pick-comment <id>`: that comment selected in every view.
    pub pick_comment: Option<u64>,
    /// `--edit-comment <id>[:cell]`: that comment selected and the edit of that cell shown.
    pub edit_comment: Option<(u64, Field)>,
    pub comment_types: bool,
    /// `--shot-c3d-export`: the export window of the active file open.
    pub c3d_export: bool,
    /// `--type-strip <id>`: the type strip shown for that comment of the active view,
    /// as right after it was made (a command run writes nothing, so it is only looked at).
    pub type_strip: Option<u64>,
    /// `--overlay <b.tak>` (may repeat): the n-th file laid over the n-th view.
    pub overlays: Vec<PathBuf>,
    /// `--hide 1|2` (may repeat): in views with a file laid over them, that file's markers hidden
    /// (1 = the view's own file, 2 = the laid-over one); stored from 0.
    pub hide: Vec<usize>,
    /// `--hover <NAME>` (v0.29.0): the marker graph drawn as if the mouse were on that graphed
    /// marker's curve (`ui::graph::lanes::LaneCache::hover_at`).
    pub hover: Option<String>,
    pub scene_view: Option<Preset>,
    pub scene_follow: bool,
    pub stage: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShotSelection {
    /// `--select`: a marker name, or several separated by commas.
    Names(String),
    /// `--select-visible`: the same marker set that 3D Ctrl+A selects.
    Visible,
}

/// `--overlay <file>` pairs taken out of `args` (for `--screenshot` and `--bench`):
/// the files, in order, and what is left.
pub fn take_overlays(args: &[String]) -> (Vec<PathBuf>, Vec<String>) {
    let (mut files, mut rest) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--overlay" && i + 1 < args.len() {
            files.push(PathBuf::from(&args[i + 1]));
            i += 2;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    (files, rest)
}

/// The plate `--plate` asks for: a plate with that name, else the plate with that number
/// (from 0).
pub fn find_plate(plates: &[PlateView], want: &str) -> Option<usize> {
    plates.iter().position(|p| p.name == want).or_else(|| want.parse::<usize>().ok().filter(|&k| k < plates.len()))
}

pub const OUTPUT_PATH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--screenshot", optional: false, replace: true,
};

/// Parse screenshot output options and the existing frame/layout options.
pub fn parse_command(args: &[String]) -> Result<(Option<AutoShot>, Vec<String>), String> {
    let (output, args) = crate::pictures::shot_output::parse(args)?;
    let (mut shot, rest) = parse(&args);
    if let Some(shot) = &mut shot {
        shot.output = output;
    }
    Ok((shot, rest))
}

/// Parse frame/layout options. Warn and drop a bad `--range`.
pub fn parse(args: &[String]) -> (Option<AutoShot>, Vec<String>) {
    let (overlays, args) = take_overlays(args);
    let args = args.as_slice();
    let mut hide = Vec::new();
    let mut shot: Option<AutoShot> = None;
    let mut frame = None;
    let mut select = None;
    let mut plate = None;
    let mut range = None;
    let mut working_range = None;
    let mut reverse_playing = false;
    let mut menu_capture = false;
    let mut edit_tools = false;
    let mut edit_pattern = false;
    let mut edit_layout = 0;
    let mut labeling_link = false;
    let mut comments = false;
    let mut pick_comment = None;
    let mut edit_comment = None;
    let mut type_strip = None;
    let mut comment_types = false;
    let mut c3d_export = false;
    let mut hover = None;
    let mut scene_view = None;
    let mut scene_follow = false;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            key if key == OUTPUT_PATH.flag && i + 1 < args.len() => {
                shot = Some(AutoShot {
                    out: crate::storage::workspace::resolve_path(&args[i + 1]),
                    output: Default::default(),
                    frame: None,
                    select: None,
                    plate: None,
                    range: None,
                    working_range: None,
                    reverse_playing: false,
                    menu_capture: false,
                    edit_tools: false,
                    edit_pattern: false,
                    edit_layout: 0,
                    labeling_link: false,
                    comments: false,
                    pick_comment: None,
                    edit_comment: None,
                    comment_types: false,
                    c3d_export: false,
                    type_strip: None,
                    overlays: Vec::new(),
                    hide: Vec::new(),
                    hover: None,
                    scene_view: None,
                    scene_follow: false,
                    stage: 0,
                });
                i += 2;
            }
            "--hide" if i + 1 < args.len() => {
                match args[i + 1].trim() {
                    "1" => hide.push(0),
                    "2" => hide.push(1),
                    "3" => hide.push(2),
                    other => eprintln!("--hide: '{other}' is not 1, 2 or 3"),
                }
                i += 2;
            }
            "--frame" if i + 1 < args.len() => {
                frame = args[i + 1].parse().ok();
                i += 2;
            }
            "--hover" if i + 1 < args.len() => {
                hover = Some(args[i + 1].trim().to_owned());
                i += 2;
            }
            "--scene-view" if i + 1 < args.len() => {
                scene_view = Preset::parse(&args[i + 1]);
                if scene_view.is_none() {
                    eprintln!("--scene-view: '{}'은 보는 방향에 없어요.", args[i + 1]);
                }
                i += 2;
            }
            "--scene-follow" => {
                scene_follow = true;
                i += 1;
            }
            "--select" if i + 1 < args.len() => {
                select = Some(ShotSelection::Names(args[i + 1].clone()));
                i += 2;
            }
            "--select-visible" => {
                select = Some(ShotSelection::Visible);
                i += 1;
            }
            "--plate" if i + 1 < args.len() => {
                plate = Some(args[i + 1].clone());
                i += 2;
            }
            "--range" if i + 1 < args.len() => {
                range = parse_dashed(&args[i + 1]);
                if range.is_none() {
                    eprintln!("--range: '{}' is not <a>-<b> (e.g. 300-900); no range", args[i + 1]);
                }
                i += 2;
            }
            "--working-range" if i + 1 < args.len() => {
                working_range = parse_dashed(&args[i + 1]);
                if working_range.is_none() {
                    eprintln!("--working-range: '{}' is not <a>-<b> (e.g. 300-900)", args[i + 1]);
                }
                i += 2;
            }
            "--reverse-playing" => {
                reverse_playing = true;
                i += 1;
            }
            "--menu-capture" => {
                menu_capture = true;
                i += 1;
            }
            "--comments" => {
                comments = true;
                i += 1;
            }
            "--edit-tools" => {
                edit_tools = true;
                i += 1;
            }
            "--labeling-link" => {
                labeling_link = true;
                i += 1;
            }
            "--edit-pattern" => {
                edit_tools = true;
                edit_pattern = true;
                i += 1;
            }
            "--edit-split" => {
                edit_layout = 2;
                i += 1;
            }
            "--edit-bottom" => {
                edit_layout = 3;
                i += 1;
            }
            "--pick-comment" if i + 1 < args.len() => {
                pick_comment = args[i + 1].trim().parse().ok();
                if pick_comment.is_none() {
                    eprintln!("--pick-comment: '{}' is not a comment ID", args[i + 1]);
                }
                i += 2;
            }
            "--shot-comment-types" => { comment_types = true; i += 1; }
            "--shot-c3d-export" => { c3d_export = true; i += 1; }
            "--edit-comment" if i + 1 < args.len() => {
                edit_comment = parse_edit(&args[i + 1]);
                if edit_comment.is_none() {
                    eprintln!("--edit-comment: '{}' is not <id>[:markers|frames|comment|type]", args[i + 1]);
                }
                i += 2;
            }
            "--type-strip" if i + 1 < args.len() => {
                type_strip = args[i + 1].trim().parse().ok();
                if type_strip.is_none() {
                    eprintln!("--type-strip: '{}' is not a comment ID", args[i + 1]);
                }
                i += 2;
            }
            _ => {
                rest.push(args[i].clone());
                i += 1;
            }
        }
    }
    if let Some(s) = shot.as_mut() {
        s.frame = frame;
        s.select = select;
        s.plate = plate;
        s.range = range;
        s.working_range = working_range;
        s.reverse_playing = reverse_playing;
        s.menu_capture = menu_capture;
        s.edit_tools = edit_tools;
        s.edit_pattern = edit_pattern;
        s.edit_layout = edit_layout;
        s.labeling_link = labeling_link;
        s.comments = comments;
        s.pick_comment = edit_comment.map(|e| e.0).or(pick_comment);
        s.edit_comment = edit_comment;
        s.comment_types = comment_types;
        s.c3d_export = c3d_export;
        s.type_strip = type_strip;
        s.overlays = overlays;
        s.hide = hide;
        s.hover = hover;
        s.scene_view = scene_view;
        s.scene_follow = scene_follow;
    }
    (shot, rest)
}

/// Save an RGBA picture, compressed. Same writer as crops and captures.
pub fn save_png(path: &Path, width: usize, height: usize, rgba: &[u8]) -> std::io::Result<()> {
    super::capture::write_png(path, [width, height], png::ColorType::Rgba, rgba)
}

/// Optional review picture of a 440 × 900 side pane, `name` inside `TAK_W2_2D_SNAPSHOT_DIR`. Writes nothing when that is unset.
#[cfg(test)]
pub(crate) fn save_pane_snapshot(ctx: &eframe::egui::Context, output: eframe::egui::FullOutput, name: &str) {
    let Some(dir) = std::env::var_os("TAK_W2_2D_SNAPSHOT_DIR") else { return };
    let mut textures = super::soft_render::Textures::default();
    textures.set(&output.textures_delta);
    let prims = ctx.tessellate(output.shapes, output.pixels_per_point);
    let image = super::soft_render::paint(&prims, &textures, [440, 900], output.pixels_per_point, eframe::egui::Color32::BLACK);
    save_png(&PathBuf::from(dir).join(name), 440, 900, &super::pixels::rgba_bytes(&image)).unwrap_or_else(|e| panic!("{name}: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points and file parts: `shot_output::tests::full_and_cropped_pictures_read_back_every_byte`.
    #[test]
    fn a_screenshot_is_saved_compressed() {
        let temp = tak_core::test_support::TempDir::new("shot_compressed");
        let path = temp.join("picture.png");
        let rgba = [30, 30, 30, 255].repeat(400 * 300);
        save_png(&path, 400, 300, &rgba).unwrap();
        let size = std::fs::metadata(&path).unwrap().len() as usize;
        assert!(size < rgba.len() / 20, "{size} of {} bytes", rgba.len());
        crate::pictures::shot_output::verify_png(&path, [400, 300]).unwrap();
    }

    #[test]
    fn parse_args() {
        let a: Vec<String> = ["--screenshot", "o.png", "--frame", "12", "--select", "LASI", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        let s = s.unwrap();
        assert_eq!(s.frame, Some(12));
        assert_eq!(s.select, Some(ShotSelection::Names("LASI".into())));
        assert_eq!(s.plate, None);
        assert!(!s.comments);
        assert_eq!(rest, vec!["x.tak".to_string()]);
        let a: Vec<String> = ["--screenshot", "o.png", "--comments", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert!(s.unwrap().comments, "--comments: the COMMENTS pane in front");
        assert_eq!(rest, vec!["x.tak".to_string()]);
        let a: Vec<String> = ["--screenshot", "o.png", "--edit-pattern", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        let s = s.unwrap();
        assert!(s.edit_tools && s.edit_pattern);
        assert_eq!(rest, vec!["x.tak".to_string()]);
        for (flag, expected) in [("--edit-split", 2), ("--edit-bottom", 3)] {
            let a: Vec<String> = ["--screenshot", "o.png", flag, "x.tak"].iter().map(|s| s.to_string()).collect();
            let (s, rest) = parse(&a);
            assert_eq!(s.unwrap().edit_layout, expected);
            assert_eq!(rest, vec!["x.tak".to_string()]);
        }
        // v0.17.1: a selected comment, an edit shown; bad values are never taken for a file.
        let a: Vec<String> = ["--screenshot", "o.png", "--pick-comment", "2", "--edit-comment", "3:frames", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        let s = s.unwrap();
        assert_eq!((s.pick_comment, s.edit_comment), (Some(3), Some((3, Field::Frames))), "the edited one is the selected one");
        assert_eq!(rest, vec!["x.tak".to_string()]);
        assert_eq!(parse_edit("4"), Some((4, Field::Markers)));
        assert_eq!(parse_edit("4:comment"), Some((4, Field::Text)));
        assert_eq!(parse_edit("4:type"), Some((4, Field::Type)));
        for bad in ["x", "4:notes", ":frames", ""] {
            assert_eq!(parse_edit(bad), None, "{bad:?}");
        }
        // v0.18.0: the type strip of a comment, for pictures.
        let a: Vec<String> = ["--screenshot", "o.png", "--type-strip", "2", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert_eq!((s.unwrap().type_strip, rest), (Some(2), vec!["x.tak".to_string()]));
        let a: Vec<String> = ["--screenshot", "o.png", "--type-strip", "x", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert_eq!((s.unwrap().type_strip, rest), (None, vec!["x.tak".to_string()]));
        let a: Vec<String> = ["--screenshot", "o.png", "--pick-comment", "two", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert_eq!((s.unwrap().pick_comment, rest), (None, vec!["x.tak".to_string()]));
        // v0.29.0: the hover of a marker's curve, for pictures; the name is never a file.
        let a: Vec<String> = ["--screenshot", "o.png", "--select", "LASI,LKNE", "--hover", "LKNE", "x.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert_eq!((s.unwrap().hover.as_deref(), rest), (Some("LKNE"), vec!["x.tak".to_string()]));
    }

    #[test]
    fn plate_argument_is_a_name_or_a_number() {
        let a: Vec<String> = ["--screenshot", "o.png", "--plate", "2", "a.tak", "b.tak"].iter().map(|s| s.to_string()).collect();
        let (s, rest) = parse(&a);
        assert_eq!(s.unwrap().plate.as_deref(), Some("2"));
        assert_eq!(rest, vec!["a.tak".to_string(), "b.tak".to_string()]);
        let plate = |name: &str| {
            let mut view = PlateView::default();
            view.name = name.into();
            view
        };
        let plates = [plate("Force Plate 1"), plate("1"), plate("Force Plate 3")];
        assert_eq!(find_plate(&plates, "Force Plate 3"), Some(2), "by name");
        assert_eq!(find_plate(&plates, "1"), Some(1), "a name first");
        assert_eq!(find_plate(&plates, "0"), Some(0), "else by number from 0");
        assert_eq!(find_plate(&plates, "3"), None, "no such plate");
        assert_eq!(find_plate(&plates, "LASI"), None);
    }

    #[test]
    fn range_argument_is_two_frames_and_never_a_file() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let (s, rest) = parse(&args(&["--screenshot", "o.png", "--range", "300-900", "--frame", "5", "a.tak", "b.tak"]));
        let s = s.unwrap();
        assert_eq!(s.range, Some((300, 900)));
        assert_eq!(s.frame, Some(5));
        assert_eq!(rest, args(&["a.tak", "b.tak"]));
        // Either order is kept as given here (ordered and clamped when applied to a view).
        assert_eq!(parse_dashed("900-300"), Some((900, 300)));
        assert_eq!(parse_dashed(" 7 - 7 "), Some((7, 7)));
        assert_eq!(parse_dashed("+0-9223372036854775807"), Some((0, i64::MAX)));
        // Bad values: no range, and the value is not taken for a file.
        for bad in ["300", "a-b", "300-", "-300", "1-2-3", "", "-5-10", "3.5-9", "5--1", "3:9", "0-9223372036854775808"] {
            assert_eq!(parse_dashed(bad), None, "{bad:?}");
            let (s, rest) = parse(&args(&["--screenshot", "o.png", "--range", bad, "x.tak"]));
            assert_eq!(s.unwrap().range, None, "{bad:?}");
            assert_eq!(rest, args(&["x.tak"]), "{bad:?}");
        }
        // Without --screenshot there is no shot; the value is still not a file.
        let (s, rest) = parse(&args(&["--range", "1-2", "x.tak"]));
        assert!(s.is_none());
        assert_eq!(rest, args(&["x.tak"]));
    }
}
