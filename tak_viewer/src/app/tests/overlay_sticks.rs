use crate::app::*;
use super::support::*;

// ───────────── Plan step 8: the laid-over file's sticks (thin white lines) ─────────────

/// Color of the first file's sticks in `stick_take`.
const STICK_RGB: [f32; 3] = [1.0, 0.0, 0.0];

/// A take of frames 0–9 with skeleton asset "S": markers A, B, C (slots 1–3, sticks A–B and
/// B–C stored in the file) and an unlabeled marker "U". `dx` = how far (m) A, B, C move along
/// x; `gone` = (marker, frame) samples left out.
fn stick_take(path: &Path, dx: [f32; 3], gone: &[(usize, u32)]) -> tak_core::tak::Take {
    use tak_core::tak::{MarkerKind, MarkerStick, SkeletonAsset, Trajectory};
    let asset = [9u8; 16];
    let base = [[0.0f32, 1.0, 0.0], [0.2, 1.2, 0.0], [0.4, 1.0, 0.0], [0.6, 1.0, 0.0]];
    let mut t = views::sample_take(path.to_str().unwrap(), &["A", "B", "C", "U"]);
    t.assets = vec![SkeletonAsset {
        uid: asset,
        name: "S".into(),
        markerset_name: None,
        model: None,
        slot_comparison_model: None,
        sticks: vec![MarkerStick { slot_a: 1, slot_b: 2, rgb: STICK_RGB }, MarkerStick { slot_a: 2, slot_b: 3, rgb: STICK_RGB }],
        marker_colors: vec![],
    }];
    t.trajectories = (0..4usize)
        .map(|k| {
            let named = k < 3;
            let frames: Vec<u32> = (0..10).filter(|f| !gone.contains(&(k, *f))).collect();
            let x = base[k][0] + if named { dx[k] } else { 0.0 };
            Trajectory {
                kind: if named { MarkerKind::Template } else { MarkerKind::Unlabeled },
                parent_uid: named.then_some(asset),
                asset_uid: named.then_some(asset),
                slot: named.then_some(k as i32 + 1),
                xyz: frames.iter().map(|_| [x, base[k][1], base[k][2]]).collect(),
                frames: frames.into(),
                ..t.trajectories[k].clone()
            }
        })
        .collect();
    t
}

/// One view showing `a` (a.tak) with `b` (b.tak) laid over it, both arrived (held loads).
fn stick_overlay_app(ctx: &egui::Context, dir: &Path, a: [f32; 3], a_gone: &[(usize, u32)], b: [f32; 3], b_gone: &[(usize, u32)]) -> TakViewerApp {
    let f = take_files(dir, &["a.tak", "b.tak"]);
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app.open(ctx, f[0].clone());
    frame_with(ctx, &mut app, vec![]);
    let tx = app.views[0].held.take().expect("a held load");
    tx.send(views::LoadMsg::Markers(Ok((tak_core::view_data::ViewData::build(stick_take(&f[0], a, a_gone)), vec![])))).unwrap();
    let (ctx_tx, comments_rx) = std::sync::mpsc::channel();
    ctx_tx.send(load_c(&f[0])).unwrap();
    app.views[0].comments_rx = Some(comments_rx);
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    lay_over(ctx, &mut app, &f[1]);
    overlay_arrive_as(ctx, &mut app, 0, stick_take(&f[1], b, b_gone));
    assert!(app.views[0].overlays[0].is_some());
    app
}

/// Paint-order places of the line segments in `color` and `width` from `a` to `b` (either way,
/// within 1 pt).
fn lines_between(shapes: &[egui::Shape], a: egui::Pos2, b: egui::Pos2, color: egui::Color32, width: f32) -> Vec<usize> {
    let near = |p: egui::Pos2, q: egui::Pos2| p.distance(q) < 1.0;
    shapes
        .iter()
        .enumerate()
        .filter(|(_, s)| match s {
            egui::Shape::LineSegment { points: [p, q], stroke } => {
                stroke.color == egui::epaint::ColorMode::Solid(color) && stroke.width == width && ((near(*p, a) && near(*q, b)) || (near(*p, b) && near(*q, a)))
            }
            _ => false,
        })
        .map(|(i, _)| i)
        .collect()
}

/// Paint-order places of all line segments in `color` and `width`.
fn lines_in(shapes: &[egui::Shape], color: egui::Color32, width: f32) -> Vec<usize> {
    shapes
        .iter()
        .enumerate()
        .filter(|(_, s)| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == egui::epaint::ColorMode::Solid(color) && stroke.width == width))
        .map(|(i, _)| i)
        .collect()
}

/// Paint-order places of the filled circles (dots) and of the white rings centered on the
/// markers of view 0 (both files; not the icons of the name tags).
fn circles_in(app: &TakViewerApp, shapes: &[egui::Shape]) -> (Vec<usize>, Vec<usize>) {
    let v = &app.views[0];
    let view = v.cam.view(v.scene_rect);
    let mut at: Vec<egui::Pos2> = v.data.iter().flat_map(|d| d.markers.iter().filter_map(|m| m.position(v.pb.frame))).filter_map(|p| view.project(p).map(|x| x.0)).collect();
    if let (Some(o), Some(f)) = (v.overlays[0].as_ref(), v.overlay_frame()) {
        at.extend(o.data.markers.iter().filter_map(|m| m.position(f)).filter_map(|p| view.project(p).map(|x| x.0)));
    }
    let (mut dots, mut rings) = (vec![], vec![]);
    for (i, s) in shapes.iter().enumerate() {
        if let egui::Shape::Circle(c) = s {
            if !at.iter().any(|p| p.distance(c.center) < 1.0) {
                continue;
            }
            if c.fill != egui::Color32::TRANSPARENT {
                dots.push(i);
            } else if c.stroke.color == theme::OVERLAY_RING && c.stroke.width == scene::OVERLAY_RING_W {
                rings.push(i);
            }
        }
    }
    (dots, rings)
}

fn white_line(shapes: &[egui::Shape], a: egui::Pos2, b: egui::Pos2) -> Vec<usize> {
    lines_between(shapes, a, b, theme::OVERLAY_STICK, scene::OVERLAY_STICK_W)
}

fn own_line(shapes: &[egui::Shape], a: egui::Pos2, b: egui::Pos2) -> Vec<usize> {
    lines_between(shapes, a, b, theme::color(tak_core::view_data::ColorSource::File(STICK_RGB)), 1.6)
}

#[test]
fn the_laid_over_files_sticks_are_white_under_the_first_files() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_sticks");
    let dir = _dir_guard.to_path_buf();
    // b's C sits 5 cm off a's C; A and B are at the same place in both.
    let mut app = stick_overlay_app(&ctx, &dir, [0.0; 3], &[], [0.0, 0.0, 0.05], &[]);
    app.views[0].pb.set_frame(3, 0.0);
    let shapes = painted(&frame_with(&ctx, &mut app, vec![]));
    let (dot, ring) = (|m| dot_on_screen(&app, 0, m), |m| ring_on_screen(&app, 0, m));
    let white = [white_line(&shapes, ring(0), ring(1)), white_line(&shapes, ring(1), ring(2))];
    let own = [own_line(&shapes, dot(0), dot(1)), own_line(&shapes, dot(1), dot(2))];
    assert!(white.iter().chain(&own).all(|l| l.len() == 1), "each file's two sticks once: {white:?} {own:?}");
    // No line of any kind from a's C to b's C (the pink "same name, apart" lines of v0.21.0
    // were taken out again).
    let near = |p: egui::Pos2, q: egui::Pos2| p.distance(q) < 1.0;
    let (c_a, c_b) = (dot(2), ring(2));
    let joins = shapes.iter().any(|s| matches!(s, egui::Shape::LineSegment { points: [p, q], .. } if (near(*p, c_a) && near(*q, c_b)) || (near(*p, c_b) && near(*q, c_a))));
    assert!(!joins, "no line between the two files' C");
    // Paint order: white sticks < the first file's sticks < dots < rings.
    let (dots, rings) = circles_in(&app, &shapes);
    assert_eq!((dots.len(), rings.len()), (4, 4), "A B C U in both files");
    let last_white = white.iter().flatten().max().unwrap();
    let (first_own, last_own) = (own.iter().flatten().min().unwrap(), own.iter().flatten().max().unwrap());
    assert!(last_white < first_own && last_own < &dots[0] && dots[3] < rings[0], "{white:?} {own:?} {dots:?} {rings:?}");
    // Key 2 hides b: no white sticks, no rings; a's sticks stay.
    // (white lines, a's sticks, rings) drawn now.
    let shown = |app: &mut TakViewerApp| {
        let s = painted(&frame_with(&ctx, app, vec![]));
        let own = (0..2).map(|k| own_line(&s, dot_on_screen(app, 0, k), dot_on_screen(app, 0, k + 1)).len()).sum::<usize>();
        (lines_in(&s, theme::OVERLAY_STICK, scene::OVERLAY_STICK_W).len(), own, circles_in(app, &s).1.len())
    };
    assert_eq!(shown(&mut app), (2, 2, 4));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num2)]);
    assert_eq!(app.views[0].shown, [true, false, true]);
    assert_eq!(shown(&mut app), (0, 2, 0), "b hidden: no white sticks, no rings");
    // Shown again; then key 1 hides a: b's white sticks stay, a's sticks go.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num2)]);
    assert_eq!(shown(&mut app), (2, 2, 4));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    assert_eq!(shown(&mut app), (2, 0, 4), "a hidden");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    assert_eq!(app.views[0].shown, [true, true, true]);
    // Taken off: none of b's lines.
    app.overlay_off(0);
    assert_eq!(shown(&mut app), (0, 2, 0));
}

#[test]
fn a_stick_with_a_missing_marker_is_not_drawn() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_gone");
    let dir = _dir_guard.to_path_buf();
    // b's C 5 cm off and missing at frame 4; a's C missing at frame 6; b's A 10 mm off.
    let mut app = stick_overlay_app(&ctx, &dir, [0.0; 3], &[(2, 6)], [0.010, 0.0, 0.05], &[(2, 4)]);
    for (frame, white_bc, own_bc) in [(3, 1, 1), (4, 0, 1), (6, 1, 0)] {
        app.views[0].pb.set_frame(frame, 0.0);
        let shapes = painted(&frame_with(&ctx, &mut app, vec![]));
        let ring = |m| ring_on_screen(&app, 0, m);
        let dot = |m| dot_on_screen(&app, 0, m);
        assert_eq!(white_line(&shapes, ring(0), ring(1)).len(), 1, "frame {frame}: b's A–B");
        let b_c = app.views[0].overlays[0].as_ref().unwrap().data.markers[2].position(frame).is_some();
        let wbc = if b_c { white_line(&shapes, ring(1), ring(2)).len() } else { 0 };
        let a_c = app.views[0].data.as_ref().unwrap().markers[2].position(frame).is_some();
        let obc = if a_c { own_line(&shapes, dot(1), dot(2)).len() } else { 0 };
        assert_eq!((wbc, obc), (white_bc, own_bc), "frame {frame}");
        // Of b's two sticks only those with both ends there; a's likewise.
        assert_eq!(lines_in(&shapes, theme::OVERLAY_STICK, scene::OVERLAY_STICK_W).len(), 1 + white_bc, "frame {frame}");
        assert_eq!(lines_in(&shapes, theme::color(tak_core::view_data::ColorSource::File(STICK_RGB)), 1.6).len(), 1 + own_bc, "frame {frame}");
    }
}

#[test]
fn without_an_overlay_the_first_file_is_drawn_as_before() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_none");
    let dir = _dir_guard.to_path_buf();
    let mut app = stick_overlay_app(&ctx, &dir, [0.0; 3], &[], [0.0, 0.0, 0.05], &[]);
    app.views[0].pb.set_frame(3, 0.0);
    app.overlay_off(0);
    idle(&ctx, &mut app);
    let shapes = painted(&frame_with(&ctx, &mut app, vec![]));
    let dot = |m| dot_on_screen(&app, 0, m);
    assert_eq!((own_line(&shapes, dot(0), dot(1)).len(), own_line(&shapes, dot(1), dot(2)).len()), (1, 1));
    let (dots, rings) = circles_in(&app, &shapes);
    assert_eq!((lines_in(&shapes, theme::OVERLAY_STICK, scene::OVERLAY_STICK_W).len(), dots.len(), rings.len()), (0, 4, 0));
}

#[test]
fn overlay_options_of_command_runs() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    let (s, rest) = shot::parse(&args(&["--screenshot", "o.png", "--overlay", "b.tak", "--frame", "5", "a.tak", "c.tak", "--overlay", "d.tak", "--hide", "2", "--hide", "x"]));
    let s = s.unwrap();
    assert_eq!(s.overlays, vec![PathBuf::from("b.tak"), PathBuf::from("d.tak")], "the n-th onto the n-th view");
    assert_eq!((s.hide, s.frame), (vec![1], Some(5)));
    assert_eq!(rest, args(&["a.tak", "c.tak"]), "laid-over files are no views");
    let (files, rest) = shot::take_overlays(&args(&["tak_viewer", "--bench", "600", "a.tak", "--overlay", "b.tak"]));
    assert_eq!((files, rest), (vec![PathBuf::from("b.tak")], args(&["tak_viewer", "--bench", "600", "a.tak"])));
    // `--screenshot … --overlay`: laid over the first view; a refused one stops the run.
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("overlay_shot");
    let dir = _dir_guard.to_path_buf();
    let f = take_files(&dir, &["a.tak", "b.tak"]);
    let shot = AutoShot { out: dir.join("x.png"), output: Default::default(), frame: None, select: None, plate: None, range: None, working_range: None, reverse_playing: false, menu_capture: false, edit_tools: false, edit_pattern: false, edit_layout: 0, labeling_link: false, comments: false, pick_comment: None, edit_comment: None, comment_types: false, c3d_export: false, type_strip: None, overlays: vec![f[0].clone()], hide: vec![], hover: None, scene_view: None, scene_follow: false, stage: 0 };
    let app = TakViewerApp::build(&ctx, None, vec![f[0].clone()], Some(shot), None);
    assert!(app.views[0].overlay_target().is_none());
    assert!(app.error.as_deref().is_some_and(|e| e.contains("이 화면에 열린 파일")), "{:?}", app.error);
}
