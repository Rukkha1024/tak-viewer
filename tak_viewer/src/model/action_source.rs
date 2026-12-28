//! Origin of one committed action. Never infer a mouse click from missing key data.
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Actor { User, Agent, Program, Unknown }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum By { Mouse, Keyboard, Unknown }

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Via {
    Shortcut, Menu, ContextMenu, Button, List, TextField, Dialog, Scene,
    Timeline, Graph, Panel, Window, FileDrop, Command,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct ActionSource {
    actor: Actor,
    by: Option<By>,
    via: Option<Via>,
    shortcut: Option<Shortcut>,
    cause: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rect: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pos: Option<[i32; 2]>,
}

// Routing compares the origin. Geometry is evidence attached to that origin.
impl PartialEq for ActionSource {
    fn eq(&self, other: &Self) -> bool {
        self.actor == other.actor && self.by == other.by && self.via == other.via
            && self.shortcut == other.shortcut && self.cause == other.cause
    }
}
impl Eq for ActionSource {}

/// A weak identity avoids keeping the old writer alive across recordings.
#[derive(Clone, Debug)]
pub(crate) struct Request {
    recording: std::sync::Weak<()>,
    source: ActionSource,
    seq: Option<u64>,
}

impl Request {
    pub(crate) fn detached(source: ActionSource) -> Self {
        Self { recording: std::sync::Weak::new(), source: source.without_target().without_cause(), seq: None }
    }

    pub(crate) fn recorded(source: ActionSource, recording: &std::sync::Arc<()>, seq: Option<u64>) -> Self {
        Self { recording: std::sync::Arc::downgrade(recording), source: source.without_cause(), seq }
    }

    pub(crate) fn source(&self) -> ActionSource { self.source }

    pub(crate) fn in_recording(&self, recording: &std::sync::Arc<()>) -> ActionSource {
        match self.seq {
            Some(seq) if self.recording.as_ptr() == std::sync::Arc::as_ptr(recording) => self.source.caused_by(seq),
            _ => self.source.without_target(),
        }
    }
}

pub(crate) const MODIFIERS: [(&str, u8); 4] = [("Ctrl", 1), ("Alt", 2), ("Shift", 4), ("Cmd", 8)];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Shortcut { key: &'static str, mods: u8 }

impl std::fmt::Display for Shortcut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (name, bit) in MODIFIERS {
            if self.mods & bit != 0 { write!(f, "{name}+")?; }
        }
        f.write_str(self.key)
    }
}

impl Serialize for Shortcut {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// No input evidence for this change.
pub(crate) fn unknown_source() -> ActionSource {
    ActionSource { actor: Actor::Unknown, by: Some(By::Unknown), via: None, shortcut: None, cause: None, rect: None, pos: None }
}

impl ActionSource {
    fn without_target(self) -> Self {
        Self { rect: None, pos: None, ..self }
    }

    pub(crate) fn same_target(self, other: Self) -> bool {
        self.rect == other.rect && self.pos == other.pos
    }

    pub(crate) fn widget(mut self, rect: eframe::egui::Rect) -> Self {
        if self.by == Some(By::Mouse) && rect.is_finite() && rect.is_positive() {
            self.rect = Some([rect.left(), rect.top(), rect.right(), rect.bottom()]);
        }
        self
    }

    pub(crate) fn scene(mut self, ctx: &eframe::egui::Context, press: bool) -> Self {
        if !ctx.data(|d| d.get_temp::<PanelDraw>(PanelDraw::id()).is_some()) { return self; }
        ctx.input(|i| {
            let mut points = i.events.iter().filter_map(|e| match e {
                eframe::egui::Event::PointerButton { pos, pressed, .. } if *pressed == press => Some(*pos),
                _ => None,
            });
            if let Some(p) = points.next().filter(|&p| i.screen_rect().contains(p) && points.next().is_none()) {
                self.pos = Some([p.x.round() as i32, p.y.round() as i32]);
            }
        });
        self
    }

    pub(crate) fn user(by: By, via: Option<Via>) -> Self {
        Self { actor: Actor::User, by: Some(by), via, ..unknown_source() }
    }

    pub(crate) fn clipboard() -> Self {
        Self::user(By::Keyboard, Some(Via::Shortcut))
    }

    pub(crate) fn stroke(key: &'static str, mods: u8) -> Self {
        Self { shortcut: Some(Shortcut { key, mods }), ..Self::user(By::Keyboard, Some(Via::Shortcut)) }
    }

    #[cfg(test)]
    /// Only pass the Hotkey list spelling of a stroke that ran the action.
    pub(crate) fn shortcut(stroke: &'static str) -> Self {
        Self::stroke(stroke, 0)
    }

    pub(crate) fn changes_origin(self, previous: Self) -> bool {
        self.actor != Actor::Unknown && (self.actor != previous.actor || self.by != previous.by || self.shortcut != previous.shortcut)
    }

    pub(crate) fn named_shortcut(self) -> bool {
        self.shortcut.is_some()
    }

    pub(crate) fn pointer_motion(self) -> bool {
        self.by == Some(By::Mouse) && matches!(self.via, Some(Via::Scene | Via::Timeline | Via::Graph | Via::Panel))
    }

    pub(crate) fn without_cause(self) -> Self {
        Self { cause: None, ..self }
    }

    pub(crate) fn agent() -> Self {
        Self { actor: Actor::Agent, by: None, via: Some(Via::Command), ..unknown_source() }
    }

    pub(crate) fn program() -> Self {
        Self { actor: Actor::Program, by: None, ..unknown_source() }
    }

    pub(crate) fn caused_by(mut self, seq: u64) -> Self {
        self.cause = Some(seq);
        self
    }

    /// Format on the writer thread only. Use the same route names as JSON.
    pub(crate) fn tag(&self) -> String {
        let device = match self.by {
            Some(By::Mouse) => "mouse",
            Some(By::Keyboard) => "key",
            Some(By::Unknown) => return "[unknown]".into(),
            None if self.actor == Actor::Agent => return "[agent]".into(),
            None => return "[program]".into(),
        };
        if let Some(key) = &self.shortcut {
            return format!("[key {key}]");
        }
        if let Some(via) = self.via {
            let route = serde_json::json!(via);
            return format!("[{device} · {}]", route.as_str().unwrap());
        }
        format!("[{device}]")
    }
}

/// Order in the panel scroll sample. Only the recording window installs a buffer.
pub(crate) enum Scroll { Labeling, Named, Unlabeled, Comments, Explorer, Editors, Ssh, Anatomy }

impl Scroll { pub(crate) const COUNT: usize = Self::Anatomy as usize + 1; }

#[derive(Default, Clone, Copy)]
pub(crate) struct PanelDraw {
    pub offsets: [f32; Scroll::COUNT],
    menu: Option<(u64, &'static str)>,
}

impl PanelDraw {
    fn id() -> eframe::egui::Id { eframe::egui::Id::new("action_log_panel_draw") }

    pub(crate) fn recording(ctx: &eframe::egui::Context, on: bool) {
        ctx.data_mut(|d| {
            if on { d.insert_temp(Self::id(), Self::default()); }
            else { d.remove::<Self>(Self::id()); }
        });
    }

    fn update(ctx: &eframe::egui::Context, f: impl FnOnce(&mut Self)) {
        ctx.data_mut(|d| {
            if let Some(mut drawn) = d.get_temp::<Self>(Self::id()) {
                f(&mut drawn);
                d.insert_temp(Self::id(), drawn);
            }
        });
    }

    pub(crate) fn visible(ctx: &eframe::egui::Context, key: impl std::hash::Hash) {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| {
            if d.get_temp::<Self>(Self::id()).is_some() {
                d.insert_temp(Self::id().with(key), pass);
            }
        });
    }

    pub(crate) fn shown(ctx: &eframe::egui::Context, key: impl std::hash::Hash) -> bool {
        let pass = ctx.cumulative_pass_nr();
        ctx.data(|d| d.get_temp::<u64>(Self::id().with(key)) == Some(pass))
    }

    pub(crate) fn menu(ctx: &eframe::egui::Context, name: &'static str) {
        let pass = ctx.cumulative_pass_nr();
        Self::update(ctx, |d| d.menu = Some((pass, name)));
    }

    pub(crate) fn read(ctx: &eframe::egui::Context) -> ([f32; Scroll::COUNT], Option<&'static str>) {
        let drawn = ctx.data(|d| d.get_temp::<Self>(Self::id())).unwrap_or_default();
        let menu = drawn.menu.filter(|&(pass, _)| pass == ctx.cumulative_pass_nr());
        (drawn.offsets, menu.map(|(_, name)| name))
    }
}

impl Scroll {
    pub(crate) fn replay(ctx: &eframe::egui::Context, offsets: [f32; Self::COUNT]) {
        ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::new("watch.scroll"), offsets));
    }

    pub(crate) fn restore(self, ctx: &eframe::egui::Context, area: eframe::egui::ScrollArea) -> eframe::egui::ScrollArea {
        match ctx.data(|d| d.get_temp::<[f32; Self::COUNT]>(eframe::egui::Id::new("watch.scroll"))) {
            Some(offsets) => area.vertical_scroll_offset(offsets[self as usize]),
            None => area,
        }
    }

    pub(crate) fn record(self, ctx: &eframe::egui::Context, y: f32) {
        PanelDraw::update(ctx, |d| d.offsets[self as usize] = y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_and_wire_fields() {
        for (source, tag, actor, by, via, shortcut) in [
            (ActionSource::shortcut("C"), "[key C]", "user", Some("keyboard"), Some("shortcut"), Some("C")),
            (ActionSource::user(By::Keyboard, Some(Via::Button)), "[key · button]", "user", Some("keyboard"), Some("button"), None),
            (ActionSource::user(By::Keyboard, None), "[key]", "user", Some("keyboard"), None, None),
            (ActionSource::user(By::Mouse, Some(Via::Menu)), "[mouse · menu]", "user", Some("mouse"), Some("menu"), None),
            (ActionSource::user(By::Mouse, None), "[mouse]", "user", Some("mouse"), None, None),
            (ActionSource::agent(), "[agent]", "agent", None, Some("command"), None),
            (ActionSource::program(), "[program]", "program", None, None, None),
            (unknown_source(), "[unknown]", "unknown", Some("unknown"), None, None),
        ] {
            assert_eq!(source.tag(), tag);
            assert_eq!(json!(source), json!({"actor":actor,"by":by,"via":via,"shortcut":shortcut,"cause":null}));
        }
        use Via::*;
        assert_eq!(json!([ContextMenu,List,TextField,Dialog,Scene,Timeline,Graph,Panel,Window,FileDrop]),
            json!(["context_menu","list","text_field","dialog","scene","timeline","graph","panel","window","file_drop"]));
    }
}
