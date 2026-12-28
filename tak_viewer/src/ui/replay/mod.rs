//! Use one Editor per recording, inside a margin-free central panel.
#![allow(dead_code)] // Until player integration.
use crate::model::action_studio::{Cursor, Effect, Motion, Point, Studio, View, Who};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32 as Color, FontId, Painter, Pos2, Rect, Shape, TextureId,
};
mod icons;
mod input;
mod preview;
mod settings;
mod tracks;
use icons::icon;
pub use preview::{Mapping, Picture, Pointer};
#[cfg(test)]
mod tests;
/// Pictures of a complete strip. They arrive one by one.
pub const FILM: usize = 16;
pub struct Frame<'a> {
    pub studio: &'a Studio,
    pub time: f64,
    pub playing: bool,
    pub picture: Option<Picture>,
    pub film: &'a [TextureId],
    pub pointer: Option<Pointer>,
    pub estimated: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    #[serde(skip)]
    Seek(f64),
    #[serde(skip)]
    Play(bool),
    Cut(f64),
    Remove(usize),
    Pin(usize),
    Speed(usize, f64),
    Trim(usize, f64, f64),
    Clean,
    Add(f64),
    Resize(usize, f64, f64),
    DropZoom(usize),
    Disable(usize, bool),
    Aim(usize, Option<Point>),
    Level(usize, Option<f64>),
    Zoom(bool, Motion, f64),
    Hide(usize, bool, bool),
    Visibility(bool, bool, bool),
    Label(f32),
    Cursor(Cursor),
    #[serde(skip)]
    Begin,
    #[serde(skip)]
    End,
    Undo,
    Redo,
}
impl Request {
    /// Apply in order. Caller handles Seek and Play.
    pub fn apply(self, s: &mut Studio) {
        use Request::*;
        match self {
            Seek(_) | Play(_) => {}
            Cut(t) => {
                s.cut(t);
            }
            Remove(i) => {
                s.remove_clip(i);
            }
            Pin(i) => {
                s.pin(i);
            }
            Speed(i, v) => {
                s.set_speed(i, v);
            }
            Trim(i, a, b) => {
                s.trim(i, a, b);
            }
            Clean => {
                s.clean_up();
            }
            Add(t) => {
                s.add_zoom(t);
            }
            Resize(i, a, b) => {
                s.resize_zoom(i, a, b);
            }
            DropZoom(i) => {
                s.remove_zoom(i);
            }
            Disable(i, b) => {
                s.disable_zoom(i, b);
            }
            Aim(i, p) => {
                s.aim(i, p);
            }
            Level(i, v) => {
                s.set_level(i, v);
            }
            Zoom(b, m, v) => {
                s.set_zoom_settings(b, m, v);
            }
            Hide(i, all, h) => {
                if all {
                    s.hide_key(i, h);
                } else {
                    s.set_hidden(i, h);
                }
            }
            Visibility(k, o, m) => {
                s.set_visibility(k, m);
                if o != s.singles {
                    s.set_singles(o);
                }
            }
            Label(v) => s.label_size = v,
            Cursor(c) => s.cursor = c,
            Begin => s.begin_drag(),
            End => s.end_drag(),
            Undo => {
                s.undo();
            }
            Redo => {
                s.redo();
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Clip(usize),
    Zoom(usize),
    Action(usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Add,
    View,
    Context(Item, f64),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Scale,
    Size,
    Label,
    Level(Option<usize>),
    Pad(usize),
    Scroll,
    Panel,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Run(Request),
    Tab(usize),
    Row(usize),
    Watch,
    Play,
    Step(bool),
    Split,
    Open(Menu),
    Slide(Handle),
    Track(Option<Item>, bool),
    Reset,
    Delete,
    Add,
}
#[derive(Clone, Copy)]
enum Drag {
    Head,
    Slide(Handle, Rect),
    Part(Item, i8, f32, f64, f64, f64),
}
#[derive(Default)]
pub struct Editor {
    pub notice: String,
    tab: usize,
    selected: Option<Item>,
    watch: bool,
    split: bool,
    hidden: [bool; 4],
    scale: f32,
    scroll: f32,
    panel: f32,
    menu: Option<(Menu, Pos2)>,
    drag: Option<Drag>,
    track: Option<Rect>,
    panel_area: Option<Rect>,
    extent: f32,
    #[cfg(test)]
    hits: Vec<(Rect, Hit)>,
}
const INK: Color = rgb(0xececee);
const DIM: Color = rgb(0x8d8d94);
const LINE: Color = rgb(0x222225);
const PAN: Color = rgb(0x0d0d0e);
const WHITE: Color = Color::WHITE;
const fn rgb(v: u32) -> Color {
    Color::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn label(p: &Painter, at: Pos2, align: Align2, s: impl ToString, z: f32, c: Color) {
    p.text(at, align, s.to_string(), FontId::proportional(z), c);
}
fn centre(p: &Painter, r: Rect, s: impl ToString, c: Color) {
    label(p, r.center(), Align2::CENTER_CENTER, s, 13., c)
}
fn line(p: &Painter, a: Pos2, b: Pos2, w: f32, c: Color) {
    p.line_segment([a, b], (w, c));
}
struct Canvas {
    p: Painter,
    mouse: Option<Pos2>,
    hits: Vec<(Rect, Hit)>,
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
    fn button(&mut self, r: Rect, s: &str, h: Hit, on: bool) {
        if on || self.over(r) {
            self.p
                .rect_filled(r, 7., if on { rgb(0x39393e) } else { rgb(0x1b1b1e) });
        }
        centre(&self.p, r, s, INK);
        self.hit(r, h);
    }
    fn slider(&mut self, r: Rect, k: f32, h: Handle) {
        let a = r.left_center();
        let b = r.right_center();
        let t = a.lerp(b, k.clamp(0., 1.));
        line(&self.p, a, b, 3., rgb(0x3a3a3f));
        line(&self.p, a, t, 3., rgb(0xd9d9dd));
        self.p.circle_filled(t, 6.5, WHITE);
        self.hit(r, Hit::Slide(h));
    }
}
impl Editor {
    pub fn show(&mut self, ui: &mut egui::Ui, f: Frame<'_>) -> Vec<Request> {
        let r = ui.available_rect_before_wrap();
        ui.allocate_rect(r, egui::Sense::hover());
        let mut c = Canvas {
            p: ui.painter_at(r),
            mouse: ui.input(|i| i.pointer.hover_pos()),
            hits: vec![],
        };
        self.scale = self.scale.max(1.);
        let s = f.studio;
        let rows: Vec<_> = (0..4)
            .filter(|&i| !self.hidden[i] && (i != 2 || s.has_agent))
            .collect();
        let y = r.bottom()
            - 8.
            - if self.watch {
                42.
            } else {
                141. + rows.len() as f32 * 37.
            };
        let x = r.left();
        let b = r.right();
        let t = r.top();
        let dock = rect(x + 8., y, r.width() - 16., r.bottom() - 8. - y);
        let stage = rect(
            x + 8.,
            t + 54.,
            r.width() - if self.watch { 16. } else { 306. },
            y - t - 62.,
        );
        let side = rect(b - 290., t + 54., 282., stage.height());
        c.p.rect_filled(r, 0., rgb(0x050505));
        line(&c.p, pos2(x, t + 45.), pos2(b, t + 45.), 1., rgb(0x161618));
        label(
            &c.p,
            pos2(x + 12., t + 15.),
            Align2::LEFT_CENTER,
            "My actions",
            13.,
            INK,
        );
        let status = if s.edited() { "Edited" } else { "Not edited" };
        let info = rect(x+12.,t+22.,(r.width()-226.).max(0.),20.);
        let hover = if self.notice.is_empty() { status.to_owned() } else { format!("{status}\n{}",self.notice) };
        ui.interact(info,ui.id().with("recording status"),egui::Sense::hover()).on_hover_text(hover);
        let mut notices = self.notice.lines();
        let first = notices.next().unwrap_or(status);
        let more = notices.count();
        let suffix = if more == 0 { String::new() } else { format!(" 외 {more}개") };
        let measure = |s: String| c.p.layout_no_wrap(s, FontId::proportional(12.), DIM).size().x;
        let mut detail = format!("{first}{suffix}");
        if measure(detail.clone()) > info.width() {
            let mut ends: Vec<_> = first.char_indices().map(|(at,_)| at).take(512).collect();
            let n = ends.partition_point(|&at| measure(format!("{}…{suffix}", &first[..at])) <= info.width());
            ends.truncate(n);
            detail = format!("{}…{suffix}", &first[..ends.last().copied().unwrap_or(0)]);
        }
        label(
            &c.p.with_clip_rect(info),
            pos2(x + 12., t + 31.),
            Align2::LEFT_CENTER,
            &detail,
            12.,
            DIM,
        );
        let clean = rect(b - 202., t + 8., 106., 30.);
        if s.pause_count > 0 {
            c.button(clean, "     Clean Up", Hit::Run(Request::Clean), false);
        } else {
            centre(&c.p, clean, "     Clean Up", rgb(0x55555b));
        }
        icon(
            &c.p,
            clean.left_center() + vec2(14., 0.),
            "cut",
            if s.pause_count > 0 { INK } else { DIM },
        );
        let full = rect(b - 92., t + 8., 80., 30.);
        c.button(
            full,
            if self.watch { "    Edit" } else { "    Watch" },
            Hit::Watch,
            false,
        );
        icon(&c.p, full.left_center() + vec2(12., 0.), "full", INK);
        for a in [stage, dock] {
            c.p.rect(a, 10., PAN, (1., LINE));
        }
        preview::draw(&mut c, stage, &f);
        self.toolbar(&mut c, dock, &f);
        if !self.watch {
            c.p.rect(side, 10., PAN, (1., LINE));
            self.settings(&mut c, side, &f);
            self.tracks(&mut c, dock, &rows, &f);
        }
        if let Some((m, p)) = self.menu {
            c.hits.clear();
            self.popup(&mut c, r, m, p, &f);
        }
        #[cfg(test)]
        {
            self.hits = c.hits.clone();
        }
        self.input(ui, &c, &f)
    }
}
