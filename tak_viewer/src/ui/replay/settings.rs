use super::*;
use Request as R;
struct Panel<'a> {
    c: &'a mut Canvas,
    x: f32,
    y: f32,
}
impl Panel<'_> {
    fn next(&mut self, h: f32) -> Rect {
        let r = rect(self.x, self.y, 210., h);
        self.y += h;
        r
    }
    fn sub(&mut self, t: &str) {
        let r = self.next(35.);
        label(
            &self.c.p,
            r.left_center() + vec2(0., 3.),
            Align2::LEFT_CENTER,
            t,
            12.,
            DIM,
        );
    }
    fn switch(&mut self, t: &str, on: bool, h: R) {
        let r = self.next(32.);
        if !self.c.p.clip_rect().intersects(r) {
            return;
        }
        label(
            &self.c.p.with_clip_rect(rect(r.left(), r.top(), 177., 32.)),
            r.left_center(),
            Align2::LEFT_CENTER,
            t,
            13.,
            INK,
        );
        let b = rect(r.right() - 30., r.top() + 7., 30., 18.);
        self.c
            .p
            .rect_filled(b, 9., if on { rgb(0x2563eb) } else { rgb(0x39393e) });
        self.c
            .p
            .circle_filled(b.center() + vec2(if on { 6. } else { -6. }, 0.), 7., WHITE);
        self.c.hit(r, Hit::Run(h));
    }
    fn range(&mut self, t: &str, v: f32, a: f32, b: f32, h: Handle) {
        let r = self.next(32.);
        label(&self.c.p, r.left_center(), Align2::LEFT_CENTER, t, 13., INK);
        self.c.slider(
            rect(self.x + 72., r.top() + 5., 84., 22.),
            (v - a) / (b - a),
            h,
        );
        let o = rect(self.x + 164., r.top() + 4., 46., 24.);
        self.c.p.rect(o, 6., rgb(0x151517), (1., LINE));
        centre(
            &self.c.p,
            o,
            format!("{v}{}", if t == "Level" { "×" } else { "" }),
            INK,
        );
    }
    fn choices(&mut self, items: &[(&str, bool, R)]) {
        let r = self.next(32.);
        self.c.p.rect(r, 8., rgb(0x151517), (1., LINE));
        let w = 206. / items.len() as f32;
        for (i, &(t, on, h)) in items.iter().enumerate() {
            self.c.button(
                rect(self.x + 2. + w * i as f32, r.top() + 3., w, 26.),
                t,
                Hit::Run(h),
                on,
            );
        }
    }
    fn wide(&mut self, t: &str, h: Hit) {
        self.y += 8.;
        let r = self.next(30.);
        self.c.p.rect(r, 7., rgb(0x151517), (1., LINE));
        self.c.button(r, t, h, false);
    }
}
impl Editor {
    pub fn needs_pad(&self, s: &Studio) -> bool {
        !self.watch && self.tab == 1 && self.selected_zoom(s).is_some_and(|i| s.zooms()[i].aim.is_some())
    }
    pub(super) fn selected_zoom(&self, s: &Studio) -> Option<usize> {
        match self.selected {
            Some(Item::Zoom(i)) if i < s.zooms().len() => Some(i),
            _ => None,
        }
    }
    pub(super) fn settings(&mut self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let s = f.studio;
        let names = ["Cursor", "Zoom", "Shortcuts"];
        let x = r.left() + 59.;
        let top = r.top() + 13.;
        line(
            &c.p,
            r.left_top() + vec2(47., 0.),
            r.left_bottom() + vec2(47., 0.),
            1.,
            LINE,
        );
        for (i, t) in names.iter().enumerate() {
            let a = rect(r.left() + 7., r.top() + 9. + 39. * i as f32, 33., 33.);
            c.button(a, "", Hit::Tab(i), self.tab == i);
            icon(&c.p, a.center(), t, if self.tab == i { WHITE } else { DIM });
        }
        let area = rect(x - 4., r.top() + 3., 225., r.height() - 6.);
        self.panel_area = Some(area);
        let old = c.p.clone();
        c.p = c.p.with_clip_rect(area);
        let mut p = Panel {
            c,
            x,
            y: top - self.panel,
        };
        let sel = self.selected_zoom(s);
        let head = p.next(26.);
        label(
            &p.c.p,
            head.left_center(),
            Align2::LEFT_CENTER,
            if self.tab == 1 && sel.is_some() {
                "Selected zoom"
            } else {
                names[self.tab]
            },
            13.,
            INK,
        );
        let reset = rect(x + 154., head.top(), 56., 26.);
        p.c.p.rect(reset, 6., rgb(0x151517), (1., LINE));
        p.c.button(reset, "Reset", Hit::Reset, false);
        p.y += 10.;
        match self.tab {
            0 => {
                let a = s.cursor;
                p.switch(
                    "Show cursor",
                    a.show,
                    R::Cursor(Cursor { show: !a.show, ..a }),
                );
                p.range("Size", a.size, 14., 56., Handle::Size);
                p.switch(
                    "Hide if it is not moving",
                    a.idle,
                    R::Cursor(Cursor { idle: !a.idle, ..a }),
                );
                p.sub("Click effect");
                p.choices(
                    &[
                        ("None", Effect::None),
                        ("Ring", Effect::Ring),
                        ("Filled", Effect::Filled),
                    ]
                    .map(|(t, e)| (t, e == a.effect, R::Cursor(Cursor { effect: e, ..a }))),
                );
                if f.estimated {
                    p.sub("Cursor position is estimated.");
                }
            }
            1 => {
                let (on, m, l) = s.zoom_settings();
                if let Some(i) = sel {
                    let z = s.zooms()[i];
                    let level = z.level.unwrap_or(l);
                    p.sub("Zoom mode");
                    p.choices(&[
                        ("Follow clicks", z.aim.is_none(), R::Aim(i, None)),
                        (
                            "Fixed area",
                            z.aim.is_some(),
                            R::Aim(i, z.aim.or_else(|| Some(s.size().map(|v| v / 2.)))),
                        ),
                    ]);
                    p.y += 8.;
                    p.range("Level", level as f32, 1.2, 4., Handle::Level(sel));
                    if let Some(at) = z.aim {
                        p.sub("Drag the frame to the place to show");
                        let a = p.next(122.);
                        p.c.p.rect_filled(a, 5., Color::BLACK);
                        if let Some(pic) = f.picture {
                            p.c.p.image(pic.id, a, pic.pad.unwrap_or_else(|| pic.uv()), WHITE);
                        }
                        let m = Mapping {
                            area: a,
                            view: View {
                                scale: 1.,
                                centre: s.size().map(|v| v / 2.),
                            },
                            size: s.size(),
                        };
                        let size = a.size() / level as f32;
                        let b =
                            Rect::from_center_size(a.shrink2(size / 2.).clamp(m.screen(at)), size);
                        for region in [
                            Rect::from_min_max(a.min, pos2(a.right(), b.top())),
                            Rect::from_min_max(pos2(a.left(), b.bottom()), a.max),
                            rect(a.left(), b.top(), b.left() - a.left(), b.height()),
                            rect(b.right(), b.top(), a.right() - b.right(), b.height()),
                        ] {
                            p.c.p.rect_filled(region, 0., Color::from_black_alpha(165));
                        }
                        p.c.p.rect_stroke(b, 0., (1., WHITE));
                        p.c.hit(a, Hit::Slide(Handle::Pad(i)));
                    }
                    p.wide(
                        if z.disabled {
                            "Enable zoom"
                        } else {
                            "Disable zoom"
                        },
                        Hit::Run(R::Disable(i, !z.disabled)),
                    );
                    p.wide("Remove zoom", Hit::Delete);
                } else {
                    p.switch("Zoom in on clicks", on, R::Zoom(!on, m, l));
                    p.range("Level", l as f32, 1.2, 4., Handle::Level(None));
                    p.sub("Zoom animation");
                    p.choices(
                        &[("Focused", Motion::Focused), ("Smooth", Motion::Smooth)]
                            .map(|(t, v)| (t, m == v, R::Zoom(on, v, l))),
                    );
                }
            }
            _ => {
                let (k, m) = s.visibility();
                let o = s.singles;
                p.switch("Show shortcuts", k, R::Visibility(!k, o, m));
                p.switch("Show single key shortcuts", o, R::Visibility(k, !o, m));
                p.switch("Show mouse actions", m, R::Visibility(k, o, !m));
                p.range("Label size", s.label_size, 12., 40., Handle::Label);
                if s.key_groups.is_empty() {
                    p.sub("No shortcuts were used in this recording.");
                } else {
                    p.sub("Used in this recording");
                    let y = p.y;
                    let first = ((area.top() - y) / 32.) as usize;
                    p.y += first as f32 * 32.;
                    for group in s.key_groups.iter().skip(first) {
                        if p.y > area.bottom() {
                            break;
                        }
                        let i = group[0];
                        let on = group.iter().any(|&j| !s.hidden(j));
                        p.switch(
                            &format!("{}  × {}", s.actions()[i].keys, group.len()),
                            on,
                            R::Hide(i, true, on),
                        );
                    }
                    p.y = y + s.key_groups.len() as f32 * 32.;
                }
            }
        }
        self.extent = (p.y + self.panel + 12. - r.bottom()).max(0.);
        if self.extent > 0. {
            let h = area.height();
            let a = rect(area.right() - 6., area.top(), 6., h);
            let thumb = (h * h / (h + self.extent)).max(15.);
            p.c.p.rect_filled(
                rect(
                    a.left(),
                    a.top() + (h - thumb) * self.panel / self.extent,
                    6.,
                    thumb,
                ),
                3.,
                rgb(0x39393e),
            );
            p.c.hit(a, Hit::Slide(Handle::Panel));
        }
        if self.panel > self.extent {
            self.panel = self.extent;
            p.c.p.ctx().request_repaint();
        }
        p.c.p = old;
    }
}
