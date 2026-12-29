//! Header, ruler, linked clips and marks. Work per frame follows the width, not the recording.
use super::*;

/// Reach of a snap, in points.
pub(super) const NEAR: f64 = 8.;
/// Biggest scale, points per ms. A short recording gets four times its fitted scale.
const FINE: f64 = 0.4;
const RULER: f32 = 41.;
const ROWS: f32 = 98.;
const ROW: Color = rgb(0x111113);
const CLIP: Color = rgb(0x1b2a5c);
const CLIP_LINE: Color = rgb(0x3f5294);
const CHOSEN: Color = rgb(0x2c4086);
const NAMES: [&str; 3] = ["Shortcuts", "Mouse", "Agent"];

/// Row `j` of the shown ones: top and height inside the panel. The first one has room for the clip's name.
fn row(j: usize) -> (f32, f32) {
    if j == 0 { (ROWS, 62.) } else { (ROWS + 65. + 41. * (j - 1) as f32, 38.) }
}
pub(super) fn height(rows: usize) -> f32 {
    rows.checked_sub(1).map_or(ROWS, |j| row(j).0 + row(j).1) + 6.
}

/// Points and output time of the timeline as last drawn.
#[derive(Clone, Copy)]
pub(super) struct Axis {
    /// Ruler and rows.
    pub area: Rect,
    pub rows: Rect,
    pub left: f32,
    pub width: f32,
    pub scale: f64,
    pub from: f64,
}
impl Axis {
    pub fn x(&self, output: f64) -> f32 {
        self.left + ((output - self.from) * self.scale) as f32
    }
    pub fn at(&self, x: f32) -> f64 {
        self.from + (x - self.left) as f64 / self.scale
    }
    pub fn shown(&self) -> f64 {
        self.width as f64 / self.scale
    }
    pub fn extent(&self, s: &Studio) -> f64 {
        s.output_len().max(self.from + self.shown())
    }
    pub fn span(&self, i: usize, s: &Studio) -> (f32, f32) {
        let cuts = s.cut_times();
        (self.x(cuts.at(i)), self.x(cuts.at(i + 1)))
    }
    /// Width of the scroll handle, and the way it can go.
    pub fn handle(&self, s: &Studio) -> (f32, f32) {
        let wide = ((self.width as f64 * self.shown() / self.extent(s)) as f32).max(20.).min(self.width);
        (wide, self.width - wide)
    }
    /// Clip under a point and which edge it is on: -1 start, 1 end, 0 neither.
    pub fn clip(&self, p: Pos2, s: &Studio) -> Option<(usize, i8)> {
        let at = self.at(p.x);
        if !self.rows.contains(p) || at < 0. || at >= s.output_len() {
            return None;
        }
        let i = s.cut_times().count(|t| t <= at).checked_sub(1)?;
        let (a, b) = self.span(i, s);
        let edge = 9f32.min((b - a) / 3.);
        Some((i, if p.x < a + edge { -1 } else if p.x > b - edge { 1 } else { 0 }))
    }
    /// Cut under a point that can be restored or joined.
    pub fn joint(&self, p: Pos2, s: &Studio) -> Option<usize> {
        let (i, side) = self.clip(p, s).filter(|c| c.1 != 0)?;
        let i = i + (side > 0) as usize;
        (s.joint(i) != Joint::Edge).then_some(i)
    }
}

/// Ruler step and its digits after the point: the smallest with room for a number.
fn step(scale: f64) -> (f64, usize) {
    [100., 500., 1000., 2000., 5000., 10_000., 15_000., 30_000., 60_000., 120_000., 300_000., 600_000.]
        .into_iter()
        .chain((0..).map(|n| 1_200_000. * f64::powi(2., n)))
        .find(|n| n * scale >= 72.)
        .map_or((600_000., 0), |n| (n, (n < 1000.) as usize))
}

impl Editor {
    fn fitted_scale(&self, s: &Studio) -> f64 {
        self.width.max(1.) as f64 / s.output_len().max(1.)
    }
    fn finest(&self, s: &Studio) -> f64 {
        FINE.max(self.fitted_scale(s) * 4.)
    }
    fn set_scale(&mut self, scale: f64, f: &Frame<'_>) {
        let s = &*f.studio;
        self.before_fit = None;
        self.fitted = scale <= self.fitted_scale(s);
        let shown = self.width as f64 / self.scale;
        let now = s.output_at(f.time);
        let still = if (self.from..=self.from + shown).contains(&now) { now } else { self.from + shown / 2. };
        let from = still - (still - self.from) * self.scale / scale;
        self.scale = scale;
        self.from = if self.fitted { 0. } else { from.clamp(0., (s.output_len() - self.width as f64 / scale).max(0.)) };
    }
    pub(super) fn resize(&mut self, by: f64, f: &Frame<'_>) {
        // After an edit the scale can be smaller than the fitted one. It stays until this grows it.
        let low = self.fitted_scale(f.studio).min(self.scale);
        self.set_scale((self.scale * by).clamp(low, self.finest(f.studio)), f);
    }
    /// Slider from the whole recording (0) to the finest scale (1), in equal ratios.
    pub(super) fn set_size(&mut self, k: f32, f: &Frame<'_>) {
        let fit = self.fitted_scale(f.studio);
        self.set_scale(fit * (self.finest(f.studio) / fit).powf(k as f64), f);
    }
    pub(super) fn fit(&mut self, s: &Studio) {
        if let Some((scale, from)) = self.before_fit.take() {
            (self.scale, self.from, self.fitted) = (scale, from, false);
        } else {
            self.before_fit = Some((self.scale, self.from));
            (self.scale, self.from, self.fitted) = (self.fitted_scale(s), 0., true);
        }
    }
    pub(super) fn scroll(&mut self, to: f64, s: &Studio) {
        let end = (s.output_len() - self.width as f64 / self.scale).max(0.);
        // An edit can leave the view past the end. Do not jump back at once.
        self.from = to.clamp(0., end.max(self.from));
    }
    fn view(&mut self, width: f32, pressed: bool, f: &Frame<'_>) {
        let s = &*f.studio;
        let old = std::mem::replace(&mut self.width, width);
        if self.scale == 0. {
            (self.scale, self.fitted) = (self.fitted_scale(s), true);
        } else if self.fitted && old != width {
            self.scale *= (width / old) as f64;
        }
        let shown = width as f64 / self.scale;
        let end = (s.output_len() - shown).max(0.);
        if self.from >= s.output_len() {
            self.from = end;
        }
        let now = s.output_at(f.time);
        // A press was aimed at the page shown so far. That one stays for this frame.
        if !pressed && (std::mem::take(&mut self.reveal) || f.rate != 0.) && self.drag.is_none()
            && !(self.from..=self.from + shown).contains(&now)
        {
            self.from = (now - shown * if f.rate < 0. { 0.9 } else { 0.1 }).clamp(0., end);
        }
    }

    pub(super) fn timeline(&mut self, c: &mut Canvas, r: Rect, rows: &[usize], f: &Frame<'_>) {
        let s = &*f.studio;
        self.view((r.width() - 192.).max(1.), c.p.ctx().input(|i| i.pointer.any_pressed()), f);
        let area = Rect::from_min_max(pos2(r.left() + 169., r.top() + RULER), pos2((r.right() - 1.).max(r.left() + 169.), r.bottom() - 1.));
        let rows_end = rows.len().checked_sub(1).map_or(ROWS, |j| row(j).0 + row(j).1);
        let x = Axis {
            area,
            rows: Rect::from_min_max(pos2(area.left(), r.top() + ROWS), pos2(area.right(), r.top() + rows_end)),
            left: r.left() + 180.,
            width: self.width,
            scale: self.scale,
            from: self.from,
        };
        self.axis = Some(x);
        self.header(c, r, f);
        self.left_column(c, r, rows, f);
        let all = c.p.clone();
        c.p = all.with_clip_rect(area.intersect(all.clip_rect()));
        c.hit(Rect::from_min_max(area.min, pos2(area.right(), x.rows.top())), Hit::Ruler);
        c.hit(x.rows, Hit::Rows);
        ruler(&c.p, &x, r.top());
        let lanes: Vec<_> = rows.iter().enumerate().map(|(j, &i)| {
            let (y, h) = row(j);
            (i, Rect::from_min_max(pos2(area.left(), r.top() + y), pos2(area.right(), r.top() + y + h)))
        }).collect();
        for (_, a) in &lanes {
            c.p.rect_filled(*a, 0., ROW);
        }
        self.clips(c, &x, &lanes, s);
        for (j, &(i, a)) in lanes.iter().enumerate() {
            self.events(c, &x, i, a.top() + if j == 0 { 31. } else { 5. }, f);
        }
        self.overlays(c, &x, r.top(), f);
        c.p = all;
        if x.extent(s) > x.shown() * 1.0001 {
            let a = Rect::from_min_max(pos2(x.left, x.rows.bottom()), pos2(x.left + x.width, r.bottom()));
            let (wide, free) = x.handle(s);
            let left = a.left() + free * (x.from / (x.extent(s) - x.shown())).clamp(0., 1.) as f32;
            c.p.rect_filled(rect(left, r.bottom() - 5.5, wide, 5.), 2.5, RAIL);
            c.hit(a, Hit::Slide(Handle::Scroll));
        }
    }

    fn header(&mut self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let y = r.top() + 20.5;
        line(&c.p, pos2(r.left() + 1., r.top() + 40.5), pos2(r.right() - 1., r.top() + 40.5), 1., LINE);
        let end = 14. + label(&c.p, pos2(r.left() + 14., y), Align2::LEFT_CENTER, "My actions", 18., INK);
        let tabs = Rect::from_center_size(pos2(r.left() + (end + 10.).max(116.) + 11., y), vec2(30., 30.));
        c.face(tabs, 7., None);
        icon(&c.p, tabs.center(), "tabs", 22., DIM);
        c.hit(tabs, Hit::Open(Menu::Tab));
        let word = width(&c.p, "View", 18.);
        let view = Rect::from_min_max(pos2(r.right() - 158. - word, y - 16.5), pos2(r.right() - 130., y + 16.5));
        c.face(view.expand2(vec2(6., 0.)), 7., None);
        label(&c.p, view.left_center(), Align2::LEFT_CENTER, "View", 18., INK);
        icon(&c.p, pos2(r.right() - 143., y), "down", 18., DIM);
        c.hit(view, Hit::Open(Menu::View));
        let wide = (width(&c.p, "Clean Up", 18.) + 20.).max(98.);
        let clean = rect(view.left() - 16. - wide, y - 16.5, wide, 33.);
        let ok = self.can(Act::CleanUp, f);
        if ok {
            c.button(clean, "Clean Up", 18., Hit::Do(Act::CleanUp), None);
        } else {
            label(&c.p, clean.center(), Align2::CENTER_CENTER, "Clean Up", 18., OFF);
        }
        c.tip(Side::Left(clean), clean, if f.studio.can_clean() {
            "Speed up idle parts over 2.6 s to 800%"
        } else {
            "No idle parts over 2.6 s"
        });
        let fit = self.fitted_scale(f.studio);
        let k = (self.scale / fit).ln() / (self.finest(f.studio) / fit).ln();
        c.slider(rect(r.right() - 116., y - 11., 100., 22.), k as f32, 5., Handle::Scale);
    }

    fn left_column(&mut self, c: &mut Canvas, r: Rect, rows: &[usize], f: &Frame<'_>) {
        line(&c.p, pos2(r.left() + 168.5, r.top() + 41.), pos2(r.left() + 168.5, r.bottom() - 1.), 1., LINE);
        self.playhead_time(c, pos2(r.left() + 14., r.top() + 69.), false, f);
        let a = rect(r.left() + 122., r.top() + 51., 36., 36.);
        let on = !self.snap_off;
        c.face(a, 7., on.then_some(HOVER));
        icon(&c.p, a.center(), "snap", 23., if on { WHITE } else { DIM });
        c.hit(a, Hit::Do(Act::Snap));
        c.tip(Side::Below(a), a, Act::Snap.tip());
        for (j, &i) in rows.iter().enumerate() {
            let y = r.top() + row(j).0 + row(j).1 / 2.;
            icon(&c.p, pos2(r.left() + 23.5, y), NAMES[i], 19., SOFT);
            label(&c.p, pos2(r.left() + 41., y), Align2::LEFT_CENTER, NAMES[i], 18., SOFT);
        }
    }
    /// The blue time. A click opens a field in its place.
    pub(super) fn playhead_time(&mut self, c: &mut Canvas, at: Pos2, bar: bool, f: &Frame<'_>) {
        self.clock_at[bar as usize] = Some(at);
        if self.clock.as_ref().is_some_and(|k| k.bar == bar) {
            return;
        }
        let text = clock(f.studio.output_at(f.time));
        // Beside the ruler an hour and more has to leave room for Snap.
        let room = if bar { f32::INFINITY } else { 104. };
        let bold = |z| c.p.layout_no_wrap(text.clone(), FontId::new(z, theme::title_family(c.p.ctx())), TIME).size().x;
        let size = (26. * (room / bold(26.)).min(1.)).max(16.);
        let w = title(&c.p, at, &text, size, TIME);
        c.hit(rect(at.x - 4., at.y - 17., w + 8., 34.), Hit::Clock(bar));
    }

    /// A cut that shows the join mark. Not the one that is being dragged.
    fn joined(&self, i: usize, s: &Studio) -> bool {
        let dragged = matches!(self.drag, Some(Drag::Edge(e)) if e.moved && i == e.clip + e.right as usize);
        !dragged && s.joint(i) == Joint::Through
    }
    fn clips(&self, c: &Canvas, x: &Axis, lanes: &[(usize, Rect)], s: &Studio) {
        let Some(&(_, first)) = lanes.first() else { return };
        let cuts = s.cut_times();
        let mut i = cuts.count(|t| x.x(t) <= x.area.left()).saturating_sub(1);
        // The speed shows at any width.
        let stripe = |a: f32, b: f32, on: bool| if on {
            c.p.rect_filled(Rect::from_min_max(pos2(a, first.top() + 3.), pos2(b, first.top() + 8.)), 1.5, theme::ACCENT);
        };
        while i < s.clips().len() {
            let (a, b) = x.span(i, s);
            if a > x.area.right() {
                break;
            }
            let chosen = self.selected == Some(i);
            if b - a < 3. && !chosen {
                // Too narrow for its own frame. Of all that start within 3 points the last one counts, too.
                for (_, lane) in lanes {
                    c.p.rect_filled(Rect::from_min_max(pos2(a, lane.top()), pos2(a + 2., lane.bottom())), 0., CLIP_LINE);
                }
                let last = cuts.count(|t| x.x(t) < a + 3.).saturating_sub(1).max(i + 1);
                stripe(a, a + 2., s.sped(i..last));
                i = self.selected.filter(|n| (i + 1..last).contains(n)).unwrap_or(last);
                continue;
            }
            let clip = s.clips()[i];
            for (_, lane) in lanes {
                let r = Rect::from_min_max(pos2(a + 0.5, lane.top()), pos2(b - 0.5, lane.bottom()));
                if chosen { boxed(&c.p, r, 4., CHOSEN, 2., LABEL) } else { boxed(&c.p, r, 4., CLIP, 1., CLIP_LINE) }
            }
            stripe(a + 1., (b - 1.).max(a + 2.), clip.speed != 1.);
            let joined = |i| self.joined(i, s);
            let y = first.top() + 18.5;
            let left = a.max(x.area.left()) + if joined(i) && a >= x.area.left() { 17. } else { 8. };
            let room = b.min(x.area.right()) - left - if joined(i + 1) { 14. } else { 5. };
            if let Some(text) = names(clip.speed).into_iter().flatten().find(|t| width(&c.p, t, 16.) <= room) {
                label(&c.p, pos2(left, y), Align2::LEFT_CENTER, text, 16., LABEL);
            }
            i += 1;
        }
        // Over both neighbours.
        let mut last = f32::NEG_INFINITY;
        let mut i = cuts.count(|t| x.x(t) < x.area.left() - 12.);
        while i < s.clips().len() && x.x(cuts.at(i)) < x.area.right() + 12. {
            let at = x.x(cuts.at(i));
            if self.joined(i, s) && at - last >= 24. {
                icon(&c.p, pos2(at, first.top() + 18.5), "through", 24., WHITE);
                last = at;
            }
            i = cuts.count(|t| x.x(t) < at + 3.).max(i + 1);
        }
    }

    /// Blocks of one row, from the right. A later one covers an earlier one.
    fn events(&self, c: &mut Canvas, x: &Axis, i: usize, y: f32, f: &Frame<'_>) {
        let s = &*f.studio;
        let mut next = s.last_shown(i, s.recorded_at(x.at(x.area.right())) + 1.);
        let mut last = f32::INFINITY;
        while let Some(k) = next {
            let start = s.actions()[k].start;
            let Some(clip) = s.clip_at(start) else { return };
            let left = x.x(s.output_at(start));
            if last - left >= 4. {
                self.event(c, x, i, k, pos2(left, y), x.span(clip, s).1 - left, last, f);
                last = left;
            }
            if left < x.area.left() {
                break; // Everything earlier lies under this one.
            }
            // One block per 4 points keeps a full row cheap.
            let before = s.recorded_at(x.at(last - 4.).max(0.));
            next = s.last_shown(i, before.min(start.next_down()));
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn event(&self, c: &mut Canvas, x: &Axis, i: usize, k: usize, at: Pos2, room: f32, next: f32, f: &Frame<'_>) {
        let s = &*f.studio;
        let a = &s.actions()[k];
        let camera = i == 1 && matches!(a.caption.as_str(),
            "Turned the view" | "Moved the view" | "Zoomed in" | "Zoomed out" | "Zoomed the view");
        let text = if i == 0 { &a.keys } else { &a.caption };
        let inner = if i == 0 { width(&c.p, text, 17.) } else { 18. };
        let long = if i == 0 { 0. } else { (a.length / s.clips()[s.clip_at(a.start).unwrap_or(0)].speed * x.scale) as f32 };
        let wide = if i == 0 { inner + 18. } else { long.max(30.) }.min(room);
        let (fill, edge, ink) = [
            (rgb(0x2b1f0c), rgb(0xa36a1c), rgb(0xffd59a)),
            (rgb(0x19191c), rgb(0x39393f), SOFT),
            (rgb(0x1d1730), rgb(0x5d4796), rgb(0xd8c9ff)),
        ][i];
        let fade = |v: Color| v.gamma_multiply(if s.hidden(k) { 0.38 } else { 1. });
        // Rows of slivers read better as plain marks.
        let fits = wide >= inner + 10. && next - at.x >= 8.;
        let b = Rect::from_min_size(at, vec2(if fits { wide } else { 2. }, 28.));
        let shown = Rect::from_min_max(b.min, pos2(b.right().min(next), b.bottom())).intersect(x.area);
        if !shown.is_positive() {
            return;
        }
        let p = c.p.with_clip_rect(shown);
        if fits {
            let here = self.stop == Some(k) && (f.time - a.start).abs() < 1.;
            boxed(&p, b, 7., fade(fill), if here { 2. } else { 1. }, if here { WHITE } else { fade(edge) });
            if i == 0 {
                label(&p, b.center(), Align2::CENTER_CENTER, text, 17., fade(ink));
            } else {
                icon(&p, b.center(), if i == 2 { "Agent" } else if camera { "move" } else { "Cursor" }, 18., fade(ink));
            }
        } else {
            p.rect_filled(b, 0., fade(edge));
        }
        let reach = if fits { shown } else { shown.expand2(vec2(2., 0.)) };
        c.hit(reach, Hit::Event(k));
        c.tip(Side::Below(reach), reach, text.clone());
    }

    fn overlays(&self, c: &mut Canvas, x: &Axis, top: f32, f: &Frame<'_>) {
        let s = &*f.studio;
        let bar = |p: &Painter, at: f32, w: f32, color: Color| {
            p.rect_filled(Rect::from_center_size(pos2(at, x.rows.center().y), vec2(w, x.rows.height())), 0., color);
        };
        if let Some(Drag::Edge(e)) = self.drag.filter(|_| s.clips().len() > 0) {
            if e.moved {
                let start = s.cut_times().at(e.clip.min(s.clips().len() - 1));
                bar(&c.p, x.x(start + if e.right { e.from.duration() } else { 0. }), 1., LABEL.gamma_multiply(0.6));
            }
        }
        if let Some((a, b)) = self.range(s) {
            let (a, b) = (x.x(s.output_at(a)), x.x(s.output_at(b)));
            let y = top + 81.;
            c.p.rect_filled(Rect::from_min_max(pos2(a, y), pos2(b, y + 14.)), 0., LABEL.gamma_multiply(0.3));
            c.p.rect_filled(Rect::from_x_y_ranges(a..=b, x.rows.y_range()), 0., WHITE.gamma_multiply(0.05));
            for (out, left, name) in [(false, a, "in"), (true, b - 13., "out")] {
                if self.marks[out as usize].is_some() {
                    let h = rect(left, y, 13., 14.);
                    c.p.rect_filled(h, 2., LABEL);
                    icon(&c.p, h.center(), name, 17., Color::BLACK);
                    c.hit(h.expand2(vec2(2., 2.)), Hit::Mark(out));
                }
            }
        }
        if let Some((Menu::Cut(i), _)) = self.menu {
            self.seam(&c.p, x, i, s);
        }
        if self.snapped {
            let at = match self.drag {
                Some(Drag::Mark(b, _)) => self.marks[b as usize].map(|t| s.output_at(t)),
                Some(Drag::Edge(e)) => s.cut_times().get(e.clip + e.right as usize),
                _ => None,
            };
            if let Some(at) = at {
                bar(&c.p, x.x(at), 1.5, WHITE.gamma_multiply(0.6));
            }
        }
        let head = |p: &Painter, t: f64, color: Color| {
            let at = x.x(s.output_at(t));
            line(p, pos2(at, top + 71.), pos2(at, x.rows.bottom()), 1.5, color);
            p.circle_filled(pos2(at, top + 71.5), 7.5, color);
        };
        let old = if let Some(Drag::Head(t)) = self.drag { Some(t) } else { self.old };
        if let Some(t) = old.filter(|t| *t != f.time) {
            head(&c.p, t, OLD);
        }
        head(&c.p, f.time, WHITE);
    }

    /// Bright line where something was removed before part `i`.
    fn seam(&self, p: &Painter, x: &Axis, i: usize, s: &Studio) {
        if let (Joint::Removed(_), Some(t)) = (s.joint(i), s.cut_times().get(i)) {
            p.rect_filled(Rect::from_center_size(pos2(x.x(t), x.rows.center().y), vec2(4., x.rows.height() + 2.)), 2., LABEL);
        }
    }

    /// Tool under the pointer, what it is about to do, and the numbers beside it.
    pub(super) fn pointer(&self, ui: &egui::Ui, c: &mut Canvas, f: &Frame<'_>) {
        let s = &*f.studio;
        let (Some(m), Some(x)) = (c.mouse, self.axis.filter(|_| !self.watch)) else { return };
        if self.menu.is_some() || self.dialog.is_some() {
            return;
        }
        let p = c.p.with_clip_rect(x.rows.expand2(vec2(14., 0.)));
        let tool = |k: &str, at: Pos2, flip: bool, color: Color| {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            for (w, color) in [(5., Color::BLACK), (2.2, color)] {
                icons::draw(&p, at, k, 28., w, flip, color);
            }
        };
        let yellow = rgb(0xffcc33);
        match self.drag {
            Some(Drag::Edge(e)) => {
                let Some(&now) = s.clips().get(e.clip) else { return };
                let edge = x.x(s.cut_times().at(e.clip + e.right as usize));
                let y = m.y.clamp(x.rows.top(), x.rows.bottom());
                if e.stretch {
                    tool("rate", pos2(edge, y), false, WHITE);
                } else {
                    tool("trim", pos2(edge + if e.right { -9. } else { 9. }, y), !e.right, yellow);
                }
                if e.moved {
                    let change = now.duration() - e.from.duration();
                    c.tip = Some((Side::Pointer(m), if e.stretch { format!("{}%", percent(now.speed)) } else {
                        format!("{}{}", if change < 0. { "-" } else { "+" }, clock(change.abs()))
                    }));
                }
            }
            Some(Drag::Mark(..)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            Some(_) => {}
            None => {
                let hit = c.hits.iter().rev().find(|(a, _)| a.contains(m)).map(|h| h.1);
                match hit {
                    Some(Hit::Mark(_)) => return ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
                    Some(Hit::Clock(_)) => return ui.ctx().set_cursor_icon(CursorIcon::Text),
                    Some(Hit::Rows | Hit::Event(_)) => {}
                    _ => return,
                }
                let Some((i, side)) = x.clip(m, s) else { return };
                if self.tool == Tool::Razor {
                    let at = x.x(s.output_at(self.place(&x, m.x, !self.snap_off, f).0));
                    p.rect_filled(Rect::from_center_size(pos2(at, x.rows.center().y), vec2(1.5, x.rows.height())), 0., RED);
                    return tool("raz", pos2(at + 12., m.y), false, WHITE);
                }
                if side != 0 && f.editable {
                    let (a, b) = x.span(i, s);
                    self.seam(&p, &x, i + (side > 0) as usize, s);
                    if self.tool == Tool::Stretch {
                        tool("rate", pos2(if side < 0 { a } else { b }, m.y), false, WHITE);
                    } else {
                        tool("trim", pos2(if side < 0 { a + 9. } else { b - 9. }, m.y), side < 0, yellow);
                    }
                } else if c.rested && !matches!(hit, Some(Hit::Event(_))) {
                    let clip = s.clips()[i];
                    let name = names(clip.speed)[0].clone().unwrap_or_default();
                    c.tip = Some((Side::Pointer(m), format!("{name}   {}", clock(clip.duration()))));
                }
            }
        }
    }
}

/// What a clip can say about itself, longest first.
fn names(speed: f64) -> [Option<String>; 2] {
    if speed == 1. {
        return [Some("My actions".into()), None];
    }
    let n = percent(speed);
    [Some(format!("My actions [{n}%]")), Some(format!("{n}%"))]
}

fn ruler(p: &Painter, x: &Axis, top: f32) {
    let (step, digits) = step(x.scale);
    let half = step / 2.;
    let first = (x.at(x.area.left() - 60.).max(0.) / half) as u64;
    for i in first.. {
        let t = i as f64 * half;
        let at = x.x(t);
        if at > x.area.right() {
            break;
        }
        let main = i % 2 == 0;
        line(p, pos2(at + 0.5, top + 67.), pos2(at + 0.5, top + if main { 75. } else { 72. }), 1., OFF);
        if main {
            let text = clock(t);
            let text = &text[..text.len() - if digits == 0 { 3 } else { 1 }];
            // Whole numbers only.
            if at >= x.area.left() - 1. && at + width(p, text, 18.) <= x.area.right() {
                label(p, pos2(at, top + 54.), Align2::LEFT_CENTER, text, 18., DIM);
            }
        }
    }
}

#[test]
fn ruler_steps_keep_numbers_apart() {
    assert_eq!(step(0.08), (1000., 0));
    assert_eq!(step(0.4), (500., 1));
    // Two hours in 1180 points.
    assert_eq!(step(1180. / 7_200_000.), (600_000., 0));
    for n in 0..200 {
        let scale = 0.8 * 0.93_f64.powi(n);
        assert!(step(scale).0 * scale >= 72.);
    }
}
#[test]
fn panel_height_follows_the_rows() {
    assert_eq!([1, 2, 3].map(height), [166., 207., 248.]);
}
