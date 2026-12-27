use super::*;
pub(super) fn icon(p: &Painter, q: Pos2, k: &str, c: Color) {
    let pt = |x: f32, y: f32| q + vec2(x, y);
    let l = |x, y, a, b| line(p, pt(x, y), pt(a, b), 1.25, c);
    let ring = |x, y, r| {
        p.circle_stroke(pt(x, y), r, (1.2, c));
    };
    let boxy = |w, h, r| {
        p.rect_stroke(Rect::from_center_size(q, vec2(w, h)), r, (1.2, c));
    };
    match k {
        "cut" => {
            ring(-4., -4., 1.8);
            ring(-4., 4., 1.8);
            l(-2.6, 2.6, 5., -5.);
            l(-2.6, -2.6, 5., 5.);
        }
        "full" => {
            for i in [-1., 1.] {
                for j in [-1., 1.] {
                    l(5. * i, 5. * j, 2. * i, 5. * j);
                    l(5. * i, 5. * j, 5. * i, 2. * j);
                }
            }
        }
        "Zoom" | "+" => {
            let a = if k == "Zoom" {
                ring(-1., -1., 4.5);
                l(2., 2., 5., 5.);
                -1.
            } else {
                0.
            };
            let d = if a == 0. { 5. } else { 2. };
            l(a - d, a, a + d, a);
            l(a, a - d, a, a + d);
        }
        "Shortcuts" => {
            boxy(14., 9., 1.5);
            for x in [-4., -1., 2., 5.] {
                l(x, -1., x + 0.2, -1.);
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
        "Screen" => {
            boxy(13., 9., 1.);
            l(0., 5., 0., 7.);
            l(-3., 7., 3., 7.);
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
        "prev" | "next" | "play" => {
            let d = if k == "prev" { -1. } else { 1. };
            if k != "play" {
                l(5. * d, -4., 5. * d, 4.);
            }
            p.add(Shape::convex_polygon(
                vec![pt(-4. * d, -5.), pt(3. * d, 0.), pt(-4. * d, 5.)],
                if k == "play" { c } else { Color::TRANSPARENT },
                (1., c),
            ));
        }
        "pause" => {
            for x in [-3., 2.] {
                line(p, pt(x, -5.), pt(x, 5.), 3., c);
            }
        }
        "down" => {
            l(-3., -2., 0., 1.);
            l(0., 1., 3., -2.);
        }
        _ => {
            p.add(Shape::closed_line(
                vec![pt(-5., -5.), pt(5., 0.), pt(1., 1.), pt(0., 5.)],
                (1.3, c),
            ));
        }
    }
}
