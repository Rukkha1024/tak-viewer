//! Panel buttons of the top bar, after Help: one press shows a panel or closes it. The look says
//! where the panel is. Shares the row with the recording sign and the side icons at its right end.
use crate::app::*;
use crate::model::action_source::Via;
use crate::ui::action_queue::widget_source;
use egui::{vec2, Color32, Sense, Stroke, Ui};

/// The buttons in screen order.
const BUTTONS: [(Pane, &str); 8] = [
    (Pane::Explorer, "Explorer"),
    (Pane::Labeling, "Labeling"),
    (Pane::Markersets, "Markersets"),
    (Pane::EditTools, "Edit Tools"),
    (Pane::Selected, "Marker Info"),
    (Pane::Comments, "Comments"),
    (Pane::Graph, "Graph"),
    (Pane::Anatomy, "Anatomy"),
];
const FRONT_FILL: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x5c);
const BEHIND_EDGE: Color32 = Color32::from_rgb(0x7a, 0x7a, 0x7a);
const CLOSED_TEXT: Color32 = Color32::from_rgb(0xa6, 0xa6, 0xa6);
const DIVIDER: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x6a);
const PAD: f32 = 6.0;
const GAP: f32 = 2.0;
/// The `···` button.
const DOTS_W: f32 = 28.0;
/// The three side icons at the right end, with their gaps.
const SIDES_W: f32 = 102.0;

/// Where a panel is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// Seen: alone in its place, or the front tab there.
    Front,
    /// Open, covered by another tab of its place.
    Behind,
    /// Closed, or put away with its side.
    Closed,
}

fn shown(dock: &DockState<Pane>, pane: Pane) -> Shown {
    let Some((surface, node, tab)) = dock.find_tab(&pane) else { return Shown::Closed };
    match &dock[surface][node] {
        egui_dock::Node::Leaf { active, .. } if *active == tab => Shown::Front,
        _ => Shown::Behind,
    }
}

fn button(ui: &mut Ui, name: &str, galley: std::sync::Arc<egui::Galley>, shown: Shown, enabled: bool) -> egui::Response {
    let color = match shown {
        Shown::Front => theme::TAB_TEXT_ACTIVE,
        Shown::Behind => theme::TEXT,
        Shown::Closed => CLOSED_TEXT,
    };
    let color = if enabled { theme::ACCENT } else { color };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 2.0 * PAD, 20.0), Sense::click());
    let painter = ui.painter();
    match shown {
        Shown::Front => { painter.rect_filled(rect, 3.0, FRONT_FILL); }
        Shown::Behind => { painter.rect_stroke(rect.shrink(0.5), 3.0, Stroke::new(1.0_f32, BEHIND_EDGE)); }
        Shown::Closed => {}
    }
    if response.hovered() {
        painter.rect_filled(rect, 3.0, Color32::from_white_alpha(28));
    }
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    let press = match shown {
        Shown::Front => "Click to close.",
        Shown::Behind => "Behind another tab. Click to bring it to the front.",
        Shown::Closed => "Click to open.",
    };
    response.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(format!("{name}\n{press} Drag its title to move it."));
    })
}

impl TakViewerApp {
    /// The panel buttons and the recording sign. Too little room → the sign loses its word, then
    /// the last buttons wait in a `···` menu.
    pub(in crate::app) fn panel_bar(&mut self, ui: &mut Ui) {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = |ui: &Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE).size().x;
        let gap = ui.spacing().item_spacing.x;
        let clock = self.action_log.trouble().or_else(|| self.action_log.elapsed().map(|t| format!("{:02}:{:02}", t.as_secs() / 60, t.as_secs() % 60)));
        let long = clock.as_ref().map(|t| format!("● Recording {t}"));
        let brief = clock.as_ref().map(|t| format!("● {t}"));
        let sign_w = |ui: &Ui, sign: &Option<String>| sign.as_ref().map_or(0.0, |s| width(ui, s) + gap);
        let galleys = BUTTONS.map(|(_, name)| ui.painter().layout_no_wrap(name.to_owned(), font.clone(), Color32::PLACEHOLDER));
        let widths = std::array::from_fn::<_, { BUTTONS.len() }, _>(|i| galleys[i].size().x + 2.0 * PAD + GAP);
        let room = ui.available_width() - SIDES_W - 1.0 - 2.0 * gap;
        let all: f32 = widths.iter().sum();
        let sign = if all + sign_w(ui, &long) <= room { long } else { brief };
        let room = room - sign_w(ui, &sign);
        let fit = if all <= room { BUTTONS.len() } else {
            (0..BUTTONS.len()).rev().find(|&n| widths[..n].iter().sum::<f32>() + DOTS_W <= room).unwrap_or(0)
        };

        let (line, _) = ui.allocate_exact_size(vec2(1.0, 14.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, DIVIDER);
        let mut pressed = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for ((pane, name), galley) in BUTTONS[..fit].iter().zip(&galleys) {
                let response = button(ui, name, galley.clone(), shown(&self.dock, *pane), *pane == Pane::Anatomy && self.settings.scene.anatomy);
                if response.clicked() { pressed = Some((*pane, *name, widget_source(&response, Via::Button))); }
            }
            if fit < BUTTONS.len() {
                ui.menu_button("···", |ui| for (pane, name) in &BUTTONS[fit..] {
                    let mut on = if *pane == Pane::Anatomy { self.settings.scene.anatomy } else { shown(&self.dock, *pane) == Shown::Front };
                    let response = ui.checkbox(&mut on, *name);
                    if response.changed() {
                        ui.close_menu();
                        pressed = Some((*pane, *name, widget_source(&response, Via::Menu)));
                    }
                });
            }
        });
        if let Some(sign) = sign {
            ui.label(RichText::new(sign).color(Color32::from_rgb(255, 100, 100)).strong());
        }
        if let Some((pane, name, source)) = pressed.filter(|_| self.capture.is_none()) {
            self.with_source(source, |app| {
                app.log_menu("Panels", name);
                let before = (app.settings.scene.anatomy, app.settings.graph_float);
                app.press_panel(pane);
                app.remember_app_source("layout", source);
                if before != (app.settings.scene.anatomy, app.settings.graph_float) {
                    app.remember_app_source("options", source);
                }
            });
        }
    }

    /// Closed or covered → shown in front. In front → closed.
    fn press_panel(&mut self, pane: Pane) {
        self.set_panel_open(pane, shown(&self.dock, pane) != Shown::Front);
    }

    pub(in crate::app) fn set_panel_open(&mut self, pane: Pane, open: bool) {
        if pane == Pane::Anatomy { self.settings.scene.anatomy = open; }
        if !open {
            self.hide_pane(pane);
        } else if pane == Pane::Graph {
            self.set_graph_float(false);
        } else {
            self.show_pane(pane);
        }
    }
}
