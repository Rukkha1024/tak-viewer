//! The upper buttons, and the numbers of every muscle.
use super::*;
use crate::model::activity::{targets, Activity, Strength};

/// EMG channels of the open file and those with a muscle. The app fills it in, the panel sees no file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Channels {
    pub count: usize,
    /// With a muscle, left and right. The long back muscle has up to three.
    pub used: [usize; 2],
}

pub(super) const LINK: Color32 = Color32::from_rgb(60, 191, 255);

/// Amber of a warning mark, the same as `theme::WARN`.
pub(super) const WARN: Color32 = Color32::from_rgb(0xe8, 0xa3, 0x3d);

/// The dash of a muscle that two devices of this file name.
pub(super) const WRONG: Color32 = WARN;

pub(super) const CHANNELS: &str = "Channels…";

/// Set by the link and taken by the table in Settings, a layer the panel may not call.
pub const OPEN_CHANNELS: &str = "open_channel_table";

/// What EMG Colors can do now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    /// No file, no body, no EMG, or a replay without colors or without an assignment.
    Unusable,
    /// EMG without any muscle: a press opens the table.
    NoMuscles,
    Ready,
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

    /// Whether two devices name a place of the back muscle on this side.
    fn places_twice(&self, side: usize) -> bool {
        targets::ALL.iter().any(|m| m.place.is_some() && self.activity.twice.contains(&format!("{}_{}", m.id, ["l", "r"][side])))
    }

    /// The value of a row on one side, and whether it has none because two devices name the muscle.
    /// Only the muscle's own row says so. A group can hold others without a value.
    pub(super) fn cell(&self, row: &Row, side: usize) -> (Strength, bool) {
        let strength = self.strongest(row, side);
        let twice = || self.back[side].is_some_and(|i| row.sides[side].contains(&i)) && self.places_twice(side)
            || row.sides[side].iter().any(|i| self.twice.contains(i));
        (strength, strength == Strength::Missing && row.children.is_empty() && twice())
    }
}

/// Percent of the muscle's own highest value in this file, `—` for a moment without a value, nothing without an electrode.
pub(super) fn percent(strength: Strength) -> String {
    match strength {
        Strength::Value(r) => format!("{:.0}", r.clamp(0., 1.) * 100.),
        Strength::Missing => "—".into(),
        Strength::NoElectrode => String::new(),
    }
}

pub(super) fn width(ui: &Ui, text: &str, font: egui::FontId) -> f32 {
    ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE)).size().x.ceil()
}

/// In the letters of the list.
pub(super) fn small_width(ui: &Ui, text: &str) -> f32 { width(ui, text, egui::FontId::proportional(12.)) }

const LAYERS: [&str; 4] = ["Muscles", "Bones", "Tendons and fasciae", "Head"];

/// The gap between the buttons, a little less where a row of the drawn layout would just not fit.
fn button_gap(ui: &Ui, narrow: bool, bars: bool) -> f32 {
    let usual = ui.spacing().item_spacing.x;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let button = |text: &str| width(ui, text, font.clone()) + 2. * ui.spacing().button_padding.x;
    let show = ui.spacing().icon_width + ui.spacing().icon_spacing + width(ui, "Show in 3D", font.clone());
    let sum = |buttons: &[&str]| buttons.iter().map(|text| button(text)).sum::<f32>();
    let joint = if bars { scale::size(narrow).x } else { button("Joint Bars") };
    let rows = if narrow {
        vec![(show + joint, 1.), (button("EMG Colors") + link_width(ui), 1.), (sum(&["Marker Gaps", "X-ray"]), 1.),
            (sum(&[LAYERS[0], LAYERS[1], LAYERS[3]]), 2.)]
    } else {
        vec![(show + joint + sum(&["EMG Colors", "Marker Gaps"]), 3.), (button("X-ray") + sum(&LAYERS), 4.)]
    };
    // Less than two points is no gap any more: let the row wrap.
    rows.into_iter().map(|(sum, gaps)| ((ui.available_width() - sum) / gaps - 0.1).min(usual)).filter(|gap| *gap >= 2.).fold(usual, f32::min)
}

/// Whether the head line has room for `Name`, `Show all` and the link before the boxes.
pub(super) fn link_in_head(ui: &Ui) -> bool {
    let row = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(row_width(ui), 20.));
    let words: f32 = ["Name", "Show all"].iter().map(|text| small_width(ui, text) + columns::GAP).sum();
    row.width() >= columns::NARROW && Columns::new(row.width(), None, 0.).title(row).width() >= words + link_width(ui) + columns::GAP
}

pub(super) fn link_width(ui: &Ui) -> f32 { width(ui, CHANNELS, egui::TextStyle::Body.resolve(ui.style())) }

/// The link to the channel table.
pub(super) fn link(ui: &mut Ui, rect: egui::Rect, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    let link = egui::Link::new(RichText::new(CHANNELS).color(LINK));
    let response = ui.put(rect, link);
    if response.clicked() { open_channels(&response, event); }
}

impl Panel {
    /// Show in 3D and every button in one flow. `beside`: the link stands next to EMG Colors.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tools(&mut self, ui: &mut Ui, on: &mut bool, display: &mut Display, ready: bool, state: State, beside: bool,
        auto: Option<u16>, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
        let narrow = row_width(ui) < columns::NARROW;
        let gap = button_gap(ui, narrow, display.joint_bars && ready);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let check = ui.checkbox(on, "Show in 3D");
            if check.changed() { event(PanelEvent::Display, &check); }
            scale::button(ui, ready, narrow, display, auto, event);
            emg_button(ui, ready, display, state, event);
            if beside && ready && state != State::Unusable {
                let size = egui::vec2(link_width(ui), ui.spacing().interact_size.y);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                link(ui, rect, event);
            }
            toggle(ui, ready, &mut display.gap_lines, "Marker Gaps", event);
            toggle(ui, ready, &mut display.xray, "X-ray", event);
            // Head before the long name leaves no hole when they wrap.
            for i in if narrow { [0, 1, 3, 2] } else { [0, 1, 2, 3] } {
                toggle(ui, ready, &mut display.layers[i], LAYERS[i], event);
            }
        });
    }

    pub(super) fn state(&self, on: bool, display: &Display, error: Option<&str>, has_file: bool) -> State {
        let unmapped = self.channels.used == [0; 2];
        if !has_file || !on || error.is_some() || self.channels.count == 0 || self.replay && (!display.emg_colors || unmapped) { State::Unusable }
        else if unmapped { State::NoMuscles } else { State::Ready }
    }
}

fn emg_button(ui: &mut Ui, ready: bool, display: &mut Display, state: State, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    let usable = ready && state != State::Unusable;
    // A file that cannot be colored shows it off and keeps the saved choice. Without a table a press opens it.
    let on = display.emg_colors && usable && state != State::NoMuscles;
    let button = ui.add_enabled(usable, egui::Button::new("EMG Colors").fill(if on { ON } else { OFF }));
    if button.clicked() {
        event(PanelEvent::Display, &button);
        display.emg_colors = !on;
        if display.emg_colors {
            // A command can have colored the muscles by length.
            display.stretch = false;
            if state == State::NoMuscles { open_channels(&button, event); }
        }
    }
}

fn open_channels(response: &egui::Response, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    response.ctx.data_mut(|d| d.insert_temp(egui::Id::new(OPEN_CHANNELS), 3_u8));
    event(PanelEvent::Channels, response);
}
