//! Text fields: Speed/Duration, and the blue time that takes a typed one.
use super::*;
use crate::model::action_studio::Clip;
use Request as R;

pub(super) struct Dialog {
    clip: usize,
    speed: String,
    duration: String,
    value: f64,
    fresh: bool,
    /// The field that takes the keys.
    row: usize,
}
pub(super) struct Clock {
    /// The one in the playback bar.
    pub bar: bool,
    text: String,
    fresh: bool,
}
impl Clock {
    pub fn new(bar: bool, text: String) -> Self {
        Self { bar, text, fresh: true }
    }
}

/// `6.9`, `0:06.90` or `1:02:03` in ms.
fn read_time(text: &str) -> Option<f64> {
    let mut parts = text.trim().split(':').rev();
    let number = |t: &str| t.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.);
    let mut sum = number(parts.next()?)?;
    for unit in [60., 3600.] {
        if let Some(t) = parts.next() {
            sum += number(t)? * unit;
        }
    }
    parts.next().is_none().then_some(sum * 1000.)
}
fn limit(speed: f64) -> f64 {
    speed.clamp(*SPEEDS.start(), *SPEEDS.end())
}
/// The first press of a key in this frame.
fn key_pressed(ui: &egui::Ui, key: Key) -> Option<usize> {
    ui.input(|i| i.events.iter().position(|e| matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key)))
}
/// The first press of a mouse button that is not on this field.
fn beside(ui: &egui::Ui, at: Rect) -> Option<usize> {
    ui.input(|i| i.events.iter().position(|e| matches!(e, egui::Event::PointerButton { pos, pressed: true, .. } if !at.contains(*pos))))
}
/// One line of text. A new field has the focus and all its text selected.
fn field(ui: &mut egui::Ui, at: Rect, id: egui::Id, text: &mut String, font: FontId, fresh: bool) -> egui::Response {
    let n = text.chars().count();
    if fresh {
        // Before the field itself, so that it takes the text of this frame.
        let mut state = egui::text_edit::TextEditState::default();
        let c = egui::text::CCursor::new;
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(c(0), c(n))));
        state.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
    }
    let edit = egui::TextEdit::singleline(text).id(id).font(font).text_color(TIME).frame(false)
        .margin(egui::Margin::ZERO).vertical_align(egui::Align::Center).desired_width(at.width());
    // egui takes the focus for a press beside a field before the field has read its text. So the field reads first
    // what came before that press, and a new field does not see the press that opened it.
    let press = beside(ui, at);
    let kept = (fresh || press.is_some()).then(|| ui.input_mut(|i| {
        (i.events.split_off(press.unwrap_or(i.events.len())), std::mem::take(&mut i.pointer))
    }));
    let field = ui.put(at, edit);
    if let Some((rest, pointer)) = kept {
        ui.input_mut(|i| {
            i.events.extend(rest);
            i.pointer = pointer;
        });
    }
    if press.is_some() {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    field
}

impl Editor {
    pub(super) fn open_speed(&mut self, s: &Studio) {
        let Some(c) = self.selected.and_then(|i| s.clips().get(i)) else { return };
        self.dialog = Some(Dialog {
            clip: self.selected.unwrap(),
            speed: percent(c.speed),
            duration: clock(c.duration()),
            value: c.speed,
            fresh: true,
            row: 0,
        });
    }
    pub(super) fn close_speed(&mut self, ok: bool, f: &mut Frame<'_>) {
        if let Some(d) = self.dialog.take().filter(|_| ok) {
            if f.studio.clips().get(d.clip).is_some_and(|c| c.speed != d.value) {
                f.run(R::Speed(d.clip, d.value));
            }
        }
    }
    /// Returns the event of this frame that closed it.
    pub(super) fn speed_dialog(&mut self, ui: &mut egui::Ui, c: &mut Canvas, r: Rect, f: &mut Frame<'_>) -> Option<usize> {
        let s = &*f.studio;
        let (Some(d), Some(x)) = (&mut self.dialog, &self.axis) else { return None };
        let Some(&clip) = s.clips().get(d.clip) else {
            self.dialog = None;
            return None;
        };
        let size = vec2(320., 174.);
        // Beside the clip, under the ruler numbers.
        let (a, b) = x.span(d.clip, s);
        let left = if b + 8. + size.x <= r.right() - 8. { b + 8. } else { a - 8. - size.x };
        let at = pos2(left, x.area.top() + 27.).min(r.max - size - vec2(8., 8.)).max(r.min + vec2(8., 8.));
        let a = Rect::from_min_size(at, size);
        boxed(&c.p, a, 9., POP, 1., POP_LINE);
        label(&c.p, at + vec2(18., 24.), Align2::LEFT_CENTER, "Speed/Duration", 18., INK);
        let recorded = |c: &Clip| c.end - c.start;
        let fresh = std::mem::take(&mut d.fresh);
        for (row, name) in ["Speed", "Duration"].into_iter().enumerate() {
            let y = at.y + 44. + 40. * row as f32;
            label(&c.p, pos2(at.x + 18., y + 17.), Align2::LEFT_CENTER, name, 16., SOFT);
            let b = rect(at.x + 118., y, 124., 34.);
            let id = ui.id().with(name);
            let focus = ui.memory(|m| m.has_focus(id)) || (fresh && row == 0);
            if focus {
                d.row = row;
            }
            boxed(&c.p, b, 6., PANEL, if focus { 1.5 } else { 1. }, if focus { BLUE } else { LINE });
            let text = if row == 0 { &mut d.speed } else { &mut d.duration };
            let field = field(ui, b.shrink2(vec2(10., 4.)), id, text, FontId::proportional(17.), fresh && row == 0);
            if field.changed() {
                let typed = if row == 0 {
                    text.trim().trim_end_matches('%').trim_end().parse::<f64>().ok().map(|v| v / 100.)
                } else {
                    read_time(text).map(|ms| recorded(&clip) / ms.max(1.))
                };
                // What is no number asks for nothing: the speed as it is.
                d.value = typed.filter(|v| v.is_finite()).map_or(clip.speed, limit);
                if row == 0 {
                    d.duration = clock(recorded(&clip) / d.value);
                } else {
                    d.speed = percent(d.value);
                }
            }
            if field.lost_focus() {
                d.speed = percent(d.value);
                d.duration = clock(recorded(&clip) / d.value);
            }
        }
        label(&c.p, at + vec2(250., 61.), Align2::LEFT_CENTER, "%", 16., SOFT);
        // A click beside the fields takes the focus away. Nothing else is there to have it.
        if ui.input(|i| i.pointer.any_pressed()) && ui.memory(|m| m.focused().is_none()) {
            let id = ui.id().with(["Speed", "Duration"][d.row]);
            ui.memory_mut(|m| m.request_focus(id));
        }
        for (left, wide, name, ok) in [(118., 88., "Cancel", false), (216., 86., "OK", true)] {
            let b = rect(at.x + left, at.y + 129., wide, 34.);
            c.button(b, name, 16., Hit::Close(ok), Some(if ok { BLUE } else { HOVER }));
        }
        let escape = key_pressed(ui, Key::Escape);
        let end = escape.or_else(|| key_pressed(ui, Key::Enter));
        if end.is_some() {
            self.close_speed(escape.is_none(), f);
        }
        end
    }
    /// Returns the event of this frame that closed it.
    pub(super) fn clock_field(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_>) -> Option<usize> {
        let k = self.clock.as_mut()?;
        let Some(at) = self.clock_at[k.bar as usize].map(|p| rect(p.x, p.y - 17., 130., 34.)) else {
            self.clock = None;
            return None;
        };
        let family = theme::title_family(ui.ctx());
        let id = ui.id().with(("playhead time", k.bar));
        let r = field(ui, at, id, &mut k.text, FontId::new(26., family), std::mem::take(&mut k.fresh));
        // Not lost_focus: a field that closes in its first frame never had it.
        let escape = key_pressed(ui, Key::Escape);
        if escape.is_none() && r.has_focus() {
            return None;
        }
        let time = read_time(&k.text).filter(|_| escape.is_none());
        self.clock = None;
        if let Some(t) = time {
            self.go(f.studio.recorded_at(t), f);
            self.old = None;
        }
        escape.or_else(|| key_pressed(ui, Key::Enter).into_iter().chain(beside(ui, at)).min())
    }
}

#[test]
fn typed_times() {
    for (text, ms) in [("6.9", 6900.), ("0:06.90", 6900.), (" 1:02 ", 62000.), ("1:00:01", 3601000.), ("90", 90000.)] {
        assert_eq!(read_time(text), Some(ms), "{text}");
    }
    for text in ["", "a", "1:", "-3", "1:2:3:4", "NaN", "1:x"] {
        assert_eq!(read_time(text), None, "{text}");
    }
}
