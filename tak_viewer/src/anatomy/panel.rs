//! List rows derived once from the atlas and session-only inspection state.
use super::{Frame, Mode, Paint, Renderer};
use eframe::egui::{self, Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tak_core::anatomy::{Layer, Model};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub layers: [bool; 4],
    pub xray: bool,
    pub gap_lines: bool,
    #[serde(skip)]
    pub stretch: bool,
    #[serde(skip)]
    pub hidden: std::sync::Arc<HashSet<usize>>,
}

impl Default for Display {
    fn default() -> Self { Self { layers: [true; 4], xray: false, gap_lines: true, stretch: false, hidden: Default::default() } }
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

pub fn decorate(renderer: &Renderer, original: &Frame, display: &Display,
    pick: Option<Pick>, joint: Option<&JointFocus>) -> Frame {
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
            if model.filler_cells[cell] && !model.lower_cells[cell] && renderer.contacts.get(i).is_some_and(|near| {
                near.iter().any(|k| display.hidden.contains(k) && matches!(model.structures[*k].group.as_str(), "neck" | "traps"))
            }) {
                paints[i].visible = false;
            }
        }
        if display.stretch && !display.xray {
            super::driver::solid_stretch(&mut frame, &renderer.model, &renderer.catalog);
        }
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
            if let Some(neighbors) = renderer.contacts.get(hidden) {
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
                    *p = Paint { rgba: [rgb[0]/255., rgb[1]/255., rgb[2]/255., 1.], visible: true, selected: true };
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
}

impl Default for Panel {
    fn default() -> Self {
        Self { pick: None, joint: None, file_id: None, search: String::new(),
            expanded: HashSet::from([0]), visible: Vec::new(), list_key: None,
            eye_key: None, eyes: Vec::new(), hidden_count: 0 }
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
        ui.horizontal_wrapped(|ui| {
            let check = ui.checkbox(on, "Show in 3D");
            if check.changed() { event(PanelEvent::Display, &check); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(ready, |ui| {
                    toggle(ui, &mut display.stretch, "Stretch", &mut event);
                    toggle(ui, &mut display.xray, "X-ray", &mut event);
                    toggle(ui, &mut display.gap_lines, "Marker Gaps", &mut event);
                });
            });
        });
        ui.add_enabled_ui(ready, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["Muscles", "Bones", "Tendons and fasciae", "Head"].into_iter().enumerate() {
                    toggle(ui, &mut display.layers[i], name, &mut event);
                }
            });
            ui.horizontal(|ui| {
                let search = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").desired_width((ui.available_width()-26.).max(50.)));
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
        if *on {
            if let Some(error) = error {
                ui.label(error);
                ui.label("몸 크기를 static에 맞춥니다.");
                let pick = ui.link("Pick Static…");
                if pick.clicked() { event(PanelEvent::Static, &pick); }
                return pick.clicked();
            }
            if let Some(scene) = scene {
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
                let columns = side_columns(header);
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
                    let show = cell(ui, link, "show_all", "Show all", Color32::from_rgb(60, 191, 255), true, false);
                    if show.clicked() {
                        event(PanelEvent::Display, &show);
                        display.show_all();
                        self.refresh_eyes(catalog, display);
                    }
                }
                cell(ui, label, "name_header", "Name", Color32::LIGHT_BLUE, false, false);
                for side in 0..2 {
                    let text = if display.stretch { ["L %", "R %"][side] } else { ["L", "R"][side] };
                    cell(ui, columns[side], ("side_header", side), text, Color32::GRAY, true, false);
                }
                if self.visible.is_empty() { ui.label("No matches"); }
                let height = (ui.available_height() - if display.stretch { 100. } else { 38. }).max(80.);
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
                        let (eye, caret, name) = name_columns(row_rect, depth);
                        let state = self.eyes[index];
                        let eye = eye_button(ui, eye, index, state);
                        if eye.clicked() {
                            event(PanelEvent::Display, &eye);
                            display.toggle_eye(r);
                        }
                        let dim = state == Eye::Hidden;
                        let sides = side_columns(row_rect);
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
                        let label = cell(ui, name, ("name", index), &r.name, color, false, false);
                        if label.clicked() {
                            event(PanelEvent::Select(both), &label);
                            selection = Some(both);
                        }
                        for side in 0..2 {
                            let pick = Pick { row: index, side: Some(side) };
                            let value = scene.frame.row_values.get(index).and_then(|v| v[side]);
                            let text = if display.stretch { value.map_or("—".into(), |x| format!("{x:+.1}")) }
                                else if r.sides[side].is_empty() { "—".into() }
                                else { ["L", "R"][side].into() };
                            let selected = selection == Some(pick) || selection == Some(both);
                            let color = if dim { Color32::from_gray(85) }
                                else if selected { Color32::WHITE }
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
                            if !r.sides[side].is_empty() && response.clicked() {
                                event(PanelEvent::Select(pick), &response);
                                selection = Some(pick);
                            }
                        }
                        if selection != self.pick { self.pick = selection; }
                    }
                });
                if display.stretch {
                    ui.label("같은 날 static보다 길어진 근육");
                    ui.label("근활성도가 아닙니다. 다리만 칠합니다.");
                    ui.horizontal(|ui| {
                        let (bar, _) = ui.allocate_exact_size(egui::vec2(96., 9.), egui::Sense::hover());
                        for i in 0..12 {
                            let fraction = i as f32 / 11.;
                            let rgb = [125.-81.*fraction, 180.-66.*fraction, 250.-56.*fraction];
                            ui.painter().rect_filled(egui::Rect::from_min_max(
                                egui::pos2(bar.left()+bar.width()*i as f32/12., bar.top()),
                                egui::pos2(bar.left()+bar.width()*(i+1) as f32/12., bar.bottom())),
                                0., Color32::from_rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8));
                        }
                        ui.label("+4.5 % ~ +20 %");
                    });
                }
            } else if has_file { ui.label("자세를 계산하고 있어요."); }
            else { ui.label("촬영 파일을 먼저 열어 주세요."); }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled(false, egui::Checkbox::new(&mut false, "EMG Colors"));
            ui.label(RichText::new("근전도(EMG) 색은 준비 중입니다.").weak());
        });
        false
    }
}

pub(super) fn side_columns(row: egui::Rect) -> [egui::Rect; 2] {
    let width = (row.width()/4.).min(36.);
    std::array::from_fn(|side| egui::Rect::from_min_max(
        egui::pos2(row.right()-width*(2-side) as f32, row.top()),
        egui::pos2(row.right()-width*(1-side) as f32, row.bottom())))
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
    let (pos, align) = if centered { (rect.center(), egui::Align2::CENTER_CENTER) }
        else { (rect.left_center(), egui::Align2::LEFT_CENTER) };
    painter.text(pos, align, text, egui::FontId::proportional(12.), color);
    response.on_hover_text(text)
}

fn toggle(ui: &mut Ui, value: &mut bool, text: &str, event: &mut impl FnMut(PanelEvent, &egui::Response)) {
    let color = if *value { Color32::from_rgb(0, 126, 193) } else { Color32::from_gray(55) };
    let response = ui.add(egui::Button::new(text).fill(color));
    if response.clicked() {
        event(PanelEvent::Display, &response);
        *value = !*value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tak_core::anatomy::Pose;

    #[test]
    fn eyes_cover_pairs_middle_groups_and_regions() {
        let model = Model::bundled().unwrap();
        let c = Catalog::new(&model);
        let mut d = Display::default();
        let mut panel = Panel::default();
        let leaf = c.leaf(c.index("external_oblique_l").unwrap()).unwrap();
        let group = c.parent(leaf).unwrap();
        let region = c.parent(group).unwrap();
        d.hide_ids(&c, "external_oblique_l");
        assert_eq!(d.eye(&c.rows[leaf]), Eye::Mixed);
        d.toggle_eye(&c.rows[leaf]);
        assert!(d.hidden.is_empty());
        d.toggle_eye(&c.rows[leaf]);
        panel.refresh_eyes(&c, &d);
        assert_eq!(panel.hidden_count, 1);
        assert_eq!(panel.eyes[leaf], Eye::Hidden);
        assert_eq!(panel.eyes[group], Eye::Mixed);
        assert_eq!(panel.eyes[region], Eye::Mixed);
        d.toggle_eye(&c.rows[group]);
        assert!(d.hidden.is_empty());
        d.toggle_eye(&c.rows[group]);
        assert_eq!(d.eye(&c.rows[group]), Eye::Hidden);
        d.toggle_eye(&c.rows[region]);
        assert!(d.hidden.is_empty());
        d.toggle_eye(&c.rows[region]);
        assert_eq!(d.eye(&c.rows[region]), Eye::Hidden);
        let mid = c.rows.iter().find(|r| r.children.is_empty() && !r.sides[2].is_empty()).unwrap();
        d.show_all();
        d.toggle_eye(mid);
        assert_eq!(d.eye(mid), Eye::Hidden);
        d.show_all();
        panel.refresh_eyes(&c, &d);
        assert_eq!(panel.hidden_count, 0);
        d.hide_ids(&c, "external_oblique,erector_spinae_l");
        assert_eq!(d.hidden.len(), 3);
        panel.refresh_eyes(&c, &d);
        assert_eq!(panel.hidden_count, 2);
    }

    #[test]
    fn narrow_header_keeps_show_all_without_count() {
        for width in [240., 388.] {
            let mut label = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width - 12., 20.));
            label.max.x = side_columns(label)[0].left();
            label.min.x += 26.;
            let (name, count, link) = header_parts(label);
            assert_eq!(count.is_some(), width > 240.);
            assert!(name.right() <= link.left() && link.right() == label.right());
            assert_eq!(link.width(), 58.);
        }
    }

    #[test]
    fn anatomy_catalog_regions_and_core_search() {
        let model = Model::bundled().unwrap();
        let catalog = Catalog::new(&model);
        let mut groups = HashMap::new();
        for (index, s) in model.structures.iter().enumerate() {
            if model.filler_cells[s.cell as usize] { continue; }
            let group = catalog.parent(catalog.leaf(index).unwrap()).unwrap();
            let region = catalog.parent(group).unwrap();
            assert!(catalog.rows[region].children.contains(&group));
            groups.insert((s.layer as u8, s.group.as_str()), catalog.rows[region].name.as_str());
        }
        let mut expected = HashMap::new();
        for (layer, region, ids) in [
            (Layer::Muscles, "Core", "abs obliques deep_core lower_back"),
            (Layer::Muscles, "Lower body", "adductors calves deep_calf foot_muscles glutes hamstrings hip_abductors hip_flexors hip_rotators peroneals quads shins"),
            (Layer::Muscles, "Upper body", "biceps chest forearm_extensors forearm_flexors hand_muscles intercostals lats neck rotator_cuff serratus shoulders traps triceps upper_back"),
            (Layer::Bones, "Bones", "arm foot hand head leg pelvis ribcage shoulder_girdle spine"),
            (Layer::Connective, "Tendons and fasciae", "connective"),
            (Layer::Shell, "Lower body", "foot_muscles"),
            (Layer::Shell, "Upper body", "hand_muscles"),
            (Layer::Shell, "Upper body", "shell"),
        ] {
            for id in ids.split_whitespace() {
                expected.insert((layer as u8, id), region);
            }
        }
        assert_eq!(groups.len(), expected.len());
        for (key, region) in expected {
            assert_eq!(groups[&key], region, "{}", key.1);
        }
        for (shell, muscle) in [("hand_l", "thenar_muscles_l"), ("foot_l", "abductor_hallucis_l")] {
            let leaf = |id| catalog.leaf(catalog.index(id).unwrap()).unwrap();
            let group = catalog.parent(leaf(shell)).unwrap();
            assert_eq!(catalog.parent(leaf(muscle)), Some(group));
            let mut display = Display::default();
            for shell_on in [true, false] {
                display.layers = [!shell_on, false, false, shell_on];
                assert!(catalog.visible(group, &display, false));
                assert_eq!(catalog.visible(leaf(shell), &display, false), shell_on);
                assert_eq!(catalog.visible(leaf(muscle), &display, false), !shell_on);
            }
        }
        let core = catalog.rows.iter().position(|r| r.name == "Core").unwrap();
        for (group, name) in [
            ("Obliques", "Internal oblique"),
            ("Lower back", "Deep spinal muscles (multifidus group)"),
        ] {
            let mut hits = Vec::new();
            catalog.walk(core, 0, &Panel::default(), &Display::default(), false, name, false, &mut hits);
            let path: Vec<_> = hits.iter().map(|&(i, depth)| (catalog.rows[i].name.as_str(), depth)).collect();
            assert_eq!(path, [("Core", 0), (group, 1), (name, 2)]);
        }
    }

    #[test]
    fn anatomy_filler_has_no_catalog_row_or_pick() {
        let model = Model::bundled().unwrap();
        let catalog = Catalog::new(&model);
        let mut fillers = 0;
        for (index, structure) in model.structures.iter().enumerate() {
            if !model.filler_cells[structure.cell as usize] {
                continue;
            }
            fillers += 1;
            assert!(catalog.index(&structure.id).is_none());
            assert!(catalog.cycle(None, index).is_none());
            assert!(catalog.structure_pick(index).is_none());
            assert!(catalog.rows.iter().all(|row| row.sides.iter().all(|side| !side.contains(&index))));
        }
        assert_eq!(fillers, 4);
        assert!(catalog.rows.iter().all(|row| !row.name.eq_ignore_ascii_case("filler")));
        assert!(catalog.index("rectus_femoris_l").is_some());
    }

    #[test]
    fn anatomy_xray_stretch_isolates_only_directly_stretched_structures() {
        let model = Arc::new(Model::bundled().unwrap());
        let renderer = Renderer::new(model.clone());
        let mut original = Frame::new(&model, Arc::new(Pose::rest(&model)));
        let (index, covered) = model.structures.iter().enumerate().find_map(|(i, s)| {
            let covered = s.surface.first()?;
            Some((i, renderer.catalog.index(covered)?))
        }).unwrap();
        let mut stretch = vec![0.; model.structures.len()];
        stretch[index] = 0.5;
        original.direct_stretch = stretch.into();
        let frame = decorate(&renderer, &original, &Display { xray: true, stretch: true, ..Display::default() }, None, None);
        assert_ne!(&frame.paint[index].rgba[..3], &renderer.default_paint[index].rgba[..3]);
        assert_eq!(frame.paint[index].rgba[3], model.shown_alone);
        assert!(!frame.paint[index].selected);
        assert_eq!(frame.paint[covered].rgba, renderer.default_paint[covered].rgba);
    }
}
