//! Where every closed panel opens again: the same split, size and tab order, in any order of closing
//! and opening. One rule for all panels, however they were closed. While a panel is away only the
//! 3D views take its room; the panels beside them keep their size.
use super::graph_home::{panel_node, show_graph, views_rect};
use super::sides::{show_side, Place};
use super::*;
use egui_dock::Split;

/// A panel window's edge, and the row with its fold and close buttons above the panels.
const WINDOW_EDGE: f32 = 6.0;
const WINDOW_ROW: f32 = 24.0;
/// A share this much off was changed by the user, not by rounding.
const MOVED: f32 = 1e-4;

/// Where a panel was when it was closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PanelPlace {
    /// In the main window. `whole` = its panels then, with those closed before; the panel goes back
    /// into it while the others still fit, else next to its old tabs or neighbours, else to that
    /// side of the window.
    Docked { side: Side, share: f32, whole: Place },
    /// In a window of its own (`mates` = the other tabs there, `rect` = its panels on screen).
    Window {
        mates: Vec<Pane>,
        rect: Rect,
        /// All panels of that window. Not in settings before v0.104.1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole: Option<Place>,
    },
    /// GRAPH, never opened: the update put its tab behind EXPLORER where Devices was a tab elsewhere.
    /// Its first look gets the width of a first opening.
    BesideExplorer,
    /// A tab in the place of a 3D view, `at` = which one.
    WithView { slot: u8, at: usize },
}

/// The remembered places, last closed last.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Places(Vec<(Pane, PanelPlace)>);

impl Places {
    pub fn get(&self, pane: Pane) -> Option<&PanelPlace> {
        self.0.iter().find(|(p, _)| *p == pane).map(|(_, place)| place)
    }

    pub fn set(&mut self, pane: Pane, place: PanelPlace) {
        self.take(pane);
        self.0.push((pane, place));
    }

    pub fn take(&mut self, pane: Pane) -> Option<PanelPlace> {
        let at = self.0.iter().position(|(p, _)| *p == pane)?;
        Some(self.0.remove(at).1)
    }

    /// Settings as read: nothing about panels that are open or gone from the app, nothing twice.
    pub fn clean(&mut self, dock: &DockState<Pane>, hidden: &Hidden) {
        let mut seen: Vec<Pane> = dock.iter_all_tabs().map(|(_, p)| *p).chain(hidden.panes()).collect();
        self.0.retain(|(pane, place)| {
            let ok = Pane::PANELS.contains(pane) && (!seen.contains(pane) || *place == PanelPlace::BesideExplorer);
            seen.push(*pane);
            ok
        });
        for (_, place) in &mut self.0 {
            let whole = match place {
                PanelPlace::Docked { whole, .. } => whole,
                PanelPlace::Window { whole: Some(whole), .. } => whole,
                _ => continue,
            };
            if let Some(kept) = whole.only(true, &|p| Pane::PANELS.contains(&p)) { *whole = kept; }
            whole.mend();
        }
    }

    /// Panels left the screen between `before` and `after` (button, ×, window, menu): remember their
    /// places, and give their room to the 3D views only.
    pub fn closed(&mut self, before: &DockState<Pane>, after: &mut DockState<Pane>, hidden: &mut Hidden, area: Rect) {
        let gone: Vec<Pane> = before.iter_all_tabs().map(|(_, p)| *p).filter(|p| Pane::PANELS.contains(p) && !has(after, *p)).collect();
        let main: Vec<Pane> = gone.iter().copied().filter(|p| panel_node(before.main_surface(), *p).is_some()).collect();
        for pane in &gone {
            // A tab nobody opened yet has no place of its own.
            if self.get(*pane) == Some(&PanelPlace::BesideExplorer) { continue; }
            let Some(mut place) = place_now(before, *pane, area) else { continue };
            if let PanelPlace::Window { whole: Some(whole), .. } = &mut place {
                let set: Vec<Pane> = whole.panes();
                if let Some(known) = self.known(whole, &set, false) { *whole = known; }
            }
            if let PanelPlace::Docked { whole, .. } = &mut place {
                let now = Arranged::of(before.main_surface(), hidden);
                *whole = self.known(&now.live, &now.open, true).unwrap_or(now.live);
            }
            self.set(*pane, place);
        }
        if main.is_empty() { return; }
        let now = Arranged::of(before.main_surface(), hidden);
        let mut whole = self.known(&now.live, &now.open, true).unwrap_or(now.live);
        let Some(rest) = whole.fold(&|p| now.open.contains(&p) && !main.contains(&p), [1.0; 2], [1.0; 2], None) else { return };
        let shown: Vec<Pane> = after.main_surface().tabs().copied().collect();
        if rest.fits(after.main_surface(), NodeIndex::root(), &|p| shown.contains(&p)) {
            rest.size(after.main_surface_mut(), NodeIndex::root(), &|p| shown.contains(&p));
        }
        if now.sides { hidden.whole = Some(rest); }
    }

    /// Bring a panel to the front: where it is, else where it was closed or hidden with its side,
    /// else (never closed) at its first place.
    pub fn open(&mut self, dock: &mut DockState<Pane>, hidden: &mut Hidden, pane: Pane, area: Rect) {
        let first_look = self.get(pane) == Some(&PanelPlace::BesideExplorer);
        let stashed = hidden.place_of(pane).filter(|_| !first_look);
        hidden.forget(pane);
        if let Some(at) = dock.find_tab(&pane) {
            dock.set_active_tab(at);
            if pane == Pane::Graph { graph_home::widen_first_look(dock, self.get(pane), area); }
        } else if let Some(place) = stashed {
            put_back(dock, pane, &place, area);
        } else if self.reopen(dock, hidden, pane) {
            if let Some(place) = self.get(pane).filter(|_| pane == Pane::Graph) { graph_home::widen_reopened(dock, place, area); }
        } else {
            match self.get(pane) {
                place if pane == Pane::Graph => show_graph(dock, place, area),
                Some(place) => put_back(dock, pane, place, area),
                None => show(dock, pane),
            }
        }
        self.take(pane);
    }

    /// Panels of `side` that its icon brings back to their own places: closed there, one by one.
    pub fn closed_on(&self, side: Side) -> Vec<Pane> {
        self.0.iter().rev().filter(|(_, place)| matches!(place, PanelPlace::Docked { side: at, .. } if *at == side)).map(|(p, _)| *p).collect()
    }

    /// Back into the newest remembered arrangement that the panels on screen still fit.
    fn reopen(&mut self, dock: &mut DockState<Pane>, hidden: &mut Hidden, pane: Pane) -> bool {
        match self.get(pane) {
            Some(PanelPlace::Docked { .. }) => {
                let now = Arranged::of(dock.main_surface(), hidden);
                let shown: Vec<Pane> = dock.main_surface().tabs().copied().collect();
                let Some(whole) = self.known_with(&now.live, &now.open, true, Some(pane)) else { return false };
                let all = put_in(whole, dock.main_surface_mut(), &shown, &now.open, pane);
                if all.is_some() && now.sides { hidden.whole = all.clone(); }
                all.is_some()
            }
            Some(PanelPlace::Window { mates, whole: Some(whole), .. }) => {
                let Some(surface) = window_of(dock, &[mates.clone(), whole.panes()].concat()) else { return false };
                let shown: Vec<Pane> = dock[surface].tabs().copied().collect();
                let Some(live) = Place::read(&dock[surface], NodeIndex::root()) else { return false };
                let Some(whole) = self.known_with(&live, &shown, false, Some(pane)) else { return false };
                put_in(whole, &mut dock[surface], &shown, &shown, pane).is_some()
            }
            _ => false,
        }
    }

    fn known(&self, live: &Place, open: &[Pane], main: bool) -> Option<Place> {
        self.known_with(live, open, main, None)
    }

    /// The newest remembered arrangement that `live` is a part of, with the sizes of now.
    fn known_with(&self, live: &Place, open: &[Pane], main: bool, pane: Option<Pane>) -> Option<Place> {
        self.0.iter().rev().find_map(|(_, place)| {
            let whole = match place {
                PanelPlace::Docked { whole, .. } if main => whole,
                PanelPlace::Window { whole: Some(whole), .. } if !main => whole,
                _ => return None,
            };
            let keep = |p: Pane| open.contains(&p);
            if pane.is_some_and(|p| !whole.holds(p)) || !whole.only(true, &keep)?.alike(live) { return None; }
            let mut whole = whole.clone();
            whole.fold(&keep, [1.0; 2], [1.0; 2], Some(live));
            Some(whole)
        })
    }
}

/// The main window's panels with those a side icon has hidden, as one arrangement.
struct Arranged {
    live: Place,
    open: Vec<Pane>,
    /// It has panels of hidden sides.
    sides: bool,
}

impl Arranged {
    fn of(tree: &Tree<Pane>, hidden: &Hidden) -> Arranged {
        let shown: Vec<Pane> = tree.tabs().copied().collect();
        let away: Vec<Pane> = hidden.panes().collect();
        let on = |p: Pane| shown.contains(&p);
        let with_sides = hidden.whole.as_ref()
            .filter(|w| !away.is_empty() && away.iter().all(|p| w.holds(*p)) && w.fits(tree, NodeIndex::root(), &on))
            .and_then(|w| {
                let mut w = w.clone();
                w.follow(tree, NodeIndex::root(), &on);
                w.only(true, &|p| on(p) || away.contains(&p))
            });
        match with_sides {
            Some(live) => Arranged { live, open: shown.iter().chain(&away).copied().collect(), sides: true },
            None => Arranged { live: Place::read(tree, NodeIndex::root()).unwrap_or(Place::Editor), open: shown, sides: false },
        }
    }
}

/// Put `pane` into `tree` at its split of `whole`. `open` = the panels with a size, shown or hidden
/// with a side. Gives the arrangement of all open panels; None = it does not fit.
fn put_in(mut whole: Place, tree: &mut Tree<Pane>, shown: &[Pane], open: &[Pane], pane: Pane) -> Option<Place> {
    let root = NodeIndex::root();
    let on = |p: Pane| shown.contains(&p);
    if !whole.fits(tree, root, &on) { return None; }
    whole.insert(tree, root, &on, &|p| p == pane);
    let all = whole.fold(&|p| p == pane || open.contains(&p), [1.0; 2], [1.0; 2], None)?;
    all.size(tree, root, &|p| p == pane || on(p));
    let at = tree.find_tab(&pane)?;
    tree.set_active_tab(at.0, at.1);
    Some(all)
}

/// The place of a panel now. None = not on screen.
pub fn place_now(dock: &DockState<Pane>, pane: Pane, area: Rect) -> Option<PanelPlace> {
    let (surface, node, tab) = dock.find_tab(&pane)?;
    if surface != SurfaceIndex::main() {
        // egui_dock 0.14 never fills in `WindowState::rect`: the panels as drawn say where it is.
        let drawn = |node: &Node<Pane>| node.rect().filter(|r| node.is_leaf() && r.is_finite() && r.is_positive());
        let rect = dock[surface].iter().filter_map(drawn).fold(Rect::NOTHING, |all, r| all.union(r));
        let mates = dock[surface][node].tabs()?.iter().copied().filter(|p| *p != pane).collect();
        let whole = Place::read(&dock[surface], NodeIndex::root());
        return (rect.is_finite() && rect.is_positive()).then_some(PanelPlace::Window { mates, rect, whole });
    }
    let tree = dock.main_surface();
    if has_view(&tree[node]) {
        let slot = tree[node].tabs()?.iter().find_map(|p| match p { Pane::View(k) => Some(*k), _ => None }).unwrap_or(0);
        return Some(PanelPlace::WithView { slot, at: tab.0 });
    }
    let whole = Place::read(tree, NodeIndex::root()).filter(|w| w.holds(pane))?;
    let views = views_rect(tree, area);
    let rect = leaf_rects(tree, area).into_iter().find(|(n, _)| *n == node)?.1;
    let side = side_of(rect.center(), views).unwrap_or(Side::Bottom);
    let share = match side {
        Side::Bottom => rect.height() / (views.height() + rect.height()).max(1.0),
        _ => rect.width() / area.width().max(1.0),
    };
    Some(PanelPlace::Docked { side, share, whole })
}

/// A closed panel back in `place`, or as near to it as the panels of now allow.
pub(super) fn put_back(dock: &mut DockState<Pane>, pane: Pane, place: &PanelPlace, area: Rect) {
    match place {
        PanelPlace::Window { mates, rect, whole } => {
            let there = whole.as_ref().map(Place::panes).unwrap_or_default();
            if let Some(surface) = window_of(dock, &[mates.clone(), there].concat()) {
                let node = mates.iter().find_map(|p| dock[surface].find_tab(p)).or_else(|| {
                    let any = *dock[surface].tabs().next()?;
                    dock[surface].find_tab(&any)
                });
                if let Some((node, _)) = node { add_tab(&mut dock[surface][node], pane, mates); }
            } else if rect.is_finite() && rect.is_positive() {
                let window = dock.add_window(vec![pane]);
                if let Some(state) = dock.get_window_state_mut(window) {
                    state.set_position(rect.min - egui::vec2(WINDOW_EDGE, WINDOW_EDGE + WINDOW_ROW))
                        .set_size(rect.size() + egui::vec2(0.0, WINDOW_ROW));
                }
            }
        }
        PanelPlace::Docked { side, share, whole } => {
            let on_screen: Vec<Pane> = dock.main_surface().tabs().copied().collect();
            let shown = |p: Pane| on_screen.contains(&p);
            let tree = dock.main_surface_mut();
            if whole.holds(pane) && whole.fits(tree, NodeIndex::root(), &shown) {
                whole.insert(tree, NodeIndex::root(), &shown, &|p| p == pane);
            } else if let Some(node) = whole.mates(pane).iter().find_map(|p| panel_node(tree, *p)) {
                add_tab(&mut tree[node], pane, &whole.tabs_with(pane));
            } else if !beside_neighbours(tree, whole, pane, area) {
                let leaves = vec![StashLeaf { tabs: vec![pane], active: 0, size: 1.0 }];
                show_side(dock, &Stash { share: *share, leaves, arrangement: None }, *side);
            }
        }
        PanelPlace::WithView { slot, at } => {
            let tree = dock.main_surface_mut();
            let node = tree.find_tab(&Pane::View(*slot)).map(|(n, _)| n)
                .or_else(|| tree.iter().position(has_view).map(NodeIndex));
            if let Some(node) = node {
                let at = (*at).min(tree[node].tabs_count());
                tree[node].insert_tab(TabIndex(at), pane);
            }
        }
        PanelPlace::BesideExplorer => {}
    }
    if !has(dock, pane) { show(dock, pane); }
    if let Some(at) = dock.find_tab(&pane) { dock.set_active_tab(at); }
}

/// The panel window that has one of these.
fn window_of(dock: &DockState<Pane>, panes: &[Pane]) -> Option<SurfaceIndex> {
    panes.iter().find_map(|p| dock.find_tab(p)).map(|(surface, ..)| surface).filter(|s| !s.is_main())
}

/// One more tab in front, before the first tab that came after it in `order`.
fn add_tab(node: &mut Node<Pane>, pane: Pane, order: &[Pane]) {
    if let Node::Leaf { tabs, active, .. } = node {
        let after = order.iter().position(|p| *p == pane).map(|k| &order[k + 1..]).unwrap_or_default();
        let at = tabs.iter().position(|p| after.contains(p)).unwrap_or(tabs.len());
        tabs.insert(at, pane);
        *active = TabIndex(at);
    }
}

/// Split the part of the window that still has the panel's old neighbours, nearest ones first.
/// A part that got other old panels among them is not that neighbourhood any more.
fn beside_neighbours(tree: &mut Tree<Pane>, whole: &Place, pane: Pane, area: Rect) -> bool {
    let mut ways = Vec::new();
    whole.neighbours(pane, &mut ways);
    let known = whole.panes();
    let rects = leaf_rects(tree, area);
    let first_editor_only = whole.editors() == 1;
    for (part, split, fraction) in ways {
        // The tab row is the first editor part; the 3D views are the others, or the same one.
        let strip = part.has_first_editor(whole);
        let views = part.editors() > usize::from(strip) || (strip && first_editor_only);
        if strip && !views { continue; }
        let near = part.panes();
        let wanted = |node: &Node<Pane>| node.tabs().is_some_and(|tabs| tabs.iter().any(|p|
            near.contains(p) || (views && matches!(p, Pane::View(_) | Pane::Empty)) || (strip && *p == Pane::LayoutTabs)));
        let leaves: Vec<NodeIndex> = rects.iter().map(|(n, _)| *n).filter(|n| wanted(&tree[*n])).collect();
        let Some(mut top) = leaves.first().copied() else { continue };
        let under = |mut leaf: NodeIndex, top: NodeIndex| loop {
            if leaf == top { return true; }
            match leaf.parent() { Some(up) => leaf = up, None => return false }
        };
        while !leaves.iter().all(|leaf| under(*leaf, top)) {
            let Some(up) = top.parent() else { break };
            top = up;
        }
        let strangers = rects.iter().filter(|(n, _)| under(*n, top) && !leaves.contains(n))
            .any(|(n, _)| tree[*n].tabs().is_some_and(|tabs| tabs.iter().any(|p| known.contains(p))));
        if strangers { continue; }
        tree.split(top, split, fraction.clamp(0.05, 0.95), Node::leaf_with(vec![pane]));
        return true;
    }
    false
}

impl Hidden {
    /// Where a side icon took this panel from.
    pub fn place_of(&self, pane: Pane) -> Option<PanelPlace> {
        [(Side::Left, &self.left), (Side::Bottom, &self.bottom), (Side::Right, &self.right)].into_iter().find_map(|(side, stash)| {
            let stash = stash.as_ref().filter(|s| s.leaves.iter().any(|l| l.tabs.contains(&pane)))?;
            let whole = self.whole.clone().filter(|w| w.holds(pane)).or_else(|| stash.place(side))?;
            Some(PanelPlace::Docked { side, share: stash.share, whole })
        })
    }
}

impl Place {
    pub(super) fn panes(&self) -> Vec<Pane> {
        match self {
            Place::Editor => Vec::new(),
            Place::Tabs { tabs, .. } => tabs.clone(),
            Place::Split { parts, .. } => [parts.0.panes(), parts.1.panes()].concat(),
        }
    }

    /// The tabs of this panel's place, itself among them.
    fn tabs_with(&self, pane: Pane) -> Vec<Pane> {
        match self {
            Place::Tabs { tabs, .. } if tabs.contains(&pane) => tabs.clone(),
            Place::Split { parts, .. } => [parts.0.tabs_with(pane), parts.1.tabs_with(pane)].concat(),
            _ => Vec::new(),
        }
    }

    /// Shares as read from the settings file, made usable.
    fn mend(&mut self) {
        if let Place::Split { fraction, parts, .. } = self {
            *fraction = if fraction.is_finite() { fraction.clamp(0.001, 0.999) } else { 0.5 };
            parts.0.mend();
            parts.1.mend();
        }
    }

    fn editors(&self) -> usize {
        match self {
            Place::Editor => 1,
            Place::Tabs { .. } => 0,
            Place::Split { parts, .. } => parts.0.editors() + parts.1.editors(),
        }
    }

    fn has_first_editor(&self, whole: &Place) -> bool {
        fn first(place: &Place) -> Option<&Place> {
            match place {
                Place::Editor => Some(place),
                Place::Tabs { .. } => None,
                Place::Split { parts, .. } => first(&parts.0).or_else(|| first(&parts.1)),
            }
        }
        first(self).zip(first(whole)).is_some_and(|(a, b)| std::ptr::eq(a, b))
    }

    /// What stood on the other side of each split around `pane`, from the inside out.
    fn neighbours<'a>(&'a self, pane: Pane, out: &mut Vec<(&'a Place, Split, f32)>) {
        let Place::Split { across, fraction, parts } = self else { return };
        let (own, other, split) = match (parts.0.holds(pane), *across) {
            (true, true) => (&parts.0, &parts.1, Split::Left),
            (true, false) => (&parts.0, &parts.1, Split::Above),
            (false, true) => (&parts.1, &parts.0, Split::Right),
            (false, false) => (&parts.1, &parts.0, Split::Below),
        };
        if !own.holds(pane) { return; }
        own.neighbours(pane, out);
        out.push((other, split, *fraction));
    }

    /// The same splits and tabs, whatever their sizes and front tabs.
    fn alike(&self, other: &Place) -> bool {
        match (self.plain(), other.plain()) {
            (Place::Editor, Place::Editor) => true,
            (Place::Tabs { tabs: a, .. }, Place::Tabs { tabs: b, .. }) => a == b,
            (Place::Split { across: a, parts: p, .. }, Place::Split { across: b, parts: q, .. }) => a == b && p.0.alike(&q.0) && p.1.alike(&q.1),
            _ => false,
        }
    }

    /// Splits that only hold the editor are one editor, as `read` gives it.
    fn plain(&self) -> &Place {
        const EDITOR: &Place = &Place::Editor;
        if self.editors() > 0 && self.panes().is_empty() { EDITOR } else { self }
    }

    /// This arrangement with only the panes `keep` accepts. The room of the others goes to the 3D
    /// views: panels beside them keep the size they have when all are open. `full` and `now` = this
    /// part's size with all open and with those kept (any unit). `live` = the kept part as it is on
    /// screen; a size changed there by the user is taken over first.
    fn fold(&mut self, keep: &impl Fn(Pane) -> bool, full: [f32; 2], now: [f32; 2], live: Option<&Place>) -> Option<Place> {
        let kept = [self.parts_kept(keep, 0), self.parts_kept(keep, 1)];
        let Place::Split { across, fraction, parts } = self else { return self.only(true, keep) };
        let axis = usize::from(!*across);
        let cut = |size: [f32; 2], fraction: f32| {
            let (mut a, mut b) = (size, size);
            a[axis] *= fraction;
            b[axis] *= 1.0 - fraction;
            (a, b)
        };
        if kept != [true, true] {
            let (a, b) = cut(full, *fraction);
            return if kept[0] { parts.0.fold(keep, a, now, live) } else { parts.1.fold(keep, b, now, live) };
        }
        let editor = (parts.0.editors() > 0, parts.1.editors() > 0);
        let grown = now[axis] / full[axis].max(f32::MIN_POSITIVE);
        // The share of the first part now ↔ with all open. Only a panel beside the editor differs.
        let to_now = |f: f32| match editor {
            _ if now[axis] == full[axis] => f,
            (false, true) => f / grown,
            (true, false) => 1.0 - (1.0 - f) / grown,
            _ => f,
        };
        let to_full = |f: f32| match editor {
            _ if now[axis] == full[axis] => f,
            (false, true) => (f * grown).clamp(0.05, 0.95),
            (true, false) => 1.0 - ((1.0 - f) * grown).clamp(0.05, 0.95),
            _ => f,
        };
        let mut share = to_now(*fraction);
        let mut inside = (None, None);
        if let Some(Place::Split { fraction: seen, parts: seen_parts, .. }) = live {
            if (seen - share).abs() > MOVED {
                *fraction = to_full(*seen);
                share = to_now(*fraction);
            }
            inside = (Some(&seen_parts.0), Some(&seen_parts.1));
        }
        let ((full_a, full_b), (now_a, now_b)) = (cut(full, *fraction), cut(now, share));
        let across = *across;
        match (parts.0.fold(keep, full_a, now_a, inside.0), parts.1.fold(keep, full_b, now_b, inside.1)) {
            (Some(a), Some(b)) => Some(Place::Split { across, fraction: share, parts: Box::new((a, b)) }),
            (a, b) => a.or(b),
        }
    }

    fn parts_kept(&self, keep: &impl Fn(Pane) -> bool, k: usize) -> bool {
        let Place::Split { parts, .. } = self else { return false };
        (if k == 0 { &parts.0 } else { &parts.1 }).only(true, keep).is_some()
    }

    /// Give the panels beside the 3D views these sizes. Only after `fits`.
    fn size(&self, tree: &mut Tree<Pane>, at: NodeIndex, shown: &impl Fn(Pane) -> bool) {
        let Place::Split { fraction, parts, .. } = self else { return };
        match (parts.0.only(true, shown).is_some(), parts.1.only(true, shown).is_some()) {
            (true, true) => {
                if (parts.0.editors() > 0) != (parts.1.editors() > 0) {
                    if let Node::Horizontal { fraction: now, .. } | Node::Vertical { fraction: now, .. } = &mut tree[at] { *now = *fraction; }
                }
                parts.0.size(tree, at.left(), shown);
                parts.1.size(tree, at.right(), shown);
            }
            (true, false) => parts.0.size(tree, at, shown),
            (false, true) => parts.1.size(tree, at, shown),
            (false, false) => {}
        }
    }
}
