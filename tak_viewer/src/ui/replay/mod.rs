//! Use one Editor per recording, inside a margin-free central panel.
use crate::model::action_studio::{Cursor, Effect, Joint, Point, Studio, Who, LANES, MIN_PART, SPEEDS};
use crate::ui::theme;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32 as Color, CursorIcon, FontId, Key, Painter, Pos2, Rect, Shape, TextureId, Vec2,
};
mod dialog;
mod icons;
mod input;
mod keys;
mod menu;
mod preview;
mod settings;
mod timeline;
use icons::icon;
use keys::Act;
pub use preview::{Picture, Pointer};
#[cfg(test)]
mod tests;

/// What one frame shows, and what its input does.
pub struct Frame<'a> {
    pub studio: &'a mut Studio,
    pub time: f64,
    /// 0 = stopped, 1 = as edited, negative = backwards.
    pub rate: f64,
    pub picture: Option<Picture>,
    pub pointer: Option<Pointer>,
    pub estimated: bool,
    /// False when this window can no longer keep edits. Play, seek and marks still work.
    pub editable: bool,
    /// The window closes after this frame. A running drag is undone.
    pub closing: bool,
    /// Requests of this frame in order, already applied. Close is left to the caller.
    pub done: Vec<Request>,
    /// How many of them changed something that is saved.
    pub changes: usize,
}
impl Frame<'_> {
    /// Apply at once, so that the next input of the same frame sees it.
    fn run(&mut self, q: Request) {
        match q {
            Request::Seek(t) => self.time = t,
            Request::Play(rate) => self.rate = rate,
            Request::Close => {}
            _ if !self.editable => return,
            _ => self.changes += q.apply(self.studio) as usize,
        }
        // Never inside removed time.
        self.time = self.studio.recorded_at(self.studio.output_at(self.time));
        self.done.push(q);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    #[serde(skip)]
    Seek(f64),
    /// Playback rate. 0 stops.
    #[serde(skip)]
    Play(f64),
    /// Close the window.
    #[serde(skip)]
    Close,
    Cut(f64),
    Remove(usize),
    Pin(usize),
    Speed(usize, f64),
    Trim(usize, f64, f64),
    /// Recorded ms from and to. The rest closes up.
    Extract(f64, f64),
    Restore(usize),
    Join(usize),
    Clean,
    Hide(usize, bool, bool),
    Visibility(bool, bool, bool),
    Label(f32),
    Cursor(Cursor),
    #[serde(skip)]
    Begin,
    #[serde(skip)]
    End,
    /// Drop the running drag and its changes.
    #[serde(skip)]
    Cancel,
    Undo,
    Redo,
}
impl Request {
    /// Tells if anything changed. Seek, Play and Close are not about the edits.
    pub fn apply(self, s: &mut Studio) -> bool {
        use Request::*;
        match self {
            Seek(_) | Play(_) | Close => false,
            Cut(t) => s.cut(t),
            Remove(i) => s.remove_clip(i),
            Pin(i) => s.pin(i),
            Extract(a, b) => s.extract(a, b),
            Restore(i) => s.restore(i),
            Join(i) => s.join(i),
            Speed(i, v) => s.set_speed(i, v),
            Trim(i, a, b) => s.trim(i, a, b),
            Clean => s.clean_up(),
            Hide(i, all, h) => if all { s.hide_key(i, h) } else { s.set_hidden(i, h) },
            Visibility(k, o, m) => {
                let singles = o != s.singles;
                if singles {
                    s.set_singles(o);
                }
                s.set_visibility(k, m) || singles
            }
            Label(v) => std::mem::replace(&mut s.label_size, v) != v,
            Cursor(c) => std::mem::replace(&mut s.cursor, c) != c,
            Begin => {
                s.begin_drag();
                false
            }
            End => {
                s.end_drag();
                false
            }
            Cancel => {
                s.cancel_drag();
                false
            }
            Undo => s.undo(),
            Redo => s.redo(),
        }
    }
}
/// Tools from the top of the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tool {
    #[default]
    Select,
    Ripple,
    Stretch,
    Razor,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Tab,
    View,
    Clip(usize),
    /// Cut before this part.
    Cut(usize),
    Event(usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Scale,
    Size,
    Label,
    Scroll,
    Panel,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Run(Request),
    Do(Act),
    Tab(usize),
    Row(usize),
    Open(Menu),
    Slide(Handle),
    Ruler,
    /// Playback bar beside its buttons. Takes the click from the picture behind it.
    Bar,
    /// The rows. Position decides on clip, edge or empty row.
    Rows,
    Event(usize),
    /// In or Out handle.
    Mark(bool),
    /// Blue time in the playback bar or beside the ruler.
    Clock(bool),
    Reset,
    /// OK or Cancel of Speed/Duration.
    Close(bool),
}
/// Drag of a clip edge. `right` = its end.
#[derive(Clone, Copy)]
struct Edge {
    clip: usize,
    right: bool,
    stretch: bool,
    x: f32,
    from: crate::model::action_studio::Clip,
    /// Playhead when the drag began.
    time: f64,
    moved: bool,
    /// Action under the press. It takes the click if no drag follows.
    event: Option<usize>,
}
/// What sliders and scroll bars change.
#[derive(Clone, Copy)]
struct Look {
    scale: f64,
    from: f64,
    fitted: bool,
    before_fit: Option<(f64, f64)>,
    panel: f32,
    cursor: Cursor,
    label: f32,
}
#[derive(Clone, Copy)]
enum Drag {
    /// Playhead, and where it was.
    Head(f64),
    /// Slider, its place, and the values before.
    Slide(Handle, Rect, Look),
    Mark(bool, Option<f64>),
    Edge(Edge),
}
#[derive(Default)]
pub struct Editor {
    pub notice: String,
    /// The first line of the notice says why a save failed.
    pub failed: bool,
    tab: usize,
    tool: Tool,
    snap_off: bool,
    selected: Option<usize>,
    /// In and Out, recorded ms.
    marks: [Option<f64>; 2],
    /// Action that a jump or click went to.
    stop: Option<usize>,
    /// Playhead before a jump, until its key goes up.
    old: Option<f64>,
    watch: bool,
    hidden: [bool; 3],
    /// Points per output ms. 0 before the first frame.
    scale: f64,
    /// Output ms at the left end.
    from: f64,
    width: f32,
    fitted: bool,
    /// Scale and left end before `\`.
    before_fit: Option<(f64, f64)>,
    reveal: bool,
    panel: f32,
    extent: f32,
    menu: Option<(Menu, Pos2)>,
    dialog: Option<dialog::Dialog>,
    clock: Option<dialog::Clock>,
    /// Left middle of the blue times: beside the ruler, in the playback bar.
    clock_at: [Option<Pos2>; 2],
    drag: Option<Drag>,
    /// Shift and Ctrl at the end of the last frame.
    held: egui::Modifiers,
    /// The dragged edge or mark sits on a target.
    snapped: bool,
    axis: Option<timeline::Axis>,
    panel_area: Option<Rect>,
    #[cfg(test)]
    hits: Vec<(Rect, Hit)>,
}
const BACK: Color = rgb(0x050505);
const PANEL: Color = rgb(0x0d0d0e);
const LINE: Color = rgb(0x222225);
const INK: Color = rgb(0xececee);
const SOFT: Color = rgb(0xc9c9ce);
const DIM: Color = rgb(0x8d8d94);
const OFF: Color = rgb(0x55555b);
const TIME: Color = rgb(0xa9bdfb);
const BLUE: Color = rgb(0x2563eb);
const HOVER: Color = rgb(0x2a2a2e);
const ON: Color = rgb(0x39393e);
const BOX: Color = rgb(0x151517);
const RAIL: Color = rgb(0x3a3a3f);
const LABEL: Color = rgb(0xcfdcff);
const RED: Color = rgb(0xff6b70);
const OLD: Color = rgb(0x5b5b62);
const POP: Color = rgb(0x1a1a1d);
const POP_LINE: Color = rgb(0x34343a);
const WHITE: Color = Color::WHITE;
/// Radius of a slider knob.
const KNOB: f32 = 8.;
/// Pointer rest before a tooltip, in seconds.
const REST: f32 = 0.4;
const fn rgb(v: u32) -> Color {
    Color::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
/// Text at a point. Returns its width.
fn label(p: &Painter, at: Pos2, align: Align2, s: impl ToString, z: f32, c: Color) -> f32 {
    p.text(at, align, s.to_string(), FontId::proportional(z), c).width()
}
fn title(p: &Painter, at: Pos2, s: &str, z: f32, c: Color) -> f32 {
    p.text(at, Align2::LEFT_CENTER, s, FontId::new(z, theme::title_family(p.ctx())), c).width()
}
fn width(p: &Painter, s: &str, z: f32) -> f32 {
    p.layout_no_wrap(s.to_owned(), FontId::proportional(z), INK).size().x
}
fn line(p: &Painter, a: Pos2, b: Pos2, w: f32, c: Color) {
    p.line_segment([a, b], (w, c));
}
/// Rectangle with its stroke inside. epaint 0.29 paints strokes outside.
fn boxed(p: &Painter, r: Rect, round: f32, fill: Color, w: f32, edge: Color) {
    p.rect(r.shrink(w), (round - w).max(0.), fill, (w, edge));
}
/// Output ms as `m:ss.cc`.
fn clock(t: f64) -> String {
    let n = (t / 10.).round().max(0.) as u64;
    format!("{}:{:02}.{:02}", n / 6000, n / 100 % 60, n % 100)
}
/// The hundredth of a second that `clock` shows, in ms.
fn grid(t: f64) -> f64 {
    (t / 10.).round() * 10.
}
/// Speed in percent. Two decimals only if it is not whole.
fn percent(speed: f64) -> String {
    let n = (speed * 1e4).round() as u64;
    match n % 100 {
        0 => format!("{}", n / 100),
        r if r % 10 == 0 => format!("{}.{}", n / 100, r / 10),
        r => format!("{}.{r:02}", n / 100),
    }
}
/// Where a tooltip goes.
#[derive(Clone, Copy)]
enum Side {
    Below(Rect),
    Left(Rect),
    Pointer(Pos2),
}
struct Canvas {
    p: Painter,
    mouse: Option<Pos2>,
    /// Start of the press while the button is down.
    press: Option<Pos2>,
    rested: bool,
    hits: Vec<(Rect, Hit)>,
    tip: Option<(Side, String)>,
}
impl Canvas {
    fn over(&self, r: Rect) -> bool {
        self.mouse
            .is_some_and(|m| r.contains(m) && self.p.clip_rect().contains(m))
    }
    fn hit(&mut self, r: Rect, h: Hit) {
        let r = r.intersect(self.p.clip_rect());
        if r.is_positive() {
            self.hits.push((r, h));
        }
    }
    fn tip(&mut self, side: Side, over: Rect, text: impl Into<String>) {
        if self.rested && self.over(over) {
            self.tip = Some((side, text.into()));
        }
    }
    /// Fill of a button for the pointer over it. Nothing at rest.
    fn face(&mut self, r: Rect, round: f32, on: Option<Color>) {
        let pressed = self.press.is_some_and(|p| r.contains(p)) && self.over(r);
        let fill = on.or(if pressed { Some(ON) } else { self.over(r).then_some(HOVER) });
        if let Some(fill) = fill {
            self.p.rect_filled(r, round, fill);
        }
    }
    fn button(&mut self, r: Rect, s: &str, z: f32, h: Hit, on: Option<Color>) {
        self.face(r, 7., on);
        label(&self.p, r.center(), Align2::CENTER_CENTER, s, z, if on == Some(BLUE) { WHITE } else { INK });
        self.hit(r, h);
    }
    fn slider(&mut self, r: Rect, k: f32, thick: f32, h: Handle) {
        let (a, b) = (r.left_center(), r.right_center());
        // The knob of the timeline size stays on its line.
        let inset = vec2(if h == Handle::Scale { KNOB } else { 0. }, 0.);
        let t = (a + inset).lerp(b - inset, k.clamp(0., 1.));
        let bar = |a: Pos2, b: Pos2| Rect::from_min_max(a - vec2(0., thick / 2.), b + vec2(0., thick / 2.));
        self.p.rect_filled(bar(a, b), thick / 2., RAIL);
        self.p.rect_filled(bar(a, t), thick / 2., rgb(0xd9d9dd));
        self.p.circle_filled(t, KNOB, WHITE);
        self.hit(r, Hit::Slide(h));
    }
}
impl Editor {
    /// Points per output ms and output ms at the left end, for pictures of a certain place.
    #[cfg(test)]
    pub fn look(&mut self, scale: f64, from: f64) {
        (self.scale, self.from, self.fitted) = (scale, from, false);
    }
    /// Right end of the fitted recording.
    #[cfg(test)]
    pub fn edge_x(&self) -> f32 {
        self.axis.map_or(0., |x| x.left + x.width)
    }
    pub fn show(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_>) {
        // Keys before this event belong to a field. What closes it is the last one of them.
        let mut field = if self.dialog.is_some() || self.clock.is_some()
            || ui.ctx().wants_keyboard_input() || ui.memory(|m| m.any_popup_open()) { usize::MAX } else { 0 };
        let r = ui.available_rect_before_wrap();
        ui.allocate_rect(r, egui::Sense::hover());
        let mouse = ui.input(|i| i.pointer.hover_pos());
        let rest = ui.input(|i| i.pointer.time_since_last_movement());
        if mouse.is_some() && rest < REST {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(REST - rest));
        }
        let mut c = Canvas {
            p: ui.painter_at(r),
            // What lies under a menu or the dialog does not react.
            mouse: mouse.filter(|_| self.menu.is_none() && self.dialog.is_none()),
            press: ui.input(|i| i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten()),
            rested: rest >= REST && self.drag.is_none(),
            hits: vec![],
            tip: None,
        };
        let rows: Vec<_> = (0..3)
            .filter(|&i| !self.hidden[i] && (i != 2 || !f.studio.lane(2).is_empty()))
            .collect();
        c.p.rect_filled(r, 0., BACK);
        self.title_bar(ui, &mut c, r, f);
        // At least as high as the four tools.
        let height = timeline::height(rows.len()).max(168.);
        let (x, y) = (r.left() + 8., r.top() + 54.);
        let bottom = r.bottom() - 8.;
        let dock = bottom - height;
        let stage = if self.watch {
            Rect::from_min_max(pos2(x, y), pos2(r.right() - 8., bottom))
        } else {
            Rect::from_min_max(pos2(x, y), pos2(r.right() - 372., dock - 8.))
        };
        boxed(&c.p, stage, 10., PANEL, 1., LINE);
        preview::draw(&mut c, stage, f);
        self.playback_bar(&mut c, stage, f);
        if !self.watch {
            let side = rect(r.right() - 364., y, 356., stage.height());
            let tools = rect(x, dock, 44., height);
            let area = Rect::from_min_max(pos2(x + 52., dock), pos2(r.right() - 8., bottom));
            for a in [side, tools, area] {
                boxed(&c.p, a, 10., PANEL, 1., LINE);
            }
            self.settings(&mut c, side, f);
            self.tools(&mut c, tools, f);
            self.timeline(&mut c, area, &rows, f);
        }
        c.mouse = mouse;
        if let Some((m, at)) = self.menu {
            c.hits.clear();
            self.popup(&mut c, r, m, at, f);
        }
        if self.dialog.is_some() {
            c.hits.clear();
            field = self.speed_dialog(ui, &mut c, r, f).map_or(field, |n| n + 1);
        }
        field = self.clock_field(ui, f).map_or(field, |n| n + 1);
        #[cfg(test)]
        {
            self.hits = c.hits.clone();
        }
        self.input(ui, &mut c, r, f, field);
        if self.dialog.is_none() && self.clock.is_none() {
            // The field went with its dialog. Keys go to the window again at once.
            ui.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
        }
        self.pointer(ui, &mut c, f);
        if let Some((side, text)) = c.tip.take() {
            tooltip(&c, r, side, &text);
        }
    }
    fn title_bar(&self, ui: &egui::Ui, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        let y = r.top() + 23.;
        line(&c.p, pos2(r.left(), r.top() + 45.5), pos2(r.right(), r.top() + 45.5), 1., rgb(0x161618));
        let left = r.left() + 14. + title(&c.p, pos2(r.left() + 14., y), "My actions", 18., INK) + 16.;
        let full = rect(r.right() - 114., r.top() + 6., 104., 34.);
        c.face(full, 7., None);
        icon(&c.p, full.left_center() + vec2(21.5, 0.), "full", 20., INK);
        label(&c.p, full.left_center() + vec2(39.5, 0.), Align2::LEFT_CENTER,
            if self.watch { "Edit" } else { "Watch" }, 18., INK);
        c.hit(full, Hit::Do(Act::Watch));
        let status = if f.studio.edited() { "Edited" } else { "Not edited" };
        let info = Rect::from_min_max(pos2(left, y - 12.), pos2((full.left() - 16.).max(left), y + 12.));
        let hover = if self.notice.is_empty() { status.to_owned() } else { format!("{status}\n{}", self.notice) };
        ui.interact(info, ui.id().with("recording status"), egui::Sense::hover()).on_hover_text(hover);
        let mut notices = self.notice.lines();
        let first = notices.next().unwrap_or(status);
        let more = notices.count();
        let suffix = if more == 0 { String::new() } else { format!(" 외 {more}개") };
        let measure = |s: &str| width(&c.p, s, 16.);
        let mut detail = format!("{first}{suffix}");
        if measure(&detail) > info.width() {
            let mut ends: Vec<_> = first.char_indices().map(|(at, _)| at).take(512).collect();
            let n = ends.partition_point(|&at| measure(&format!("{}…{suffix}", &first[..at])) <= info.width());
            ends.truncate(n);
            detail = format!("{}…{suffix}", &first[..ends.last().copied().unwrap_or(0)]);
        }
        label(&c.p.with_clip_rect(info), pos2(left, y), Align2::LEFT_CENTER, &detail, 16.,
            if self.failed { RED } else { DIM });
    }
    fn tools(&mut self, c: &mut Canvas, r: Rect, f: &Frame<'_>) {
        for (i, (tool, name)) in [(Tool::Select, "Cursor"), (Tool::Ripple, "rip"), (Tool::Stretch, "rate"), (Tool::Razor, "raz")]
            .into_iter().enumerate()
        {
            let a = rect(r.left() + 5., r.top() + 8. + 40. * i as f32, 34., 34.);
            let act = Act::Tool(tool);
            let on = self.tool == tool;
            let ok = self.can(act, f);
            if ok {
                c.face(a, 7., on.then_some(BLUE));
                c.hit(a, Hit::Do(act));
            }
            icon(&c.p, a.center(), name, if i == 0 { 18. } else { 22. },
                if !ok { OFF } else if on { WHITE } else { SOFT });
            c.tip(Side::Below(a), a, act.tip());
        }
    }
}
fn tooltip(c: &Canvas, r: Rect, side: Side, text: &str) {
    let size = vec2(width(&c.p, text, 16.) + 20., 32.);
    // Beside the pointer, the first place that leaves the event blocks free.
    let at = match side {
        Side::Below(a) if a.bottom() + 6. + size.y <= r.bottom() => pos2(a.left(), a.bottom() + 6.),
        Side::Below(a) => pos2(a.left(), a.top() - 6. - size.y),
        Side::Left(a) => pos2(a.left() - 8. - size.x, a.center().y - size.y / 2.),
        Side::Pointer(m) => {
            let spots = [vec2(16., 16.), vec2(-16. - size.x, 16.), vec2(16., -16. - size.y), vec2(-16. - size.x, -16. - size.y)];
            let free = |d: &Vec2| {
                let a = Rect::from_min_size(m + *d, size);
                r.contains_rect(a) && !c.hits.iter().any(|(b, h)| matches!(h, Hit::Event(_)) && b.intersects(a))
            };
            m + *spots.iter().find(|d| free(d)).unwrap_or(&spots[0])
        }
    };
    let at = at.min(r.max - size).max(r.min);
    let a = Rect::from_min_size(at, size);
    boxed(&c.p, a, 7., POP, 1., OLD);
    label(&c.p, a.center(), Align2::CENTER_CENTER, text, 16., INK);
}
