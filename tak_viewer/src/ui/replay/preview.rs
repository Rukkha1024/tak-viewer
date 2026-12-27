use super::*;
#[derive(Clone, Copy)]
pub struct Picture {
    pub pad: Option<Rect>,
    pub id: TextureId,
    pub size: Point,
}
#[derive(Clone, Copy)]
pub struct Pointer {
    pub at: Point,
    pub shape: egui::CursorIcon,
    pub pressed: bool,
    pub idle_ms: f64,
    pub click: Option<(Point, f64)>,
}
#[derive(Clone, Copy)]
pub struct Mapping {
    pub area: Rect,
    pub view: View,
    pub size: Point,
}
impl Mapping {
    pub fn screen(self, p: Point) -> Pos2 {
        let d = |i: usize| {
            ((p[i] - self.view.centre[i]) * self.view.scale / self.size[i].max(1.)) as f32
        };
        self.area.center() + self.area.size() * vec2(d(0), d(1))
    }
    pub fn window(self, p: Pos2) -> Point {
        let d = (p - self.area.center()) / self.area.size();
        std::array::from_fn(|i| {
            (self.view.centre[i] + d[i] as f64 * self.size[i] / self.view.scale)
                .clamp(0., self.size[i])
        })
    }
}
pub(super) fn draw(c: &mut Canvas, r: Rect, f: &Frame<'_>) {
    let s = f.studio;
    let v = s.zoom_at(f.time);
    let size = s.size().map(|n| n.max(1.));
    let [w, h] = f.picture.map_or(size, |p| p.size).map(|n| n.max(1.) as f32);
    let sh = ((r.height() - 16.) * 0.1).clamp(34., 58.);
    let k = ((r.width() - 22.) / w)
        .min((r.height() - 16. - sh) / h)
        .max(0.);
    let a = rect(r.center().x - w * k / 2., r.top() + 11., w * k, h * k);
    let m = Mapping {
        area: a,
        view: v,
        size,
    };
    let p = c.p.with_clip_rect(a);
    c.hit(r, Hit::Play);
    if let Some(pic) = f.picture {
        p.image(
            pic.id,
            Rect::from_min_max(m.screen([0.; 2]), m.screen(size)),
            pic.uv(),
            WHITE,
        );
    }
    if let Some(ptr) = f.pointer {
        let scale = a.width() / size[0] as f32;
        if let Some((at, age)) = ptr.click.filter(|(_, t)| (0. ..480.).contains(t)) {
            let t = age as f32 / 480.;
            let b = m.screen(at);
            let d = (7. + 26. * t) * scale * v.scale as f32;
            match s.cursor.effect {
                Effect::Ring => {
                    p.circle_stroke(
                        b,
                        d,
                        (
                            3. * scale * v.scale as f32,
                            WHITE.gamma_multiply(0.9 * (1. - t)),
                        ),
                    );
                }
                Effect::Filled => {
                    p.circle_filled(b, d, WHITE.gamma_multiply(0.4 * (1. - t)));
                }
                _ => {}
            }
        }
        if s.cursor.show && (!s.cursor.idle || ptr.idle_ms < 900. || ptr.pressed) {
            pointer(
                &p,
                m.screen(ptr.at),
                ptr.shape,
                s.cursor.size * scale * v.scale.sqrt() as f32 * if ptr.pressed { 0.86 } else { 1. },
            );
        }
    }
    let Some(cap) = s.caption_at(f.time) else {
        return;
    };
    let p =
        c.p.with_clip_rect(rect(a.left(), a.bottom(), a.width(), sh));
    let z = (s.label_size * (a.width() / 900.).clamp(0.6, 1.4)).min(sh / 2.2);
    let fade = |c: Color| c.gamma_multiply(cap.opacity as f32);
    let width = |t: &str| {
        p.layout_no_wrap(t.into(), FontId::proportional(z), INK)
            .size()
            .x
    };
    let keys: Vec<_> = cap
        .action
        .caps()
        .map(|t| (t, (width(t) + z * 0.8).max(z * 1.6)))
        .collect();
    let mut x = a.center().x
        - (width(&cap.action.caption)
            + if keys.is_empty() {
                z * 1.35
            } else {
                keys.iter().map(|v| v.1 + z * 0.25).sum()
            })
            / 2.;
    let y = a.bottom() + sh / 2.;
    if keys.is_empty() {
        let color = fade(rgb(0xd5d5da));
        let q = pos2(x + z * 0.44, y);
        let w = z * 0.09;
        if cap.action.who == Who::Mouse {
            let b = Rect::from_center_size(q, vec2(0.85 * z, 1.24 * z));
            p.rect_stroke(b, z * 0.42, (w, color));
            let t = q - vec2(0., z * 0.1);
            line(&p, b.center_top(), t, w, color);
            line(&p, pos2(b.left(), t.y), pos2(b.right(), t.y), w, color);
        } else if cap.action.who == Who::Agent {
            p.rect_stroke(
                Rect::from_center_size(q, vec2(0.95 * z, 0.8 * z)),
                z * 0.2,
                (w, color),
            );
            line(&p, q - vec2(0., z * 0.7), q - vec2(0., z * 0.4), w, color);
        }
        x += z * 1.35;
    }
    for (t, w) in keys {
        let b = rect(x, y - z * 0.8, w, z * 1.6);
        p.rect_filled(b, z * 0.32, fade(rgb(0x46464d)));
        p.rect_filled(rect(x, b.top(), w, z * 1.48), z * 0.32, fade(rgb(0x5a5a62)));
        label(&p, b.center(), Align2::CENTER_CENTER, t, z, fade(WHITE));
        x += w + z * 0.25;
    }
    label(
        &p,
        pos2(x, y),
        Align2::LEFT_CENTER,
        &cap.action.caption,
        z,
        fade(INK),
    );
}
fn pointer(p: &Painter, q: Pos2, shape: egui::CursorIcon, h: f32) {
    use eframe::egui::CursorIcon::{
        AllScroll, Crosshair, Grab, Grabbing, Move, None, PointingHand, ResizeHorizontal,
        ResizeNeSw, ResizeNwSe, ResizeVertical, Text, VerticalText,
    };
    let pt = |x, y| q + vec2(x, y) * (h / 20.);
    let path = |pts: &[(f32, f32)]| {
        let points: Vec<_> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        for (w, c) in [(3.6, Color::BLACK), (1.7, WHITE)] {
            p.add(Shape::line(points.clone(), (w * h / 20., c)));
        }
    };
    match shape {
        None => {}
        Text | VerticalText => {
            path(&[(-4., -9.), (4., -9.)]);
            path(&[(0., -9.), (0., 9.)]);
            path(&[(-4., 9.), (4., 9.)]);
        }
        PointingHand | Grab | Grabbing => {
            p.rect(
                rect(q.x - h * 0.2, q.y + h * 0.32, h * 0.65, h * 0.62),
                h * 0.18,
                WHITE,
                (1., Color::BLACK),
            );
            path(&[(0., 0.), (0., 10.)]);
        }
        Crosshair | Move | ResizeHorizontal | ResizeVertical | ResizeNeSw | ResizeNwSe
        | AllScroll => {
            let diag = matches!(shape, ResizeNeSw | ResizeNwSe);
            for vert in [false, true] {
                if vert && matches!(shape, ResizeHorizontal | ResizeNeSw)
                    || !vert && matches!(shape, ResizeVertical | ResizeNwSe)
                {
                    continue;
                }
                let d = if diag {
                    if vert {
                        vec2(0.7, 0.7)
                    } else {
                        vec2(0.7, -0.7)
                    }
                } else if vert {
                    vec2(0., 1.)
                } else {
                    vec2(1., 0.)
                };
                for sign in [-1., 1.] {
                    let a = d * sign * 9.;
                    let b = d * sign * 6.;
                    let n = d.rot90() * 3.;
                    path(&[(0., 0.), (a.x, a.y)]);
                    if shape != Crosshair {
                        path(&[((b + n).x, (b + n).y), (a.x, a.y), ((b - n).x, (b - n).y)]);
                    }
                }
            }
        }
        _ => {
            let v = vec![
                q,
                pt(0., 17.),
                pt(4., 13.2),
                pt(6.8, 19.5),
                pt(9.6, 18.3),
                pt(6.9, 12.2),
                pt(12.2, 12.),
            ];
            p.add(Shape::closed_line(v.clone(), (h * 0.13, Color::BLACK)));
            for i in [vec![0, 1, 2, 5, 6], vec![2, 3, 4, 5]] {
                p.add(Shape::convex_polygon(
                    i.into_iter().map(|n| v[n]).collect(),
                    WHITE,
                    egui::Stroke::NONE,
                ));
            }
        }
    }
}

impl Picture {
    pub(super) fn uv(self) -> Rect {
        if matches!(self.id,TextureId::User(_)) {
            Rect { min: pos2(0.,1.), max: pos2(1.,self.pad.map_or(0., |r| r.min.y)) }
        } else { rect(0.,0.,1.,1.) }
    }
}
