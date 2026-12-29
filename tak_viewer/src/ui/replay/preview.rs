use super::*;
#[derive(Clone, Copy)]
pub struct Picture {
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
/// Between the picture and the playback bar.
const CAPTION: f32 = 52.;
const BAR: f32 = 64.;

impl Editor {
    pub(super) fn playback_bar(&mut self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let s = &*f.studio;
        let y = r.bottom() - BAR / 2.;
        line(&c.p, pos2(r.left() + 1., r.bottom() - BAR + 0.5), pos2(r.right() - 1., r.bottom() - BAR + 0.5), 1., LINE);
        c.hit(Rect::from_min_max(pos2(r.left(), r.bottom() - BAR), r.max), Hit::Bar);
        self.playhead_time(c, pos2(r.left() + 20., y), true, f);
        let mid = r.center().x;
        let buttons = [
            (-214., Act::Mark(false), "in"),
            (-166., Act::Mark(true), "out"),
            (-102., Act::GoMark(false), "gin"),
            (-54., Act::Step(-1), "sb"),
            (54., Act::Step(1), "sf"),
            (102., Act::GoMark(true), "gout"),
            (166., Act::Extract, "ext"),
        ];
        for (dx, act, name) in buttons {
            // Watching needs no editing.
            if self.watch && !matches!(act, Act::Step(_)) {
                continue;
            }
            let a = Rect::from_center_size(pos2(mid + dx, y), vec2(44., 44.));
            let ok = self.can(act, f);
            if ok {
                c.face(a, 8., None);
                c.hit(a, Hit::Do(act));
            }
            icon(&c.p, a.center(), name, 24., if ok { INK } else { OFF });
            c.tip(Side::Below(a), a, act.tip());
        }
        let q = pos2(mid, y);
        let a = Rect::from_center_size(q, vec2(52., 52.));
        c.face(a, 26., (!(c.over(a) && c.press.is_some_and(|p| a.contains(p)))).then_some(HOVER));
        if f.rate == 0. {
            c.p.add(Shape::convex_polygon(vec![q + vec2(-8., -11.), q + vec2(10., 0.), q + vec2(-8., 11.)], INK, egui::Stroke::NONE));
        } else {
            for dx in [-9., 3.] {
                c.p.rect_filled(rect(q.x + dx, q.y - 10., 6., 20.), 0., INK);
            }
        }
        c.hit(a, Hit::Do(Act::Play));
        c.tip(Side::Below(a), a, Act::Play.tip());
        let length = self.range(s).map_or(s.output_len(), |(a, b)| s.output_at(b) - s.output_at(a));
        label(&c.p, pos2(r.right() - 20., y), Align2::RIGHT_CENTER, clock(length), 26., DIM);
    }
}
pub(super) fn draw(c: &mut Canvas, r: Rect, f: &Frame<'_>) {
    let s = &*f.studio;
    let size = s.size().map(|n| n.max(1.));
    let [w, h] = f.picture.map_or(size, |p| p.size).map(|n| n.max(1.) as f32);
    let room = vec2(r.width() - 16., r.height() - 8. - CAPTION - BAR).max(Vec2::ZERO);
    let k = (room.x / w).min(room.y / h);
    let a = rect(r.center().x - w * k / 2., r.top() + 8., w * k, h * k);
    let screen = |p: Point| {
        let d = |i: usize| (p[i] / size[i]) as f32;
        a.min + a.size() * vec2(d(0), d(1))
    };
    let p = c.p.with_clip_rect(a);
    c.hit(r, Hit::Do(Act::Play));
    if let Some(pic) = f.picture {
        p.image(
            pic.id,
            a,
            pic.uv(),
            WHITE,
        );
    }
    if let Some(ptr) = f.pointer {
        let scale = a.width() / size[0] as f32;
        if let Some((at, age)) = ptr.click.filter(|(_, t)| (0. ..480.).contains(t)) {
            let t = age as f32 / 480.;
            let b = screen(at);
            let d = (7. + 26. * t) * scale;
            match s.cursor.effect {
                Effect::Ring => {
                    p.circle_stroke(
                        b,
                        d,
                        (
                            3. * scale,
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
                screen(ptr.at),
                ptr.shape,
                s.cursor.size * scale * if ptr.pressed { 0.86 } else { 1. },
            );
        }
    }
    let Some(cap) = s.caption_at(s.shown_at(f.time)) else {
        return;
    };
    let p =
        c.p.with_clip_rect(rect(r.left() + 8., a.bottom(), r.width() - 16., CAPTION));
    // 22 gives the 21.6 of the screen draft at the usual window size. Never under 16.
    let z = (s.label_size * (a.width() / 777.).clamp(0.6, 1.4)).clamp(16., CAPTION / 1.7);
    // A stopped picture shows the whole caption, also at the very start of an action.
    let opacity = if f.rate == 0. { 1. } else { cap.opacity };
    let fade = |c: Color| c.gamma_multiply(opacity as f32);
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
    let y = a.bottom() + CAPTION / 2.;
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
            Rect { min: pos2(0.,1.), max: pos2(1.,0.) }
        } else { rect(0.,0.,1.,1.) }
    }
}
