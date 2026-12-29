//! Cursor and shortcut settings on the right.
use super::*;
use Request as R;
const NAMES: [&str; 2] = ["Cursor", "Shortcuts"];
struct Panel<'a> {
    c: &'a mut Canvas,
    x: f32,
    y: f32,
    /// False when edits cannot be kept.
    on: bool,
}
impl Panel<'_> {
    fn next(&mut self, h: f32) -> Rect {
        let r = rect(self.x, self.y, 268., h);
        self.y += h;
        r
    }
    fn text(&self, at: Pos2, align: Align2, t: &str, z: f32, c: Color) {
        label(&self.c.p, at, align, t, z, if self.on { c } else { OFF });
    }
    fn hit(&mut self, r: Rect, h: Hit) {
        if self.on {
            self.c.hit(r, h);
        }
    }
    fn group(&mut self, t: &str) {
        let r = self.next(42.);
        self.text(r.left_top() + vec2(0., 26.), Align2::LEFT_CENTER, t, 16., DIM);
    }
    fn switch(&mut self, t: &str, count: Option<usize>, high: f32, on: bool, h: R) {
        let r = self.next(high);
        if !self.c.p.clip_rect().intersects(r) {
            return;
        }
        let room = if count.is_some() { 170. } else { 222. };
        let p = self.c.p.with_clip_rect(self.c.p.clip_rect().intersect(rect(r.left(), r.top(), room, high)));
        label(&p, r.left_center(), Align2::LEFT_CENTER, t, 16., if self.on { INK } else { OFF });
        if let Some(n) = count {
            self.text(r.left_center() + vec2(216., 0.), Align2::RIGHT_CENTER, &format!("×{n}"), 16., DIM);
        }
        let b = Rect::from_center_size(pos2(r.right() - 19., r.center().y), vec2(38., 22.));
        self.c.p.rect_filled(b, 11., if on && self.on { BLUE } else { RAIL });
        self.c.p.circle_filled(b.center() + vec2(if on { 8. } else { -8. }, 0.), 9., if self.on { WHITE } else { DIM });
        self.hit(r, Hit::Run(h));
    }
    fn range(&mut self, t: &str, v: f32, a: f32, b: f32, h: Handle) {
        let r = self.next(38.);
        self.text(r.left_center(), Align2::LEFT_CENTER, t, 16., INK);
        let hits = self.c.hits.len();
        self.c.slider(rect(self.x + 96., r.top() + 8., 104., 22.), (v - a) / (b - a), 4., h);
        if !self.on {
            self.c.hits.truncate(hits);
        }
        let o = rect(self.x + 212., r.top() + 4., 56., 30.);
        boxed(&self.c.p, o, 6., BOX, 1., LINE);
        self.text(o.center(), Align2::CENTER_CENTER, &v.to_string(), 16., INK);
    }
    fn choices(&mut self, items: &[(&str, bool, R)]) {
        let r = self.next(34.);
        boxed(&self.c.p, r, 8., BOX, 1., LINE);
        let w = (r.width() - 6.) / items.len() as f32;
        for (i, &(t, on, h)) in items.iter().enumerate() {
            let a = rect(r.left() + 3. + w * i as f32, r.top() + 3., w, 28.);
            if self.on {
                self.c.button(a, t, 16., Hit::Run(h), on.then_some(ON));
            } else {
                self.text(a.center(), Align2::CENTER_CENTER, t, 16., OFF);
            }
        }
    }
}
impl Editor {
    pub(super) fn settings(&mut self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let s = &*f.studio;
        line(&c.p, r.left_top() + vec2(56.5, 1.), r.left_bottom() + vec2(56.5, -1.), 1., LINE);
        for (i, t) in NAMES.iter().enumerate() {
            let a = rect(r.left() + 8., r.top() + 8. + 46. * i as f32, 40., 40.);
            let on = self.tab == i;
            c.face(a, 7., on.then_some(ON));
            icon(&c.p, a.center(), t, 20., if on { WHITE } else { DIM });
            c.hit(a, Hit::Tab(i));
            c.tip(Side::Below(a), a, *t);
        }
        let area = Rect::from_min_max(r.min + vec2(58., 3.), pos2(r.right() - 3., (r.bottom() - 3.).max(r.top() + 3.)));
        self.panel_area = Some(area);
        let old = c.p.clone();
        c.p = c.p.with_clip_rect(area.intersect(old.clip_rect()));
        let top = r.top() - self.panel;
        let mut p = Panel { c, x: r.left() + 72., y: top + 56., on: f.editable };
        title(&p.c.p, pos2(p.x, top + 29.), NAMES[self.tab], 18., INK);
        let reset = rect(r.left() + 272., top + 13., 68., 32.);
        boxed(&p.c.p, reset, 7., BOX, 1., LINE);
        if p.on {
            p.c.button(reset, "Reset", 16., Hit::Reset, None);
        } else {
            p.text(reset.center(), Align2::CENTER_CENTER, "Reset", 16., OFF);
        }
        if self.tab == 0 {
            let a = s.cursor;
            p.switch("Show cursor", None, 38., a.show, R::Cursor(Cursor { show: !a.show, ..a }));
            p.range("Size", a.size, 14., 56., Handle::Size);
            p.switch("Hide if it is not moving", None, 38., a.idle, R::Cursor(Cursor { idle: !a.idle, ..a }));
            p.group("Click effect");
            p.choices(&[("None", Effect::None), ("Ring", Effect::Ring), ("Filled", Effect::Filled)]
                .map(|(t, e)| (t, e == a.effect, R::Cursor(Cursor { effect: e, ..a }))));
            if f.estimated {
                p.group("Cursor position is estimated.");
            }
        } else {
            let (k, m) = s.visibility();
            let o = s.singles;
            p.switch("Show shortcuts", None, 38., k, R::Visibility(!k, o, m));
            p.switch("Show single key shortcuts", None, 38., o, R::Visibility(k, !o, m));
            p.switch("Show mouse actions", None, 38., m, R::Visibility(k, o, !m));
            p.range("Label size", s.label_size, 12., 40., Handle::Label);
            if s.key_groups.is_empty() {
                p.group("No shortcuts were used in this recording.");
            } else {
                p.group("Used in this recording");
                let y = p.y;
                let first = ((area.top() - y) / 34.).max(0.) as usize;
                p.y += first as f32 * 34.;
                for (n, group) in s.key_groups.iter().enumerate().skip(first) {
                    if p.y > area.bottom() {
                        break;
                    }
                    let i = group[0];
                    let on = s.key_shown[n];
                    p.switch(&s.actions()[i].keys, Some(group.len()), 34., on, R::Hide(i, true, on));
                }
                p.y = y + s.key_groups.len() as f32 * 34.;
            }
        }
        self.extent = (p.y + self.panel + 12. - r.bottom()).max(0.);
        if self.extent > 0. {
            let h = area.height().max(1.);
            let a = rect(area.right() - 6., area.top(), 6., h);
            let thumb = (h * h / (h + self.extent)).max(15.).min(h);
            p.c.p.rect_filled(rect(a.left(), a.top() + (h - thumb) * self.panel / self.extent, 6., thumb), 3., ON);
            p.c.hit(a, Hit::Slide(Handle::Panel));
        }
        if self.panel > self.extent {
            self.panel = self.extent;
            p.c.p.ctx().request_repaint();
        }
        p.c.p = old;
    }
}
