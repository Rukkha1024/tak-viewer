//! Colors and fonts (`apps/docs/design.md`): VS Code Dark+ for the frame around the panes,
//! Motive 3 for what is inside them.
//! Sources: OptiTrack docs (Settings: Views defaults, Labels pane, Graph View pane, Viewport)
//! and their screenshots, retrieved 2026-11-09. Hex values are sampled by eye from those
//! screenshots (implementation choice); documented defaults are noted where they exist.

use eframe::egui::{self, text::{LayoutJob, TextWrapping}, vec2, Color32, FontData, FontDefinitions, FontFamily, Pos2, Rounding, Shape, Stroke};
use tak_core::view_data::ColorSource;

// Panels / chrome: VS Code Default Dark+ (side bar, editor, tabs, status bar). The inside of
// the 3D view and of the panes stays Motive.
pub const PANEL_BG: Color32 = Color32::from_rgb(0x25, 0x25, 0x26);
pub const PANEL_BG_DARK: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
pub const ROW_ALT: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2c);
pub const MENU_BG: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
/// Tab row behind the tabs; a pane title (EXPLORER, LABELS …) sits on it without a tab shape.
pub const TAB_BAR_BG: Color32 = Color32::from_rgb(0x25, 0x25, 0x26);
/// Key caps in the controls help and the layout row's + hover (tabs themselves have no box).
pub const TAB_BG_INACTIVE: Color32 = Color32::from_rgb(0x2d, 0x2d, 0x2d);
pub const TAB_TEXT_ACTIVE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
pub const TAB_TEXT_DIM: Color32 = Color32::from_rgb(0x8f, 0x8f, 0x8f);
// Underlined tabs (Figma `1281:2946`): no tab boxes, a light underline under the shown tab, thin
// dividers in the layout and file rows.
/// Underline under the shown tab (light grey, so it never mixes with the active view's blue).
pub const TAB_UNDERLINE: Color32 = Color32::from_rgb(0xe7, 0xe7, 0xe7);
pub const TAB_UNDERLINE_W: f32 = 3.0;
/// Dividers between tabs and the bottom line of the layout and file rows.
pub const TAB_LINE: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
pub const LAYOUT_TAB_DIVIDER_H: f32 = 16.0;
pub const FILE_TAB_DIVIDER_H: f32 = 14.0;
/// Close × of tabs that are not shown.
pub const TAB_CLOSE_DIM: Color32 = Color32::from_rgb(0x6f, 0x6f, 0x6f);
pub const STATUS_BG: Color32 = Color32::from_rgb(0x00, 0x7a, 0xcc);
pub const STATUS_TEXT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
pub const HEADER_BG: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
pub const TEXT: Color32 = Color32::from_rgb(0xd2, 0xd2, 0xd2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8c, 0x8c, 0x8c);
/// Motive accent (cyan headers / active mode).
pub const ACCENT: Color32 = Color32::from_rgb(0x2f, 0xc0, 0xd8);
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xa3, 0x3d);

// Labels use red for a point absent at the current frame.
pub const LABEL_TRACKED: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xe6);
pub const LABEL_ABSENT: Color32 = Color32::from_rgb(0xf0, 0x5a, 0x5a);
pub const LABEL_UNTRACKED: Color32 = Color32::from_rgb(0xe0, 0x3c, 0xe0);

// 3D viewport. Settings default background "black"; screenshot ≈ #1c1c1c. Grid default white.
pub const VIEW_BG: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1c);
/// Edge of the active 3D view, pane borders while dragged (VS Code focus blue).
pub const ACTIVE_VIEW: Color32 = Color32::from_rgb(0x00, 0x7f, 0xd4);
/// Where a dragged pane tab or file would land (ACTIVE_VIEW, about 35% opaque).
pub const DROP_FILL: Color32 = Color32::from_rgba_premultiplied(0x00, 0x2d, 0x4b, 0x5a);
pub const GRID_MINOR: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
pub const GRID_MAJOR: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
pub const HUD_TEXT: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
pub const ASSET_TAG_BG: Color32 = Color32::from_rgb(0x6e, 0x6e, 0x6e);
pub const ASSET_TAG_TEXT: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);

// Axes: triad X red, Y green, Z blue (screenshot); graph lanes use the same hues.
pub const AXIS_X: Color32 = Color32::from_rgb(0xdc, 0x3c, 0x3c);
pub const AXIS_Y: Color32 = Color32::from_rgb(0x4c, 0xd0, 0x3c);
pub const AXIS_Z: Color32 = Color32::from_rgb(0x2a, 0x9c, 0xdc);
/// Left and right stick colors of the 3D view, for L and R buttons that are on.
pub const SIDE_COLORS: [Color32; 2] = [Color32::from_rgb(110, 210, 240), Color32::from_rgb(60, 210, 60)];

// Markers. Settings defaults: passive/unlabeled "white", labeled "white" unless the Color
// visual aid shows the constraint color (file per-marker table), size 14 mm,
// Primary Selection "cyan", Selection (secondary) "yellow".
pub const UNLABELED: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf0);
pub const LABELED_DEFAULT: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf0);
pub const SELECT_PRIMARY: Color32 = Color32::from_rgb(0x00, 0xe5, 0xff);
pub const SELECT_SECONDARY: Color32 = Color32::from_rgb(0xff, 0xe8, 0x2a);
pub const NAME_TAG_BG: Color32 = Color32::from_rgba_premultiplied(0x10, 0x10, 0x10, 0xc0);
/// The first laid-over file, markers and sticks. The second one is red.
pub const OVERLAY_RING: Color32 = Color32::WHITE;
pub const OVERLAY_COLORS: [Color32; 2] = [OVERLAY_RING, Color32::from_rgb(0xFF, 0x3B, 0x3B)];
#[cfg(test)]
pub const OVERLAY_STICK: Color32 = OVERLAY_COLORS[0];
/// Left-drag selection box (implementation choice: faint white fill, light grey edge).
pub const BOX_SELECT_FILL: Color32 = Color32::from_rgba_premultiplied(0x18, 0x18, 0x18, 0x18);
pub const BOX_SELECT_EDGE: Color32 = Color32::from_rgb(0xd0, 0xd0, 0xd0);
/// Fallback when the file has no per-marker color: asset palette (cycled).
pub const ASSET_COLORS: [Color32; 4] = [
    Color32::from_rgb(0x2f, 0xc0, 0xd8),
    Color32::from_rgb(0xe0, 0x4b, 0xe0),
    Color32::from_rgb(0x6c, 0xd8, 0x4a),
    Color32::from_rgb(0xff, 0x9a, 0x3c),
];
pub const EXTRA_TINT: Color32 = Color32::from_rgb(0x96, 0x96, 0x96);
pub const OTHER_PARENT: Color32 = Color32::from_rgb(0xf0, 0xc0, 0x50);
pub const UNKNOWN_KIND: Color32 = Color32::from_rgb(0xa0, 0xa0, 0xa0);

// Force plates.
pub const PLATE_FILL: Color32 = Color32::from_rgba_premultiplied(0x28, 0x30, 0x3a, 0x70);
pub const PLATE_EDGE: Color32 = Color32::from_rgb(0x7a, 0x8a, 0x9e);
/// Force plates added up: curves and path, and their name in GRAPH.
pub const PLATE_SUM: Color32 = ASSET_COLORS[1];
pub const PLATE_SUM_TEXT: Color32 = Color32::from_rgb(0xee, 0x86, 0xee);
/// Plates in the floor map of GRAPH.
pub const FLOOR_PLATE_FILL: Color32 = Color32::from_rgba_premultiplied(0x1f, 0x23, 0x29, 0x8c);
pub const FLOOR_PLATE_EDGE: Color32 = Color32::from_rgb(0x9a, 0xa6, 0xb4);
pub const FLOOR_NUMBER: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
pub const FLOOR_GRID: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const PLATE_ACTIVE: Color32 = Color32::from_rgb(0x3d, 0xd6, 0x8c);
/// Edge of the plate chosen in a view (its graph floats over the 3D) and the mark on that
/// graph's name tag (implementation choice: the primary-selection cyan).
pub const PLATE_CHOSEN: Color32 = SELECT_PRIMARY;

// Graph view (Settings default: dark scheme, black background) and navigation bar.
pub const GRAPH_BG: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub const GRAPH_SEP: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
pub const GRAPH_GRID: Color32 = Color32::from_rgb(0x44, 0x44, 0x44);
pub const GRAPH_WATERMARK: Color32 = Color32::from_rgba_premultiplied(0x3a, 0x3a, 0x3a, 0xff);
pub const GRAPH_CURSOR: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf0);
pub const NAV_BG: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
pub const NAV_GAP: Color32 = Color32::from_rgb(0x8c, 0x22, 0x22);
pub const NAV_GAP_BRIGHT: Color32 = Color32::from_rgb(0xe0, 0x2a, 0x2a);
/// Edit-mode control deck timeline is green (Motive Basics).
pub const TIMELINE_GREEN: Color32 = Color32::from_rgb(0x46, 0xc8, 0x5a);
/// Inclusive edit range in GRAPH and the playback band: yellow outline and faint fill.
pub const RANGE: Color32 = Color32::from_rgb(0xff, 0xcc, 0x33);
/// Band strip under the seek zone (a little lighter than `NAV_BG`, so the two zones read apart).
pub const BAND_BG: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
/// A comment's block in the band strip: solid orange, with a thin dark edge and dark text.
pub const COMMENT: Color32 = Color32::from_rgb(0xff, 0x98, 0x00);
pub const COMMENT_EDGE: Color32 = Color32::from_rgb(0x5a, 0x36, 0x00);
pub const COMMENT_TEXT: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
/// The selected comment: its block in the band strip gets a white 2 pt edge; its COMMENTS row a
/// VS Code list-selection blue fill with a 1 pt blue edge (the "current frame is inside" mark
/// stays the thin orange bar, so the two never look alike).
pub const COMMENT_PICKED: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
pub const PICKED_ROW: Color32 = Color32::from_rgb(0x09, 0x47, 0x71);
pub const PICKED_EDGE: Color32 = ACTIVE_VIEW;

/// Screen color for a color source recorded by `tak_core::view_data`.
pub fn color(src: ColorSource) -> Color32 {
    match src {
        ColorSource::File(rgb) => rgb_f(rgb),
        ColorSource::Asset(i) => ASSET_COLORS[i % ASSET_COLORS.len()],
        ColorSource::AssetExtra(i) => lerp(ASSET_COLORS[i % ASSET_COLORS.len()], EXTRA_TINT, 0.6),
        ColorSource::OtherParent => OTHER_PARENT,
        ColorSource::Unknown => UNKNOWN_KIND,
        ColorSource::Unlabeled => UNLABELED,
    }
}

pub fn rgb_f(rgb: [f32; 3]) -> Color32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(c(rgb[0]), c(rgb[1]), c(rgb[2]))
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

fn bold_face(path: &str, regular: &FontData) -> Option<FontData> {
    #[cfg(target_os = "macos")]
    if path.ends_with("AppleSDGothicNeo.ttc") {
        let bytes = regular.font.as_ref();
        let index = (0..ttf_parser::fonts_in_collection(bytes)?).find(|&i| {
            ttf_parser::Face::parse(bytes, i).is_ok_and(|face| face.weight().to_number() == 700)
        })?;
        return Some(FontData { index, ..regular.clone() });
    }
    let _ = regular;
    let bold = path.replace("malgun.ttf", "malgunbd.ttf").replace("-Regular.ttc", "-Bold.ttc");
    if bold == path { return None; }
    std::fs::read(bold).ok().map(FontData::from_owned)
}

/// Use the matching bold face for pane titles only. Reuse bytes across atlas resets.
pub fn install_fonts(ctx: &egui::Context) {
    let candidates = [
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
        r"C:\Windows\Fonts\malgun.ttf",
        "/mnt/c/Windows/Fonts/malgun.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];
    static FACES: std::sync::OnceLock<Option<(Vec<u8>, Option<FontData>)>> = std::sync::OnceLock::new();
    let mut fonts = FontDefinitions::default();
    let faces = FACES.get_or_init(|| {
        for path in candidates {
            let Ok(bytes) = std::fs::read(path) else { continue };
            #[cfg(target_os = "macos")]
            {
                use ab_glyph::Font;
                if !ab_glyph::FontRef::try_from_slice(&bytes)
                    .is_ok_and(|font| ['한', '글', '화', '면'].iter().all(|&ch| font.glyph_id(ch).0 != 0))
                {
                    continue;
                }
            }
            let regular = FontData::from_owned(bytes);
            let bold = bold_face(path, &regular);
            return Some((regular.font.into_owned(), bold));
        }
        None
    });
    if let Some((regular, _)) = faces {
        fonts.font_data.insert("korean".into(), FontData::from_static(regular));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().insert(0, "korean".into());
        }
    }
    let mut titles = fonts.families[&FontFamily::Proportional].clone();
    if let Some((_, Some(bold))) = faces {
        let mut face = FontData::from_static(bold.font.as_ref());
        face.index = bold.index;
        fonts.font_data.insert("bold".into(), face);
        titles.insert(0, "bold".into());
    }
    fonts.families.insert(FontFamily::Name("Pane Bold".into()), titles);
    ctx.set_fonts(fonts);
}

/// Headless capture resets the atlas to stock fonts for one pass.
pub fn title_family(ctx: &egui::Context) -> FontFamily {
    let family = FontFamily::Name("Pane Bold".into());
    ctx.fonts(|fonts| if fonts.families().contains(&family) {
        family
    } else {
        FontFamily::Proportional
    })
}

pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL_BG;
    visuals.window_fill = PANEL_BG;
    visuals.extreme_bg_color = PANEL_BG_DARK;
    visuals.faint_bg_color = ROW_ALT;
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.widgets.noninteractive.bg_fill = PANEL_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x3a, 0x3a, 0x3a));
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x36, 0x36, 0x36);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x36, 0x36, 0x36);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x46, 0x46, 0x46);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x46, 0x46, 0x46);
    visuals.widgets.active.bg_fill = ACCENT.gamma_multiply(0.7);
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.rounding = Rounding::same(2.0);
    }
    visuals.window_rounding = Rounding::same(3.0);
    // Always dark like Motive, even when Windows is in light mode.
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(6.0, 2.0);
        style.spacing.interact_size.y = 20.0;
    });
}

/// The two strokes of a ×, `half` points from `c` to each side: first ↘, then ↙ (`down`) or ↗. The
/// way a stroke runs is not seen, but it decides how its soft edge rounds, so each × keeps its own.
pub fn cross(c: Pos2, half: f32, down: bool) -> [[Pos2; 2]; 2] {
    let at = |x: f32, y: f32| c + vec2(x, y);
    let (upper, lower) = (at(half, -half), at(-half, half));
    [[at(-half, -half), at(half, half)], if down { [upper, lower] } else { [lower, upper] }]
}

/// A × painted as two line segments (the font may not have the sign).
pub fn paint_cross(p: &egui::Painter, c: Pos2, half: f32, down: bool, stroke: Stroke) {
    for line in cross(c, half, down) {
        p.line_segment(line, stroke);
    }
}

/// Where a filled triangle points.
#[derive(Clone, Copy)]
pub enum Arrow {
    Down,
    Right,
    Up,
}

/// Filled triangle of a list that folds or drops down.
pub fn triangle(p: &egui::Painter, c: Pos2, to: Arrow, color: Color32) {
    let points = match to {
        Arrow::Down => [vec2(-4.0, -2.5), vec2(4.0, -2.5), vec2(0.0, 3.0)],
        Arrow::Right => [vec2(-2.5, -4.0), vec2(3.0, 0.0), vec2(-2.5, 4.0)],
        Arrow::Up => [vec2(-4.0, 2.5), vec2(4.0, 2.5), vec2(0.0, -3.0)],
    };
    p.add(Shape::convex_polygon(points.map(|v| c + v).to_vec(), color, Stroke::NONE));
}

/// One line, cut with `…` at `width`, inside a word too. Colors and what a line break does come
/// with the job.
pub fn one_line(mut job: LayoutJob, width: f32) -> LayoutJob {
    job.wrap = TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, ..Default::default() };
    job
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn installed_font_renders_hangul() {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    ctx.begin_pass(egui::RawInput::default());
    ctx.fonts(|fonts| {
        for ch in ['한', '글', '화', '면'] {
            assert!(fonts.has_glyph(&egui::FontId::proportional(14.0), ch), "missing {ch}");
        }
    });
    let _ = ctx.end_pass();
}

/// What `draw` paints in one frame, shape by shape.
#[cfg(test)]
pub(crate) fn drawn(mut draw: impl FnMut(&egui::Ui)) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let out = ctx.run(egui::RawInput::default(), |ctx| {
        draw(&egui::Ui::new(ctx.clone(), egui::LayerId::background(), egui::Id::new("drawn"), egui::UiBuilder::new()));
    });
    out.shapes.into_iter().map(|clipped| clipped.shape).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, FontId};

    #[test]
    fn both_ways_of_a_cross_join_the_same_corners() {
        let c = pos2(10.25, 20.0);
        let [first, down] = cross(c, 4.0, true);
        assert_eq!(first, [pos2(6.25, 16.0), pos2(14.25, 24.0)]);
        assert_eq!(down, [pos2(14.25, 16.0), pos2(6.25, 24.0)]);
        assert_eq!(cross(c, 4.0, false), [first, [down[1], down[0]]]);
    }

    #[test]
    fn one_line_keeps_colors_and_the_rule_for_line_breaks() {
        let font = FontId::proportional(13.0);
        let simple = LayoutJob::simple("a\nb".into(), font.clone(), TEXT, 50.0);
        let single = LayoutJob::simple_singleline("a\nb".into(), font, TEXT_DIM);
        for (job, breaks, color) in [(simple, true, TEXT), (single, false, TEXT_DIM)] {
            let cut = one_line(job, 30.0);
            assert_eq!((cut.wrap.max_width, cut.wrap.max_rows, cut.wrap.break_anywhere), (30.0, 1, true));
            assert_eq!(cut.wrap.overflow_character, Some('…'));
            assert_eq!((cut.break_on_newline, cut.sections[0].format.color), (breaks, color));
        }
    }
}
