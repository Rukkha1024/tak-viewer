//! List rows derived once from the atlas and session-only inspection state.
mod checks;
mod columns;
mod emg;
mod scale;
pub(crate) use scale::has_keys as scale_has_keys;
pub(crate) const JOINT_SCALES: [u16; 6] = [0, 100, 200, 400, 800, 1600];
#[cfg(test)]
mod tests;

pub use checks::{Boxes, Check, Chosen, BLUE};
use columns::Columns;
pub(crate) use columns::{box_in, paint_box, Look};
pub use emg::{Channels, OPEN_CHANNELS};
use super::{Frame, Mode, Paint, Renderer};
use eframe::egui::{self, Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use crate::model::{action_source::Scroll, activity::Strength};
use tak_core::anatomy::{Layer, Model};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub layers: [bool; 4],
    pub xray: bool,
    pub gap_lines: bool,
    pub joint_bars: bool,
    /// Zero selects the automatic step of each file.
    pub joint_scale: u16,
    #[serde(skip)]
    pub replay_step: Option<u16>,
    pub emg_colors: bool,
    /// Muscles colored by their length. Only a command sets it, the panel has no button.
    #[serde(skip)]
    pub stretch: bool,
    #[serde(skip)]
    pub hidden: std::sync::Arc<HashSet<usize>>,
}

impl Default for Display {
    fn default() -> Self { Self { layers: [true; 4], xray: false, gap_lines: true, joint_bars: false,
        joint_scale: 800, replay_step: None, emg_colors: false, stretch: false, hidden: Default::default() } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Eye { Shown, Mixed, Hidden }

impl Display {
    fn eye(&self, row: &Row) -> Eye {
        if self.hidden.is_empty() { return Eye::Shown; }
        let mut members = row.sides.iter().flatten().map(|i| self.hidden.contains(i));
        let first = members.next().unwrap_or(false);
        if members.any(|hidden| hidden != first) { Eye::Mixed }
        else if first { Eye::Hidden } else { Eye::Shown }
    }

    pub(crate) fn toggle_eye(&mut self, row: &Row) {
        let hide = self.eye(row) == Eye::Shown;
        let hidden = std::sync::Arc::make_mut(&mut self.hidden);
        for &i in row.sides.iter().flatten() {
            if hide { hidden.insert(i); } else { hidden.remove(&i); }
        }
    }

    pub(crate) fn show_all(&mut self) { self.hidden = Default::default(); }

    pub(crate) fn hide_ids(&mut self, catalog: &Catalog, ids: &str) {
        let hidden = std::sync::Arc::make_mut(&mut self.hidden);
        for id in ids.split(',').map(str::trim) {
            if let Some(i) = catalog.index(id) { hidden.insert(i); }
            if !id.ends_with("_l") && !id.ends_with("_r") {
                for side in ["l", "r"] {
                    if let Some(i) = catalog.index(&format!("{id}_{side}")) { hidden.insert(i); }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Row {
    pub name: String,
    pub sides: [Vec<usize>; 3],
    children: Vec<usize>,
    parent: Option<usize>,
    layers: [bool; 4],
    lower_layers: [bool; 4],
}

pub struct Catalog {
    pub rows: Vec<Row>,
    leaves: Vec<Option<usize>>,
    ids: HashMap<String, usize>,
    sides: Vec<usize>,
}

impl Catalog {
    pub fn new(model: &Model) -> Self {
        let mut rows: Vec<Row> = ["Lower body", "Core", "Upper body", "Bones", "Tendons and fasciae"]
            .into_iter().map(|name| Row { name: name.into(), ..Default::default() }).collect();
        let mut groups = HashMap::new();
        let mut names = HashMap::new();
        let mut leaves = vec![None; model.structures.len()];
        let mut ids = HashMap::new();
        let mut sides = vec![2; model.structures.len()];
        let mut regions = HashMap::<(u8, &str), (usize, usize, bool)>::new();
        for structure in &model.structures {
            if model.filler_cells[structure.cell as usize] {
                continue;
            }
            let lower = model.lower_cells[structure.cell as usize];
            let core = match structure.layer {
                Layer::Muscles => matches!(structure.group.as_str(), "abs" | "obliques" | "deep_core" | "lower_back"),
                _ => structure.joints.iter().all(|&i| {
                    let name = &model.joints[i as usize].name;
                    name == "pelvis" || name == "root" || name.starts_with("spine")
                }),
            };
            let counts = regions.entry((structure.layer as u8, &structure.group)).or_insert((0, 0, true));
            counts.0 += usize::from(lower);
            counts.1 += 1;
            counts.2 &= core;
        }
        for (index, structure) in model.structures.iter().enumerate() {
            if model.filler_cells[structure.cell as usize] {
                continue;
            }
            let lower = model.lower_cells[structure.cell as usize];
            let (lower_count, count, core) = regions[&(structure.layer as u8, structure.group.as_str())];
            let region = match structure.layer {
                Layer::Bones => 3,
                Layer::Connective => 4,
                Layer::Shell if structure.group == "hand_muscles" => 2,
                Layer::Shell if structure.group == "foot_muscles" => 0,
                _ if core => 1,
                _ if lower_count * 2 > count => 0,
                _ => 2,
            };
            let group = *groups.entry((region, structure.group.clone())).or_insert_with(|| {
                push_row(&mut rows, region, group_name(&structure.group))
            });
            let leaf = *names.entry((group, structure.name.clone())).or_insert_with(|| {
                push_row(&mut rows, group, structure.name.clone())
            });
            let side = match structure.side.as_str() { "left" => 0, "right" => 1, _ => 2 };
            for row in [region, group, leaf] {
                rows[row].sides[side].push(index);
                rows[row].layers[structure.layer as usize] = true;
                rows[row].lower_layers[structure.layer as usize] |= lower;
            }
            leaves[index] = Some(leaf);
            sides[index] = side;
            ids.insert(structure.id.clone(), index);
        }
        Self { rows, leaves, ids, sides }
    }

    pub fn leaf(&self, index: usize) -> Option<usize> { self.leaves.get(index).copied().flatten() }
    pub fn parent(&self, row: usize) -> Option<usize> { self.rows[row].parent }
    pub fn index(&self, id: &str) -> Option<usize> { self.ids.get(id).copied() }
    pub fn matches(&self, row: usize, text: &str) -> bool {
        self.rows[row].name.to_lowercase().contains(&text.to_lowercase())
    }
    pub fn values(&self, percent: &[Option<f32>]) -> Vec<[Option<f32>; 2]> {
        self.rows.iter().map(|row| std::array::from_fn(|side| {
            row.sides[side].iter().filter_map(|&i| percent[i]).max_by(f32::total_cmp)
        })).collect()
    }
    fn visible(&self, row: usize, display: &Display, lower: bool) -> bool {
        let r = &self.rows[row];
        let layers = if lower { r.lower_layers } else { r.layers };
        layers.into_iter().zip(display.layers).any(|(present, on)| present && on)
    }
    fn walk(&self, row: usize, depth: usize, panel: &Panel, display: &Display, lower: bool,
        query: &str, parent_match: bool, out: &mut Vec<(usize, usize)>) -> bool {
        if !self.visible(row, display, lower) { return false; }
        let r = &self.rows[row];
        let matched = parent_match || self.matches(row, query);
        let start = out.len();
        out.push((row, depth));
        let mut child_match = false;
        if !query.is_empty() || panel.expanded.contains(&row) {
            for &child in &r.children {
                child_match |= self.walk(child, depth + 1, panel, display, lower, query, matched, out);
            }
        }
        if query.is_empty() || matched || child_match { true } else { out.truncate(start); false }
    }
}

fn push_row(rows: &mut Vec<Row>, parent: usize, name: String) -> usize {
    let row = rows.len();
    rows.push(Row { name, parent: Some(parent), ..Default::default() });
    rows[parent].children.push(row);
    row
}

fn group_name(id: &str) -> String {
    match id {
        "hip_rotators" => "Deep hip rotators".into(),
        "deep_calf" => "Deep calf muscles".into(),
        _ => {
            let mut name = id.replace('_', " ");
            if let Some(first) = name.get_mut(..1) { first.make_ascii_uppercase(); }
            name
        }
    }
}

/// Both segment names are atlas joint names. Biomech joint selection calls this
/// through the app's set_anatomy_joint_focus method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JointFocus {
    pub reference: String,
    pub moving: String,
}

impl JointFocus {
    pub fn from_graph((joint, side): (crate::model::graph_cells::Joint, crate::model::graph_cells::Side)) -> Self {
        use crate::model::graph_cells::{Joint, Side};
        let suffix = match side { Side::L => "l", Side::R => "r" };
        let thigh = format!("thigh_{suffix}");
        let shin = format!("shin_{suffix}");
        let (reference, moving) = match joint {
            Joint::Hip => ("pelvis".into(), thigh),
            Joint::Knee => (thigh, shin),
            Joint::Ankle => (shin, format!("foot_{suffix}")),
        };
        Self { reference, moving }
    }
    pub fn graph_joint(&self) -> Option<(crate::model::graph_cells::Joint, crate::model::graph_cells::Side)> {
        use crate::model::graph_cells::{Joint, Side};
        match (self.reference.as_str(), self.moving.as_str()) {
            ("pelvis", "thigh_l") => Some((Joint::Hip, Side::L)),
            ("pelvis", "thigh_r") => Some((Joint::Hip, Side::R)),
            ("thigh_l", "shin_l") => Some((Joint::Knee, Side::L)),
            ("thigh_r", "shin_r") => Some((Joint::Knee, Side::R)),
            ("shin_l", "foot_l") => Some((Joint::Ankle, Side::L)),
            ("shin_r", "foot_r") => Some((Joint::Ankle, Side::R)),
            _ => None,
        }
    }
}

#[cfg(test)]
pub fn decorate(renderer: &Renderer, original: &Frame, display: &Display,
    chosen: &Chosen, joint: Option<&JointFocus>) -> Frame {
    decorate_activity(renderer, original, display, chosen, joint, &Default::default())
}

pub fn decorate_activity(renderer: &Renderer, original: &Frame, display: &Display,
    chosen: &Chosen, joint: Option<&JointFocus>, activity: &crate::model::activity::Activity) -> Frame {
    let mut frame = original.clone();
    frame.mode = if display.xray { Mode::Xray } else { Mode::Solid };
    frame.layer_visible = display.layers;
    if !display.stretch || display.xray { frame.paint = renderer.default_paint.clone(); }
    if display.stretch && display.xray {
        for (paint, &amount) in std::sync::Arc::make_mut(&mut frame.paint).iter_mut().zip(original.direct_stretch.iter()) {
            if amount > 0. {
                let base = paint.rgba[..3].try_into().unwrap();
                paint.rgba[..3].copy_from_slice(&super::driver::stretch_color(base, amount));
                paint.rgba[3] = renderer.model.shown_alone;
            }
        }
    }
    if !display.hidden.is_empty() {
        // Discard colors propagated to fascia before the eyes were applied.
        if display.stretch && !display.xray { frame.paint = renderer.default_paint.clone(); }
        let paints = std::sync::Arc::make_mut(&mut frame.paint);
        for &i in display.hidden.iter() {
            if let Some(p) = paints.get_mut(i) { p.visible = false; }
        }
        // The dark sheet that closes the neck stands right behind its muscles: it goes with the first of them.
        let model = &renderer.model;
        for (i, s) in model.structures.iter().enumerate() {
            let cell = s.cell as usize;
            if model.filler_cells[cell] && !model.lower_cells[cell] && renderer.neighbors(i).is_some_and(|near| {
                near.iter().any(|k| display.hidden.contains(k) && matches!(model.structures[*k].group.as_str(), "neck" | "traps"))
            }) {
                paints[i].visible = false;
            }
        }
        if display.stretch && !display.xray {
            super::driver::solid_stretch(&mut frame, &renderer.model, &renderer.catalog);
        }
    }
    if display.emg_colors && joint.is_none() {
        super::muscle::apply(renderer, &mut frame, activity);
    }
    if !chosen.is_empty() {
        let strength = if display.xray { renderer.model.shown_alone } else { 1. };
        let paints = std::sync::Arc::make_mut(&mut frame.paint);
        for i in chosen.iter() {
            if let Some(paint) = paints.get_mut(i).filter(|p| p.visible) {
                paint.selected = true;
                paint.rgba = [BLUE[0], BLUE[1], BLUE[2], strength];
            }
        }
    }
    if !display.xray && !display.hidden.is_empty() {
        let paints = std::sync::Arc::make_mut(&mut frame.paint);
        for &hidden in display.hidden.iter() {
            if let Some(neighbors) = renderer.neighbors(hidden) {
                for &i in neighbors {
                    if paints[i].visible && renderer.model.structures[i].layer != Layer::Bones {
                        paints[i].rgba[3] = renderer.model.shown_alone;
                    }
                }
            }
        }
    }
    if let Some(joint) = joint {
        frame.layer_visible = [false, true, false, false];
        frame.mode = Mode::Solid;
        let paints = std::sync::Arc::make_mut(&mut frame.paint);
        for (s, p) in renderer.model.structures.iter().zip(paints) {
            if s.layer != Layer::Bones { continue; }
            for (name, rgb) in [(&joint.reference, [255., 212., 132.]), (&joint.moving, [216., 137., 50.])] {
                if !s.joints.is_empty() && s.joints.iter().all(|&i| {
                    let j = &renderer.model.joints[i as usize];
                    j.name == *name || j.helper.is_some_and(|h| renderer.model.joints[h.source as usize].name == *name)
                        || name.strip_prefix("foot_").is_some_and(|side| j.name.strip_prefix("toes_") == Some(side))
                }) {
                    *p = Paint { rgba: [rgb[0]/255., rgb[1]/255., rgb[2]/255., 1.], visible: true, selected: true,
                        signal: Default::default() };
                }
            }
        }
    }
    frame
}

pub enum PanelEvent {
    Display,
    Channels,
    Static,
    StaticAuto,
    Search { active: bool },
    Expand { row: usize, expanded: bool },
    /// A name: this row alone, `side` is `None`. A box: 0 left, 1 right, 2 middle, added or taken away.
    Select { row: usize, side: Option<usize>, chosen: bool },
}

/// What the static row shows. `path` is none while an automatic search has no answer yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaticRow {
    pub path: Option<PathBuf>,
    /// A hand pick, from the command line, the panel or a drop.
    pub manual: bool,
    /// A hand pick whose person or day differs from the take.
    pub differs: bool,
    /// A remembered or window pick: × clears it. A typed static has none.
    pub clear: bool,
}

/// How the list stands, for a recording. Its scroll place is kept with those of the other panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    search: String,
    /// Rows with their children shown.
    open: BTreeSet<usize>,
}

impl Default for Listed {
    fn default() -> Self { Self { search: String::new(), open: BTreeSet::from([0]) } }
}

pub struct Panel {
    pub chosen: Chosen,
    pub joint: Option<JointFocus>,
    pub file_id: Option<usize>,
    pub search: String,
    expanded: BTreeSet<usize>,
    visible: Vec<(usize, usize)>,
    eye_key: Option<(usize, std::sync::Arc<HashSet<usize>>)>,
    eyes: Vec<Eye>,
    hidden_count: usize,
    list_key: Option<(usize, String, [bool; 4], bool)>,
    /// EMG of the open file, for the button of EMG Colors.
    pub channels: Channels,
    pub replay: bool,
    /// For the number of a checked box. The app knows the fonts.
    pub bold: egui::FontFamily,
}

impl Default for Panel {
    fn default() -> Self {
        Self { chosen: Chosen::default(), joint: None, file_id: None, search: String::new(),
            expanded: Listed::default().open, visible: Vec::new(), list_key: None,
            eye_key: None, eyes: Vec::new(), hidden_count: 0,
            channels: Channels::default(), replay: false, bold: egui::FontFamily::Proportional }
    }
}

impl Panel {
    fn refresh_eyes(&mut self, catalog: &Catalog, display: &Display) {
        let key = (catalog as *const Catalog as usize, display.hidden.clone());
        if self.eye_key.as_ref() == Some(&key) { return; }
        self.eyes = catalog.rows.iter().map(|row| display.eye(row)).collect();
        self.hidden_count = catalog.rows.iter().zip(&self.eyes)
            .filter(|(row, eye)| row.children.is_empty() && **eye != Eye::Shown).count();
        self.eye_key = Some(key);
    }

    pub fn expand_named(&mut self, catalog: &Catalog, name: &str) -> bool {
        if let Some(index) = catalog.rows.iter().position(|r| !r.children.is_empty() && r.name.eq_ignore_ascii_case(name)) {
            let mut row = Some(index);
            while let Some(i) = row {
                self.expanded.insert(i);
                row = catalog.parent(i);
            }
            self.list_key = None;
            return true;
        }
        false
    }
    /// Typed words that are no part of any name stay out of a recording. What stands there instead finds nothing too.
    pub fn listed(&self) -> Listed {
        let found = !self.visible.is_empty() && self.list_key.as_ref().is_some_and(|key| key.1 == self.search);
        let search = if found || self.search.trim().is_empty() { self.search.clone() } else { "[hidden]".into() };
        Listed { search, open: self.expanded.clone() }
    }

    /// The list of a recording. Older ones kept nothing of it: open the groups that hold a chosen part.
    pub fn set_list(&mut self, catalog: &Catalog, listed: Option<Listed>) {
        let Listed { search, open } = listed.unwrap_or_else(|| {
            let mut old = Listed::default();
            for leaf in self.chosen.iter().filter_map(|i| catalog.leaf(i)) {
                old.open.extend(std::iter::successors(catalog.parent(leaf), |&row| catalog.parent(row)));
            }
            old
        });
        self.search = search;
        if self.expanded != open {
            self.expanded = open;
            self.list_key = None;
        }
    }

    /// Open the groups above a row.
    pub fn reveal(&mut self, catalog: &Catalog, row: usize) {
        let mut row = Some(row);
        while let Some(i) = row {
            self.expanded.insert(i);
            row = catalog.parent(i);
        }
        self.list_key = None;
    }

    /// Muscles by atlas ID, for commands. `none` clears. `Err` names the unknown one.
    pub fn choose_ids<'a>(&mut self, catalog: &Catalog, ids: &'a str) -> Result<(), &'a str> {
        let parts = if ids == "none" { Vec::new() } else { catalog.named(ids)? };
        for row in parts.iter().filter_map(|&i| catalog.leaf(i)) { self.reveal(catalog, row); }
        self.chosen.only(parts);
        Ok(())
    }

    /// A click on the body: this muscle alone, or nothing when it was alone already. `add` changes only this muscle.
    pub fn click(&mut self, catalog: &Catalog, id: &str, add: bool) {
        let Some((row, parts)) = catalog.index(id).and_then(|index| catalog.muscle(index)) else { return };
        let mut alone = Chosen::default();
        alone.only(parts.iter().copied());
        let shown = if add { self.chosen.toggle(&parts) } else if self.chosen == alone { self.chosen = Chosen::default(); false }
            else { self.chosen = alone; true };
        if shown { self.reveal(catalog, row); }
    }

    /// Names, numbers and controls only: no sentence, no reason and no hover text but the full name of a cut one.
    /// Return true when the person asks to choose a static file.
    pub fn show(&mut self, ui: &mut Ui, on: &mut bool, display: &mut Display,
        scene: Option<&super::SceneFrame>, error: Option<&str>, has_file: bool, static_row: &StaticRow,
        mut event: impl FnMut(PanelEvent, &egui::Response)) -> bool {
        let ready = *on && scene.is_some() && error.is_none();
        let state = self.state(*on, display, error, has_file);
        // In the head line of the list, or beside the button where that is too short.
        let head = emg::link_in_head(ui);
        ui.add_space(4.);
        self.tools(ui, on, display, ready, state, !head, scene.and_then(|s| s.legs.auto_step()), &mut event);
        let mut pick_static = false;
        if *on && (error.is_none() || static_row.manual) && (has_file || static_row.path.is_some()) {
            pick_static |= static_line(ui, static_row, &mut event);
        }
        ui.add_enabled_ui(ready, |ui| {
            ui.horizontal(|ui| {
                let search = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").desired_width((ui.available_width()-40.).max(50.)));
                if search.lost_focus() { event(PanelEvent::Search { active: !self.search.is_empty() }, &search); }
                if !self.search.is_empty() {
                    let clear = ui.small_button("×");
                    if clear.clicked() {
                        self.search.clear();
                        event(PanelEvent::Search { active: false }, &clear);
                    }
                }
            });
        });
        ui.add(egui::Separator::default().spacing(3.));
        // A percent column only while some muscle has an electrode. The body stays plain without one.
        // The picture on screen can be some frames older than the scene. Its colors and these numbers agree.
        let shown = scene.filter(|_| ready && display.emg_colors).map(|s| (s, s.drawn(ui.ctx()).1));
        let measured = shown.as_ref().and_then(|(s, activity)| emg::Measured::new(&s.renderer.catalog, activity));
        if *on {
            if error.is_some() {
                let pick = ui.link(RichText::new("Pick Static…").color(emg::LINK));
                if pick.clicked() { event(PanelEvent::Static, &pick); }
                pick_static |= pick.clicked();
            } else if let Some(scene) = scene {
                self.list(ui, display, scene, measured.as_ref(), head && state != emg::State::Unusable, &mut event);
            }
        }
        pick_static
    }

    #[allow(clippy::too_many_arguments)]
    fn list(&mut self, ui: &mut Ui, display: &mut Display, scene: &super::SceneFrame,
        measured: Option<&emg::Measured<'_>>, link: bool, mut event: impl FnMut(PanelEvent, &egui::Response)) {
        let renderer = &scene.renderer;
        let catalog = &renderer.catalog;
        let lower = scene.frame.lower_only;
        let key = (std::sync::Arc::as_ptr(renderer) as usize, self.search.clone(), display.layers, lower);
        if self.list_key.as_ref() != Some(&key) {
            let mut rows = Vec::new();
            for region in 0..5 {
                catalog.walk(region, 0, self, display, lower, self.search.trim(), false, &mut rows);
            }
            self.visible = rows;
            self.list_key = Some(key);
        }
        // Reserve the scrollbar and use one fixed width for the header and every row.
        let width = row_width(ui);
        let (header, _) = ui.allocate_exact_size(egui::vec2(width, 20.), egui::Sense::hover());
        let strong = egui::FontId::new(12., self.bold.clone());
        let hundred = measured.map_or(0., |_| emg::width(ui, "100", strong.clone()));
        let columns = Columns::new(width, measured.map(|m| m.sides), hundred);
        self.refresh_eyes(catalog, display);
        self.head(ui, display, catalog, columns.title(header), link, &mut event);
        for side in 0..2 {
            let (rect, text) = columns.head(header, side);
            cell(ui, rect, ("side_header", side), text, Color32::GRAY, false);
        }
        let height = ui.available_height().max(80.);
        ui.spacing_mut().item_spacing.y = 1.;
        let area = Scroll::Anatomy.restore(ui.ctx(), egui::ScrollArea::vertical().max_height(height));
        let list = area.show_rows(ui, 20., self.visible.len(), |ui, range| {
            for n in range {
                let (index, depth) = self.visible[n];
                let r = &catalog.rows[index];
                let boxes = catalog.boxes(&self.chosen, index);
                let (row_rect, _) = ui.allocate_exact_size(egui::vec2(width, 20.), egui::Sense::hover());
                let fill = if boxes.any_all() { Color32::from_rgb(30, 76, 106) }
                    else if n % 2 == 0 { Color32::from_rgb(40, 40, 40) }
                    else { Color32::from_rgb(36, 36, 36) };
                ui.painter().rect_filled(row_rect, 0., fill);
                let [eye, arrow, name] = columns.names(row_rect, depth);
                let state = self.eyes[index];
                let eye = eye_button(ui, eye, index, state);
                if eye.clicked() {
                    event(PanelEvent::Display, &eye);
                    display.toggle_eye(r);
                }
                let dim = state == Eye::Hidden;
                if !r.children.is_empty() {
                    let expand = cell(ui, arrow, ("expand", index),
                        if self.expanded.contains(&index) || !self.search.is_empty() { "▼" } else { "›" },
                        Color32::GRAY, true);
                    if expand.clicked() {
                        if !self.expanded.remove(&index) { self.expanded.insert(index); }
                        event(PanelEvent::Expand { row:index, expanded:self.expanded.contains(&index) }, &expand);
                        self.list_key = None;
                    }
                }
                let color = if dim { Color32::from_gray(0x8a) } else { ui.visuals().text_color() };
                let label = cell(ui, name, ("name", index), &r.name, color, false);
                if label.clicked() {
                    event(PanelEvent::Select { row: index, side: None, chosen: true }, &label);
                    self.chosen.only(catalog.parts(index, None));
                }
                let mut check = |ui: &mut Ui, side: usize, square: egui::Rect, press: egui::Rect, check: Check| {
                    let response = ui.interact(press, ui.id().with(("side", index, side)), egui::Sense::click());
                    paint_box(ui.painter(), square, check, if dim { Look::Off } else { Look::Usual });
                    if response.clicked() {
                        let chosen = self.chosen.toggle(&catalog.parts(index, Some(side)));
                        event(PanelEvent::Select { row: index, side: Some(side), chosen }, &response);
                    }
                };
                match boxes {
                    Boxes::Middle(state) => {
                        let square = columns.middle_box(row_rect);
                        check(ui, 2, square, square.expand(3.), state);
                    }
                    Boxes::Sides(sides) => for (side, state) in sides.into_iter().enumerate() {
                        let Some(state) = state else { continue };
                        let (emg, twice) = measured.map_or((Strength::NoElectrode, false), |m| m.cell(r, side));
                        check(ui, side, columns.check_box(row_rect, side), columns.press(row_rect, side), state);
                        let Some(room) = columns.number(row_rect, side) else { continue };
                        let checked = state == Check::All && !dim;
                        let color = if dim { Color32::from_gray(85) }
                            else if twice { emg::WRONG }
                            else if checked { Color32::WHITE }
                            else if matches!(emg, Strength::Value(_)) { ui.visuals().text_color() }
                            else { ui.visuals().weak_text_color() };
                        let font = if checked { strong.clone() } else { egui::FontId::proportional(12.) };
                        let words = ui.painter().layout_no_wrap(emg::percent(emg), font, color);
                        ui.painter().galley(egui::pos2(room.left(), room.center().y - words.size().y / 2.), words, color);
                    }
                }
            }
        });
        Scroll::Anatomy.record(ui.ctx(), list.state.offset.y);
    }

    /// `Name`, what is hidden and the link to the channel table, from the right as far as there is room.
    fn head(&mut self, ui: &mut Ui, display: &mut Display, catalog: &Catalog, mut room: egui::Rect, link: bool,
        event: &mut impl FnMut(PanelEvent, &egui::Response)) {
        let take = |room: &mut egui::Rect, width: f32, gap: f32| {
            let mut part = *room;
            part.max.x = (part.right() - gap).max(room.left());
            part.min.x = (part.right() - width).max(room.left());
            room.max.x = part.left();
            part
        };
        if link {
            let part = take(&mut room, emg::link_width(ui), columns::GAP + 4.);
            emg::link(ui, part, event);
        }
        if self.hidden_count > 0 {
            let part = take(&mut room, emg::small_width(ui, "Show all"), if link { columns::GAP } else { 6. });
            let show = cell(ui, part, "show_all", "Show all", emg::LINK, false);
            let count = format!("{} hidden", self.hidden_count);
            let width = emg::small_width(ui, &count);
            if room.width() >= emg::small_width(ui, "Name") + width + 16. {
                let part = take(&mut room, width, 6.);
                cell(ui, part, "hidden_count", &count, Color32::GRAY, false);
            }
            if show.clicked() {
                event(PanelEvent::Display, &show);
                display.show_all();
                self.refresh_eyes(catalog, display);
            }
        }
        cell(ui, room, "name_header", "Name", Color32::LIGHT_BLUE, false);
    }
}

/// A strip for the scrollbar stays free beside every row.
fn row_width(ui: &Ui) -> f32 { (ui.available_width()-12.).max(24.) }

/// One row: `Static`, an amber warning mark, the file name link and a clear ×.
/// Returns true when the name was clicked.
fn static_line(ui: &mut Ui, info: &StaticRow, event: &mut impl FnMut(PanelEvent, &egui::Response)) -> bool {
    const HEIGHT: f32 = 20.;
    const MARK: f32 = 12.;
    let width = row_width(ui);
    let (row, _) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), egui::Sense::hover());
    let gap = ui.spacing().item_spacing.x;
    let label_w = emg::small_width(ui, "Static");
    let name = info.path.as_deref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned());
    let clear_size = info.clear.then(|| small_button_size(ui, "×"));
    let mut clicked = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
        ui.set_min_size(row.size());
        let color = Color32::from_gray(0x8a);
        let label = egui::Rect::from_min_size(row.min, egui::vec2(label_w, HEIGHT));
        cell(ui, label, ("static_label",), "Static", color, false);
        let mut x = row.left() + label_w + gap;
        if info.differs {
            let mark = egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::vec2(MARK, HEIGHT));
            warning_mark(ui.painter(), mark.center(), emg::WARN);
            x += MARK + gap;
        }
        if let Some(name) = &name {
            let reserve = clear_size.map_or(0., |size| size.x + gap);
            let name_w = (row.right() - x - reserve).max(0.);
            let rect = egui::Rect::from_min_max(egui::pos2(x, row.top()), egui::pos2(x + name_w, row.bottom()));
            let link = cell(ui, rect, ("static_name",), name, emg::LINK, false);
            if link.clicked() {
                event(PanelEvent::Static, &link);
                clicked = true;
            }
        }
        if let Some(size) = clear_size {
            let at = egui::pos2(row.right() - size.x / 2., row.center().y);
            let clear = ui.put(egui::Rect::from_center_size(at, size), egui::Button::new("×").small().frame(false));
            if clear.clicked() { event(PanelEvent::StaticAuto, &clear); }
        }
    });
    clicked
}

/// Natural size of a small button with `text`, as the Search clear button gets it.
fn small_button_size(ui: &Ui, text: &str) -> egui::Vec2 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE));
    galley.size() + egui::vec2(2. * ui.spacing().button_padding.x, 0.)
}

/// Amber triangle outline with an exclamation mark.
fn warning_mark(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = egui::Stroke::new(1.2_f32, color);
    let points = [egui::vec2(-5.5, 4.5), egui::vec2(5.5, 4.5), egui::vec2(0., -5.)];
    painter.add(egui::Shape::closed_line(points.map(|p| center + p).to_vec(), stroke));
    painter.line_segment([center + egui::vec2(0., -1.8), center + egui::vec2(0., 1.2)], stroke);
    painter.circle_filled(center + egui::vec2(0., 3.), 0.75, color);
}

fn eye_button(ui: &mut Ui, rect: egui::Rect, index: usize, state: Eye) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(("eye", index)), egui::Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    let color = if response.hovered() { Color32::WHITE }
        else if state == Eye::Hidden { Color32::GRAY } else { Color32::LIGHT_GRAY };
    let stroke = egui::Stroke::new(1.3, color);
    let at = |x, y| rect.center() + egui::vec2(x, y);
    for sign in [-1., 1.] {
        let points = (-6..=6).map(|x| {
            let x = x as f32;
            at(x, sign * 4.4 * (1. - x*x/36.))
        }).collect();
        painter.add(egui::Shape::line(points, stroke));
    }
    match state {
        Eye::Shown => painter.circle_filled(rect.center(), 2.2, color),
        Eye::Mixed => painter.line_segment([at(-2.4, 0.), at(2.4, 0.)], egui::Stroke::new(1.8, color)),
        Eye::Hidden => painter.line_segment([at(-5., 6.), at(5., -6.)], stroke),
    };
    response
}

fn cell(ui: &mut Ui, rect: egui::Rect, key: impl std::hash::Hash, text: &str, color: Color32, centered: bool) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(key), egui::Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(12.), color);
    if !centered { job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width()); }
    let galley = ui.fonts(|f| f.layout_job(job));
    let cut = galley.elided;
    let x = if centered { rect.center().x - galley.size().x / 2. } else { rect.left() };
    painter.galley(egui::pos2(x, rect.center().y - galley.size().y / 2.), galley, color);
    if cut { response.on_hover_text(text) } else { response }
}

const ON: Color32 = Color32::from_rgb(0, 126, 193);
const OFF: Color32 = Color32::from_gray(55);

fn toggle(ui: &mut Ui, ready: bool, value: &mut bool, text: &str, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    let response = ui.add_enabled(ready, egui::Button::new(text).fill(if *value { ON } else { OFF }));
    if response.clicked() {
        event(PanelEvent::Display, &response);
        *value = !*value;
    }
}
