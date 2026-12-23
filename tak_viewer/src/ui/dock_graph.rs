//! Where GRAPH opens first: beside EXPLORER. Afterwards where it was closed (`dock_places.rs`). How
//! wide its column gets, and when it is in front (the graph floating over the 3D waits meanwhile).
use super::places::{put_back, PanelPlace};
use super::*;

/// Left column of a new arrangement, as a share of the window. As wide as before v5 (0.19), but
/// not the same number: a column with this share was made by v5 and never resized, so the first
/// look at GRAPH may widen it. A column from older settings or sized by hand never matches.
pub const START_LEFT: f32 = 0.1899;
/// The left column gets at least this wide when GRAPH opens in it.
const GRAPH_W: f32 = 480.0;
/// The 3D views keep this much when the column gets wider.
const VIEWS_W: f32 = 320.0;

/// GRAPH is the shown tab of its place.
pub fn graph_in_front(dock: &DockState<Pane>) -> bool {
    dock.find_tab(&Pane::Graph).is_some_and(|(surface, node, tab)| matches!(&dock[surface][node], Node::Leaf { active, .. } if *active == tab))
}

/// Another tab of GRAPH's place comes to the front, EXPLORER if it is there. False = GRAPH is
/// alone in its place.
pub fn put_graph_behind(dock: &mut DockState<Pane>) -> bool {
    let Some((surface, node, tab)) = dock.find_tab(&Pane::Graph) else { return false };
    let Node::Leaf { tabs, active, .. } = &mut dock[surface][node] else { return false };
    if tabs.len() < 2 { return false; }
    if *active == tab {
        let next = if tab.0 == 0 { 1 } else { tab.0 - 1 };
        *active = TabIndex(tabs.iter().position(|p| *p == Pane::Explorer).unwrap_or(next));
    }
    true
}

/// Bring GRAPH to the front: where it is, else in `place`, else beside EXPLORER.
pub fn show_graph(dock: &mut DockState<Pane>, place: Option<&PanelPlace>, area: Rect) {
    if let Some(at) = dock.find_tab(&Pane::Graph) {
        dock.set_active_tab(at);
        widen_first_look(dock, place, area);
        return;
    }
    match place {
        Some(place) if *place != PanelPlace::BesideExplorer => {
            put_back(dock, Pane::Graph, place, area);
            widen_reopened(dock, place, area);
        }
        _ => {
            let tree = dock.main_surface_mut();
            if let Some(node) = panel_node(tree, Pane::Explorer) {
                add_tab(&mut tree[node]);
                widen_column(dock, area, GRAPH_W);
            } else {
                // Only the 3D views give room for the new column.
                let (all, views) = (area.width().max(1.0), views_rect(tree, area).width());
                let width = GRAPH_W.min((views - VIEWS_W).max(views * 0.4));
                tree.split_left(NodeIndex::root(), width / all, vec![Pane::Graph]);
                resize(tree, NodeIndex::root().right(), all, all - width);
            }
        }
    }
}

/// GRAPH is back on the left: as wide as it was. A start column nobody opened it in had no width for it.
pub(super) fn widen_reopened(dock: &mut DockState<Pane>, place: &PanelPlace, area: Rect) {
    if let PanelPlace::Docked { side: Side::Left, share, .. } = place {
        let was = share * area.width();
        let untouched = (share - START_LEFT).abs() < 1e-4;
        widen_column(dock, area, if untouched { GRAPH_W } else { was.min(GRAPH_W) });
    }
}

/// EXPLORER comes back as the first tab of a left column that GRAPH has. False = no such column.
pub(super) fn explorer_beside_graph(dock: &mut DockState<Pane>) -> bool {
    let tree = dock.main_surface_mut();
    let Some(node) = panel_node(tree, Pane::Graph) else { return false };
    if !side_leaves(tree, NOMINAL_AREA, Side::Left).0.iter().any(|(n, _)| *n == node) { return false; }
    let Node::Leaf { tabs, active, .. } = &mut tree[node] else { return false };
    tabs.insert(0, Pane::Explorer);
    *active = TabIndex(0);
    true
}

/// GRAPH came to the front beside EXPLORER for the first time, in a start column that was never
/// resized or in a tab the update made: room for it.
pub fn widen_first_look(dock: &mut DockState<Pane>, place: Option<&PanelPlace>, area: Rect) {
    let tree = dock.main_surface();
    let beside = panel_node(tree, Pane::Graph).filter(|n| tree[*n].tabs().is_some_and(|t| t.contains(&Pane::Explorer)));
    let start = beside.and_then(|n| column_split(tree, n))
        .is_some_and(|split| matches!(&tree[split], Node::Horizontal { fraction, .. } if *fraction == START_LEFT));
    let first = start || (beside.is_some() && place == Some(&PanelPlace::BesideExplorer));
    if first && graph_in_front(dock) { widen_column(dock, area, GRAPH_W); }
}

fn add_tab(node: &mut Node<Pane>) {
    if let Node::Leaf { tabs, active, .. } = node {
        tabs.push(Pane::Graph);
        *active = TabIndex(tabs.len() - 1);
    }
}

/// The place of a panel in the main window, unless it shares it with a 3D view.
pub(super) fn panel_node(tree: &Tree<Pane>, pane: Pane) -> Option<NodeIndex> {
    tree.find_tab(&pane).map(|(node, _)| node).filter(|n| !has_view(&tree[*n]))
}

/// The rectangle around all 3D views.
pub(super) fn views_rect(tree: &Tree<Pane>, area: Rect) -> Rect {
    leaf_rects(tree, area).into_iter().filter(|(n, _)| has_view(&tree[*n])).fold(Rect::NOTHING, |all, (_, r)| all.union(r))
}

fn holds_view(tree: &Tree<Pane>, at: NodeIndex) -> bool {
    match tree.iter().nth(at.0) {
        None | Some(Node::Empty) => false,
        Some(node @ Node::Leaf { .. }) => has_view(node),
        Some(_) => holds_view(tree, at.left()) || holds_view(tree, at.right()),
    }
}

/// The split with `node` in its left part and 3D views in its right part.
fn column_split(tree: &Tree<Pane>, node: NodeIndex) -> Option<NodeIndex> {
    let mut at = node;
    while let Some(up) = at.parent() {
        if at == up.left() && matches!(tree[up], Node::Horizontal { .. }) && holds_view(tree, up.right()) { return Some(up); }
        at = up;
    }
    None
}

fn width_of(tree: &Tree<Pane>, at: NodeIndex, window: f32) -> f32 {
    let Some(up) = at.parent() else { return window };
    let all = width_of(tree, up, window);
    match &tree[up] {
        Node::Horizontal { fraction, .. } if at == up.left() => all * fraction,
        Node::Horizontal { fraction, .. } => all * (1.0 - fraction),
        _ => all,
    }
}

/// Make GRAPH's left column at least `want` points wide. Only the 3D views give room; the other
/// panels keep their width. Never narrower, and nothing when GRAPH is not in a left column.
fn widen_column(dock: &mut DockState<Pane>, area: Rect, want: f32) {
    let tree = dock.main_surface_mut();
    let Some(node) = panel_node(tree, Pane::Graph) else { return };
    let Some(split) = column_split(tree, node) else { return };
    let all = width_of(tree, split, area.width());
    let now = width_of(tree, split.left(), area.width());
    // Columns side by side in there: their sizes are the user's.
    if (now - width_of(tree, node, area.width())).abs() > 1.0 { return; }
    let more = (want - now).min(views_rect(tree, area).width() - VIEWS_W);
    if more < 1.0 { return; }
    if let Node::Horizontal { fraction, .. } = &mut tree[split] { *fraction = (now + more) / all; }
    resize(tree, split.right(), all - now, all - now - more);
}

/// The part at `at` went from `old` to `new` points: panels beside 3D views keep their width.
fn resize(tree: &mut Tree<Pane>, at: NodeIndex, old: f32, new: f32) {
    let (left, right) = (at.left(), at.right());
    match tree.iter().nth(at.0) {
        Some(Node::Horizontal { fraction, .. }) => {
            let (a, b) = (old * fraction, old * (1.0 - fraction));
            let first = match (holds_view(tree, left), holds_view(tree, right)) {
                (true, false) => new - b,
                (false, true) => a,
                _ => new * fraction,
            };
            let first = first.clamp(new * 0.05, new * 0.95);
            if let Node::Horizontal { fraction, .. } = &mut tree[at] { *fraction = first / new; }
            resize(tree, left, a, first);
            resize(tree, right, b, new - first);
        }
        Some(Node::Vertical { .. }) => {
            resize(tree, left, old, new);
            resize(tree, right, old, new);
        }
        _ => {}
    }
}
