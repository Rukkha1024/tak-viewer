//! Every start and Reset Layout use this dock: EXPLORER over GRAPH on the left. 3D views fill the center. Labeling left of
//! Edit Tools at top right, COMMENTS across the right below both. Marker Info, Markersets and
//! Anatomy start closed. GRAPH starts in front, so the floating marker graph waits
//! (`ui/graph/float.rs`). Drag a panel to another side, tab it with others, or float it
//! (`egui_dock`). Save the layout with the settings.
//! Toggles (`Side`): everything docked left of / below / right of the 3D views is hidden as a
//! whole and comes back where it was, split as it was (`dock/sides.rs`, `Hidden`).
//! 3D views: up to `MAX_VIEWS` (`views.rs`), always in the main window. A new view splits the
//! biggest view: 1 → 2 side by side → 3 → 2×2 (VS Code "open to the side").
//! Drawing of each pane is in `app/frame.rs` (`Tabs`); this file only knows the layout and tab look.

use super::theme;
use crate::model::views::MAX_VIEWS;
use eframe::egui::{self, pos2, Color32, Pos2, Rect, Rounding, Stroke};
use egui_dock::{DockState, Node, NodeIndex, OverlayType, Style, SurfaceIndex, TabIndex, TabInteractionStyle, TabStyle, Translations, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Saved-layout schema; valid older layouts migrate in place and keep their panels/views.
/// 1 = v0.7.0: graph / devices below the views, graph is its own pane.
/// 2 = v0.10.0: the graph floats over the 3D views, so no pane below them; devices is a tab
/// next to the selected marker.
/// 3 = v0.32.0: Labeling / Edit Tools tabs; v0.32.5 also merges any legacy Labels in place.
/// 4 = v0.95.0: taller Labeling for new docks only. Keep all saved fractions.
/// 5: GRAPH beside Explorer in new docks only. Saved docks stay as they are; a GRAPH pane no
/// longer turns the floating graph off for good.
/// 6: Devices is part of GRAPH (`merge_devices`); no other panel of a saved dock moves.
/// 7: GRAPH below EXPLORER, editing panes side by side above COMMENTS on every start.
pub const LAYOUT_VERSION: u32 = 7;
/// Height of the tab row (file tabs of the 3D views, pane titles).
pub const TAB_H: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "SavedPane")]
pub enum Pane {
    /// Editor area with no open 3D views; keeps the surrounding pane positions.
    Empty,
    /// Fixed-height host for the top-level layout tabs, above all 3D views.
    LayoutTabs,
    /// 3D view of one file; the number is its slot (0..MAX_VIEWS) in `TakViewerApp::views`.
    View(u8),
    Explorer,
    /// Legacy saved marker-list pane; merged into `Labeling` before layout validation.
    Labels,
    Labeling,
    Markersets,
    EditTools,
    /// Facts about the selected marker (its X/Y/Z graph is `Graph`).
    Selected,
    Graph,
    /// Legacy saved devices pane; merged into `Graph` when settings are read.
    Devices,
    /// The Comments of the active view's file (v0.17.0, `ui/comment_list.rs`).
    Comments,
    Anatomy,
}

/// Panes as read from the settings. Before v0.6.0 there was one 3D view, saved as `Scene`.
#[derive(Deserialize)]
enum SavedPane {
    Empty,
    LayoutTabs,
    Scene,
    View(u8),
    Explorer,
    Labels,
    Labeling,
    Markersets,
    EditTools,
    Selected,
    Graph,
    Devices,
    Comments,
    Anatomy,
}

impl From<SavedPane> for Pane {
    fn from(p: SavedPane) -> Pane {
        match p {
            SavedPane::Empty => Pane::Empty,
            SavedPane::LayoutTabs => Pane::LayoutTabs,
            SavedPane::Scene => Pane::View(0),
            SavedPane::View(k) => Pane::View(k),
            SavedPane::Explorer => Pane::Explorer,
            SavedPane::Labels => Pane::Labels,
            SavedPane::Labeling => Pane::Labeling,
            SavedPane::Markersets => Pane::Markersets,
            SavedPane::EditTools => Pane::EditTools,
            SavedPane::Selected => Pane::Selected,
            SavedPane::Graph => Pane::Graph,
            SavedPane::Devices => Pane::Devices,
            SavedPane::Comments => Pane::Comments,
            SavedPane::Anatomy => Pane::Anatomy,
        }
    }
}

/// The places around the 3D views that a toggle shows / hides as a whole (VS Code: primary
/// side bar, panel, secondary side bar).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Left,
    Bottom,
    Right,
}

impl Pane {
    /// Panes other than the 3D views (each at most once, can be closed from the "보기" menu).
    pub const PANELS: [Pane; 8] = [Pane::Explorer, Pane::Labeling, Pane::Markersets, Pane::EditTools, Pane::Selected, Pane::Graph, Pane::Comments, Pane::Anatomy];

    /// Title on the pane's tab (a 3D view's tab shows its file name instead, `app/frame.rs`).
    pub fn title(self) -> &'static str {
        match self {
            Pane::Empty => "",
            Pane::LayoutTabs => "",
            Pane::View(_) => "3D View",
            Pane::Explorer => "EXPLORER",
            Pane::Labels | Pane::Labeling => "Labeling",
            Pane::Markersets => "Markersets",
            Pane::EditTools => "Edit Tools",
            Pane::Selected => "Marker Info",
            Pane::Graph => "GRAPH",
            Pane::Devices => "Devices",
            Pane::Comments => "COMMENTS",
            Pane::Anatomy => "Anatomy",
        }
    }

    /// Where the pane sits in the first arrangement (None for the 3D views).
    pub fn home(self) -> Option<Side> {
        match self {
            Pane::View(_) | Pane::Empty | Pane::LayoutTabs => None,
            Pane::Explorer | Pane::Graph => Some(Side::Left),
            Pane::Labels | Pane::Labeling | Pane::Markersets | Pane::EditTools | Pane::Selected | Pane::Devices | Pane::Comments | Pane::Anatomy => Some(Side::Right),
        }
    }

    /// The pane this one shares a place with (as tabs) in the first arrangement.
    fn tab_mate(self) -> Option<Pane> {
        match self {
            Pane::Labeling => Some(Pane::EditTools),
            Pane::Markersets | Pane::EditTools => Some(Pane::Labeling),
            Pane::Selected => Some(Pane::Comments),
            Pane::Devices => Some(Pane::Selected),
            Pane::Comments => Some(Pane::Selected),
            Pane::Anatomy => Some(Pane::EditTools),
            _ => None,
        }
    }
}

fn translations() -> Translations {
    let mut t = Translations::english();
    t.tab_context_menu.close_button = "Close".to_owned();
    t.tab_context_menu.eject_button = "Float Panel".to_owned();
    t.window.close_button_tooltip = "Close Window".to_owned();
    t
}

/// Screen area used to place new views before the first frame is drawn (window default size).
pub const NOMINAL_AREA: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1600.0, 900.0) };

/// First arrangement with one 3D view.
pub fn default_layout() -> DockState<Pane> {
    default_layout_for(&[0])
}

/// Start dock with these 3D views. Split fractions are shares of the parent, from its left or top.
pub fn default_layout_for(slots: &[u8]) -> DockState<Pane> {
    let first = slots.first().copied().unwrap_or(0);
    let mut d = DockState::new(vec![if slots.is_empty() { Pane::Empty } else { Pane::View(first) }]);
    let s = d.main_surface_mut();
    // Pane edges measured in the start layout screenshot (3840 px wide, 1998 px dock height).
    let [scene, explorer] = s.split_left(NodeIndex::root(), 703.0 / 3840.0, vec![Pane::Explorer]);
    s.split_below(explorer, 0.5, vec![Pane::Graph]);
    let [scene, right] = s.split_right(scene, (2899.0 - 703.0) / (3840.0 - 703.0), vec![Pane::Labeling]);
    let [labeling, _] = s.split_below(right, 1412.0 / 1998.0, vec![Pane::Comments]);
    s.split_right(labeling, 517.0 / 941.0, vec![Pane::EditTools]);
    s.set_focused_node(scene);
    d.translations = translations();
    for &k in &slots[1.min(slots.len())..] {
        add_view(&mut d, k, NOMINAL_AREA);
    }
    focus_view(&mut d, first);
    d
}

/// Only one 3D view (command line captures without side panes).
pub fn scene_only(slot: u8) -> DockState<Pane> {
    let mut d = DockState::new(vec![Pane::View(slot)]);
    d.translations = translations();
    d
}

/// A saved layout requires a main-window editor (a view or the empty placeholder), valid
/// view slots and no duplicate panes; otherwise the default layout is used.
pub fn sanitize(dock: DockState<Pane>) -> DockState<Pane> {
    let mut counts: HashMap<Pane, usize> = HashMap::new();
    let mut view_elsewhere = false;
    for ((surface, _), tab) in dock.iter_all_tabs() {
        *counts.entry(*tab).or_default() += 1;
        match tab {
            Pane::View(k) => view_elsewhere |= surface != SurfaceIndex::main() || usize::from(*k) >= MAX_VIEWS,
            Pane::Empty => view_elsewhere |= surface != SurfaceIndex::main(),
            _ => {}
        }
    }
    let slots = views(&dock);
    let empty = counts.contains_key(&Pane::Empty);
    if (slots.is_empty() != empty) || view_elsewhere || counts.values().any(|&c| c > 1) {
        return default_layout();
    }
    let mut d = dock;
    d.translations = translations();
    d
}

/// Slots of the 3D views in the layout, smallest first.
pub fn views(dock: &DockState<Pane>) -> Vec<u8> {
    let mut v: Vec<u8> = dock
        .iter_all_tabs()
        .filter_map(|(_, t)| match t {
            Pane::View(k) => Some(*k),
            _ => None,
        })
        .collect();
    v.sort_unstable();
    v
}

/// Slots of the 3D views in reading order on screen: top to bottom, then left to right (from
/// the split fractions, so known before drawing); views tabbed in one place in tab order.
/// OPEN EDITORS numbers its groups "화면 1" … this way.
pub fn views_reading_order(dock: &DockState<Pane>) -> Vec<u8> {
    let s = dock.main_surface();
    let mut places: Vec<(Rect, Vec<u8>)> = leaf_rects(s, NOMINAL_AREA)
        .into_iter()
        .filter_map(|(n, r)| {
            let slots: Vec<u8> = s[n]
                .tabs()?
                .iter()
                .filter_map(|t| match t {
                    Pane::View(k) => Some(*k),
                    _ => None,
                })
                .collect();
            (!slots.is_empty()).then_some((r, slots))
        })
        .collect();
    places.sort_by(|a, b| a.0.top().round().total_cmp(&b.0.top().round()).then(a.0.left().total_cmp(&b.0.left())));
    places.into_iter().flat_map(|(_, k)| k).collect()
}

/// The smallest slot that has no view yet (None when `MAX_VIEWS` are open).
pub fn free_slot(dock: &DockState<Pane>) -> Option<u8> {
    let used = views(dock);
    (0..MAX_VIEWS as u8).find(|k| !used.contains(k))
}

fn has_view(node: &Node<Pane>) -> bool {
    node.tabs().is_some_and(|t| t.iter().any(|p| matches!(p, Pane::View(_) | Pane::Empty)))
}

/// Rectangles of the main-window leaves, from the split fractions inside `area`
/// (known before anything is drawn; tab bars are ignored).
fn leaf_rects(tree: &Tree<Pane>, area: Rect) -> Vec<(NodeIndex, Rect)> {
    fn walk(tree: &Tree<Pane>, at: NodeIndex, r: Rect, out: &mut Vec<(NodeIndex, Rect)>) {
        if at.0 >= tree.len() {
            return;
        }
        match &tree[at] {
            Node::Leaf { .. } => out.push((at, r)),
            Node::Horizontal { fraction, .. } => {
                let x = r.left() + r.width() * fraction;
                walk(tree, at.left(), Rect::from_min_max(r.min, pos2(x, r.bottom())), out);
                walk(tree, at.right(), Rect::from_min_max(pos2(x, r.top()), r.max), out);
            }
            Node::Vertical { fraction, .. } => {
                let y = r.top() + r.height() * fraction;
                walk(tree, at.left(), Rect::from_min_max(r.min, pos2(r.right(), y)), out);
                walk(tree, at.right(), Rect::from_min_max(pos2(r.left(), y), r.max), out);
            }
            Node::Empty => {}
        }
    }
    let mut out = Vec::new();
    if !tree.is_empty() {
        walk(tree, NodeIndex::root(), area, &mut out);
    }
    out
}

/// The smallest part of the layout that holds every 3D view (a new bottom pane goes below it,
/// so it sits between the side panes like the VS Code panel).
fn views_root(tree: &Tree<Pane>) -> NodeIndex {
    let mut top: Option<usize> = None;
    for (i, node) in tree.iter().enumerate() {
        if has_view(node) {
            top = Some(match top {
                None => i,
                Some(mut a) => {
                    let mut b = i;
                    while a != b {
                        if a > b {
                            a = (a - 1) / 2;
                        } else {
                            b = (b - 1) / 2;
                        }
                    }
                    a
                }
            });
        }
    }
    NodeIndex(top.unwrap_or(0))
}

/// The editor's split tree, without the surrounding panels. It is small enough to save with
/// each top-level layout tab; the view data and view state stay in their own runtime slots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EditorLayout {
    Empty,
    Leaf { slots: Vec<u8>, active: u8 },
    Horizontal { fraction: f32, left: Box<EditorLayout>, right: Box<EditorLayout> },
    Vertical { fraction: f32, top: Box<EditorLayout>, bottom: Box<EditorLayout> },
}

/// Ignore corrupt, repeated or out-of-range slots in a saved layout, collapsing empty splits.
pub fn valid_editor_layout(layout: &EditorLayout) -> EditorLayout {
    fn clean(layout: &EditorLayout, seen: &mut [bool; MAX_VIEWS]) -> Option<EditorLayout> {
        match layout {
            EditorLayout::Empty => None,
            EditorLayout::Leaf { slots, active } => {
                let mut kept = Vec::new();
                for &slot in slots {
                    let Some(found) = seen.get_mut(usize::from(slot)) else { continue };
                    if !*found { *found = true; kept.push(slot); }
                }
                if kept.is_empty() { return None; }
                let chosen = if kept.contains(active) { *active } else { kept[0] };
                Some(EditorLayout::Leaf { slots: kept, active: chosen })
            }
            EditorLayout::Horizontal { fraction, left, right } => {
                let left = clean(left, seen);
                let right = clean(right, seen);
                match (left, right) {
                    (Some(left), Some(right)) => Some(EditorLayout::Horizontal {
                        fraction: if fraction.is_finite() { fraction.clamp(0.05, 0.95) } else { 0.5 },
                        left: Box::new(left), right: Box::new(right),
                    }),
                    (left, right) => left.or(right),
                }
            }
            EditorLayout::Vertical { fraction, top, bottom } => {
                let top = clean(top, seen);
                let bottom = clean(bottom, seen);
                match (top, bottom) {
                    (Some(top), Some(bottom)) => Some(EditorLayout::Vertical {
                        fraction: if fraction.is_finite() { fraction.clamp(0.05, 0.95) } else { 0.5 },
                        top: Box::new(top), bottom: Box::new(bottom),
                    }),
                    (top, bottom) => top.or(bottom),
                }
            }
        }
    }
    clean(layout, &mut [false; MAX_VIEWS]).unwrap_or(EditorLayout::Empty)
}

/// Extract just the views. A panel between two view leaves stays in the main dock and is
/// omitted from the tab's tree; the view leaves on its sides remain in the same order.
pub fn editor_layout(dock: &DockState<Pane>) -> EditorLayout {
    fn walk(tree: &Tree<Pane>, at: NodeIndex) -> Option<EditorLayout> {
        if at.0 >= tree.len() { return None; }
        match &tree[at] {
            Node::Empty => None,
            Node::Leaf { tabs, active, .. } => {
                let slots: Vec<u8> = tabs.iter().filter_map(|p| match p { Pane::View(k) => Some(*k), _ => None }).collect();
                if slots.is_empty() {
                    return tabs.contains(&Pane::Empty).then_some(EditorLayout::Empty);
                }
                let chosen = tabs.get(active.0).and_then(|p| match p { Pane::View(k) => Some(*k), _ => None }).unwrap_or(slots[0]);
                Some(EditorLayout::Leaf { slots, active: chosen })
            }
            Node::Horizontal { fraction, .. } | Node::Vertical { fraction, .. } => {
                let left = walk(tree, at.left());
                let right = walk(tree, at.right());
                match (left, right) {
                    (None, None) => None,
                    (Some(one), None) | (None, Some(one)) => Some(one),
                    (Some(left), Some(right)) => Some(match &tree[at] {
                        Node::Horizontal { .. } => EditorLayout::Horizontal { fraction: *fraction, left: Box::new(left), right: Box::new(right) },
                        _ => EditorLayout::Vertical { fraction: *fraction, top: Box::new(left), bottom: Box::new(right) },
                    }),
                }
            }
        }
    }
    walk(dock.main_surface(), NodeIndex::root()).unwrap_or(EditorLayout::Empty)
}

/// Replace only the view tree, leaving all side/bottom panels and their state in the dock.
/// The last view becomes the existing `Empty` placeholder before new splits are installed.
pub fn set_editor_layout(dock: &mut DockState<Pane>, layout: &EditorLayout) {
    for slot in views(dock) { remove_view(dock, slot); }
    let Some((surface, node, _)) = dock.find_tab(&Pane::Empty) else { return };
    if surface != SurfaceIndex::main() { return; }
    fn put(tree: &mut Tree<Pane>, node: NodeIndex, layout: &EditorLayout) {
        match layout {
            EditorLayout::Empty => {}
            EditorLayout::Leaf { slots, active } => {
                if let Node::Leaf { tabs, active: selected, .. } = &mut tree[node] {
                    let Some(at) = tabs.iter().position(|p| *p == Pane::Empty) else { return };
                    let mut unique = Vec::new();
                    for &slot in slots {
                        if usize::from(slot) < MAX_VIEWS && !unique.contains(&slot) { unique.push(slot); }
                    }
                    if unique.is_empty() { return; }
                    tabs.splice(at..=at, unique.iter().copied().map(Pane::View));
                    *selected = TabIndex(at + unique.iter().position(|slot| slot == active).unwrap_or(0));
                }
            }
            EditorLayout::Horizontal { fraction, left, right } => {
                let [a, b] = tree.split_right(node, fraction.clamp(0.05, 0.95), vec![Pane::Empty]);
                put(tree, a, left);
                put(tree, b, right);
            }
            EditorLayout::Vertical { fraction, top, bottom } => {
                let [a, b] = tree.split_below(node, fraction.clamp(0.05, 0.95), vec![Pane::Empty]);
                put(tree, a, top);
                put(tree, b, bottom);
            }
        }
    }
    put(dock.main_surface_mut(), node, &valid_editor_layout(layout));
}

/// Add a small, non-closeable row above the whole editor, never above the side panels.
/// Older saved docks have no row; adding it here migrates them without rearranging panels.
pub fn ensure_layout_strip(dock: &mut DockState<Pane>, active: u8) {
    if has(dock, Pane::LayoutTabs) { return; }
    let tree = dock.main_surface_mut();
    let root = views_root(tree);
    tree.split_above(root, 0.05, vec![Pane::LayoutTabs]);
    focus_view(dock, active);
}

/// Keep the host row one tab-bar high when the window or a side panel is resized.
pub fn size_layout_strip(dock: &mut DockState<Pane>) {
    let Some((surface, node, _)) = dock.find_tab(&Pane::LayoutTabs) else { return };
    if surface != SurfaceIndex::main() || node.0 == 0 || node.0 % 2 == 0 { return; }
    let parent = NodeIndex((node.0 - 1) / 2);
    if let Node::Vertical { rect, fraction } = &mut dock[surface][parent] {
        if rect.height().is_finite() && rect.height() > TAB_H * 2.0 {
            *fraction = (TAB_H / rect.height()).clamp(0.0, 0.5);
        }
    }
}

/// The pane whose dock tab egui is dragging (`ctx.dragged_id()`). Uses egui_dock 0.14's tab id
/// inside `DockArea::id("panes")` (`show/leaf.rs`).
pub fn dragged_pane(dock: &DockState<Pane>, id: egui::Id) -> Option<Pane> {
    let root = egui::Id::new("panes");
    dock.iter_surfaces().enumerate().find_map(|(s, surface)| {
        surface.node_tree()?.iter().enumerate().find_map(|(n, node)| {
            node.tabs()?.iter().enumerate().find_map(|(t, tab)| {
                (root.with((SurfaceIndex(s), "surface")).with((NodeIndex(n), "node")).with((t, "tab")) == id).then_some(*tab)
            })
        })
    })
}

/// Screen rectangle for the strip. `None` until the dock has been drawn at least once.
pub fn layout_strip_rect(dock: &DockState<Pane>) -> Option<Rect> {
    let (surface, node, _) = dock.find_tab(&Pane::LayoutTabs)?;
    let rect = dock[surface][node].rect()?;
    (rect.is_positive() && rect.is_finite()).then_some(rect)
}

pub fn empty_rect(dock: &DockState<Pane>) -> Option<Rect> {
    let (surface, node, _) = dock.find_tab(&Pane::Empty)?;
    dock[surface][node].rect().filter(|r| r.is_positive() && r.is_finite())
}

/// Put a new 3D view next to the others: the biggest view is cut in half. The second view
/// goes to the right of the first (VS Code "open to the side"); later ones go below unless the
/// view is clearly wider than tall (1 → 2 side by side → 3 → 2×2). The new view gets the focus.
pub fn add_view(dock: &mut DockState<Pane>, slot: u8, area: Rect) {
    if dock.find_tab(&Pane::View(slot)).is_some() {
        return;
    }
    if views(dock).is_empty() {
        *dock = default_layout_for(&[slot]);
        return;
    }
    let count = views(dock).len();
    let s = dock.main_surface_mut();
    let rects = leaf_rects(s, area);
    let mut best: Option<(NodeIndex, Rect)> = None;
    for &(n, r) in rects.iter().filter(|(n, _)| has_view(&s[*n])) {
        if best.map_or(true, |(_, b)| r.area() > b.area() * 1.001) {
            best = Some((n, r));
        }
    }
    let new = vec![Pane::View(slot)];
    let [_, added] = match best {
        Some((n, r)) if count >= 2 && r.height() > r.width() * 0.8 => s.split_below(n, 0.5, new),
        Some((n, _)) => s.split_right(n, 0.5, new),
        None => s.split_right(NodeIndex::root(), 0.5, new),
    };
    s.set_focused_node(added);
}

/// Take a 3D view out of the layout. The last one becomes an empty editor in the same place.
pub fn remove_view(dock: &mut DockState<Pane>, slot: u8) {
    if let Some((surface, node, tab)) = dock.find_tab(&Pane::View(slot)) {
        if views(dock).len() == 1 {
            if let Node::Leaf { tabs, .. } = &mut dock[surface][node] {
                tabs[tab.0] = Pane::Empty;
            }
        } else {
            dock.remove_tab((surface, node, tab));
        }
    }
}

/// Make a 3D view the shown tab of its place and give that place the focus.
pub fn focus_view(dock: &mut DockState<Pane>, slot: u8) {
    if let Some((surface, node, tab)) = dock.find_tab(&Pane::View(slot)) {
        dock.set_active_tab((surface, node, tab));
        dock.set_focused_node_and_surface((surface, node));
    }
}

pub fn has(dock: &DockState<Pane>, pane: Pane) -> bool {
    dock.find_tab(&pane).is_some()
}

/// Close a pane (3D views are closed with their tab ✕, `remove_view`).
pub fn hide(dock: &mut DockState<Pane>, pane: Pane) {
    if matches!(pane, Pane::View(_) | Pane::Empty) {
        return;
    }
    if let Some(loc) = dock.find_tab(&pane) {
        dock.remove_tab(loc);
    }
}

/// Bring a pane to the front. First open goes beside its tab mate when available, else to
/// its side (`Pane::home`). GRAPH has its own fallback for older docks (`show_graph`).
pub fn show(dock: &mut DockState<Pane>, pane: Pane) {
    if pane == Pane::Graph {
        return graph_home::show_graph(dock, None, NOMINAL_AREA);
    }
    if let Some(loc) = dock.find_tab(&pane) {
        dock.set_active_tab(loc);
        return;
    }
    if pane == Pane::Explorer && explorer_beside_graph(dock) {
        return;
    }
    let s = dock.main_surface_mut();
    if let Some((node, _)) = pane.tab_mate().and_then(|m| s.find_tab(&m)) {
        if let Node::Leaf { tabs, active, .. } = &mut s[node] {
            tabs.push(pane);
            *active = TabIndex(tabs.len() - 1);
            return;
        }
    }
    let mate = Pane::PANELS.iter().filter(|p| p.home() == pane.home()).find_map(|p| s.find_tab(p)).map(|(node, _)| node);
    match (pane.home(), mate) {
        (Some(Side::Right), Some(node)) => {
            s.split_below(node, 0.5, vec![pane]);
        }
        (Some(Side::Right), None) => {
            s.split_right(NodeIndex::root(), 0.75, vec![pane]);
        }
        _ => {
            s.split_left(NodeIndex::root(), 0.19, vec![pane]);
        }
    }
}

// ───────────────────────────── Toggles ─────────────────────────────

/// One hidden place of panes: its tabs, which one was shown, and its height (side panes) or
/// width (bottom panes) in points, to give the places their old proportions back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StashLeaf {
    pub tabs: Vec<Pane>,
    pub active: usize,
    pub size: f32,
}

/// What a toggle took off one side: the places top to bottom (side) or left to right (bottom),
/// and the share of the window (side) or of the views + panes height (bottom) they had.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stash {
    pub share: f32,
    pub leaves: Vec<StashLeaf>,
    /// How those places were split among themselves. Older settings have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrangement: Option<Place>,
}

mod sides;
pub use sides::{toggle_side, Place};
use sides::arranged;
mod graph_home;
pub use graph_home::{graph_in_front, put_graph_behind, widen_first_look};
mod places;
pub use places::{PanelPlace, Places};
use graph_home::explorer_beside_graph;
mod devices;
pub use devices::merge_devices;

/// Panes hidden by the toggles, per side. Saved with the settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hidden {
    pub left: Option<Stash>,
    pub bottom: Option<Stash>,
    pub right: Option<Stash>,
    /// All panels, shown and hidden, as they were when the first side was hidden. A side goes
    /// back into it while the panels on screen still fit. Older settings have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whole: Option<Place>,
}

/// Merge the former marker-list pane before validating a saved layout. Prefer an existing
/// `Labeling` pane, even when a side toggle has hidden it; otherwise rename the old pane in
/// place. Remove other copies without moving the retained docked or floating pane. A closed
/// marker-list pane stays closed. This runs before the app starts recording layout history.
pub fn merge_label_panels(dock: &mut DockState<Pane>, hidden: &mut Hidden) {
    let existing = has(dock, Pane::Labeling) || hidden.panes().any(|p| p == Pane::Labeling);
    let mut retained = false;
    let mut merge = |pane: &mut Pane| {
        if *pane == Pane::Labeling || (!existing && *pane == Pane::Labels) {
            *pane = if retained { Pane::Labels } else { Pane::Labeling };
            retained = true;
        }
    };
    for (_, pane) in dock.iter_all_tabs_mut() {
        merge(pane);
    }
    for stash in [&mut hidden.left, &mut hidden.bottom, &mut hidden.right].into_iter().flatten() {
        for pane in stash.leaves.iter_mut().flat_map(|leaf| &mut leaf.tabs) {
            merge(pane);
        }
    }
    // Removing through DockState also removes empty leaves/windows and repairs active tabs.
    while let Some(loc) = dock.find_tab(&Pane::Labels) {
        dock.remove_tab(loc);
    }
    hidden.forget(Pane::Labels);
}

/// Add Edit Tools to a pre-version-3 arrangement without reopening a closed marker list.
pub fn migrate_labeling(dock: &mut DockState<Pane>, hidden: &mut Hidden) {
    merge_label_panels(dock, hidden);
    if has(dock, Pane::EditTools) || hidden.panes().any(|p| p == Pane::EditTools) {
        return;
    }
    if let Some((surface, node, tab)) = dock.find_tab(&Pane::Labeling) {
        if let Node::Leaf { tabs, active, .. } = &mut dock[surface][node] {
            tabs.insert(tab.0 + 1, Pane::EditTools);
            if active.0 > tab.0 {
                active.0 += 1;
            }
            return;
        }
    }
    for stash in [&mut hidden.left, &mut hidden.bottom, &mut hidden.right].into_iter().flatten() {
        for leaf in &mut stash.leaves {
            if let Some(at) = leaf.tabs.iter().position(|p| *p == Pane::Labeling) {
                leaf.tabs.insert(at + 1, Pane::EditTools);
                if leaf.active > at {
                    leaf.active += 1;
                }
                return;
            }
        }
    }
    show(dock, Pane::EditTools);
}

impl Hidden {
    /// An icon has nothing to bring back to this side.
    pub fn is_empty(&self, side: Side) -> bool {
        match side {
            Side::Left => self.left.is_none(),
            Side::Bottom => self.bottom.is_none(),
            Side::Right => self.right.is_none(),
        }
    }

    pub(crate) fn slot(&mut self, side: Side) -> &mut Option<Stash> {
        match side {
            Side::Left => &mut self.left,
            Side::Bottom => &mut self.bottom,
            Side::Right => &mut self.right,
        }
    }

    pub(crate) fn panes(&self) -> impl Iterator<Item = Pane> + '_ {
        [&self.left, &self.bottom, &self.right].into_iter().flatten().flat_map(|s| s.leaves.iter()).flat_map(|l| l.tabs.iter().copied())
    }

    /// A pane shown or closed some other way is no longer hidden by a toggle.
    pub fn forget(&mut self, pane: Pane) {
        self.keep(|p| p != pane);
    }

    fn keep(&mut self, mut keep: impl FnMut(Pane) -> bool) {
        for side in [Side::Left, Side::Bottom, Side::Right] {
            let slot = self.slot(side);
            let mut empty = false;
            if let Some(stash) = slot.as_mut() {
                for leaf in &mut stash.leaves {
                    let mut at = 0;
                    let mut active = 0;
                    leaf.tabs.retain(|p| {
                        let retained = keep(*p);
                        if at < leaf.active && retained {
                            active += 1;
                        }
                        at += 1;
                        retained
                    });
                    leaf.active = active.min(leaf.tabs.len().saturating_sub(1));
                }
                stash.leaves.retain(|l| !l.tabs.is_empty());
                empty = stash.leaves.is_empty();
            }
            if empty {
                *slot = None;
            }
        }
        if self.panes().next().is_none() { self.whole = None; }
    }

    /// Settings as read: no 3D views, nothing that is on screen, nothing twice.
    pub fn clean(&mut self, dock: &DockState<Pane>) {
        let mut seen: Vec<Pane> = dock.iter_all_tabs().map(|(_, t)| *t).collect();
        self.keep(|p| {
            let ok = !matches!(p, Pane::View(_)) && !seen.contains(&p);
            seen.push(p);
            ok
        });
    }
}

fn side_of(center: Pos2, views: Rect) -> Option<Side> {
    if center.x < views.left() {
        Some(Side::Left)
    } else if center.x > views.right() {
        Some(Side::Right)
    } else if center.y > views.bottom() {
        Some(Side::Bottom)
    } else {
        None
    }
}

/// Places without a 3D view that lie on `side` of the views (top to bottom for the sides,
/// left to right for the bottom), and the rectangle around all views.
fn side_leaves(tree: &Tree<Pane>, area: Rect, side: Side) -> (Vec<(NodeIndex, Rect)>, Rect) {
    let rects = leaf_rects(tree, area);
    let mut views = Rect::NOTHING;
    for (n, r) in &rects {
        if has_view(&tree[*n]) {
            views = views.union(*r);
        }
    }
    let mut out: Vec<(NodeIndex, Rect)> = rects.into_iter().filter(|(n, r)| !has_view(&tree[*n]) && side_of(r.center(), views) == Some(side)).collect();
    let key = |r: &Rect| if side == Side::Bottom { r.left() } else { r.top() };
    out.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
    (out, views)
}

/// Panes are docked on this side of the 3D views now (the toggle is "on").
pub fn side_open(dock: &DockState<Pane>, area: Rect, side: Side) -> bool {
    !side_leaves(dock.main_surface(), area, side).0.is_empty()
}

/// Take every pane docked on this side off the screen. None when there is none.
fn hide_side(dock: &mut DockState<Pane>, area: Rect, side: Side) -> Option<Stash> {
    let s = dock.main_surface();
    let (leaves, views) = side_leaves(s, area, side);
    if leaves.is_empty() {
        return None;
    }
    let around = leaves.iter().fold(Rect::NOTHING, |a, (_, r)| a.union(*r));
    let share = match side {
        Side::Bottom => around.height() / (views.height() + around.height()).max(1.0),
        _ => around.width() / area.width().max(1.0),
    };
    let gone: Vec<Pane> = leaves.iter().flat_map(|(n, _)| s[*n].tabs().unwrap_or_default().iter().copied()).collect();
    let stash = Stash {
        share,
        arrangement: arranged(s, NodeIndex::root(), &leaf_rects(s, area), &gone).map(|(place, _)| place),
        leaves: leaves
            .iter()
            .map(|(n, r)| StashLeaf {
                tabs: s[*n].tabs().map(<[Pane]>::to_vec).unwrap_or_default(),
                active: match &s[*n] {
                    Node::Leaf { active, .. } => active.0,
                    _ => 0,
                },
                size: if side == Side::Bottom { r.width() } else { r.height() },
            })
            .collect(),
    };
    for pane in stash.leaves.iter().flat_map(|l| l.tabs.iter()) {
        if let Some(loc) = dock.find_tab(pane) {
            dock.remove_tab(loc);
        }
    }
    Some(stash)
}

/// The panes an icon would bring to a side that has nothing, shown or hidden.
pub fn brings(dock: &DockState<Pane>, hidden: &Hidden, side: Side) -> Vec<Pane> {
    home_stash(dock, hidden, side).into_iter().flat_map(|s| s.leaves).flat_map(|l| l.tabs).collect()
}

/// The panes that belong to this side in the first arrangement and are neither on screen nor
/// hidden by another toggle. GRAPH comes only when the bottom is asked for (Ctrl+J), where there
/// is nothing else; showing the left side does not open it uninvited.
fn home_stash(dock: &DockState<Pane>, hidden: &Hidden, side: Side) -> Option<Stash> {
    let free: Vec<Pane> = Pane::PANELS.iter().copied().filter(|p| if *p == Pane::Graph { side == Side::Bottom } else { p.home() == Some(side) }).filter(|p| !has(dock, *p) && !hidden.panes().any(|h| h == *p)).collect();
    if free.is_empty() {
        return None;
    }
    let leaf = |tabs: Vec<Pane>, size: f32| StashLeaf { tabs, active: 0, size };
    Some(match side {
        Side::Left => Stash { share: 0.19, leaves: vec![leaf(free, 1.0)], arrangement: None },
        Side::Bottom => Stash { share: 0.28, leaves: vec![leaf(free, 1.0)], arrangement: None },
        Side::Right => {
            // Editing tabs on top; the others share one place below them.
            let (labels, rest): (Vec<Pane>, Vec<Pane>) = free.into_iter().partition(|p| matches!(p, Pane::Labeling | Pane::EditTools));
            Stash { share: 0.25, leaves: [(labels, 0.6), (rest, 0.4)].into_iter().filter(|(tabs, _)| !tabs.is_empty()).map(|(tabs, size)| leaf(tabs, size)).collect(), arrangement: None }
        }
    })
}

// ───────────────────────────── Tab look ─────────────────────────────

fn tab(bg: Color32, text: Color32) -> TabInteractionStyle {
    TabInteractionStyle { outline_color: Color32::TRANSPARENT, rounding: Rounding::ZERO, bg_fill: bg, text_color: text }
}

fn with_states(base: &TabStyle, shown: TabInteractionStyle, shown_unfocused: TabInteractionStyle, other: TabInteractionStyle, hovered: TabInteractionStyle) -> TabStyle {
    let mut t = base.clone();
    t.focused = shown.clone();
    t.focused_with_kb_focus = shown;
    t.active = shown_unfocused.clone();
    t.active_with_kb_focus = shown_unfocused;
    t.inactive = other.clone();
    t.inactive_with_kb_focus = other;
    t.hovered = hovered;
    t.hline_below_active_tab_name = false;
    t
}

/// File tab of a 3D view. No tab box (draft 4): every tab on the row color; `on_tab_button`
/// adds the underline and dividers. `chosen` = the app's active view: its shown tab has white
/// text whichever pane has the keyboard; the other views' tabs are dim.
pub fn view_tab_style(base: &TabStyle, chosen: bool) -> TabStyle {
    let shown = tab(theme::TAB_BAR_BG, if chosen { theme::TAB_TEXT_ACTIVE } else { theme::TAB_TEXT_DIM });
    with_states(base, shown.clone(), shown, tab(theme::TAB_BAR_BG, theme::TAB_TEXT_DIM), tab(theme::TAB_BAR_BG, theme::TEXT))
}

/// Title of a side / bottom pane: plain text on the tab row, no tab shape; the shown title is
/// white with an underline (`paint_pane_title_edge`).
pub fn panel_tab_style(base: &TabStyle) -> TabStyle {
    let shown = tab(theme::TAB_BAR_BG, theme::TAB_TEXT_ACTIVE);
    with_states(base, shown.clone(), shown, tab(theme::TAB_BAR_BG, theme::TAB_TEXT_DIM), tab(theme::TAB_BAR_BG, theme::TEXT))
}

/// The tab shown in each place (leaf) of every surface, floating windows included.
pub fn shown_tabs(dock: &DockState<Pane>) -> Vec<Pane> {
    active_panes(dock).collect()
}

#[cfg(any(windows, test))]
pub(crate) fn visible_view_count(dock: &DockState<Pane>) -> usize {
    active_panes(dock).filter(|pane| matches!(pane, Pane::View(_))).count()
}

fn active_panes(dock: &DockState<Pane>) -> impl Iterator<Item = Pane> + '_ {
    dock.iter_surfaces()
        .filter_map(|s| s.node_tree())
        .flat_map(|t| t.iter())
        .filter_map(|n| match n {
            Node::Leaf { tabs, active, .. } => tabs.get(active.0).copied(),
            _ => None,
        })
}

/// Underline under a shown tab, `lift` points above the tab's bottom edge.
pub(crate) fn paint_underline(painter: &egui::Painter, r: Rect, lift: f32) {
    let bottom = r.bottom() - lift;
    painter.rect_filled(Rect::from_min_max(pos2(r.left(), bottom - theme::TAB_UNDERLINE_W), pos2(r.right(), bottom)), 0.0, theme::TAB_UNDERLINE);
}

/// Grey 1 pt line along the bottom of a tab row, whose lower edge is `bottom`.
pub(crate) fn paint_row_line(painter: &egui::Painter, x: egui::Rangef, bottom: f32) {
    painter.hline(x, bottom - 0.5, Stroke::new(1.0_f32, theme::TAB_LINE));
}

/// Grey 1 pt line at the right edge of a tab, `height` points high in its middle.
pub(crate) fn paint_tab_divider(painter: &egui::Painter, tab: Rect, height: f32) {
    let half = height / 2.0;
    painter.vline(tab.right() - 0.5, (tab.center().y - half)..=(tab.center().y + half), Stroke::new(1.0_f32, theme::TAB_LINE));
}

/// egui_dock paints every tab's × in one color (`close_tab_color`); a shown tab's is white.
fn paint_close_bright(painter: &egui::Painter, r: Rect) {
    let center = pos2(r.right() - TAB_CLOSE_W.min(TAB_H) / 2.0, r.center().y);
    // Two-point paths, not line segments: scene tests count white 1 pt segments as the laid-over
    // file's sticks, and these marks are not sticks. Same look.
    let stroke = Stroke::new(1.0_f32, theme::TAB_TEXT_ACTIVE);
    for line in theme::cross(center, TAB_CLOSE_X / 2.0, true) {
        painter.add(egui::Shape::line(line.to_vec(), stroke));
    }
}

/// Pane title edge (draft 4): underline on the row's bottom edge under the shown title, no
/// dividers. `r` = the tab as egui_dock drew it.
pub fn paint_pane_title_edge(painter: &egui::Painter, r: Rect, shown: bool, closeable: bool) {
    if shown {
        paint_underline(painter, r, 0.0);
        if closeable { paint_close_bright(painter, r); }
    }
}

/// File tab edge (draft 4): bottom line, divider at the right edge, and on the shown tab an
/// underline 1 pt above the bottom line (clear of the active view's blue edge below the row).
pub fn paint_file_tab_edge(painter: &egui::Painter, r: Rect, shown: bool, closeable: bool) {
    paint_row_line(painter, r.x_range(), r.bottom());
    paint_tab_divider(painter, r, theme::FILE_TAB_DIVIDER_H);
    if shown {
        paint_underline(painter, r, 1.0);
        if closeable { paint_close_bright(painter, r); }
    }
}

/// Bottom line of a file tab row past its last tab, painted from the 3D body below (`body` =
/// the view's place under the row).
pub fn paint_file_row_line(painter: &egui::Painter, body: Rect) {
    paint_row_line(painter, body.x_range(), body.top());
}

/// Width of egui_dock's close-button square at the right end of a tab
/// (`Style::TAB_CLOSE_BUTTON_SIZE`, crate-private in egui_dock 0.14) and the size of its ✕.
const TAB_CLOSE_W: f32 = 24.0;
const TAB_CLOSE_X: f32 = 9.0;

/// The tab of a 3D view that is alone in its place, as egui_dock put it this frame. Such a
/// view has no tab row: the 3D is drawn over it and the tab is painted as a name tag on this
/// spot. The real tab underneath still takes the drag, ✕ and click.
#[derive(Clone, Debug)]
pub struct ViewTag {
    pub rect: Rect,
    pub label: String,
    pub hovered: bool,
    pub dragged: bool,
}

/// A number that changes when the pane layout a person sees changes (v0.16.0 undo,
/// `app/history/undo.rs`): which panes are where, the tab shown in each place, the split shares and
/// where floating pane windows are. Not the focus, tab-bar scroll or the rects egui_dock works
/// out every frame (those change with the window size). No allocation, so it can run every frame.
pub fn shape(dock: &DockState<Pane>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let tree = |t: &Tree<Pane>, h: &mut std::collections::hash_map::DefaultHasher| {
        // egui_dock may retain unused trailing slots after rebuilding a split. Those slots
        // do not change the visible tree and must not manufacture a new undo action.
        let used = t.iter().enumerate().filter(|(_, n)| !matches!(n, Node::Empty)).map(|(i, _)| i + 1).last().unwrap_or(0);
        for (index, n) in t.iter().take(used).enumerate() {
            match n {
                Node::Empty => 0u8.hash(h),
                Node::Leaf { tabs, active, .. } => {
                    1u8.hash(h);
                    tabs.hash(h);
                    active.0.hash(h);
                }
                Node::Vertical { fraction, .. } => {
                    2u8.hash(h);
                    // The strip has a fixed height. Its fraction changes on a window resize,
                    // which must not create an undo action.
                    let left = NodeIndex(index).left();
                    let fixed_strip = left.0 < t.len() && t[left].tabs().is_some_and(|tabs| tabs.contains(&Pane::LayoutTabs));
                    if !fixed_strip { fraction.to_bits().hash(h); }
                }
                Node::Horizontal { fraction, .. } => {
                    3u8.hash(h);
                    fraction.to_bits().hash(h);
                }
            }
        }
    };
    for s in dock.iter_surfaces() {
        match s {
            egui_dock::Surface::Empty => 0u8.hash(&mut h),
            egui_dock::Surface::Main(t) => {
                1u8.hash(&mut h);
                tree(t, &mut h);
            }
            egui_dock::Surface::Window(t, w) => {
                2u8.hash(&mut h);
                let r = w.rect();
                for v in [r.min.x, r.min.y, r.max.x, r.max.y] {
                    v.to_bits().hash(&mut h);
                }
                tree(t, &mut h);
            }
        }
    }
    h.finish()
}

/// After a layout was put back (undo): floating pane windows go back to where they were
/// (egui keeps a window's place in its own memory, so it is set again explicitly).
pub fn place_windows(dock: &mut DockState<Pane>) {
    for s in dock.iter_surfaces_mut() {
        if let egui_dock::Surface::Window(_, w) = s {
            let r = w.rect();
            if r.is_finite() && r.is_positive() {
                w.set_position(r.min);
                w.set_size(r.size());
            }
        }
    }
}

/// 3D views alone in their place in the main window (no other pane tabbed with them): these
/// get a name tag instead of a tab row.
pub fn lone_views(dock: &DockState<Pane>) -> Vec<u8> {
    dock.main_surface()
        .iter()
        .filter_map(|node| match node.tabs() {
            Some([Pane::View(k)]) => Some(*k),
            _ => None,
        })
        .collect()
}

/// Paint a view's name tag over its 3D: dark, or blue on the chosen view when there are
/// several. The name and ✕ sit where egui_dock has them, so the tag works like the tab.
pub fn paint_view_tag(ui: &egui::Ui, painter: &egui::Painter, tag: &ViewTag, chosen: bool, closeable: bool) {
    let r = tag.rect;
    let close_w = if closeable { TAB_CLOSE_W.min(TAB_H) } else { 0.0 };
    let fill = if chosen {
        theme::ACTIVE_VIEW
    } else if tag.hovered {
        Color32::from_black_alpha(210)
    } else {
        Color32::from_black_alpha(160)
    };
    painter.rect_filled(r.shrink2(egui::vec2(2.0, 4.0)), 4.0, fill);
    let text_rect = Rect::from_min_max(r.min, pos2(r.right() - close_w, r.bottom()));
    let color = if chosen { theme::TAB_TEXT_ACTIVE } else { theme::TEXT };
    painter.text(text_rect.center(), egui::Align2::CENTER_CENTER, &tag.label, egui::TextStyle::Button.resolve(ui.style()), color);
    if closeable {
        let c = Rect::from_center_size(pos2((text_rect.right() + r.right()) / 2.0, r.center().y), egui::Vec2::splat(close_w));
        let hot = ui.ctx().pointer_hover_pos().is_some_and(|p| c.contains(p));
        if hot {
            painter.rect_filled(c.shrink(4.0), 3.0, Color32::from_white_alpha(28));
        }
        let color = if hot || chosen { theme::TAB_TEXT_ACTIVE } else { theme::TAB_TEXT_DIM };
        theme::paint_cross(painter, c.center(), TAB_CLOSE_X / 2.0, true, Stroke::new(1.0_f32, color));
    }
}

pub fn paint_view_pick(painter: &egui::Painter, tag: Rect, order: usize) {
    let blue = theme::ACTIVE_VIEW;
    painter.rect_stroke(tag.shrink(1.0), 4.0, Stroke::new(1.5, blue));
    let label = if order == 1 { "1 Base".to_owned() } else { order.to_string() };
    let font = egui::FontId::proportional(11.0);
    let text = painter.layout_no_wrap(label, font, theme::TAB_TEXT_ACTIVE);
    let pad = egui::vec2(5.0, 2.0);
    let badge = Rect::from_min_size(egui::pos2(tag.left() + 3.0, tag.bottom() - 2.0), text.size() + 2.0 * pad);
    painter.rect_filled(badge, 3.0, blue);
    painter.galley(badge.min + pad, text, theme::TAB_TEXT_ACTIVE);
}

/// Where a file dropped on a 3D view goes, from the pointer's place in the view (the same
/// split as egui_dock's drop preview for tabs): the middle half = into that view, else the
/// side whose edge is nearest along the diagonals (VS Code editor drop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Center,
    Left,
    Right,
    Above,
    Below,
}

pub fn drop_zone(rect: Rect, p: Pos2) -> DropZone {
    let a = egui::vec2((p.x - rect.left()) / rect.width().max(1.0) - 0.5, (p.y - rect.top()) / rect.height().max(1.0) - 0.5);
    if a.x.abs() < 0.25 && a.y.abs() < 0.25 {
        return DropZone::Center;
    }
    match (a.x - a.y > 0.0, -a.x - a.y > 0.0) {
        (true, true) => DropZone::Above,
        (false, true) => DropZone::Left,
        (true, false) => DropZone::Right,
        (false, false) => DropZone::Below,
    }
}

/// The part of a view's place a dropped file would fill (shown while dragging).
pub fn drop_preview(rect: Rect, zone: DropZone) -> Rect {
    let c = rect.center();
    match zone {
        DropZone::Center => rect,
        DropZone::Left => Rect::from_min_max(rect.min, pos2(c.x, rect.bottom())),
        DropZone::Right => Rect::from_min_max(pos2(c.x, rect.top()), rect.max),
        DropZone::Above => Rect::from_min_max(rect.min, pos2(rect.right(), c.y)),
        DropZone::Below => Rect::from_min_max(pos2(rect.left(), c.y), rect.max),
    }
}

/// Put 3D view `slot` beside view `target`, in half of its place on the `zone` side. The new
/// view gets the focus. False (nothing changed) for `Center`, a missing target or a slot
/// already shown.
pub fn add_view_at(dock: &mut DockState<Pane>, slot: u8, target: u8, zone: DropZone) -> bool {
    if dock.find_tab(&Pane::View(slot)).is_some() {
        return false;
    }
    let Some((node, _)) = dock.main_surface().find_tab(&Pane::View(target)) else { return false };
    let s = dock.main_surface_mut();
    let new = vec![Pane::View(slot)];
    let [_, added] = match zone {
        DropZone::Left => s.split_left(node, 0.5, new),
        DropZone::Right => s.split_right(node, 0.5, new),
        DropZone::Above => s.split_above(node, 0.5, new),
        DropZone::Below => s.split_below(node, 0.5, new),
        DropZone::Center => return false,
    };
    s.set_focused_node(added);
    true
}

/// One edge drop: incoming views share that half evenly, perpendicular to the edge.
pub fn add_views_at(dock: &mut DockState<Pane>, slots: &[u8], target: u8, zone: DropZone) -> bool {
    let Some(&first) = slots.first() else { return false };
    if zone == DropZone::Center || slots.len() + views(dock).len() > MAX_VIEWS
        || slots.iter().enumerate().any(|(i, k)| usize::from(*k) >= MAX_VIEWS
            || slots[..i].contains(k) || dock.find_tab(&Pane::View(*k)).is_some()) { return false; }
    if !add_view_at(dock, first, target, zone) { return false; }
    let mut last = first;
    for (i, &slot) in slots.iter().enumerate().skip(1) {
        let (node, _) = dock.main_surface().find_tab(&Pane::View(last)).expect("just added view");
        let fraction = 1.0 / (slots.len() - i + 1) as f32;
        let tree = dock.main_surface_mut();
        let [_, added] = if matches!(zone, DropZone::Left | DropZone::Right) {
            tree.split_below(node, fraction, vec![Pane::View(slot)])
        } else {
            tree.split_right(node, fraction, vec![Pane::View(slot)])
        };
        tree.set_focused_node(added);
        last = slot;
    }
    true
}

/// Dock colors (VS Code Dark+ tab row, thin pane borders that turn blue while dragged).
/// A dragged tab lands where it is let go, shown as a blue area (VS Code): a side of a
/// place = beside it, its middle = tabbed with it (egui_dock's default needs its small drop
/// buttons in the middle).
pub fn style(egui_style: &egui::Style) -> Style {
    let mut s = Style::from_egui(egui_style);
    s.main_surface_border_stroke = Stroke::NONE;
    s.tab_bar.bg_fill = theme::TAB_BAR_BG;
    s.tab_bar.height = TAB_H;
    s.tab_bar.hline_color = theme::TAB_BAR_BG;
    s.tab_bar.rounding = Rounding::ZERO;
    s.tab = panel_tab_style(&s.tab);
    s.tab.tab_body.stroke = Stroke::NONE;
    s.tab.tab_body.rounding = Rounding::ZERO;
    s.buttons.close_tab_color = theme::TAB_CLOSE_DIM;
    s.buttons.close_tab_active_color = theme::TAB_TEXT_ACTIVE;
    s.separator.color_idle = theme::GRAPH_SEP;
    s.separator.color_hovered = theme::ACTIVE_VIEW;
    s.separator.color_dragged = theme::ACTIVE_VIEW;
    s.overlay.overlay_type = OverlayType::HighlightedAreas;
    s.overlay.selection_color = theme::DROP_FILL;
    s
}

/// GRAPH in its place of older versions: below the 3D views (layout tests).
#[cfg(test)]
pub(crate) fn graph_below(dock: &mut DockState<Pane>) {
    hide(dock, Pane::Graph);
    let top = views_root(dock.main_surface());
    dock.main_surface_mut().split_below(top, 0.72, vec![Pane::Graph]);
}

/// Where the 3D views are, as rectangles inside `area` (layout tests).
#[cfg(test)]
pub(crate) fn view_rects(dock: &DockState<Pane>, area: Rect) -> Vec<(u8, Rect)> {
    let s = dock.main_surface();
    let mut out: Vec<(u8, Rect)> = leaf_rects(s, area)
        .into_iter()
        .filter_map(|(n, r)| {
            s[n].tabs()?.iter().find_map(|t| match t {
                Pane::View(k) => Some((*k, r)),
                _ => None,
            })
        })
        .collect();
    out.sort_by_key(|(k, _)| *k);
    out
}

#[cfg(test)]
pub(crate) fn v6_layout() -> DockState<Pane> {
    let mut dock = DockState::new(vec![Pane::View(0)]);
    let tree = dock.main_surface_mut();
    let [view, _] = tree.split_left(NodeIndex::root(), graph_home::START_LEFT, vec![Pane::Explorer, Pane::Graph]);
    let [view, right] = tree.split_right(view, 0.70, vec![Pane::Labeling, Pane::EditTools]);
    tree.split_below(right, 0.87, vec![Pane::Selected]);
    tree.set_focused_node(view);
    dock.translations = translations();
    dock
}

#[cfg(test)]
mod tests;
