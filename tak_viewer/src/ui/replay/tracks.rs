use super::*;
pub(super) const NAMES: [&str; 5] = ["Shortcuts", "Mouse", "Agent", "Zoom", "Screen"];
fn clock(t: f64) -> String {
    let n = (t / 10.).round() as u64;
    format!("{}:{:02}.{:02}", n / 6000, n / 100 % 60, n % 100)
}
impl Editor {
    pub(super) fn toolbar(&self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let s = f.studio;
        let x = r.center().x;
        let y = r.top() + 21.;
        label(
            &c.p,
            pos2(x - 60., y),
            Align2::RIGHT_CENTER,
            clock(s.output_at(f.time)),
            13.,
            INK,
        );
        label(
            &c.p,
            pos2(x + 60., y),
            Align2::LEFT_CENTER,
            clock(s.output_len()),
            13.,
            DIM,
        );
        for (dx, k, h) in [
            (-36., "prev", Hit::Step(false)),
            (0., if f.playing { "pause" } else { "play" }, Hit::Play),
            (36., "next", Hit::Step(true)),
        ] {
            let a = rect(x + dx - 15., y - 15., 30., 30.);
            if dx == 0. {
                c.p.circle_filled(a.center(), 15., rgb(0x2a2a2e));
            }
            c.button(a, "", h, false);
            icon(&c.p, a.center(), k, INK);
        }
        if self.watch {
            return;
        }
        line(
            &c.p,
            pos2(r.left(), y + 20.),
            pos2(r.right(), y + 20.),
            1.,
            LINE,
        );
        for (left, t, k, h) in [
            (r.left() + 8., "Add", "+", Hit::Open(Menu::Add)),
            (r.left() + 89., "    Split", "cut", Hit::Split),
            (r.right() - 180., "View", "", Hit::Open(Menu::View)),
        ] {
            let a = rect(left, y - 15., 76., 30.);
            if h == Hit::Split && self.split {
                c.p.rect_filled(a, 7., rgb(0xe5484d));
            }
            c.button(a, t, h, false);
            if !k.is_empty() {
                icon(&c.p, pos2(left + 13., y), k, INK);
            }
            if h != Hit::Split {
                icon(&c.p, pos2(left + 65., y), "down", DIM);
            }
        }
        c.slider(
            rect(r.right() - 95., y - 10., 86., 20.),
            (self.scale - 1.) / 5.,
            Handle::Scale,
        );
    }
    pub(super) fn tracks(&mut self, c: &mut Canvas, r: Rect, rows: &[usize], f: &Frame<'_>) {
        let s = f.studio;
        let len = s.output_len().max(1.);
        let area = rect(
            r.left() + 115.,
            r.top() + 41.,
            r.width() - 130.,
            r.height() - 49.,
        );
        self.track = Some(area);
        let w = area.width() * self.scale;
        self.scroll = self.scroll.clamp(0., (w - area.width()).max(0.));
        let start = area.left() - self.scroll;
        let px = |o: f64| start + (o / len) as f32 * w;
        let x = |t: f64| px(s.output_at(t));
        let lo = s.recorded_at(len * (self.scroll / w) as f64);
        let hi = s.recorded_at(len * ((self.scroll + area.width()) / w) as f64);
        let y = area.top();
        let old = c.p.clone();
        line(
            &old,
            pos2(area.left() - 14., y),
            pos2(area.left() - 14., r.bottom()),
            1.,
            LINE,
        );
        c.p = old.with_clip_rect(area.expand2(vec2(14., 0.)));
        c.hit(area, Hit::Track(None, false));
        let step = [500., 1000., 2000., 5000., 10000., 30000.]
            .into_iter()
            .find(|&n| n / len * w as f64 > 62.)
            .unwrap_or((len * 62. / w as f64 / 60000.).ceil() * 60000.);
        let unit = step / 2.;
        let first = (s.output_at(lo) / unit) as u64;
        for i in first..=first + (area.width() / 30.) as u64 + 3 {
            let t = i as f64 * unit;
            if t > len {
                break;
            }
            let a = px(t);
            let major = i % 2 == 0;
            line(
                &c.p,
                pos2(a, y + 22.),
                pos2(a, y + if major { 29. } else { 26. }),
                1.,
                rgb(0x4a4a50),
            );
            if major && t < len * 0.97 {
                let text = clock(t);
                label(
                    &c.p,
                    pos2(a, y + 11.),
                    Align2::LEFT_CENTER,
                    &text[..text.len() - if step < 1000. { 1 } else { 3 }],
                    12.,
                    DIM,
                );
            }
        }
        let mut lanes = [None; 5];
        for (j, i) in rows.iter().copied().chain([4]).enumerate() {
            let a = rect(
                area.left(),
                y + 46. + 37. * j as f32,
                area.width(),
                if i == 4 { 48. } else { 30. },
            );
            lanes[i] = Some(a);
            icon(&old, pos2(r.left() + 20., a.center().y), NAMES[i], DIM);
            label(
                &old,
                pos2(r.left() + 35., a.center().y),
                Align2::LEFT_CENTER,
                NAMES[i],
                13.,
                rgb(0xc9c9ce),
            );
            c.p.rect_filled(a, 7., rgb(0x111113));
            c.hit(a, Hit::Track(None, i == 3));
        }
        let mut last = [f32::INFINITY; 3];
        let lower = s.recorded_at(len * ((self.scroll - 220.) / w) as f64);
        let end = s.actions().partition_point(|a| a.start <= hi);
        for i in (s.first_active(lower).min(end)..end).rev() {
            let a = &s.actions()[i];
            if !s.kept(a.start) { continue; }
            let j = match a.who {
                Who::Shortcut => 0,
                Who::Mouse => 1,
                Who::Agent => 2,
                _ => continue,
            };
            let Some(row) = lanes[j] else { continue };
            let left = x(a.start);
            let width = x(a.start + a.length) - left;
            if width < 1.
                && s.clips()
                    .get(s.clips().partition_point(|c| c.end <= a.start))
                    .is_none_or(|c| c.start > a.start || c.removed)
            {
                continue;
            }
            let t = if j == 0 { &a.keys } else { &a.caption };
            let size = width.max(if j == 0 {
                t.chars().count() as f32 * 7.5 + 16.
            } else {
                22.
            });
            let b = rect(left, row.top(), size, 30.);
            if !area.intersects(b) || last[j] - left < 4. { // One mark per 4 points keeps a full row cheap.
                continue;
            }
            let p = c.p.with_clip_rect(Rect::from_min_max(
                b.min,
                pos2(last[j].min(b.right()), b.bottom()),
            ));
            last[j] = left;
            let (bg, edge, ink) = [
                (0x2b1f0c, 0xa36a1c, 0xffd59a),
                (0x19191c, 0x39393f, 0xc9c9ce),
                (0x1d1730, 0x5d4796, 0xd8c9ff),
            ][j];
            let fade = |v| rgb(v).gamma_multiply(if s.hidden(i) { 0.38 } else { 1. });
            p.rect(b, 7., fade(bg), (1., fade(edge)));
            let camera=j==1 && matches!(t.as_str(),"Turned the view"|"Moved the view"|"Zoomed in"|"Zoomed out"|"Zoomed the view");
            if j == 0 || (!camera && width > t.chars().count() as f32 * 6.6 + 14.) {
                label(&p, b.center(), Align2::CENTER_CENTER, t, 12., fade(ink));
            } else {
                icon(
                    &p,
                    b.center(),
                    if j == 2 {
                        "Agent"
                    } else if camera {
                        "move"
                    } else {
                        "Cursor"
                    },
                    fade(ink),
                );
            }
            c.hit(p.clip_rect(), Hit::Track(Some(Item::Action(i)), false));
        }
        if let Some(row) = lanes[3] {
            let (on, _, l) = s.zoom_settings();
            for i in s.visible_zooms(lo, hi) {
                let z = s.zooms()[i];
                if s.output_at(z.end) - s.output_at(z.start) < 40. {
                    continue;
                }
                let b = rect(x(z.start), row.top(), x(z.end) - x(z.start), 30.);
                let fade = if z.disabled || !on { 0.38 } else { 1. };
                c.p.rect(
                    b,
                    7.,
                    rgb(0x0f1f47).gamma_multiply(fade),
                    (1., rgb(0x2f55b8).gamma_multiply(fade)),
                );
                if b.width() > 34. {
                    let mode = if b.width() <= 150. {
                        ""
                    } else if z.aim.is_some() {
                        " · Fixed area"
                    } else {
                        " · Follow clicks"
                    };
                    label(
                        &c.p,
                        b.center(),
                        Align2::CENTER_CENTER,
                        format!("{}×{}", z.level.unwrap_or(l), mode),
                        12.,
                        rgb(0xdfe7ff).gamma_multiply(fade),
                    );
                }
                self.part(c, b, Item::Zoom(i));
            }
            if let Some(m) = c
                .mouse
                .filter(|m| row.contains(*m) && !self.split && self.drag.is_none())
            {
                let t = self.time(m.x, s);
                if s.visible_zooms(t, t + 150.).next().is_none() {
                    let a = rect(m.x, row.top(), 34., 30.);
                    c.p.rect(a, 7., rgb(0x0f1f47), (1., rgb(0x2f55b8)));
                    icon(&c.p, a.center(), "+", INK);
                }
            }
        }
        let row = lanes[4].unwrap();
        let clips = s.clips();
        let first = clips.partition_point(|v| v.end < lo).saturating_sub(1);
        for (i, v) in clips.iter().enumerate().skip(first) {
            if v.start > hi {
                break;
            }
            let b = rect(x(v.start), row.top(), x(v.end) - x(v.start), 48.);
            if b.width() > 0. && area.intersects(b) {
                film(&c.p, b, f, *v);
                self.part(c, b, Item::Clip(i));
            }
        }
        for i in first..=clips.len() {
            let a = if i == 0 { 0. } else { clips[i - 1].end };
            let b = clips.get(i).map_or(s.length(), |v| v.start);
            if x(b) > area.right() + 14. {
                break;
            }
            if b == a && (i == 0 || i == clips.len()) {
                continue;
            }
            let left = if i > 0 {
                x(b) - x(clips[i - 1].start)
            } else {
                28.
            };
            let right = clips.get(i).map_or(28., |v| x(v.end) - x(b));
            let width = left.min(right).clamp(1., 28.);
            let pin = rect(x(b) - width / 2., y + 23., width, 23.);
            c.p.rect_filled(pin, 10., rgb(0xeaa21c));
            if width < 13. {
                c.hit(pin, Hit::Run(Request::Pin(i)));
                continue;
            } else if a == b {
                icon(&c.p, pin.center(), "cut", Color::BLACK);
            } else {
                let d = (b - a) / 1000.;
                label(
                    &c.p,
                    pin.center(),
                    Align2::CENTER_CENTER,
                    if d < 9.95 {
                        format!("{d:.1}s")
                    } else {
                        format!("{d:.0}s")
                    },
                    11.,
                    Color::BLACK,
                );
            }
            c.hit(pin, Hit::Run(Request::Pin(i)));
        }
        let head = |q, color| {
            line(&c.p, pos2(q, y + 24.), pos2(q, area.bottom()), 1.5, color);
            c.p.circle_filled(pos2(q, y + 29.), 6., color);
        };
        if let Some(m) = c.mouse.filter(|m| area.contains(*m) && self.drag.is_none()) {
            head(m.x, rgb(0x5b5b62));
        }
        head(x(f.time), WHITE);
        c.p = old;
        if self.scale > 1. {
            let a = rect(area.left(), r.bottom() - 9., area.width(), 9.);
            c.p.rect_filled(
                rect(
                    a.left() + self.scroll / self.scale,
                    a.top(),
                    a.width() / self.scale,
                    6.,
                ),
                3.,
                rgb(0x3a3a3f),
            );
            c.hit(a, Hit::Slide(Handle::Scroll));
        }
    }
    fn part(&self, c: &mut Canvas, b: Rect, item: Item) {
        if self.selected == Some(item) {
            c.p.rect_stroke(b, 7., (2., rgb(0xcfdcff)));
        }
        if self.selected == Some(item) || c.over(b) {
            let w = 9f32.min(b.width() / 3.);
            for x in [b.left(), b.right() - w] {
                c.p.rect_filled(rect(x, b.top(), w, b.height()), 3., rgb(0xa9bdfb));
            }
        }
        c.hit(b, Hit::Track(Some(item), false));
    }
}
fn film(p: &Painter, b: Rect, f: &Frame<'_>, v: crate::model::action_studio::Clip) {
    let p = p.with_clip_rect(b);
    let a = p.clip_rect();
    let s = f.studio;
    let at = |x: f32| v.start + (v.end - v.start) * ((x - b.left()) / b.width()) as f64;
    p.rect_filled(b, 7., rgb(0x7f95d8));
    let [w, h] = s.size();
    let tw = (36. * w / h.max(1.)).clamp(12., 256.) as f32;
    let mut x = b.left() + ((a.left() - b.left()) / tw).floor() * tw;
    while x < a.right() {
        let i = (at(x + tw / 2.) / s.length() * FILM as f64) as usize;
        if let Some(&id) = f.film.get(i.min(FILM - 1)) {
            p.image(
                id,
                rect(x, b.top(), tw - 1., 36.),
                rect(0., 0., 1., 1.),
                WHITE,
            );
        }
        x += tw;
    }
    p.rect_filled(
        rect(b.left(), b.top(), b.width(), 36.),
        0.,
        Color::from_rgba_unmultiplied(120, 150, 235, 51),
    );
    p.rect_filled(
        rect(b.left(), b.top() + 36., b.width(), 12.),
        0.,
        rgb(0x12235a),
    );
    let mut x = a.left();
    while x < a.right() {
        line(
            &p,
            pos2(x, b.bottom()),
            pos2(x, b.bottom() - 1. - 9.6 * s.busy(at(x))),
            2.,
            rgb(0xa9bdfb),
        );
        x += 2.;
    }
    p.rect_stroke(b, 7., (1., rgb(0x9fb2ee)));
    if v.speed != 1. {
        let width = if v.speed >= 10. || v.speed.fract() != 0. {
            34f32
        } else {
            26.
        };
        let badge = rect(
            b.left() + (b.width() - width).clamp(0., 9.),
            b.top() + 3.,
            width.min(b.width()),
            17.,
        );
        p.rect_filled(badge, 5., rgb(0x0a1a45));
        if badge.width() >= 16. {
            label(
                &p,
                badge.center(),
                Align2::CENTER_CENTER,
                format!("{}×", v.speed),
                12.,
                WHITE,
            );
        }
    }
}
