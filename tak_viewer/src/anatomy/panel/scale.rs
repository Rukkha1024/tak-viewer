//! The label toggles all bars. Only the arrow opens the scale list.
use super::*;
use egui::{pos2, vec2, Align2, FontId, Id, Key, Rect, Response, Sense};

const LINE: Color32 = Color32::from_rgb(139, 199, 230);
const INK: Color32 = Color32::from_rgb(243, 240, 230);

pub(super) fn size(narrow: bool) -> egui::Vec2 { vec2(if narrow { 76. } else { 92. }, 21.) }

/// The app routes shortcuts before drawing. Keep Space and the navigation keys here.
pub(crate) fn has_keys(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| ctx.data(|d| d.get_temp::<bool>(id.with("scale_keys")) == Some(true)))
}

fn focus(ui: &Ui, response: &Response) {
    ui.data_mut(|d| d.insert_temp(response.id.with("scale_keys"), true));
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect.shrink(1.), 1., (1., LINE));
    }
}

pub(super) fn button(ui: &mut Ui, ready: bool, narrow: bool, display: &mut Display, auto: Option<u16>,
    event: &mut impl FnMut(PanelEvent, &Response)) {
    let popup = ui.make_persistent_id("joint_scale");
    if !display.joint_bars || !ready {
        ui.data_mut(|d| d.remove::<usize>(popup));
        let text = ui.add_enabled(ready, egui::Button::new("Joint Bars").fill(OFF));
        if text.clicked() {
            display.joint_bars = true;
            event(PanelEvent::Display, &text);
        }
        focus(ui, &text);
        return;
    }
    let (id, rect) = ui.allocate_space(size(narrow));
    let split = rect.left() + if narrow { 61. } else { 72. };
    let text = ui.interact(Rect::from_min_max(rect.min, pos2(split, rect.bottom())), id, Sense::click());
    let mut row = ui.data(|d| d.get_temp::<usize>(popup));
    let arrow_id = id.with("arrow");
    let pressed = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
    if let Some(i) = &mut row {
        if ui.input(|i| i.key_pressed(Key::Tab)) {
            row = None; // Normal egui focus order, including Shift+Tab.
        } else if pressed(Key::Escape) {
            row = None;
            ui.memory_mut(|m| m.request_focus(arrow_id));
        } else if pressed(Key::Home) { *i = 0; }
        else if pressed(Key::End) { *i = JOINT_SCALES.len() - 1; }
        else if pressed(Key::ArrowUp) { *i = i.saturating_sub(1); }
        else if pressed(Key::ArrowDown) { *i = (*i + 1).min(JOINT_SCALES.len() - 1); }
    }
    let arrow = ui.interact(Rect::from_min_max(pos2(split, rect.top()), rect.max), arrow_id, Sense::click());
    let selected = JOINT_SCALES.iter().position(|&step| step == display.joint_scale).unwrap_or(4);
    if text.clicked() {
        row = None;
        display.joint_bars = false;
        event(PanelEvent::Display, &text);
    } else if let Some(index) = row.filter(|_| arrow.fake_primary_click) {
        display.joint_scale = JOINT_SCALES[index];
        event(PanelEvent::Display, &arrow);
        row = None;
    } else if arrow.clicked() || (arrow.has_focus() && pressed(Key::ArrowDown)) {
        row = row.is_none().then_some(selected);
        arrow.request_focus();
    }
    if arrow.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(arrow.id, egui::EventFilter {
            vertical_arrows: true, escape: row.is_some(), ..Default::default()
        }));
    }
    let p = ui.painter();
    p.rect_filled(rect, 2., ON);
    if text.hovered() { p.rect_stroke(text.rect.shrink(0.5), 2., ui.style().interact(&text).bg_stroke); }
    if arrow.hovered() || row.is_some() { p.rect_filled(arrow.rect, 2., Color32::from_rgb(14, 99, 156)); }
    p.rect_filled(Rect::from_min_size(arrow.rect.min + vec2(0., 2.), vec2(1., 17.)), 0., LINE);
    // Some system fonts have wider letters and no down triangle.
    let mut font = FontId::proportional(12.5);
    while narrow && font.size > 10. && emg::width(ui, "Joint Bars", font.clone()) > 58. { font.size -= 0.5; }
    p.text(rect.min + vec2(if narrow { 2. } else { 6. }, 2.), Align2::LEFT_TOP, "Joint Bars", font, Color32::WHITE);
    let c = arrow.rect.center();
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-3., -2.), c + vec2(3., -2.), c + vec2(0., 2.)],
        Color32::WHITE, egui::Stroke::NONE));
    focus(ui, &text);
    focus(ui, &arrow);
    if let Some(index) = row {
        let area = bounds(rect, ui.max_rect(), ui.ctx().screen_rect());
        if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !area.contains(p))) {
            row = None;
        } else if let Some((clicked, response)) = list(ui, popup, area, index, selected, auto) {
            display.joint_scale = JOINT_SCALES[clicked];
            event(PanelEvent::Display, &response);
            arrow.request_focus();
            row = None;
        }
    }
    ui.data_mut(|d| if let Some(index) = row { d.insert_temp(popup, index); } else { d.remove::<usize>(popup); });
}

fn bounds(button: Rect, pane: Rect, screen: Rect) -> Rect {
    let x = button.left().min(pane.right() - 156.).max(pane.left());
    let y = if button.bottom() + 163. <= screen.bottom() { button.bottom() + 3. }
        else { (button.top() - 163.).max(screen.top()) };
    Rect::from_min_size(pos2(x, y), vec2(155., 160.))
}

fn list(ui: &Ui, id: Id, area: Rect, focus: usize, selected: usize, auto: Option<u16>) -> Option<(usize, Response)> {
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(area.min).fade_in(false)
        .default_size(area.size()).movable(false).show(ui.ctx(), |ui| {
            let (rect, response) = ui.allocate_exact_size(area.size(), Sense::click());
            let painter = ui.painter();
            painter.rect(rect.shrink(0.5), 3., Color32::from_rgb(37, 37, 38), (1., Color32::from_gray(91)));
            let mut picked = None;
            for (i, step) in JOINT_SCALES.iter().enumerate() {
                let at = rect.min + vec2(0., 5. + 25. * i as f32);
                let over = |p: egui::Pos2| p.y >= at.y && p.y < at.y + 25.;
                let fill = Rect::from_min_size(at + vec2(4., 0.), vec2(147., 24.));
                if i == selected {
                    painter.rect_filled(fill, 0., Color32::from_rgb(9, 71, 113));
                    painter.text(at + vec2(10., 1.), Align2::LEFT_TOP, "✓", FontId::proportional(13.), INK);
                } else if response.hover_pos().is_some_and(over) {
                    painter.rect_filled(fill, 0., Color32::from_rgb(55, 55, 61));
                }
                if i == focus && focus != selected { painter.rect_stroke(fill.shrink(0.5), 0., (1., LINE)); }
                let label = if i == 0 { auto.map_or_else(|| "Auto".to_owned(), |s| format!("Auto · {s}°/s")) }
                    else { format!("{step}°/s") };
                painter.text(at + vec2(31., 2.), Align2::LEFT_TOP, label, FontId::proportional(13.), INK);
                if response.clicked() && response.interact_pointer_pos().is_some_and(over) { picked = Some(i); }
            }
            picked.map(|index| (index, response))
        }).inner
}
