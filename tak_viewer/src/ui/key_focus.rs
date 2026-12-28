//! Destructive/list shortcuts follow the last clicked, visible UI region.
//! Resolve after drawing: even a click and Delete in one egui pass use current geometry.
//! egui keeps the value by key and type, so types, key, readers and writers stay together here.
use eframe::egui::{self, Key};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Target {
    #[default]
    Blocked,
    Scene(usize),
    Markers(usize),
    /// The yellow edit-range band of a 3D view's playback bar. Delete and other marker keys act
    /// as on the view pane (`Markers`); F sets the green working range to the yellow range.
    PlaybackBand(usize),
    /// Marker curves or Tracks rows of a GRAPH cell: view, cell. Keys that edit act only while
    /// that cell shows exactly the selected markers (`edit_key_refused`).
    Graph(usize, usize),
    /// The rest of a GRAPH cell: its name row, force plate and EMG curves. Same rule, and Delete
    /// never removes marker samples here.
    GraphCell(usize, usize),
    /// The rest of the GRAPH pane: toolbar and list. Fits the graph like the curves, but
    /// Delete there removes no marker samples.
    GraphTools(usize),
    /// The time strip under the cells. A press there leaves the clicked cell as it was
    /// (`settle_cell_focus`), so this never stays the target.
    GraphStrip(usize),
    NamedMarkers(usize),
    UnlabeledMarkers(usize),
    Comments,
    Editors,
    Workspace,
}

impl Target {
    /// Somewhere in GRAPH of this view.
    pub(crate) fn graph(self) -> Option<usize> {
        match self {
            Self::Graph(slot, _) | Self::GraphCell(slot, _) | Self::GraphTools(slot) | Self::GraphStrip(slot) => Some(slot),
            _ => None,
        }
    }
    /// A cell of GRAPH: view, cell.
    pub(crate) fn cell(self) -> Option<(usize, usize)> {
        match self {
            Self::Graph(slot, at) | Self::GraphCell(slot, at) => Some((slot, at)),
            _ => None,
        }
    }
    /// The yellow band of a 3D view's playback bar.
    pub(crate) fn playback_band(self) -> Option<usize> {
        match self {
            Self::PlaybackBand(slot) => Some(slot),
            _ => None,
        }
    }
}

/// The GRAPH cell of the last click, with what it is: places change, the click does not.
#[derive(Clone, Debug)]
pub(crate) struct ClickedCell {
    pub(crate) slot: usize,
    pub(crate) file_id: usize,
    pub(crate) at: usize,
    pub(crate) cell: Option<crate::model::graph_cells::Cell>,
    /// On its curves, not its name row or a device cell (`Target::Graph`).
    pub(crate) curves: bool,
}

impl ClickedCell {
    pub(crate) fn target(&self) -> Target {
        if self.curves { Target::Graph(self.slot, self.at) } else { Target::GraphCell(self.slot, self.at) }
    }

    pub(crate) fn same_cell(&self, other: &Self) -> bool {
        self.slot == other.slot && self.file_id == other.file_id && self.cell == other.cell
    }
}

#[derive(Clone)]
struct Region {
    rect: egui::Rect,
    layer: egui::LayerId,
    target: Target,
}

#[derive(Clone, Default)]
struct Focus {
    target: Option<Target>,
    regions: Vec<Region>,
    /// Regions of the frame before: what a click arriving now is on, before anything is drawn.
    last: Vec<Region>,
    /// The cell under this press before loading or layout changes can replace it.
    pressed_cell: Option<ClickedCell>,
    blocked: bool,
}

fn id() -> egui::Id { egui::Id::new("clicked_shortcut_focus") }

/// egui's wants_keyboard_input also includes buttons and menu items.
pub(crate) fn text_input_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

fn own_keys_id() -> egui::Id { egui::Id::new("window_with_own_keys") }

/// While a control of this window has the keyboard, plain keys are for it alone: Space presses it, arrows go to the
/// next one, letters do nothing. Buttons in the panes do not ask for this, there Space plays.
pub(crate) fn own_keys(ui: &egui::Ui) { ui.ctx().data_mut(|data| data.insert_temp(own_keys_id(), ui.layer_id())); }

/// Whether a control of such a window has the keyboard. Asked before drawing too, so it goes by the last frame.
pub(crate) fn control_has_keys(ctx: &egui::Context) -> bool {
    if crate::anatomy::panel::scale_has_keys(ctx) { return true; }
    let Some(layer) = ctx.data(|data| data.get_temp::<egui::LayerId>(own_keys_id())) else { return false };
    ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|control| control.layer_id == layer)
}

fn input_priority(ctx: &egui::Context) -> bool {
    text_input_focused(ctx) || control_has_keys(ctx) || crate::ui::explorer::menu::is_open(ctx) || ctx.memory(|m| m.any_popup_open()) || ctx.input(|i| {
        !i.focused || i.key_down(Key::M) || i.events.iter().any(|event| matches!(event,
            egui::Event::Key { key: Key::M, pressed: true, modifiers, .. } if modifiers.is_none()))
    })
}

/// Keep priority from before widgets consume a key, dismiss a popup, or end an edit.
pub(crate) fn begin_frame(ctx: &egui::Context, blocked: bool, initial: Target) {
    let blocked = blocked || input_priority(ctx);
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        focus.target.get_or_insert(initial);
        focus.last = std::mem::take(&mut focus.regions);
        focus.pressed_cell = None;
        focus.blocked = blocked;
    });
}

/// Register only the drawn region. Later, more specific regions override their pane.
/// Layer identity prevents clicks on an overlying window from reaching a pane below it.
pub(crate) fn region(ui: &egui::Ui, rect: egui::Rect, target: Target) {
    if rect.is_positive() {
        ui.ctx().data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).regions.push(Region {
            rect, layer: ui.layer_id(), target,
        }));
    }
}

/// The click's own coordinates, not the pointer's latest (possibly hover-only) position.
fn clicked_at(ctx: &egui::Context) -> Option<(egui::Pos2, Option<egui::LayerId>)> {
    let pos = ctx.input(|i| i.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
        _ => None,
    }))?;
    Some((pos, ctx.layer_id_at(pos)))
}

/// Hand the keys to a region that is on screen, e.g. when a box over it closes.
pub(crate) fn give(ctx: &egui::Context, target: Target) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).target = Some(target));
}

fn hit(regions: &[Region], pos: egui::Pos2, layer: Option<egui::LayerId>) -> Target {
    regions.iter().rev().find(|r| Some(r.layer) == layer && r.rect.contains(pos)).map_or(Target::Blocked, |r| r.target)
}

/// Before drawing, hit the regions the user saw. After drawing, also check the new regions.
fn click_target(ctx: &egui::Context, pos: egui::Pos2, layer: Option<egui::LayerId>) -> (Target, Option<ClickedCell>) {
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        let regions = if focus.regions.is_empty() { &focus.last } else { &focus.regions };
        (hit(regions, pos, layer), focus.pressed_cell.clone())
    })
}

pub(crate) fn finish_frame(ctx: &egui::Context) {
    let click = clicked_at(ctx);
    let focused = ctx.input(|i| i.focused);
    ctx.data_mut(|data| {
        let focus = data.get_temp_mut_or_default::<Focus>(id());
        if !focused {
            focus.target = Some(Target::Blocked);
        } else if let Some((pos, layer)) = click {
            focus.target = Some(hit(&focus.regions, pos, layer));
        } else if focus.target.is_some_and(|target| target != Target::Blocked
            && !focus.regions.iter().any(|r| r.target == target)) {
            // A closed or hidden pane cannot retain destructive keyboard shortcuts. A cell that went
            // away leaves the rest of its pane, where only the graph's own keys act.
            let pane = focus.target.and_then(Target::graph).map(Target::GraphTools);
            focus.target = pane.filter(|pane| focus.regions.iter().any(|r| r.target == *pane)).or(Some(Target::Blocked));
        }
    });
}

pub(crate) fn target(ctx: &egui::Context) -> Target {
    ctx.data(|data| data.get_temp::<Focus>(id()).and_then(|focus| focus.target)).unwrap_or_default()
}

pub(crate) fn keys_blocked(ctx: &egui::Context) -> bool {
    input_priority(ctx) || ctx.data(|data| data.get_temp::<Focus>(id()).is_some_and(|focus| focus.blocked))
}

/// What a press of this frame is on, and the cell noted under it (`note_press`).
pub(crate) fn last_press(ctx: &egui::Context) -> Option<(Target, Option<ClickedCell>)> {
    let (pos, layer) = clicked_at(ctx)?;
    Some(click_target(ctx, pos, layer))
}

/// Keep the cell under this press before loading or layout changes can replace it.
pub(crate) fn note_press(ctx: &egui::Context, cell: ClickedCell) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Focus>(id()).pressed_cell = Some(cell));
}

/// egui menus, popups and small popovers all draw in the foreground. The layout tabs live there too,
/// and a Comment's type list follows the cell-edit rules. `own` = the popover that asks whether
/// something opened over it.
pub(crate) fn other_popup_open(ctx: &egui::Context, own: egui::Id) -> bool {
    let fixed = [egui::Id::new("whole_layout_strip"), egui::Id::new("comment_type_list"), own];
    ctx.memory(|m| m.any_popup_open() || m.areas().visible_layer_ids().iter()
        .any(|layer| layer.order == egui::Order::Foreground && !fixed.contains(&layer.id)))
}
