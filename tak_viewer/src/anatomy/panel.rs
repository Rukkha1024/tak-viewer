//! List rows derived once from the atlas and session-only inspection state.
mod emg;
#[cfg(test)]
mod tests;

pub use emg::{Channels, OPEN_CHANNELS};
use super::{Frame, Mode, Paint, Renderer};
use eframe::egui::{self, Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use crate::model::activity::Strength;
use tak_core::anatomy::{Layer, Model};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub layers: [bool; 4],
    pub xray: bool,
    pub gap_lines: bool,
    pub joint_bars: bool,
    pub emg_colors: bool,
    #[serde(skip)]
    pub stretch: bool,
    #[serde(skip)]
    pub hidden: std::sync::Arc<HashSet<usize>>,
}

impl Default for Display {
    fn default() -> Self { Self { layers: [true; 4], xray: false, gap_lines: true, joint_bars: false,
        emg_colors: false, stretch: false, hidden: Default::default() } }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub row: usize,
    pub side: Option<usize>,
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
    pub fn structure_pick(&self, index: usize) -> Option<Pick> {
        Some(Pick { row: self.leaf(index)?, side: Some(self.sides[index]) })
    }
    pub fn cycle(&self, current: Option<Pick>, index: usize) -> Option<Pick> {
        let leaf = self.leaf(index)?;
        let group = self.parent(leaf)?;
        let side = Some(self.sides[index]);
        match current {
            Some(p) if p.row == leaf && (p.side == side || p.side.is_none()) => None,
            Some(p) if p.row == group && (p.side == side || p.side.is_none()) => Some(Pick { row: leaf, side }),
            _ => Some(Pick { row: group, side }),
        }
    }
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
    pick: Option<Pick>, joint: Option<&JointFocus>) -> Frame {
    decorate_activity(renderer, original, display, pick, joint, &Default::default())
}

pub fn decorate_activity(renderer: &Renderer, original: &Frame, display: &Display,
    pick: Option<Pick>, joint: Option<&JointFocus>, activity: &crate::model::activity::Activity) -> Frame {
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
    if let Some(pick) = pick {
        if let Some(row) = renderer.catalog.rows.get(pick.row) {
            let paints = std::sync::Arc::make_mut(&mut frame.paint);
            let strength = if display.xray { renderer.model.shown_alone } else { 1. };
            for (side, indices) in row.sides.iter().enumerate() {
                if pick.side.is_none_or(|picked| picked == side) {
                    for &i in indices {
                        if !paints[i].visible { continue; }
                        paints[i].selected = true;
                        paints[i].rgba = [0.91, 0.19, 0.20, strength];
                    }
                }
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

pub(crate) struct Notes<'a> {
    pub head_beyond_neck_m: f64,
    pub low_pelvis: bool,
    pub wrong_order: &'a [(&'static str, &'static str)],
}

impl Notes<'_> {
    fn labels(&self) -> impl Iterator<Item = String> + '_ {
        [
            (self.head_beyond_neck_m > 0.030).then_some("머리 앞뒤 마커 이름을 확인하세요"),
            self.low_pelvis.then_some("골반 마커가 낮게 붙은 것 같습니다"),
        ].into_iter().flatten().map(str::to_owned).chain(self.wrong_order.iter().map(|(first, second)| {
            format!("static의 마커 이름을 확인하세요 ({first}, {second})")
        }))
    }
}

#[test]
fn anatomy_notes_follow_the_threshold_and_include_each_static_pair() {
    let mut notes = Notes { head_beyond_neck_m: 0.030, low_pelvis: false, wrong_order: &[] };
    assert_eq!(notes.labels().count(), 0);
    notes.head_beyond_neck_m = 0.031;
    notes.low_pelvis = true;
    notes.wrong_order = &[("C7", "T10"), ("LASI", "LPSI")];
    assert_eq!(notes.labels().collect::<Vec<_>>(), [
        "머리 앞뒤 마커 이름을 확인하세요",
        "골반 마커가 낮게 붙은 것 같습니다",
        "static의 마커 이름을 확인하세요 (C7, T10)",
        "static의 마커 이름을 확인하세요 (LASI, LPSI)",
    ]);
}

pub enum PanelEvent {
    Display,
    Channels,
    Static,
    Search { active: bool },
    Expand { row: usize, expanded: bool },
    Select(Pick),
}

pub struct Panel {
    pub pick: Option<Pick>,
    pub joint: Option<JointFocus>,
    pub file_id: Option<usize>,
    pub search: String,
    expanded: HashSet<usize>,
    visible: Vec<(usize, usize)>,
    eye_key: Option<(usize, std::sync::Arc<HashSet<usize>>)>,
    eyes: Vec<Eye>,
    hidden_count: usize,
    list_key: Option<(usize, String, [bool; 4], bool)>,
    /// EMG of the open file, for the line at the foot.
    pub channels: Channels,
    pub replay: bool,
    /// Stretch switched EMG Colors off.
    stretch_won: bool,
    foot_height: f32,
}

impl Default for Panel {
    fn default() -> Self {
        Self { pick: None, joint: None, file_id: None, search: String::new(),
            expanded: HashSet::from([0]), visible: Vec::new(), list_key: None,
            eye_key: None, eyes: Vec::new(), hidden_count: 0,
            channels: Channels::default(), replay: false, stretch_won: false, foot_height: 34. }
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
    pub fn reveal(&mut self, catalog: &Catalog, pick: Pick) {
        self.pick = Some(pick);
        let mut row = Some(pick.row);
        while let Some(i) = row {
            self.expanded.insert(i);
            row = catalog.parent(i);
        }
        self.list_key = None;
    }

    pub fn click(&mut self, catalog: &Catalog, id: &str) {
        if let Some(index) = catalog.index(id) {
            self.pick = catalog.cycle(self.pick, index);
            if let Some(pick) = self.pick { self.reveal(catalog, pick); }
        }
    }

    /// Return true when the person asks to choose a static file.
    pub fn show(&mut self, ui: &mut Ui, on: &mut bool, display: &mut Display,
        scene: Option<&super::SceneFrame>, error: Option<&str>, notes: Option<Notes<'_>>,
        has_file: bool, mut event: impl FnMut(PanelEvent, &egui::Response)) -> bool {
        let ready = *on && scene.is_some() && error.is_none();
        ui.add_space(4.);
        self.tools(ui, on, display, ready, &mut event);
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
        ui.separator();
        let state = self.state(*on, display, scene, error, has_file);
        // A percent column only while some muscle has an electrode. The body stays plain without one.
        // The picture on screen can be some frames older than the scene. Its colors and these numbers agree.
        let shown = scene.filter(|_| ready && display.emg_colors).map(|s| (s, s.drawn(ui.ctx()).1));
        let measured = shown.as_ref().and_then(|(s, activity)| emg::Measured::new(&s.renderer.catalog, activity));
        let mut pick_static = false;
        if *on {
            if let Some(error) = error {
                ui.label(error);
                ui.label("몸 크기를 static에 맞춥니다.");
                if display.joint_bars { ui.label("관절 막대도 static이 있어야 나옵니다."); }
                let pick = ui.link(RichText::new("Pick Static…").color(emg::LINK));
                if pick.clicked() { event(PanelEvent::Static, &pick); }
                pick_static = pick.clicked();
            } else if let Some(scene) = scene {
                self.list(ui, display, scene, notes, measured.as_ref(), &mut event);
            } else if self.channels.pending { ui.label("촬영 파일을 읽고 있어요."); }
            else if has_file { ui.label("자세를 계산하고 있어요."); }
            else { ui.label("열린 촬영 파일이 없어요."); }
        }
        let reason = scene.filter(|_| ready && (display.joint_bars || display.emg_colors)).and_then(|s| s.activity.error.as_deref());
        self.foot(ui, display, state, ready, measured.is_some(), reason, &mut event);
        pick_static
    }

    fn list(&mut self, ui: &mut Ui, display: &mut Display, scene: &super::SceneFrame, notes: Option<Notes<'_>>,
        measured: Option<&emg::Measured<'_>>, mut event: impl FnMut(PanelEvent, &egui::Response)) {
        let renderer = &scene.renderer;
        let catalog = &renderer.catalog;
        let lower = scene.frame.lower_only;
        if lower { ui.label("윗몸 마커가 없어 다리와 골반만 그립니다."); }
        else { ui.label(RichText::new("윗몸은 마커로 추정한 화면용 자세입니다").weak()); }
        for text in notes.iter().flat_map(Notes::labels) {
            ui.label(text);
        }
        if self.joint.is_some() { ui.label("관절을 골라 근육과 힘줄, 머리를 숨겼어요."); }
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
        let width = (ui.available_width()-12.).max(24.);
        let (header, _) = ui.allocate_exact_size(egui::vec2(width, 20.), egui::Sense::hover());
        let only = measured.filter(|_| width < 240.).and_then(|m| match m.sides { [false, _] => Some(1), [_, false] => Some(0), _ => None });
        // The letters alone need less room than numbers.
        let letters = width < 240. && measured.is_none() && !display.stretch;
        let columns = shown_sides(header, only, letters);
        self.refresh_eyes(catalog, display);
        let mut label = header;
        label.max.x = columns[0].left();
        label.min.x = (label.left() + 26.).min(label.right());
        if self.hidden_count > 0 {
            let (name, count, link) = header_parts(label);
            label = name;
            if let Some(count) = count {
                cell(ui, count, "hidden_count", &format!("{} hidden", self.hidden_count), Color32::GRAY, true, false);
            }
            let show = cell(ui, link, "show_all", "Show all", emg::LINK, true, false);
            if show.clicked() {
                event(PanelEvent::Display, &show);
                display.show_all();
                self.refresh_eyes(catalog, display);
            }
        }
        cell(ui, label, "name_header", "Name", Color32::LIGHT_BLUE, false, false);
        for side in 0..2 {
            if only.is_some_and(|only| only != side) { continue; }
            let text = if display.stretch || measured.is_some() { ["L %", "R %"][side] } else { ["L", "R"][side] };
            let head = cell(ui, columns[side], ("side_header", side), text, Color32::GRAY, true, false);
            if measured.is_some() { head.on_hover_text("100 % = the highest EMG of the same muscle in this file"); }
        }
        if self.visible.is_empty() { ui.label("No matches"); }
        let height = (ui.available_height() - self.foot_height).max(80.);
        ui.spacing_mut().item_spacing.y = 1.;
        egui::ScrollArea::vertical().max_height(height).show_rows(ui, 20., self.visible.len(), |ui, range| {
            for n in range {
                let (index, depth) = self.visible[n];
                let r = &catalog.rows[index];
                let mut selection = self.pick;
                let chosen = selection.is_some_and(|p| p.row == index);
                let (row_rect, _) = ui.allocate_exact_size(egui::vec2(width, 20.), egui::Sense::hover());
                let fill = if chosen { Color32::from_rgb(30, 76, 106) }
                    else if n % 2 == 0 { Color32::from_rgb(40, 40, 40) }
                    else { Color32::from_rgb(36, 36, 36) };
                ui.painter().rect_filled(row_rect, 0., fill);
                let sides = shown_sides(row_rect, only, letters);
                let (eye, caret, mut name) = name_columns(row_rect, depth);
                name.max.x = sides[0].left();
                let state = self.eyes[index];
                let eye = eye_button(ui, eye, index, state);
                if eye.clicked() {
                    event(PanelEvent::Display, &eye);
                    display.toggle_eye(r);
                }
                let dim = state == Eye::Hidden;
                if !r.children.is_empty() {
                    let expand = cell(ui, caret, ("expand", index),
                        if self.expanded.contains(&index) || !self.search.is_empty() { "▼" } else { "›" },
                        Color32::GRAY, true, false);
                    if expand.clicked() {
                        if !self.expanded.remove(&index) { self.expanded.insert(index); }
                        event(PanelEvent::Expand { row:index, expanded:self.expanded.contains(&index) }, &expand);
                        self.list_key = None;
                    }
                }
                let both = Pick { row: index, side: None };
                let color = if dim { Color32::GRAY } else { ui.visuals().text_color() };
                let mut label = cell(ui, name, ("name", index), &r.name, color, false, false);
                for side in 0..2 {
                    if let Some(places) = measured.and_then(|m| m.places(r, side)) {
                        label = label.on_hover_text(format!("{}\n{places}", ["Left", "Right"][side]));
                    }
                }
                if label.clicked() {
                    event(PanelEvent::Select(both), &label);
                    selection = Some(both);
                }
                for side in 0..2 {
                    if only.is_some_and(|only| only != side) { continue; }
                    let pick = Pick { row: index, side: Some(side) };
                    let value = scene.frame.row_values.get(index).and_then(|v| v[side]);
                    let (emg, text, about) = measured.map(|m| m.cell(r, side))
                        .map_or((None, String::new(), String::new()), |(emg, text, about)| (Some(emg), text, about));
                    let text = if emg.is_some() { text }
                        else if display.stretch { value.map_or("—".into(), |x| format!("{x:+.1}")) }
                        else if r.sides[side].is_empty() { "—".into() }
                        else { ["L", "R"][side].into() };
                    let selected = selection == Some(pick) || selection == Some(both);
                    let color = if dim { Color32::from_gray(85) }
                        else if selected { Color32::WHITE }
                        else if matches!(emg, Some(Strength::Value(_))) { ui.visuals().text_color() }
                        else if display.stretch {
                            let amount = ((value.unwrap_or(4.5) - 4.5) / 15.5).clamp(0., 1.);
                            let blend = super::driver::stretch_onset(amount);
                            let neutral = ui.visuals().weak_text_color();
                            let c = |a: u8, b: u8| (a as f32 * (1. - blend) + b as f32 * blend).round() as u8;
                            Color32::from_rgb(c(neutral.r(), Color32::LIGHT_BLUE.r()),
                                c(neutral.g(), Color32::LIGHT_BLUE.g()),
                                c(neutral.b(), Color32::LIGHT_BLUE.b()))
                        }
                        else { ui.visuals().weak_text_color() };
                    let response = cell(ui, sides[side], ("side", index, side), &text, color,
                        true, !dim && selected && !r.sides[side].is_empty());
                    let response = if about.is_empty() { response } else { response.on_hover_text(about) };
                    if !r.sides[side].is_empty() && response.clicked() {
                        event(PanelEvent::Select(pick), &response);
                        selection = Some(pick);
                    }
                }
                if selection != self.pick { self.pick = selection; }
            }
        });
    }
}

pub(super) fn side_columns(row: egui::Rect) -> [egui::Rect; 2] {
    let width = (row.width()/4.).min(36.);
    std::array::from_fn(|side| egui::Rect::from_min_max(
        egui::pos2(row.right()-width*(2-side) as f32, row.top()),
        egui::pos2(row.right()-width*(1-side) as f32, row.bottom())))
}

/// Both side columns, or in a narrow panel the only one with electrodes.
fn shown_sides(row: egui::Rect, only: Option<usize>, letters: bool) -> [egui::Rect; 2] {
    let mut sides = side_columns(row);
    if letters {
        let width = sides[1].width().min(20.);
        for (rect, right) in sides.iter_mut().zip([row.right() - width, row.right()]) {
            (rect.min.x, rect.max.x) = (right - width, right);
        }
    }
    if let Some(only) = only {
        let right = sides[1];
        sides = [egui::Rect::from_min_max(right.min, right.left_bottom()); 2];
        sides[only] = right;
    }
    sides
}

pub(super) fn name_columns(row: egui::Rect, depth: usize) -> (egui::Rect, egui::Rect, egui::Rect) {
    let right = side_columns(row)[0].left();
    let eye_right = (row.left() + 20.).min(right);
    let left = (eye_right + depth as f32 * 12.).min(right);
    let caret_right = (left + 18.).min(right);
    let make = |a, b| egui::Rect::from_min_max(egui::pos2(a, row.top()), egui::pos2(b, row.bottom()));
    (make(row.left(), eye_right), make(left, caret_right), make(caret_right, right))
}

fn header_parts(mut name: egui::Rect) -> (egui::Rect, Option<egui::Rect>, egui::Rect) {
    let mut link = name;
    link.min.x = (link.right() - 58.).max(link.left());
    name.max.x = link.left();
    let count = (name.width() >= 112.).then(|| {
        let mut count = name;
        count.min.x = count.right() - 70.;
        name.max.x = count.left();
        count
    });
    (name, count, link)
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
    response.on_hover_text(if state == Eye::Shown { "Hide" } else { "Show" })
}

fn cell(ui: &mut Ui, rect: egui::Rect, key: impl std::hash::Hash, text: &str, color: Color32, centered: bool, selected: bool) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(key), egui::Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    if selected {
        painter.rect_filled(rect.shrink(1.), 2., Color32::from_rgb(195, 42, 42));
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(12.), color);
    if !centered { job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width()); }
    let galley = ui.fonts(|f| f.layout_job(job));
    let x = if centered { rect.center().x - galley.size().x / 2. } else { rect.left() };
    painter.galley(egui::pos2(x, rect.center().y - galley.size().y / 2.), galley, color);
    if text.is_empty() { response } else { response.on_hover_text(text) }
}

fn toggle(ui: &mut Ui, value: &mut bool, text: &str, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    let color = if *value { Color32::from_rgb(0, 126, 193) } else { Color32::from_gray(55) };
    let response = ui.add(egui::Button::new(text).fill(color));
    if response.clicked() {
        event(PanelEvent::Display, &response);
        *value = !*value;
    }
}
