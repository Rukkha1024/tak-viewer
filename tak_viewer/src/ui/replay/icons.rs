//! Icons of the replay window, centred on a point.
use super::*;

/// 24 x 24 paths from the screen draft.
const PATHS: [(&str, &str); 14] = [
    ("rip", "M12 4V20M9 12H2.5M5.5 9L2.5 12L5.5 15M15 12H21.5M18.5 9L21.5 12L18.5 15"),
    ("rate", "M3 4H21V12H3ZM4 18.5H20M7 15.5L4 18.5L7 21.5M17 15.5L20 18.5L17 21.5"),
    ("raz", "M3.5 10.5L10.5 3.5L20.5 13.5L13.5 20.5ZM9 9L15 15"),
    ("trim", "M17 4H21V20H17M3 12H15M11.5 8.5L15 12L11.5 15.5"),
    ("in", "M14.5 4C11 4 12.5 10 9.5 12C12.5 14 11 20 14.5 20"),
    ("out", "M9.5 4C13 4 11.5 10 14.5 12C11.5 14 13 20 9.5 20"),
    ("gin", "M8 4C4.5 4 6 10 3 12C6 14 4.5 20 8 20M21 12H10M13.5 8.5L10 12L13.5 15.5"),
    ("gout", "M16 4C19.5 4 18 10 21 12C18 14 19.5 20 16 20M3 12H14M10.5 8.5L14 12L10.5 15.5"),
    ("sb", "M14 6L5 12L14 18ZM18.5 6V18"),
    ("sf", "M10 6L19 12L10 18ZM5.5 6V18"),
    ("ext", "M1.5 13H6.5V20.5H1.5ZM17.5 13H22.5V20.5H17.5ZM8.7 14.3L11.1 16.75L8.7 19.2M15.3 14.3L12.9 16.75L15.3 19.2M12 11.5V3M8.5 6.5L12 3L15.5 6.5"),
    ("snap", "M5 4H9.5V12.5A2.5 2.5 0 0 0 14.5 12.5V4H19V12.5A7 7 0 0 1 5 12.5ZM5 8.5H9.5M14.5 8.5H19"),
    ("tabs", "M4 7H20M4 12H20M4 17H20"),
    ("through", "M5 8L11 12L5 16ZM19 8L13 12L19 16Z"),
];
/// Closed shapes of these are filled.
const FILLED: [&str; 3] = ["sb", "sf", "through"];

struct Stroke {
    points: Vec<Pos2>,
    closed: bool,
}

/// `M L H V C Z` and half circles `A`, absolute only.
fn parse(path: &str) -> Vec<Stroke> {
    let mut out: Vec<Stroke> = vec![];
    let mut rest = path;
    while let Some(op) = rest.chars().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |i| i + 1);
        let n: Vec<f32> = rest[1..end].split([' ', ',']).filter_map(|v| v.parse().ok()).collect();
        rest = &rest[end..];
        if op == 'M' {
            out.push(Stroke { points: vec![pos2(n[0], n[1])], closed: false });
            continue;
        }
        let s = out.last_mut().unwrap();
        let from = *s.points.last().unwrap();
        match op {
            'L' => s.points.push(pos2(n[0], n[1])),
            'H' => s.points.push(pos2(n[0], from.y)),
            'V' => s.points.push(pos2(from.x, n[0])),
            'C' => for i in 1..=10 {
                let t = i as f32 / 10.;
                let at = |a: f32, b: f32, c: f32, d: f32| {
                    let u = 1. - t;
                    u * u * u * a + 3. * u * u * t * b + 3. * u * t * t * c + t * t * t * d
                };
                s.points.push(pos2(at(from.x, n[0], n[2], n[4]), at(from.y, n[1], n[3], n[5])));
            },
            'A' => {
                let to = pos2(n[5], n[6]);
                let arm = from - from.lerp(to, 0.5);
                let turn = std::f32::consts::PI * if n[4] == 1. { 1. } else { -1. };
                for i in 1..=12 {
                    let (sin, cos) = (turn * i as f32 / 12.).sin_cos();
                    s.points.push(from.lerp(to, 0.5) + vec2(arm.x * cos - arm.y * sin, arm.x * sin + arm.y * cos));
                }
            }
            _ => s.closed = true,
        }
    }
    out
}

fn path(k: &str) -> Option<&'static [Stroke]> {
    static ALL: std::sync::OnceLock<Vec<Vec<Stroke>>> = std::sync::OnceLock::new();
    let i = PATHS.iter().position(|p| p.0 == k)?;
    Some(&ALL.get_or_init(|| PATHS.iter().map(|p| parse(p.1)).collect())[i])
}

/// One path icon with its own line width, for pointers. `flip` mirrors it left to right.
pub(super) fn draw(p: &Painter, q: Pos2, k: &str, size: f32, w: f32, flip: bool, c: Color) {
    let z = size / 24.;
    for s in path(k).unwrap_or_default() {
        let points: Vec<_> = s.points.iter()
            .map(|a| q + vec2(if flip { 12. - a.x } else { a.x - 12. }, a.y - 12.) * z).collect();
        p.add(match s.closed {
            true if FILLED.contains(&k) => Shape::convex_polygon(points, c, egui::Stroke::NONE),
            true => Shape::closed_line(points, (w, c)),
            false => Shape::line(points, (w, c)),
        });
    }
}

pub(super) fn icon(p: &Painter, q: Pos2, k: &str, size: f32, c: Color) {
    if path(k).is_some() {
        return draw(p, q, k, size, 1.7 * size / 24., false, c);
    }
    // The older ones, each with the box it was drawn for.
    let z = size / match k {
        "full" => 14.,
        "move" | "down" => 16.,
        "Shortcuts" | "Mouse" | "Agent" => 19.6,
        _ => 22.5,
    };
    let w = 1.7 * size / 24.;
    let pt = |x: f32, y: f32| q + vec2(x, y) * z;
    let l = |x, y, a, b| line(p, pt(x, y), pt(a, b), w, c);
    let boxy = |x: f32, y: f32, r: f32| {
        p.rect_stroke(Rect::from_center_size(q, vec2(x, y) * z), r * z, (w, c));
    };
    match k {
        "full" => {
            for i in [-1., 1.] {
                for j in [-1., 1.] {
                    l(5. * i, 5. * j, 2. * i, 5. * j);
                    l(5. * i, 5. * j, 5. * i, 2. * j);
                }
            }
        }
        "Shortcuts" => {
            boxy(14., 9., 1.5);
            for x in [-4., -1., 2., 5.] {
                l(x - 0.6, -1., x + 0.6, -1.);
            }
            l(-2., 2., 2., 2.);
        }
        "Mouse" => {
            boxy(8., 13., 4.);
            l(0., -6., 0., -1.);
            l(-4., -1., 4., -1.);
        }
        "Agent" => {
            boxy(11., 8., 2.);
            l(0., -7., 0., -4.);
            for x in [-2., 2.] {
                l(x, 0., x, 0.6);
            }
        }
        "move" => {
            for i in [-1., 1.] {
                l(0., 0., 6. * i, 0.);
                l(0., 0., 0., 6. * i);
                for j in [-1., 1.] {
                    l(6. * i, 0., 4. * i, 2. * j);
                    l(0., 6. * i, 2. * j, 4. * i);
                }
            }
        }
        "down" => {
            l(-4., -2., 0., 2.);
            l(0., 2., 4., -2.);
        }
        _ => {
            p.add(Shape::closed_line(
                vec![pt(-5., -5.), pt(5., 0.), pt(1., 1.), pt(0., 5.)],
                (w, c),
            ));
        }
    }
}

#[test]
fn every_path_parses_inside_its_box() {
    for (name, text) in PATHS {
        let strokes = parse(text);
        assert_eq!(strokes.len(), text.matches('M').count(), "{name}");
        let closed = strokes.iter().filter(|s| s.closed).count();
        assert_eq!(closed, text.matches('Z').count(), "{name}");
        for s in &strokes {
            assert!(s.points.len() > 1 && s.points.iter().all(|p| (0. ..=24.).contains(&p.x) && (0. ..=24.).contains(&p.y)),
                "{name} {:?}", s.points);
        }
    }
    // The bow of the magnet hangs down.
    assert!(parse(PATHS[11].1)[0].points.iter().any(|p| p.y > 19.));
}
