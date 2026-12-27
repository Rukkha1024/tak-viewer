use super::*;
use Request as R;
impl Editor {
    pub(super) fn time(&self, x: f32, s: &Studio) -> f64 {
        let a = self.track.unwrap();
        s.recorded_at(
            s.output_len() * ((x - a.left() + self.scroll) / (a.width() * self.scale)) as f64,
        )
    }
    pub(super) fn popup(&self, c: &mut Canvas, r: Rect, m: Menu, pos: Pos2, f: &Frame<'_>) {
        let s = f.studio;
        let mut items = vec![];
        let mut speed = None;
        match m {
            Menu::Add => items.push(("Zoom at the playhead".into(), "Z", Hit::Add)),
            Menu::View => {
                for (i, n) in tracks::NAMES[..4].iter().enumerate() {
                    items.push((
                        n.to_string(),
                        if self.hidden[i] { "" } else { "✓" },
                        Hit::Row(i),
                    ));
                }
            }
            Menu::Context(Item::Clip(i), t) => {
                speed = Some(i);
                items.push(("Split here".into(), "C", Hit::Run(R::Cut(t))));
                items.push(("Remove".into(), "Del", Hit::Delete));
            }
            Menu::Context(Item::Zoom(i), _) => {
                let off = s.zooms()[i].disabled;
                items.push((
                    if off { "Enable" } else { "Disable" }.into(),
                    "",
                    Hit::Run(R::Disable(i, !off)),
                ));
                items.push(("Remove".into(), "Del", Hit::Delete));
            }
            Menu::Context(Item::Action(i), _) => {
                let h = s.hidden(i);
                let verb = if h { "Show" } else { "Hide" };
                items.push((
                    format!("{verb} this shortcut"),
                    "",
                    Hit::Run(R::Hide(i, false, !h)),
                ));
                items.push((
                    format!("{verb} every {}", s.actions()[i].keys),
                    "",
                    Hit::Run(R::Hide(i, true, !h)),
                ));
            }
        }
        let h = 10. + 29. * items.len() as f32 + if speed.is_some() { 87. } else { 0. };
        let x = pos.x.min(r.right() - 215.).max(r.left());
        let mut y = pos.y.min(r.bottom() - h - 8.).max(r.top());
        c.p.rect(rect(x, y, 207., h), 9., rgb(0x1a1a1d), (1., rgb(0x34343a)));
        y += 5.;
        if let Some(i) = speed {
            label(
                &c.p,
                pos2(x + 12., y + 10.),
                Align2::LEFT_CENTER,
                "Set speed",
                12.,
                DIM,
            );
            y += 24.;
            for (j, v) in [0.5, 1., 1.5, 2., 3., 4., 8., 16.].into_iter().enumerate() {
                let b = rect(
                    x + 5. + 49. * (j % 4) as f32,
                    y + 29. * (j / 4) as f32,
                    49.,
                    29.,
                );
                if s.clips()[i].speed == v {
                    c.p.rect_filled(b, 6., rgb(0x2563eb));
                }
                c.button(b, &format!("{v}×"), Hit::Run(R::Speed(i, v)), false);
            }
            y += 63.;
        }
        for (t, k, h) in items {
            let a = rect(x + 5., y, 197., 29.);
            c.button(a, "", h, false);
            label(
                &c.p.with_clip_rect(a),
                a.left_center() + vec2(8., 0.),
                Align2::LEFT_CENTER,
                t,
                13.,
                INK,
            );
            label(
                &c.p,
                a.right_center() - vec2(8., 0.),
                Align2::RIGHT_CENTER,
                k,
                12.,
                DIM,
            );
            y += 29.;
        }
    }
    pub(super) fn input(&mut self, ui: &egui::Ui, c: &Canvas, f: &Frame<'_>) -> Vec<R> {
        let mut out = vec![];
        let s = f.studio;
        let hit = |p| c.hits.iter().rev().find(|(a, _)| a.contains(p)).copied();
        if let Some((a, h)) = c.mouse.and_then(hit) {
            let icon = match h {
                Hit::Track(_, _) if self.split => egui::CursorIcon::Crosshair,
                Hit::Track(Some(Item::Clip(_) | Item::Zoom(_)), _)
                    if edge(a, c.mouse.unwrap().x) != 0 =>
                {
                    egui::CursorIcon::ResizeHorizontal
                }
                Hit::Slide(Handle::Pad(_)) => egui::CursorIcon::Move,
                _ => egui::CursorIcon::PointingHand,
            };
            ui.ctx().set_cursor_icon(icon);
        }
        let focused = ui.ctx().wants_keyboard_input() || ui.memory(|m| m.any_popup_open());
        let events = ui.input(|i| i.events.clone());
        for event in events {
            use eframe::egui::Event::{Key, MouseWheel, PointerButton, PointerMoved};
            match event {
                Key {
                    key,
                    pressed: true,
                    modifiers, repeat,
                    ..
                } if !focused && !(repeat && key == egui::Key::Space) => {
                    if key == egui::Key::Escape {
                        self.menu = None;
                        self.split = false;
                        self.selected = None;
                        self.watch = false;
                        self.finish(&mut out);
                        continue;
                    }
                    if self.menu.is_some() || self.drag.is_some() {
                        continue;
                    }
                    let ctrl = modifiers.ctrl || modifiers.command;
                    let action = match (ctrl, key) {
                        (true, egui::Key::Z) => {
                            Hit::Run(if modifiers.shift { R::Redo } else { R::Undo })
                        }
                        (true, egui::Key::Y) => Hit::Run(R::Redo),
                        (false, egui::Key::Space) => Hit::Play,
                        (false, egui::Key::C) => Hit::Run(R::Cut(f.time)),
                        (false, egui::Key::Z) => Hit::Add,
                        (false, egui::Key::Delete | egui::Key::Backspace) => Hit::Delete,
                        (false, egui::Key::ArrowLeft | egui::Key::ArrowRight) => {
                            Hit::Step(key == egui::Key::ArrowRight)
                        }
                        _ => continue,
                    };
                    self.command(action, Rect::NOTHING, f, &mut out);
                }
                PointerButton {
                    pos,
                    button,
                    pressed: true,
                    ..
                } => {
                    if self.menu.take().is_some() && hit(pos).is_none() {
                        break;
                    }
                    let Some((a, h)) = hit(pos) else { continue };
                    if button == egui::PointerButton::Secondary {
                        if let Hit::Track(Some(item), _) = h {
                            if let Item::Action(i) = item {
                                if s.actions()[i].who != Who::Shortcut {
                                    continue;
                                }
                            } else {
                                self.select(item);
                            }
                            self.menu = Some((Menu::Context(item, self.time(pos.x, s)), pos));
                        }
                    } else if button == egui::PointerButton::Primary {
                        match h {
                            Hit::Slide(k) => {
                                if matches!(k, Handle::Level(Some(_)) | Handle::Pad(_)) {
                                    out.push(R::Begin);
                                }
                                self.drag = Some(Drag::Slide(k, a));
                                self.motion(pos, f, &mut out);
                            }
                            Hit::Track(item, z) => self.press(item, z, a, pos, f, &mut out),
                            _ => self.command(h, a, f, &mut out),
                        }
                    }
                }
                PointerMoved(p) => self.motion(p, f, &mut out),
                PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => self.finish(&mut out),
                MouseWheel { delta, .. } if self.menu.is_none() && !self.watch => {
                    if self.panel_area.is_some_and(|a| c.over(a)) {
                        self.panel = (self.panel - delta.y).clamp(0., self.extent);
                    } else if let Some(a) = self.track.filter(|&a| c.over(a)) {
                        self.scroll = (self.scroll - delta.x - delta.y)
                            .clamp(0., a.width() * (self.scale - 1.));
                    }
                }
                _ => {}
            }
        }
        // PointerGone at the window edge does not end a drag. The button does.
        if self.drag.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            self.finish(&mut out);
        }
        if !out.is_empty() || ui.input(|i| !i.events.is_empty()) {
            ui.ctx().request_repaint();
        }
        out
    }
    fn finish(&mut self, out: &mut Vec<R>) {
        if matches!(
            self.drag.take(),
            Some(Drag::Part(..) | Drag::Slide(Handle::Level(Some(_)) | Handle::Pad(_), _))
        ) {
            out.push(R::End);
        }
    }
    fn select(&mut self, item: Item) {
        self.selected = Some(item);
        if matches!(item, Item::Zoom(_)) {
            self.tab = 1;
            self.panel = 0.;
        }
    }
    fn command(&mut self, h: Hit, a: Rect, f: &Frame<'_>, out: &mut Vec<R>) {
        let s = f.studio;
        match h {
            Hit::Run(R::Cut(t)) => {
                if s.clips()
                    .get(s.clips().partition_point(|v| v.end <= t))
                    .is_some_and(|v| v.start + 60. < t && v.end > t + 60.)
                {
                    out.push(R::Cut(t));
                    self.selected = None;
                }
            }
            Hit::Run(q) => {
                if matches!(q, R::Pin(_) | R::Clean | R::Undo | R::Redo) {
                    self.selected = None;
                }
                out.push(q);
            }
            Hit::Tab(i) => {
                self.tab = i;
                self.panel = 0.;
                if i != 1 {
                    self.selected = None;
                }
            }
            Hit::Row(i) => self.hidden[i] = !self.hidden[i],
            Hit::Watch => self.watch = !self.watch,
            Hit::Play => {
                if s.output_at(f.time) >= s.output_len() - 1. {
                    out.push(R::Seek(s.recorded_at(0.)));
                }
                out.push(R::Play(!f.playing));
            }
            Hit::Step(next) => {
                let acts = s.actions();
                let t = if next {
                    acts.get(acts.partition_point(|a| a.start <= f.time + 1.))
                        .map_or(s.length(), |a| a.start)
                } else {
                    let n = acts.partition_point(|a| a.start < f.time - 300.);
                    if n == 0 {
                        0.
                    } else {
                        acts[n - 1].start
                    }
                };
                out.push(R::Seek(s.recorded_at(s.output_at(t))));
            }
            Hit::Split => self.split = !self.split,
            Hit::Open(m) => self.menu = Some((m, a.left_bottom() + vec2(0., 4.))),
            Hit::Delete => match self.selected.take() {
                Some(Item::Zoom(i)) => out.push(R::DropZoom(i)),
                Some(Item::Clip(i)) if s.clips().len() > 1 => out.push(R::Remove(i)),
                _ => {}
            },
            Hit::Add => self.add(f.time, s, out),
            Hit::Reset => match self.tab {
                0 => out.push(R::Cursor(Cursor::default())),
                1 => {
                    out.push(R::Zoom(true, Motion::Focused, 2.));
                    if let Some(i) = self.selected_zoom(s) {
                        out.extend([R::Begin, R::Level(i, None), R::Aim(i, None), R::End]);
                    }
                }
                _ => out.extend([R::Visibility(true, true, true), R::Label(22.)]),
            },
            _ => {}
        }
    }
    fn add(&mut self, t: f64, s: &Studio, out: &mut Vec<R>) {
        if s.length() > 0. {
            self.select(Item::Zoom(s.zooms().len()));
            let a = t.min((s.length() - 600.).max(0.));
            out.extend([R::Add(a), R::Seek((a + 700.).min(s.length()))]);
        }
    }
    fn press(
        &mut self,
        item: Option<Item>,
        zoom: bool,
        a: Rect,
        pos: Pos2,
        f: &Frame<'_>,
        out: &mut Vec<R>,
    ) {
        let s = f.studio;
        let t = self.time(pos.x, s);
        if self.split {
            self.split = false;
            return self.command(Hit::Run(R::Cut(t)), a, f, out);
        }
        self.selected = None;
        let Some(item) = item else {
            if zoom && s.visible_zooms(t, t + 150.).next().is_none() {
                self.add(t, s, out);
            } else {
                self.drag = Some(Drag::Head);
                out.push(R::Seek(t));
            }
            return;
        };
        let e = edge(a, pos.x);
        let (start, end, rate) = match item {
            Item::Action(i) => {
                let v = &s.actions()[i];
                if v.who == Who::Shortcut {
                    self.tab = 2;
                    self.panel = 0.;
                }
                out.push(R::Seek(s.recorded_at(s.output_at(v.start + 250.))));
                return;
            }
            Item::Zoom(i) => {
                let v = s.zooms()[i];
                (v.start, v.end, 1.)
            }
            Item::Clip(i) => {
                self.select(item);
                if e == 0 {
                    out.push(R::Seek(t));
                    return;
                }
                let v = s.clips()[i];
                (v.start, v.end, v.speed)
            }
        };
        self.select(item);
        out.push(R::Begin);
        self.drag = Some(Drag::Part(
            item,
            e,
            pos.x,
            start,
            end,
            rate * s.output_len() / (self.track.unwrap().width() * self.scale) as f64,
        ));
    }
    fn motion(&mut self, p: Pos2, f: &Frame<'_>, out: &mut Vec<R>) {
        let s = f.studio;
        match self.drag {
            None => {}
            Some(Drag::Head) => out.push(R::Seek(self.time(p.x, s))),
            Some(Drag::Slide(h, r)) => {
                let d = ((p - r.min) / r.size()).clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.));
                let k = d.x;
                match h {
                    Handle::Scale => {
                        self.scale = 1. + (k * 50.).round() / 10.;
                        let w = self.track.unwrap().width();
                        self.scroll = w
                            * (self.scale * (s.output_at(f.time) / s.output_len().max(1.)) as f32
                                - 0.5);
                    }
                    Handle::Size => out.push(R::Cursor(Cursor {
                        size: 14. + (42. * k).round(),
                        ..s.cursor
                    })),
                    Handle::Label => out.push(R::Label(12. + (28. * k).round())),
                    Handle::Level(i) => {
                        let v = (12. + (28. * k).round()) as f64 / 10.;
                        let (on, m, _) = s.zoom_settings();
                        out.push(if let Some(i) = i {
                            R::Level(i, Some(v))
                        } else {
                            R::Zoom(on, m, v)
                        });
                    }
                    Handle::Pad(i) => out.push(R::Aim(
                        i,
                        Some(std::array::from_fn(|j| s.size()[j] * d[j] as f64)),
                    )),
                    Handle::Scroll => {
                        self.scroll = r.width() * (k * self.scale - 0.5).clamp(0., self.scale - 1.)
                    }
                    Handle::Panel => {
                        self.panel = (d.y * (r.height() + self.extent) - r.height() / 2.)
                            .clamp(0., self.extent)
                    }
                }
            }
            Some(Drag::Part(item, e, x, a, b, rate)) => {
                if (p.x - x).abs() < 3.
                    && match item {
                        Item::Clip(i) => {
                            s.clips().get(i).is_some_and(|v| v.start == a && v.end == b)
                        }
                        Item::Zoom(i) => {
                            s.zooms().get(i).is_some_and(|v| v.start == a && v.end == b)
                        }
                        _ => true,
                    }
                {
                    return;
                }
                let delta = (p.x - x) as f64 * rate;
                let (lo, hi) = match item {
                    Item::Clip(i) => {
                        let v = s.clips();
                        (
                            if i == 0 { 0. } else { v[i - 1].end },
                            v.get(i + 1).map_or(s.length(), |c| c.start),
                        )
                    }
                    Item::Zoom(i) => {
                        let mut lo: f64 = 0.;
                        let mut hi = s.length();
                        for (j, z) in s.zooms().iter().enumerate() {
                            if i != j {
                                if z.end <= a {
                                    lo = lo.max(z.end);
                                }
                                if z.start >= b {
                                    hi = hi.min(z.start);
                                }
                            }
                        }
                        (lo, hi)
                    }
                    _ => return,
                };
                let (start, end) = match e {
                    -1 => ((a + delta).max(lo).min(b - 300.), b),
                    1 => (a, (b + delta).min(hi).max(a + 300.)),
                    _ => {
                        let t = (a + delta).max(lo).min(hi - (b - a));
                        (t, t + (b - a))
                    }
                };
                if start < lo || end > hi {
                    return;
                }
                out.push(match item {
                    Item::Clip(i) => R::Trim(i, start, end),
                    Item::Zoom(i) => R::Resize(i, start, end),
                    _ => return,
                });
            }
        }
    }
}
fn edge(a: Rect, x: f32) -> i8 {
    let w = 9f32.min(a.width() / 3.);
    if x < a.left() + w {
        -1
    } else if x > a.right() - w {
        1
    } else {
        0
    }
}
