//! The upper buttons and the foot of the panel: EMG Colors with its channels, and a scale for each display that is on.
use super::*;
use crate::anatomy::muscle;
use crate::model::activity::{targets, Activity, Strength};

/// EMG channels of the open file and those with a muscle. The app fills it in, the panel sees no file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Channels {
    pub count: usize,
    /// With a muscle, left and right. The long back muscle has up to three.
    pub used: [usize; 2],
    /// The devices of the file are still being read.
    pub pending: bool,
}

pub(super) const LINK: Color32 = Color32::from_rgb(60, 191, 255);
/// Something the person still has to do.
const NEEDED: Color32 = Color32::from_rgb(0xe8, 0xa3, 0x3d);

/// Set by the link and taken by the table in Settings, a layer the panel may not call.
pub const OPEN_CHANNELS: &str = "open_channel_table";

/// Why the switch is off or empty, or what the colors use.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum State {
    NoFile,
    ReplayOff,
    ReplayUnmapped,
    NoBody,
    /// It is not known yet whether there is any.
    Loading,
    NoEmg,
    NoMuscles,
    TakenByStretch,
    Reading,
    Used([usize; 2]),
}

impl State {
    pub(super) fn text(&self) -> String {
        match self {
            State::NoFile => String::new(),
            State::ReplayOff => "녹화 당시 근전도 색 표시가 꺼져 있었어요.".into(),
            State::ReplayUnmapped => "이 녹화에는 사용할 수 있는 근전도 연결이 없어요.".into(),
            State::NoBody => "몸을 그려야 칠할 수 있어요.".into(),
            State::NoEmg => "이 파일에는 EMG가 없어요.".into(),
            State::NoMuscles => "채널의 근육을 먼저 정해 주세요.".into(),
            State::TakenByStretch => "Stretch를 켜서 꺼졌어요.".into(),
            State::Loading | State::Reading => "EMG를 읽고 있어요.".into(),
            State::Used([left, right]) => {
                let sides = match (left, right) { (_, 0) => "L", (0, _) => "R", _ => "L R" };
                format!("{} channel{} · {sides}", left + right, if left + right == 1 { "" } else { "s" })
            }
        }
    }

    fn enabled(&self) -> bool { !matches!(self, State::NoFile | State::NoBody | State::Loading | State::NoEmg | State::ReplayOff | State::ReplayUnmapped) }
}

/// The one body muscle with several electrode places.
const BACK: &str = "erector_spinae";

/// Values of the picture for the rows of the list.
pub(super) struct Measured<'a> {
    activity: &'a Activity,
    back: [Option<usize>; 2],
    /// A muscle with an electrode, left and right.
    pub sides: [bool; 2],
    /// Muscles of the list that two devices name.
    twice: Vec<usize>,
}

const TWICE: &str = "두 장치에 함께 연결돼 있어요. Channels…에서 장치 구성을 확인하세요.";

impl<'a> Measured<'a> {
    /// `None` without any electrode: the body stays plain then, and so does the list.
    pub(super) fn new(catalog: &Catalog, activity: &'a Activity) -> Option<Self> {
        let back = ["l", "r"].map(|side| catalog.index(&format!("{BACK}_{side}")));
        let mut sides = [0, 1].map(|side| activity.back(side) != [Strength::NoElectrode; 3]);
        for (index, strength) in activity.strengths.iter().enumerate() {
            if *strength != Strength::NoElectrode { sides[catalog.sides[index].min(1)] = true; }
        }
        let twice = activity.twice.iter().filter_map(|id| catalog.index(id)).collect();
        (sides != [false; 2]).then_some(Self { activity, back, sides, twice })
    }

    /// The strongest measured muscle of a row on one side. A row with an electrode but no value now is `Missing`.
    pub(super) fn strongest(&self, row: &Row, side: usize) -> Strength {
        let places = self.back.get(side).copied().flatten().filter(|i| row.sides[side].contains(i))
            .map_or([Strength::NoElectrode; 3], |_| self.activity.back(side));
        row.sides[side].iter().map(|&i| self.activity.strength(i)).chain(places)
            .fold(Strength::NoElectrode, |best, s| match (best, s) {
                (Strength::Value(a), Strength::Value(b)) => Strength::Value(a.max(b)),
                (Strength::Value(_), _) | (Strength::Missing, Strength::NoElectrode) => best,
                _ => s,
            })
    }

    /// Which places of the back muscle on this side two devices name.
    fn places_twice(&self, side: usize) -> [bool; 3] {
        let mut found = [false; 3];
        if self.activity.twice.is_empty() { return found; }
        for m in targets::ALL { if let Some(level) = m.place { found[level] = self.activity.twice.contains(&format!("{}_{}", m.id, ["l", "r"][side])); } }
        found
    }

    /// The number of a row and what it means.
    pub(super) fn cell(&self, row: &Row, side: usize) -> (Strength, String, String) {
        let strength = self.strongest(row, side);
        let back = self.back[side].is_some_and(|i| row.sides[side].contains(&i)) && self.places_twice(side) != [false; 3];
        let twice = back || row.sides[side].iter().any(|i| self.twice.contains(i));
        let (text, about) = percent(strength);
        if twice && strength == Strength::Missing {
            // The muscle's own row says why. A group can hold others without a value.
            let text = if row.children.is_empty() { "두 곳".to_owned() } else { text };
            return (strength, text, self.places(row, side).unwrap_or_else(|| TWICE.to_owned()));
        }
        (strength, text, self.places(row, side).unwrap_or_else(|| about.to_owned()))
    }

    /// The places of the back muscle one by one, for its own row only.
    pub(super) fn places(&self, row: &Row, side: usize) -> Option<String> {
        let own = row.children.is_empty() && self.back[side].is_some_and(|i| row.sides[side].contains(&i));
        if !own || self.activity.back(side) == [Strength::NoElectrode; 3] { return None; }
        let twice = self.places_twice(side);
        let lines = targets::ALL.iter().filter_map(|m| Some((m.name, m.place?))).map(|(name, level)| {
            if twice[level] { return format!("{name}: {TWICE}"); }
            format!("{name}: {}", match self.activity.back(side)[level] { Strength::NoElectrode => "no electrode".into(), Strength::Missing => "—".into(), s => format!("{} %", percent(s).0) })
        });
        Some(lines.collect::<Vec<_>>().join("\n"))
    }
}

/// Percent of the muscle's own highest value in this file, `—` for a moment without a value, nothing without an electrode.
pub(super) fn percent(strength: Strength) -> (String, &'static str) {
    match strength {
        Strength::Value(r) => (format!("{:.0}", r.clamp(0., 1.) * 100.), "% of the highest EMG of this muscle in this file"),
        Strength::Missing => ("—".into(), "이 순간에는 EMG 값이 없어요."),
        Strength::NoElectrode => (String::new(), "No electrode here"),
    }
}

fn width(ui: &Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE)).size().x
}

fn check_width(ui: &Ui, text: &str) -> f32 {
    ui.spacing().icon_width + ui.spacing().icon_spacing + width(ui, text)
}

impl Panel {
    /// Show in 3D and the display buttons. One line when it all fits, else the buttons wrap from the left edge.
    pub(super) fn tools(&mut self, ui: &mut Ui, on: &mut bool, display: &mut Display, ready: bool,
        event: &mut impl FnMut(PanelEvent, &egui::Response)) {
        let gap = ui.spacing().item_spacing.x;
        let names = ["Joint Bars", "Marker Gaps", "X-ray", "Stretch"];
        let buttons: f32 = names.iter().map(|n| width(ui, n) + 2. * ui.spacing().button_padding.x + gap).sum();
        let room = ui.available_width() - check_width(ui, "Show in 3D") - buttons;
        let one_line = room >= 0.;
        ui.horizontal(|ui| {
            let check = ui.checkbox(on, "Show in 3D");
            if check.changed() { event(PanelEvent::Display, &check); }
            if one_line {
                ui.add_space(room.floor());
                ui.add_enabled_ui(ready, |ui| self.display_buttons(ui, display, [0, 1, 2, 3], event));
            }
        });
        ui.add_enabled_ui(ready, |ui| {
            if !one_line { ui.horizontal_wrapped(|ui| self.display_buttons(ui, display, [0, 2, 1, 3], event)); }
            ui.horizontal_wrapped(|ui| {
                // Head before the long name leaves no hole when they wrap.
                for i in if one_line { [0, 1, 2, 3] } else { [0, 1, 3, 2] } {
                    toggle(ui, &mut display.layers[i], ["Muscles", "Bones", "Tendons and fasciae", "Head"][i], event);
                }
            });
        });
    }

    fn display_buttons(&mut self, ui: &mut Ui, display: &mut Display, order: [usize; 4],
        event: &mut impl FnMut(PanelEvent, &egui::Response)) {
        for i in order {
            match i {
                0 => toggle(ui, &mut display.joint_bars, "Joint Bars", event),
                1 => toggle(ui, &mut display.gap_lines, "Marker Gaps", event),
                2 => toggle(ui, &mut display.xray, "X-ray", event),
                _ => {
                    let before = display.stretch;
                    toggle(ui, &mut display.stretch, "Stretch", event);
                    // Both color the muscles. The last switch wins.
                    if before != display.stretch {
                        self.stretch_won = display.stretch && display.emg_colors;
                        if display.stretch { display.emg_colors = false; }
                    }
                }
            }
        }
    }

    pub(super) fn state(&self, on: bool, display: &Display, scene: Option<&crate::anatomy::SceneFrame>,
        error: Option<&str>, has_file: bool) -> State {
        if !has_file { return State::NoFile; }
        if self.replay && !display.emg_colors { return State::ReplayOff; }
        if self.replay && !self.channels.pending && self.channels.used == [0; 2] { return State::ReplayUnmapped; }
        if self.channels.count == 0 { return if self.channels.pending { State::Loading } else { State::NoEmg }; }
        if !on || error.is_some() { return State::NoBody; }
        if self.channels.used == [0; 2] { return State::NoMuscles; }
        if display.stretch && self.stretch_won { return State::TakenByStretch; }
        if let Some(activity) = scene.map(|s| &s.activity).filter(|_| display.emg_colors) {
            let shown = activity.strengths.iter().any(|s| matches!(s, Strength::Value(_)));
            // `pending` can also mean the joint speeds.
            if activity.pending && !shown { return State::Reading; }
        }
        State::Used(self.channels.used)
    }

    /// The scales of what is on, then EMG Colors. The list above leaves exactly the height this took last time.
    /// `reason`: why some speeds or colors are missing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn foot(&mut self, ui: &mut Ui, display: &mut Display, state: State, ready: bool, colored: bool, reason: Option<&str>,
        event: &mut impl FnMut(PanelEvent, &egui::Response)) {
        let top = ui.cursor().top();
        if ready { scales(ui, display, colored); }
        if let Some(reason) = reason { ui.label(reason); }
        ui.separator();
        let gap = ui.spacing().item_spacing.x;
        let link = state.enabled();
        let text = state.text();
        let check_w = check_width(ui, "EMG Colors");
        let link_w = if link { width(ui, "Channels…") + gap } else { 0. };
        let room = ui.available_width() - check_w - link_w - 2. * gap;
        let one_line = width(ui, &text) <= room;
        let status = |ui: &mut Ui| {
            let color = if state == State::NoMuscles { NEEDED } else { ui.visuals().weak_text_color() };
            ui.label(RichText::new(&text).color(color));
        };
        ui.horizontal(|ui| {
            let usable = ready && state.enabled();
            // A file that cannot be colored shows an empty box and keeps the saved choice.
            let mut value = display.emg_colors && usable;
            let check = ui.add_enabled(usable, egui::Checkbox::new(&mut value, "EMG Colors"));
            if check.changed() {
                event(PanelEvent::Display, &check);
                display.emg_colors = value;
                self.stretch_won = false;
                if value {
                    display.stretch = false;
                    if state == State::NoMuscles { open_channels(&check, event); }
                }
            }
            if one_line { status(ui); }
            if link {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let link = ui.link(RichText::new("Channels…").color(LINK)).on_hover_text("Set the muscle and side of each EMG channel");
                    if link.clicked() { open_channels(&link, event); }
                });
            }
        });
        if !one_line { status(ui); }
        let height = ui.cursor().top() - top;
        if (height - self.foot_height).abs() > 0.5 {
            self.foot_height = height;
            ui.ctx().request_repaint();
        }
    }
}

fn open_channels(response: &egui::Response, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    response.ctx.data_mut(|d| d.insert_temp(egui::Id::new(OPEN_CHANNELS), 3_u8));
    event(PanelEvent::Channels, response);
}

/// One swatch and its words.
fn key(ui: &mut Ui, swatch: f32, text: &str, paint: impl FnOnce(&egui::Painter, egui::Rect)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(swatch, 9.), egui::Sense::hover());
        paint(ui.painter(), rect);
        ui.label(text);
    });
}

fn color32([r, g, b]: [f32; 3]) -> Color32 {
    Color32::from_rgb((r * 255.).round() as u8, (g * 255.).round() as u8, (b * 255.).round() as u8)
}

/// The slanted lines of a muscle without a color.
fn lines(ui: &mut Ui, swatch: f32, gray: [f32; 3], text: &str) {
    key(ui, swatch, text, |painter, rect| {
        painter.rect_filled(rect, 0., color32(gray));
        let line = egui::Stroke::new(1., color32(gray.map(|c| c * 0.68)));
        let clip = painter.with_clip_rect(rect);
        let mut x = rect.left() - rect.height();
        while x < rect.right() {
            clip.line_segment([egui::pos2(x, rect.bottom()), egui::pos2(x + rect.height(), rect.top())], line);
            x += 4.;
        }
    });
}

const EMG_SCALE: &str = "EMG 0 ~ 100 % (근육마다 이 파일의 최댓값)";
const SPEED_SCALE: &str = "관절 속도 0 ~ 800 °/s, 가운데 400";

fn scales(ui: &mut Ui, display: &Display, colored: bool) {
    // Korean letters are wider on Windows, so the words themselves decide what fits.
    let needed = [(colored, EMG_SCALE), (display.joint_bars, SPEED_SCALE)].iter().filter(|(on, _)| *on).map(|(_, text)| {
        egui::WidgetText::from(*text).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x
    }).fold(0., f32::max);
    let wide = ui.available_width() >= 96. + ui.spacing().item_spacing.x + needed.ceil();
    let bar = if wide { 96. } else { 50. };
    if colored {
        key(ui, bar, if wide { EMG_SCALE } else { "0 ~ 파일 최댓값" }, |painter, rect| {
            let mut mesh = egui::Mesh::default();
            let steps = 24;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let x = egui::lerp(rect.x_range(), t);
                mesh.colored_vertex(egui::pos2(x, rect.top()), color32(muscle::color(t)));
                mesh.colored_vertex(egui::pos2(x, rect.bottom()), color32(muscle::color(t)));
                if i > 0 {
                    let n = 2 * i;
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n - 1, n, n + 1);
                }
            }
            painter.add(mesh);
        });
        if wide {
            ui.horizontal(|ui| {
                lines(ui, 42., muscle::UNMEASURED, "전극 없음");
                ui.add_space(6.);
                lines(ui, 42., muscle::GAP, "지금 값 없음");
            });
        } else { lines(ui, bar, muscle::UNMEASURED, "전극 없음"); }
    }
    if display.stretch {
        ui.label("같은 날 static보다 길어진 근육");
        ui.label("근활성도가 아닙니다. 다리만 칠합니다.");
        key(ui, bar, "+4.5 % ~ +20 %", |painter, rect| for i in 0..12 {
            let fraction = i as f32 / 11.;
            let rgb = [125.-81.*fraction, 180.-66.*fraction, 250.-56.*fraction];
            painter.rect_filled(egui::Rect::from_min_max(
                egui::pos2(rect.left()+rect.width()*i as f32/12., rect.top()),
                egui::pos2(rect.left()+rect.width()*(i+1) as f32/12., rect.bottom())),
                0., Color32::from_rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8));
        });
    }
    if display.joint_bars {
        key(ui, bar, if wide { SPEED_SCALE } else { "0 ~ 800 °/s" }, |painter, rect| {
            // The empty bar beside a joint (`anatomy/bars.rs`), with its mark at half.
            let gray = egui::Stroke::new(1., Color32::from_rgb(163, 162, 154));
            painter.rect(rect.shrink(0.5), 1.5, Color32::from_rgb(20, 20, 20), gray);
            for (from, to) in [(rect.top(), rect.top() + 2.5), (rect.bottom() - 2.5, rect.bottom())] {
                painter.vline(rect.center().x, from..=to, gray);
            }
        });
    }
}
