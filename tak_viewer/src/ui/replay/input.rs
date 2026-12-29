//! Keys, pointer and wheel of one frame, in the order they came.
use super::*;
use Request as R;

/// A drag starts after this many points.
const SLACK: f32 = 3.;
impl Editor {
    pub(super) fn input(&mut self, ui: &mut egui::Ui, c: &mut Canvas, r: Rect, f: &mut Frame<'_>, mut field: usize) {
        use eframe::egui::Event::{Cut, Key as Press, MouseWheel, PointerButton, PointerMoved};
        const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;
        let hits = std::mem::take(&mut c.hits);
        let hit = |p| hits.iter().rev().find(|(a, _)| a.contains(p)).copied();
        let (events, now, down, focused) = ui.input(|i| (i.events.clone(), i.modifiers, i.pointer.primary_down(), i.focused));
        // The close came while the drag was running. A release behind it does not finish the drag.
        if f.closing {
            self.cancel(f);
        }
        // The button went up without telling, for example outside the window: nothing after that moves the drag.
        let first = events.iter().find_map(|e| if let PointerButton { button: PRIMARY, pressed, .. } = e { Some(*pressed) } else { None });
        if focused && first.unwrap_or(!down) {
            self.finish(f);
        }
        let drawn = self.layout(f);
        // As far as an event tells. A move before the first one that does is as old as that one.
        let told = |e: &egui::Event| match e {
            Press { modifiers, .. } | PointerButton { modifiers, .. } | MouseWheel { modifiers, .. } => Some(*modifiers),
            _ => None,
        };
        let mut mods = events.iter().find_map(told).unwrap_or(now);
        for (n, event) in events.iter().enumerate() {
            mods = told(event).unwrap_or(mods);
            let typing = n < field;
            match event {
                Press { key, pressed: true, repeat, .. } if !typing => {
                    if *key == Key::Escape {
                        if !repeat {
                            self.escape(f);
                        }
                    } else if self.menu.is_none() && self.drag.is_none() {
                        if let Some(a) = Act::of(mods, *key).filter(|a| !repeat || a.repeats()) {
                            self.act(a, f);
                        }
                    }
                }
                Press { pressed: false, .. } => self.old = None,
                Cut if !typing && self.menu.is_none() && self.drag.is_none() => {
                    if let Some(a) = cut_key(&events[n..], self.held, now, delete_down()) {
                        self.act(a, f);
                    }
                }
                // Another button during a drag means nothing.
                PointerButton { button, pressed: true, .. } if self.drag.is_some() && *button != PRIMARY => {}
                PointerButton { pos, button, pressed: true, .. } => {
                    self.old = None;
                    self.finish(f);
                    // Hit areas are those of the last drawing. If something moved since, the press could mean the
                    // wrong thing. Better none.
                    if self.layout(f) != drawn {
                        continue;
                    }
                    let menu = self.menu.take();
                    let Some((a, h)) = hit(*pos) else { continue };
                    if *button == egui::PointerButton::Secondary && menu.is_none() {
                        self.context(h, *pos, f);
                    } else if *button == PRIMARY {
                        self.press(h, a, *pos, mods.shift, f);
                    }
                }
                PointerMoved(p) => self.motion(*p, mods.shift, f),
                PointerButton { button: PRIMARY, pressed: false, .. } => self.finish(f),
                MouseWheel { unit, delta, .. } if self.menu.is_none() && self.dialog.is_none() && !self.watch => {
                    let delta = *delta * match unit {
                        egui::MouseWheelUnit::Point => 1.,
                        egui::MouseWheelUnit::Line => 40.,
                        egui::MouseWheelUnit::Page => 400.,
                    };
                    if self.panel_area.is_some_and(|a| c.over(a)) {
                        self.panel = (self.panel - delta.y).clamp(0., self.extent);
                    } else if let Some(x) = self.axis.filter(|x| c.over(x.area)) {
                        self.scroll(self.from - (delta.x + delta.y) as f64 / x.scale, f.studio);
                    }
                }
                _ => {}
            }
            // What comes after the close is not for this window any more.
            if f.done.last() == Some(&R::Close) {
                break;
            }
            if !typing && (self.dialog.is_some() || self.clock.is_some()) {
                // The rest belongs to the new field, up to what closes it.
                ui.input_mut(|i| i.events = events[n + 1..].to_vec());
                let end = if self.dialog.is_some() { self.speed_dialog(ui, c, r, f) } else { self.clock_field(ui, f) };
                field = end.map_or(usize::MAX, |k| n + 1 + k + 1);
            }
        }
        self.held = now;
        // Nor does a drag that began in this frame.
        if f.closing {
            self.cancel(f);
        }
        // PointerGone at the window edge does not end a drag. The button does.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.finish(f);
        }
        if !f.done.is_empty() || !events.is_empty() {
            ui.ctx().request_repaint();
        }
        c.hits = hits;
    }
    /// All that decides where things lie.
    fn layout(&self, f: &Frame<'_>) -> impl PartialEq {
        (f.changes, self.scale, self.from, self.panel, self.tab, self.watch, self.hidden, self.marks, self.menu,
            self.dialog.is_some(), self.clock.is_some())
    }
    /// One step per press.
    fn escape(&mut self, f: &mut Frame<'_>) {
        if self.menu.take().is_some() || self.cancel(f) || self.selected.take().is_some() {
        } else if self.tool != Tool::Select {
            self.tool = Tool::Select;
        } else {
            self.watch = false;
        }
    }
    /// Undo the running drag. False if there is none.
    fn cancel(&mut self, f: &mut Frame<'_>) -> bool {
        self.snapped = false;
        match self.drag.take() {
            None => return false,
            Some(Drag::Head(t)) => f.run(R::Seek(t)),
            Some(Drag::Mark(b, t)) => self.marks[b as usize] = t,
            Some(Drag::Edge(e)) => {
                f.run(R::Cancel);
                if f.rate == 0. {
                    f.run(R::Seek(e.time));
                }
            }
            Some(Drag::Slide(h, _, old)) => {
                (self.scale, self.from, self.fitted, self.before_fit) = (old.scale, old.from, old.fitted, old.before_fit);
                self.panel = old.panel;
                match h {
                    Handle::Size => f.run(R::Cursor(old.cursor)),
                    Handle::Label => f.run(R::Label(old.label)),
                    _ => {}
                }
            }
        }
        true
    }
    fn finish(&mut self, f: &mut Frame<'_>) {
        self.snapped = false;
        if let Some(Drag::Edge(e)) = self.drag.take() {
            f.run(R::End);
            if let Some(i) = e.event.filter(|_| !e.moved) {
                self.visit(i, f);
            }
        }
    }
    /// A click on an action: go there. A shortcut opens its settings.
    fn visit(&mut self, i: usize, f: &mut Frame<'_>) {
        let v = &f.studio.actions()[i];
        if v.who == Who::Shortcut {
            self.tab = 1;
            self.panel = 0.;
        }
        self.stop = Some(i);
        f.run(R::Seek(v.start));
    }
    fn context(&mut self, h: Hit, pos: Pos2, f: &Frame<'_>) {
        let s = &*f.studio;
        let Some(x) = self.axis.filter(|_| f.editable && matches!(h, Hit::Rows | Hit::Event(_))) else { return };
        let menu = if let Some(i) = x.joint(pos, s) {
            Menu::Cut(i)
        } else if let Hit::Event(i) = h {
            if s.actions()[i].who != Who::Shortcut {
                return;
            }
            Menu::Event(i)
        } else if let Some((i, _)) = x.clip(pos, s) {
            self.selected = Some(i);
            Menu::Clip(i)
        } else {
            return;
        };
        self.menu = Some((menu, pos));
    }
    fn press(&mut self, h: Hit, a: Rect, pos: Pos2, shift: bool, f: &mut Frame<'_>) {
        let s = &*f.studio;
        match h {
            Hit::Run(q) => {
                if matches!(q, R::Restore(_) | R::Join(_)) {
                    self.selected = None;
                }
                f.run(q);
            }
            Hit::Do(q) => self.act(q, f),
            Hit::Tab(i) => {
                self.tab = i;
                self.panel = 0.;
            }
            Hit::Row(i) => self.hidden[i] = !self.hidden[i],
            Hit::Bar => {}
            Hit::Open(m) => self.menu = Some((m, a.left_bottom() + vec2(0., 4.))),
            Hit::Clock(bar) => self.clock = Some(dialog::Clock::new(bar, clock(s.output_at(f.time)))),
            Hit::Close(ok) => self.close_speed(ok, f),
            Hit::Slide(k) => {
                let old = Look { scale: self.scale, from: self.from, fitted: self.fitted, before_fit: self.before_fit,
                    panel: self.panel, cursor: s.cursor, label: s.label_size };
                self.drag = Some(Drag::Slide(k, a, old));
                self.motion(pos, false, f);
            }
            Hit::Mark(b) => self.drag = Some(Drag::Mark(b, self.marks[b as usize])),
            Hit::Ruler => {
                self.drag = Some(Drag::Head(f.time));
                self.motion(pos, shift, f);
            }
            Hit::Rows | Hit::Event(_) => {
                let Some(x) = self.axis else { return };
                if self.tool == Tool::Razor {
                    if x.clip(pos, s).is_some() {
                        self.cut(self.place(&x, pos.x, !self.snap_off, f).0, f);
                    }
                    return;
                }
                let clip = x.clip(pos, s);
                let event = if let Hit::Event(i) = h { Some(i) } else { None };
                if let Some((i, side)) = clip.filter(|c| c.1 != 0 && f.editable) {
                    if event.is_none() {
                        self.selected = Some(i);
                    }
                    self.drag = Some(Drag::Edge(Edge {
                        clip: i,
                        right: side > 0,
                        stretch: self.tool == Tool::Stretch,
                        x: pos.x,
                        from: s.clips()[i],
                        time: f.time,
                        moved: false,
                        event,
                    }));
                    f.run(R::Begin);
                } else if let Some(i) = event {
                    self.visit(i, f);
                } else {
                    self.selected = clip.map(|c| c.0);
                }
            }
            Hit::Reset => match self.tab {
                0 => f.run(R::Cursor(Cursor::default())),
                _ => {
                    f.run(R::Visibility(true, true, true));
                    f.run(R::Label(22.));
                }
            },
        }
    }
    fn motion(&mut self, p: Pos2, shift: bool, f: &mut Frame<'_>) {
        let s = &*f.studio;
        match self.drag {
            None => {}
            Some(Drag::Head(_)) => {
                let Some(x) = self.axis else { return };
                f.run(R::Seek(self.place(&x, p.x, shift, f).0));
            }
            Some(Drag::Mark(b, _)) => {
                let Some(x) = self.axis else { return };
                let (t, snapped) = self.place(&x, p.x, !self.snap_off, f);
                // A handle stops at the other one.
                let other = self.marks[!b as usize].map(|t| s.output_at(t));
                let at = s.output_at(t);
                if other.is_none_or(|o| if b { at > o } else { at < o }) {
                    self.marks[b as usize] = Some(t);
                    self.snapped = snapped;
                }
            }
            Some(Drag::Slide(h, r, _)) => {
                let d = ((p - r.min) / r.size()).clamp(Vec2::ZERO, Vec2::splat(1.));
                let k = d.x;
                match h {
                    Handle::Scale => self.set_size(((p.x - r.left() - KNOB) / (r.width() - 2. * KNOB)).clamp(0., 1.), f),
                    Handle::Size => f.run(R::Cursor(Cursor { size: 14. + (42. * k).round(), ..s.cursor })),
                    Handle::Label => f.run(R::Label(12. + (28. * k).round())),
                    Handle::Scroll => {
                        let Some(x) = self.axis else { return };
                        // The middle of the handle goes to the pointer.
                        let (wide, free) = x.handle(s);
                        self.scroll((x.extent(s) - x.shown()) * ((p.x - r.left() - wide / 2.) / free.max(1.)).clamp(0., 1.) as f64, s);
                    }
                    Handle::Panel => {
                        self.panel = (d.y * (r.height() + self.extent) - r.height() / 2.).clamp(0., self.extent)
                    }
                }
            }
            Some(Drag::Edge(mut e)) => {
                if !e.moved && (p.x - e.x).abs() < SLACK {
                    return;
                }
                e.moved = true;
                self.selected = Some(e.clip);
                self.drag = Some(Drag::Edge(e));
                let Some(x) = self.axis else { return };
                // Whole hundredths, so that the shown change is the real one.
                let delta = grid((p.x - e.x) as f64 / x.scale);
                let (q, snapped) = if e.stretch { self.stretch(e, delta, &x) } else { self.trim(e, delta, &x, f) };
                self.snapped = snapped;
                f.run(q);
                // Hold the moment under the playhead while its clip changes.
                if f.rate == 0. {
                    f.run(R::Seek(e.time));
                }
            }
        }
    }
    /// The request of a drag this far, and if it snapped.
    fn stretch(&self, e: Edge, delta: f64, x: &timeline::Axis) -> (R, bool) {
        if delta == 0. {
            return (R::Speed(e.clip, e.from.speed), false);
        }
        let recorded = e.from.end - e.from.start;
        let mut length = e.from.duration() + if e.right { delta } else { -delta };
        // Onto the recorded speed.
        let snapped = !self.snap_off && (length - recorded).abs() * x.scale <= timeline::NEAR;
        if snapped {
            length = recorded;
        }
        let speed = if length > 0. { recorded / length } else { *SPEEDS.end() };
        (R::Speed(e.clip, speed.clamp(*SPEEDS.start(), *SPEEDS.end())), snapped)
    }
    fn trim(&self, e: Edge, delta: f64, x: &timeline::Axis, f: &Frame<'_>) -> (R, bool) {
        let s = &*f.studio;
        let (a, b) = (e.from.start, e.from.end);
        if delta == 0. {
            return (R::Trim(e.clip, a, b), false);
        }
        // Pulled inward an edge stays inside, also when something to snap to lies just outside.
        // A part that is shorter already keeps its length.
        let (lo, hi) = match (e.right, delta < 0.) {
            (true, true) => ((a + MIN_PART).min(b), b),
            (true, false) => (b, s.gap(e.clip + 1).1),
            (false, true) => (s.gap(e.clip).0, a),
            (false, false) => (a, (b - MIN_PART).max(a)),
        };
        let mut t = if e.right { b } else { a } + delta * e.from.speed;
        let mut snapped = false;
        if !self.snap_off {
            // Onto something in the recording: an action, the playhead or a mark.
            let near = |v: f64| (v - t).abs() / e.from.speed * x.scale;
            let targets = around(s, t).chain([e.time]).chain(self.marks.into_iter().flatten());
            if let Some(v) = targets.filter(|&v| near(v) <= timeline::NEAR && (lo..=hi).contains(&v))
                .min_by(|a, b| near(*a).total_cmp(&near(*b))) {
                (t, snapped) = (v, true);
            }
        }
        // Not clamp: it panics if rounding ever turns the two around.
        let t = t.max(lo).min(hi);
        (if e.right { R::Trim(e.clip, a, t) } else { R::Trim(e.clip, t, b) }, snapped)
    }
    /// Recorded time under a point of the timeline. Hundredths, or the nearest target within reach and true.
    pub(super) fn place(&self, x: &timeline::Axis, px: f32, snap: bool, f: &Frame<'_>) -> (f64, bool) {
        let s = &*f.studio;
        let at = x.at(px).clamp(0., s.output_len());
        if snap {
            let near = |t: &f64| (s.output_at(*t) - at).abs() * x.scale;
            let cuts = s.cut_times();
            let k = cuts.count(|t| t <= at);
            let head = !matches!(self.drag, Some(Drag::Head(_)));
            let marks = self.marks.into_iter().flatten().filter(|_| head && !matches!(self.drag, Some(Drag::Mark(..))));
            let targets = [k.checked_sub(1), Some(k)].into_iter().flatten()
                .filter_map(|k| cuts.get(k)).map(|t| s.recorded_at(t))
                .chain(around(s, s.recorded_at(at)).filter(|&t| s.kept(t)))
                .chain(head.then_some(f.time)).chain(marks);
            if let Some(t) = targets.filter(|t| near(t) <= timeline::NEAR).min_by(|a, b| near(a).total_cmp(&near(b))) {
                return (t, true);
            }
        }
        (s.recorded_at(grid(at)), false)
    }
}
/// egui-winit sends X with Ctrl or Cmd, and on Windows Delete with Shift, as Cut without a key. The key that goes up
/// behind it tells which. No such key: it is still down. Shift or Ctrl can go up a moment earlier, so what was held
/// in the frame before counts too. In doubt nothing.
pub(super) fn cut_key(after: &[egui::Event], before: egui::Modifiers, now: egui::Modifiers, delete_down: bool) -> Option<Act> {
    let up = after.iter().find_map(|e| match e {
        egui::Event::Key { key: key @ (Key::X | Key::Delete), pressed: false, modifiers, .. } => Some((*key, *modifiers)),
        _ => None,
    });
    let (key, mods) = up.unwrap_or((if delete_down { Key::Delete } else { Key::X }, now));
    let mods = mods | before | if key == Key::Delete { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
    Act::of(mods, key).filter(|_| mods.any())
}
#[cfg(windows)]
fn delete_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_DELETE};
    // SAFETY: asks for the state of one key.
    unsafe { GetKeyState(VK_DELETE.into()) < 0 }
}
/// Only Windows sends Delete as Cut.
#[cfg(not(windows))]
fn delete_down() -> bool {
    false
}
/// Starts of the actions just before and after a recorded time, of every row.
fn around(s: &Studio, t: f64) -> impl Iterator<Item = f64> + '_ {
    (0..LANES.len()).flat_map(move |i| {
        let row = s.lane(i);
        let n = row.partition_point(|&k| s.actions()[k].start <= t);
        [n.checked_sub(1), Some(n)].into_iter().flatten().filter_map(|k| row.get(k)).map(|&k| s.actions()[k].start)
    })
}
