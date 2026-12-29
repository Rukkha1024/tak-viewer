//! What keys, buttons and menus do. One list for all three.
use super::*;
use Request as R;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Act {
    Tool(Tool),
    AddEdit,
    /// In or Out at the playhead.
    Mark(bool),
    GoMark(bool),
    ClearMarks,
    MarkClip,
    SelectHere,
    Extract,
    Delete,
    /// Remove up to the cut before or after the playhead.
    TrimHere(bool),
    Speed,
    Play,
    /// Backwards or on. Again = faster.
    Shuttle(bool),
    Stop,
    /// Hundredths of a second.
    Step(i32),
    /// Previous or next cut.
    Cut(bool),
    /// Start or end.
    End(bool),
    /// Previous or next action.
    Action(bool),
    Snap,
    Bigger(bool),
    Fit,
    CleanUp,
    Undo,
    Redo,
    Watch,
    Close,
}

const NONE: u8 = 0;
const SHIFT: u8 = 1;
const CTRL: u8 = 2;
/// Exact modifiers, key, action, the key's name on screen. The first key of an action names it.
pub(super) const KEYS: [(u8, Key, Act, &str); 43] = [
    (NONE, Key::V, Act::Tool(Tool::Select), "V"),
    (NONE, Key::B, Act::Tool(Tool::Ripple), "B"),
    (NONE, Key::R, Act::Tool(Tool::Stretch), "R"),
    (NONE, Key::C, Act::Tool(Tool::Razor), "C"),
    (CTRL, Key::K, Act::AddEdit, "Ctrl+K"),
    (NONE, Key::I, Act::Mark(false), "I"),
    (NONE, Key::O, Act::Mark(true), "O"),
    (SHIFT, Key::I, Act::GoMark(false), "Shift+I"),
    (SHIFT, Key::O, Act::GoMark(true), "Shift+O"),
    (CTRL | SHIFT, Key::X, Act::ClearMarks, "Ctrl+Shift+X"),
    (NONE, Key::X, Act::MarkClip, "X"),
    (NONE, Key::D, Act::SelectHere, "D"),
    (NONE, Key::Quote, Act::Extract, "'"),
    (SHIFT, Key::Delete, Act::Delete, "Shift+Delete"),
    (NONE, Key::Delete, Act::Delete, "Delete"),
    (NONE, Key::Backspace, Act::Delete, "Backspace"),
    (NONE, Key::Q, Act::TrimHere(false), "Q"),
    (NONE, Key::W, Act::TrimHere(true), "W"),
    (CTRL, Key::R, Act::Speed, "Ctrl+R"),
    (NONE, Key::Space, Act::Play, "Space"),
    (NONE, Key::J, Act::Shuttle(false), "J"),
    (NONE, Key::K, Act::Stop, "K"),
    (NONE, Key::L, Act::Shuttle(true), "L"),
    (NONE, Key::ArrowLeft, Act::Step(-1), "←"),
    (NONE, Key::ArrowRight, Act::Step(1), "→"),
    (SHIFT, Key::ArrowLeft, Act::Step(-5), "Shift+←"),
    (SHIFT, Key::ArrowRight, Act::Step(5), "Shift+→"),
    (NONE, Key::ArrowUp, Act::Cut(false), "↑"),
    (NONE, Key::ArrowDown, Act::Cut(true), "↓"),
    (NONE, Key::Home, Act::End(false), "Home"),
    (NONE, Key::End, Act::End(true), "End"),
    (SHIFT, Key::M, Act::Action(true), "Shift+M"),
    (CTRL | SHIFT, Key::M, Act::Action(false), "Ctrl+Shift+M"),
    (NONE, Key::S, Act::Snap, "S"),
    (NONE, Key::Equals, Act::Bigger(true), "="),
    // Shift and = arrive as Plus, the number pad sends it alone.
    (SHIFT, Key::Plus, Act::Bigger(true), "+"),
    (NONE, Key::Plus, Act::Bigger(true), "+"),
    (NONE, Key::Minus, Act::Bigger(false), "-"),
    (NONE, Key::Backslash, Act::Fit, "\\"),
    (CTRL, Key::Z, Act::Undo, "Ctrl+Z"),
    (CTRL | SHIFT, Key::Z, Act::Redo, "Ctrl+Shift+Z"),
    (CTRL, Key::Y, Act::Redo, "Ctrl+Y"),
    (CTRL, Key::W, Act::Close, "Ctrl+W"),
];
/// Two times this close, in ms, are one. Rounding stays far below it.
const SAME: f64 = 1e-4;
/// Fastest shuttle speed.
const FAST: f64 = 8.;

impl Act {
    pub fn key(self) -> &'static str {
        KEYS.iter().find(|k| k.2 == self).map_or("", |k| k.3)
    }
    pub fn of(m: egui::Modifiers, key: Key) -> Option<Self> {
        // An input method hides the character. Then Shift and = is all that is known of a +.
        let key = if m.shift && key == Key::Equals { Key::Plus } else { key };
        let held = if m.shift { SHIFT } else { NONE } | if m.ctrl || m.command { CTRL } else { NONE };
        KEYS.iter().find(|k| !m.alt && k.0 == held && k.1 == key).map(|k| k.2)
    }
    /// Goes on while the key is down.
    pub fn repeats(self) -> bool {
        matches!(self, Act::Step(_) | Act::Cut(_) | Act::Action(_) | Act::Bigger(_))
    }
    pub fn name(self) -> &'static str {
        match self {
            Act::Tool(Tool::Select) => "Selection Tool",
            Act::Tool(Tool::Ripple) => "Ripple Edit Tool",
            Act::Tool(Tool::Stretch) => "Rate Stretch Tool",
            Act::Tool(Tool::Razor) => "Razor Tool",
            Act::AddEdit => "Add Edit",
            Act::Mark(false) => "Mark In",
            Act::Mark(true) => "Mark Out",
            Act::GoMark(false) => "Go to In",
            Act::GoMark(true) => "Go to Out",
            Act::ClearMarks => "Clear In and Out",
            Act::MarkClip => "Mark Clip",
            Act::Extract => "Extract",
            Act::Delete => "Ripple Delete",
            Act::Speed => "Speed/Duration…",
            Act::Play => "Play-Stop",
            Act::Step(n) if n < 0 => "Step Back",
            Act::Step(_) => "Step Forward",
            Act::Snap => "Snap in Timeline",
            Act::CleanUp => "Clean Up",
            Act::Undo => "Undo",
            Act::Redo => "Redo",
            _ => "",
        }
    }
    /// Name and key, as in a tooltip.
    pub fn tip(self) -> String {
        format!("{} ({})", self.name(), self.key())
    }
}

impl Editor {
    /// In and Out as the range they stand for, recorded ms. None without a mark.
    pub(super) fn range(&self, s: &Studio) -> Option<(f64, f64)> {
        let [a, b] = self.marks;
        (a.is_some() || b.is_some()).then(|| (a.unwrap_or(0.), b.unwrap_or(s.length())))
    }
    pub(super) fn set_mark(&mut self, out: bool, t: f64, s: &Studio) {
        let at = |m: Option<f64>| m.map(|t| s.output_at(t));
        self.marks[out as usize] = Some(t);
        // The new mark wins over one on its wrong side.
        if let [Some(a), Some(b)] = self.marks.map(at) {
            if a > b {
                self.marks[!out as usize] = None;
            }
        }
    }
    /// Can this be done now? Decides on grey buttons and menu rows too.
    pub(super) fn can(&self, a: Act, f: &Frame<'_>) -> bool {
        let s = &*f.studio;
        match a {
            Act::GoMark(out) => self.marks[out as usize].is_some(),
            Act::Extract => f.editable && self.range(s).is_some_and(|(a, b)| s.can_extract(a, b)),
            Act::Delete => f.editable && self.selected.is_some() && s.clips().len() > 1,
            Act::Speed => f.editable && self.selected.is_some(),
            Act::CleanUp => f.editable && s.can_clean(),
            Act::Undo => f.editable && s.can_undo(),
            Act::Redo => f.editable && s.can_redo(),
            Act::ClearMarks => self.range(s).is_some(),
            Act::AddEdit => f.editable && s.can_cut(f.time).is_some(),
            Act::TrimHere(_) => f.editable,
            Act::Tool(t) => f.editable || t == Tool::Select,
            _ => true,
        }
    }
    pub(super) fn act(&mut self, a: Act, f: &mut Frame<'_>) {
        if !self.can(a, f) {
            return;
        }
        let s = &*f.studio;
        let now = s.output_at(f.time);
        match a {
            Act::Tool(t) => self.tool = t,
            Act::AddEdit => self.cut(f.time, f),
            Act::Mark(b) => self.set_mark(b, f.time, s),
            Act::GoMark(b) => self.go(self.marks[b as usize].unwrap_or(f.time), f),
            Act::ClearMarks => self.marks = [None; 2],
            Act::MarkClip => {
                if let Some(c) = s.clip_at(f.time).map(|i| s.clips()[i]) {
                    self.marks = [Some(c.start), Some(c.end)];
                }
            }
            Act::SelectHere => self.selected = s.clip_at(f.time),
            Act::Extract => {
                let (a, b) = self.range(s).unwrap_or_default();
                self.extract(a, b, f);
                self.marks = [None; 2];
            }
            Act::Delete => {
                if let Some((i, c)) = self.selected.take().and_then(|i| Some((i, *s.clips().get(i)?))) {
                    f.run(R::Remove(i));
                    f.run(R::Seek(c.start));
                    self.reveal = true;
                }
            }
            Act::TrimHere(next) => {
                let Some(to) = near_cut(s, now, next) else { return };
                let (a, b) = if next { (f.time, to) } else { (to, f.time) };
                self.extract(a, b, f);
            }
            Act::Speed => self.open_speed(s),
            Act::Play => {
                let rate = if f.rate == 0. { 1. } else { 0. };
                self.play(rate, f);
            }
            Act::Stop => f.run(R::Play(0.)),
            Act::Shuttle(on) => {
                let way = if on { 1. } else { -1. };
                let speed = if f.rate * way > 0. { (f.rate * way * 2.).min(FAST) } else { 1. };
                self.play(speed * way, f);
            }
            Act::Step(n) => {
                f.run(R::Seek(s.recorded_at((grid(now) + 10. * n as f64).max(0.))));
                self.reveal = true;
            }
            Act::Cut(next) => {
                if let Some(t) = near_cut(s, now, next) {
                    self.go(t, f);
                }
            }
            Act::End(b) => self.go(s.recorded_at(if b { s.output_len() } else { 0. }), f),
            Act::Action(next) => {
                // Kept ones with a row of their own.
                let mut near = LANES.iter().enumerate().filter_map(|(i, _)| {
                    let row = s.lane(i);
                    let t = |&k: &usize| s.actions()[k].start;
                    let kept = |k: &&usize| s.kept(s.actions()[**k].start);
                    if next {
                        row[row.partition_point(|k| t(k) <= f.time + SAME)..].iter().find(kept)
                    } else {
                        row[..row.partition_point(|k| t(k) < f.time - SAME)].iter().rev().find(kept)
                    }
                }).collect::<Vec<_>>();
                near.sort_unstable();
                if let Some(&&i) = if next { near.first() } else { near.last() } {
                    self.go(s.actions()[i].start, f);
                    self.stop = Some(i);
                }
            }
            Act::Snap => self.snap_off = !self.snap_off,
            Act::Bigger(b) => self.resize(if b { 1.5 } else { 1. / 1.5 }, f),
            Act::Fit => self.fit(s),
            Act::CleanUp => {
                self.selected = None;
                f.run(R::Clean);
            }
            Act::Undo | Act::Redo => {
                self.selected = None;
                f.run(if a == Act::Undo { R::Undo } else { R::Redo });
            }
            Act::Watch => self.watch = !self.watch,
            Act::Close => f.run(R::Close),
        }
    }
    /// Forwards at the end starts over.
    fn play(&self, rate: f64, f: &mut Frame<'_>) {
        let s = &*f.studio;
        if rate > 0. && s.output_at(f.time) >= s.output_len() - 1. {
            f.run(R::Seek(s.recorded_at(0.)));
        }
        f.run(R::Play(rate));
    }
    /// Remove recorded time and stand at the join. Nothing if nothing would be left.
    fn extract(&mut self, a: f64, b: f64, f: &mut Frame<'_>) {
        if f.studio.can_extract(a, b) {
            self.selected = None;
            self.reveal = true;
            f.run(R::Extract(a, b));
            f.run(R::Seek(a));
        }
    }
    /// Move the playhead and leave a grey one where it was.
    pub(super) fn go(&mut self, t: f64, f: &mut Frame<'_>) {
        self.old = Some(f.time);
        self.reveal = true;
        f.run(R::Seek(t));
    }
    /// Cut if both sides stay long enough.
    pub(super) fn cut(&mut self, t: f64, f: &mut Frame<'_>) {
        if f.studio.can_cut(t).is_some() {
            f.run(R::Cut(t));
            self.selected = None;
        }
    }
}

/// The next cut or end after an output time, or the one before it. Recorded ms.
fn near_cut(s: &Studio, now: f64, next: bool) -> Option<f64> {
    let cuts = s.cut_times();
    let i = if next { cuts.count(|t| t <= now + SAME) } else { cuts.count(|t| t < now - SAME).checked_sub(1)? };
    cuts.get(i).map(|t| s.recorded_at(t))
}
