//! How a side hidden by a toggle remembers its splits, sizes and front tabs, and goes back to them.
use super::*;
use egui_dock::Split;

/// Panel splits of the main window. All splits that only hold the editor (3D views, layout tab
/// row, empty editor) are one `Editor` block, so views can come and go while a side is hidden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    Editor,
    Tabs { tabs: Vec<Pane>, active: usize },
    /// `across`: first = left, second = right; else first = top, second = bottom.
    Split { across: bool, fraction: f32, parts: Box<(Place, Place)> },
}

fn is_editor(node: &Node<Pane>) -> bool {
    node.tabs().is_some_and(|tabs| tabs.iter().any(|p| matches!(p, Pane::View(_) | Pane::Empty | Pane::LayoutTabs)))
}

/// A split share from the settings file that egui_dock accepts.
fn share_of(fraction: f32) -> f32 {
    if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.5 }
}

impl Place {
    pub(super) fn read(tree: &Tree<Pane>, at: NodeIndex) -> Option<Place> {
        match tree.iter().nth(at.0)? {
            Node::Empty => None,
            node if is_editor(node) => Some(Place::Editor),
            Node::Leaf { tabs, active, .. } => Some(Place::Tabs { tabs: tabs.clone(), active: active.0 }),
            node @ (Node::Horizontal { fraction, .. } | Node::Vertical { fraction, .. }) => {
                match (Place::read(tree, at.left())?, Place::read(tree, at.right())?) {
                    (Place::Editor, Place::Editor) => Some(Place::Editor),
                    parts => Some(Place::Split { across: matches!(node, Node::Horizontal { .. }), fraction: *fraction, parts: Box::new(parts) }),
                }
            }
        }
    }

    pub(super) fn holds(&self, pane: Pane) -> bool {
        match self {
            Place::Editor => false,
            Place::Tabs { tabs, .. } => tabs.contains(&pane),
            Place::Split { parts, .. } => parts.0.holds(pane) || parts.1.holds(pane),
        }
    }

    /// The same places with one panel under another name.
    pub(super) fn rename(&mut self, from: Pane, to: Pane) {
        match self {
            Place::Editor => {}
            Place::Tabs { tabs, .. } => tabs.iter_mut().filter(|p| **p == from).for_each(|p| *p = to),
            Place::Split { parts, .. } => {
                parts.0.rename(from, to);
                parts.1.rename(from, to);
            }
        }
    }

    /// One more tab, last, in the place of `beside`.
    pub(super) fn add_tab(&mut self, beside: Pane, pane: Pane) {
        match self {
            Place::Editor => {}
            Place::Tabs { tabs, .. } => if tabs.contains(&beside) { tabs.push(pane) },
            Place::Split { parts, .. } => {
                parts.0.add_tab(beside, pane);
                parts.1.add_tab(beside, pane);
            }
        }
    }

    /// The other tabs of this panel's place.
    pub(super) fn mates(&self, pane: Pane) -> Vec<Pane> {
        match self {
            Place::Editor => Vec::new(),
            Place::Tabs { tabs, .. } if tabs.contains(&pane) => tabs.iter().copied().filter(|p| *p != pane).collect(),
            Place::Tabs { .. } => Vec::new(),
            Place::Split { parts, .. } => [parts.0.mates(pane), parts.1.mates(pane)].concat(),
        }
    }

    /// Without the panes `keep` refuses (and without the editor when `editor` is false).
    pub(super) fn only(&self, editor: bool, keep: &impl Fn(Pane) -> bool) -> Option<Place> {
        match self {
            Place::Editor => editor.then_some(Place::Editor),
            Place::Tabs { tabs, active } => {
                let left: Vec<Pane> = tabs.iter().copied().filter(|p| keep(*p)).collect();
                let active = tabs.get(*active).and_then(|p| left.iter().position(|q| q == p)).unwrap_or(0);
                (!left.is_empty()).then_some(Place::Tabs { tabs: left, active })
            }
            Place::Split { across, fraction, parts } => match (parts.0.only(editor, keep), parts.1.only(editor, keep)) {
                (Some(a), Some(b)) => Some(Place::Split { across: *across, fraction: *fraction, parts: Box::new((a, b)) }),
                (a, b) => a.or(b),
            },
        }
    }

    /// The main window at `at` is this arrangement with some panes missing.
    pub(super) fn fits(&self, tree: &Tree<Pane>, at: NodeIndex, shown: &impl Fn(Pane) -> bool) -> bool {
        match self {
            Place::Editor => matches!(Place::read(tree, at), Some(Place::Editor)),
            Place::Tabs { tabs, .. } => {
                let node = &tree[at];
                !is_editor(node) && node.tabs().is_some_and(|now| tabs.iter().filter(|p| shown(**p)).eq(now))
            }
            Place::Split { across, parts, .. } => match (parts.0.only(true, shown), parts.1.only(true, shown)) {
                (Some(_), Some(_)) => {
                    let same = match &tree[at] {
                        Node::Horizontal { .. } => *across,
                        Node::Vertical { .. } => !*across,
                        _ => false,
                    };
                    same && parts.0.fits(tree, at.left(), shown) && parts.1.fits(tree, at.right(), shown)
                }
                (Some(_), None) => parts.0.fits(tree, at, shown),
                (None, Some(_)) => parts.1.fits(tree, at, shown),
                (None, None) => false,
            },
        }
    }

    /// Take the sizes and front tabs of the panes on screen. Only after `fits`.
    pub(super) fn follow(&mut self, tree: &Tree<Pane>, at: NodeIndex, shown: &impl Fn(Pane) -> bool) {
        match self {
            Place::Editor => {}
            Place::Tabs { tabs, active } => {
                if let Node::Leaf { tabs: now, active: front, .. } = &tree[at] {
                    if let Some(k) = now.get(front.0).and_then(|p| tabs.iter().position(|q| q == p)) { *active = k; }
                }
            }
            Place::Split { fraction, parts, .. } => {
                match (parts.0.only(true, shown).is_some(), parts.1.only(true, shown).is_some()) {
                    (true, true) => {
                        if let Node::Horizontal { fraction: now, .. } | Node::Vertical { fraction: now, .. } = &tree[at] { *fraction = *now; }
                        parts.0.follow(tree, at.left(), shown);
                        parts.1.follow(tree, at.right(), shown);
                    }
                    (true, false) => parts.0.follow(tree, at, shown),
                    (false, true) => parts.1.follow(tree, at, shown),
                    (false, false) => {}
                }
            }
        }
    }

    fn front(&self) -> (Vec<Pane>, usize) {
        match self {
            Place::Editor => (Vec::new(), 0),
            Place::Tabs { tabs, active } => (tabs.clone(), *active),
            Place::Split { parts, .. } => parts.0.front(),
        }
    }

    /// Split the leaf at `at`, which holds the tabs of `front`, into this arrangement.
    fn build(&self, tree: &mut Tree<Pane>, at: NodeIndex) {
        match self {
            Place::Editor => {}
            Place::Tabs { active, .. } => {
                if let Node::Leaf { active: front, .. } = &mut tree[at] { *front = TabIndex(*active); }
            }
            Place::Split { across, fraction, parts } => {
                let split = if *across { Split::Right } else { Split::Below };
                let [a, b] = tree.split(at, split, share_of(*fraction), Node::leaf_with(parts.1.front().0));
                parts.0.build(tree, a);
                parts.1.build(tree, b);
            }
        }
    }

    /// Put the panes `back` accepts into the main window, each at its own split or among its old
    /// tabs. Only after `fits`.
    pub(super) fn insert(&self, tree: &mut Tree<Pane>, at: NodeIndex, shown: &impl Fn(Pane) -> bool, back: &impl Fn(Pane) -> bool) {
        let (across, fraction, parts) = match self {
            Place::Editor => return,
            Place::Tabs { tabs, .. } => {
                if let Node::Leaf { tabs: now, active, .. } = &mut tree[at] {
                    let front = now.get(active.0).copied();
                    *now = tabs.iter().copied().filter(|p| shown(*p) || back(*p)).collect();
                    *active = TabIndex(now.iter().position(|p| Some(*p) == front).unwrap_or(0));
                }
                return;
            }
            Place::Split { across, fraction, parts } => (across, fraction, parts),
        };
        match (parts.0.only(true, shown).is_some(), parts.1.only(true, shown).is_some()) {
            (true, true) => {
                parts.0.insert(tree, at.left(), shown, back);
                parts.1.insert(tree, at.right(), shown, back);
            }
            (first, second) if first != second => {
                let (there, gone) = if first { (&parts.0, &parts.1) } else { (&parts.1, &parts.0) };
                let mut old = at;
                if let Some(place) = gone.only(false, back) {
                    let split = match (*across, first) {
                        (true, true) => Split::Right,
                        (true, false) => Split::Left,
                        (false, true) => Split::Below,
                        (false, false) => Split::Above,
                    };
                    let [kept, new] = tree.split(at, split, share_of(*fraction), Node::leaf_with(place.front().0));
                    place.build(tree, new);
                    old = kept;
                }
                there.insert(tree, old, shown, back);
            }
            _ => {}
        }
    }
}

/// The splits among `panes` alone, sized by the room they have now.
pub(super) fn arranged(tree: &Tree<Pane>, at: NodeIndex, rects: &[(NodeIndex, Rect)], panes: &[Pane]) -> Option<(Place, Rect)> {
    match tree.iter().nth(at.0)? {
        Node::Empty => None,
        Node::Leaf { tabs, active, .. } => {
            if is_editor(&tree[at]) || !tabs.iter().any(|p| panes.contains(p)) { return None; }
            let rect = rects.iter().find(|(n, _)| *n == at)?.1;
            Some((Place::Tabs { tabs: tabs.clone(), active: active.0 }, rect))
        }
        node => {
            let across = matches!(node, Node::Horizontal { .. });
            match (arranged(tree, at.left(), rects, panes), arranged(tree, at.right(), rects, panes)) {
                (Some((a, ra)), Some((b, rb))) => {
                    let (x, y) = if across { (ra.width(), rb.width()) } else { (ra.height(), rb.height()) };
                    let fraction = (x / (x + y).max(1.0)).clamp(0.05, 0.95);
                    Some((Place::Split { across, fraction, parts: Box::new((a, b)) }, ra.union(rb)))
                }
                (a, b) => a.or(b),
            }
        }
    }
}

/// A side from older settings: only a column (sides) or a row (bottom) is known.
fn in_line(leaves: &[StashLeaf], side: Side) -> Option<Place> {
    let (first, rest) = leaves.split_first()?;
    let here = Place::Tabs { tabs: first.tabs.clone(), active: first.active.min(first.tabs.len().saturating_sub(1)) };
    let Some(below) = in_line(rest, side) else { return Some(here) };
    let sizes: f32 = leaves.iter().map(|l| l.size.max(1.0)).sum();
    let fraction = (first.size.max(1.0) / sizes).clamp(0.05, 0.95);
    Some(Place::Split { across: side == Side::Bottom, fraction, parts: Box::new((here, below)) })
}

impl Stash {
    pub(super) fn place(&self, side: Side) -> Option<Place> {
        let mut leaves = self.leaves.clone();
        leaves.retain(|l| !l.tabs.is_empty());
        let known = |p: Pane| leaves.iter().any(|l| l.tabs.contains(&p));
        self.arrangement.as_ref()
            .filter(|place| leaves.iter().flat_map(|l| &l.tabs).all(|p| place.holds(*p)))
            .and_then(|place| place.only(false, &known))
            .or_else(|| in_line(&leaves, side))
    }
}

/// Put hidden panes back on their side at the edge of the window (or below the 3D views), split
/// among themselves as they were. For a window that changed while they were hidden.
pub(super) fn show_side(dock: &mut DockState<Pane>, stash: &Stash, side: Side) {
    let Some(place) = stash.place(side) else { return };
    let share = stash.share.clamp(0.05, 0.7);
    let s = dock.main_surface_mut();
    let first = place.front().0;
    let [_, node] = match side {
        Side::Left => s.split_left(NodeIndex::root(), share, first),
        Side::Right => s.split_right(NodeIndex::root(), 1.0 - share, first),
        Side::Bottom => {
            let top = views_root(s);
            s.split_below(top, 1.0 - share, first)
        }
    };
    place.build(s, node);
}

/// Toggle one side: panes docked there are hidden as a whole; when there are none, the ones
/// hidden before come back where they were (or, the first time, the side's own panes).
/// Floating windows and panes stacked on a 3D view are left alone.
pub fn toggle_side(dock: &mut DockState<Pane>, hidden: &mut Hidden, area: Rect, side: Side) {
    let on_screen: Vec<Pane> = dock.main_surface().tabs().copied().collect();
    let shown = |p: Pane| on_screen.contains(&p);
    let root = NodeIndex::root();
    let fits = hidden.whole.as_ref().is_some_and(|w| w.fits(dock.main_surface(), root, &shown));
    if fits {
        if let Some(whole) = &mut hidden.whole { whole.follow(dock.main_surface(), root, &shown); }
    }
    let before = Place::read(dock.main_surface(), root);
    if let Some(mut stash) = hide_side(dock, area, side) {
        if !fits { hidden.whole = before; }
        if let Some(older) = hidden.slot(side).take() {
            // Panes hidden before and still away go below (bottom: right of) these.
            stash.arrangement = match (stash.place(side), older.place(side)) {
                (Some(a), Some(b)) => Some(Place::Split { across: side == Side::Bottom, fraction: 0.5, parts: Box::new((a, b)) }),
                (a, b) => a.or(b),
            };
            stash.leaves.extend(older.leaves);
        }
        *hidden.slot(side) = Some(stash);
        return;
    }
    let before = hidden.slot(side).take();
    if let Some(stash) = before.or_else(|| home_stash(dock, hidden, side)) {
        let back: Vec<Pane> = stash.leaves.iter().flat_map(|l| l.tabs.iter().copied()).collect();
        match hidden.whole.as_ref().filter(|w| fits && back.iter().all(|p| w.holds(*p))) {
            Some(whole) => whole.insert(dock.main_surface_mut(), root, &shown, &|p| back.contains(&p)),
            None => show_side(dock, &stash, side),
        }
    }
    if hidden.panes().next().is_none() { hidden.whole = None; }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_of(d: &DockState<Pane>, pane: Pane) -> Rect {
        let s = d.main_surface();
        let (node, _) = s.find_tab(&pane).unwrap();
        leaf_rects(s, NOMINAL_AREA).into_iter().find(|(n, _)| *n == node).unwrap().1
    }

    /// Every split, size and front tab, as saved.
    fn exact(d: &DockState<Pane>) -> Place {
        Place::read(d.main_surface(), NodeIndex::root()).unwrap()
    }

    /// A finished layout: Explorer | views over Graph | Labeling beside (Edit Tools over
    /// Selected + Comments), like the user's with more places.
    fn side_by_side() -> DockState<Pane> {
        let mut d = DockState::new(vec![Pane::View(0)]);
        let s = d.main_surface_mut();
        let [left, labeling] = s.split_right(NodeIndex::root(), 0.66, vec![Pane::Labeling]);
        let [_, tools] = s.split_right(labeling, 0.52, vec![Pane::EditTools]);
        let [_, info] = s.split_below(tools, 0.7, vec![Pane::Selected, Pane::Comments]);
        if let Node::Leaf { active, .. } = &mut s[info] { *active = TabIndex(1); }
        let [explorer, view] = s.split_right(left, 0.19, vec![Pane::View(0)]);
        if let Node::Leaf { tabs, .. } = &mut s[explorer] { *tabs = vec![Pane::Explorer]; }
        s.split_below(view, 0.72, vec![Pane::Graph]);
        ensure_layout_strip(&mut d, 0);
        d
    }

    #[test]
    fn each_side_comes_back_with_the_same_splits_sizes_and_front_tabs() {
        use Side::{Bottom, Left, Right};
        for order in [[Right, Left, Bottom], [Left, Bottom, Right], [Bottom, Right, Left]] {
            for back in [[Right, Left, Bottom], [Left, Bottom, Right], [Bottom, Right, Left]] {
                let mut d = side_by_side();
                let before = exact(&d);
                let mut hidden = Hidden::default();
                for side in order { toggle_side(&mut d, &mut hidden, NOMINAL_AREA, side); }
                assert_eq!(exact(&d), Place::Editor, "only the editor is left");
                // An app restart in between.
                let text = ron::to_string(&(&d, &hidden)).unwrap();
                let (mut d, mut hidden): (DockState<Pane>, Hidden) = ron::from_str(&text).unwrap();
                hidden.clean(&d);
                for side in back { toggle_side(&mut d, &mut hidden, NOMINAL_AREA, side); }
                assert_eq!(exact(&d), before, "{order:?} then {back:?}");
                assert_eq!(hidden, Hidden::default());
            }
        }
    }

    #[test]
    fn graph_as_a_left_tab_hides_and_returns_with_its_column() {
        for front in [Pane::Explorer, Pane::Graph] {
            let mut d = default_layout();
            show(&mut d, front);
            let before = exact(&d);
            let mut hidden = Hidden::default();
            toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
            assert!(!has(&d, Pane::Explorer) && !has(&d, Pane::Graph));
            let text = ron::to_string(&(&d, &hidden)).unwrap();
            let (mut d, mut hidden): (DockState<Pane>, Hidden) = ron::from_str(&text).unwrap();
            hidden.clean(&d);
            toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
            assert_eq!((exact(&d), &hidden), (before.clone(), &Hidden::default()), "{front:?}");
            // One of the two shown on its own meanwhile: the next hide and show joins them again.
            for alone in [Pane::Explorer, Pane::Graph] {
                toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
                let place = hidden.place_of(Pane::Graph);
                hidden.forget(alone);
                if alone == Pane::Graph { graph_home::show_graph(&mut d, place.as_ref(), NOMINAL_AREA); } else { show(&mut d, alone); }
                toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
                toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
                let (node, _) = d.main_surface().find_tab(&Pane::Graph).unwrap();
                assert_eq!(d.main_surface()[node].tabs(), Some([Pane::Explorer, Pane::Graph].as_slice()), "{alone:?}");
                assert_eq!(hidden, Hidden::default());
            }
        }
    }

    #[test]
    fn a_side_beside_a_full_width_bottom_panel_returns_beside_the_views_only() {
        let mut d = DockState::new(vec![Pane::View(0)]);
        let [top, _] = d.main_surface_mut().split_below(NodeIndex::root(), 0.7, vec![Pane::Graph]);
        d.main_surface_mut().split_right(top, 0.8, vec![Pane::Labeling]);
        let before = exact(&d);
        let mut hidden = Hidden::default();
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        // Another view meanwhile: the panels still go back to their places.
        add_view(&mut d, 1, NOMINAL_AREA);
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        assert_eq!(exact(&d), before);
        assert_eq!(views(&d), vec![0, 1]);
    }

    #[test]
    fn a_hidden_side_keeps_its_splits_when_the_other_panels_were_changed() {
        let mut d = side_by_side();
        let right = |d: &DockState<Pane>| exact(d).only(false, &|p: Pane| p.home() == Some(Side::Right)).unwrap();
        let before = right(&d);
        let mut hidden = Hidden::default();
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        // A size changed on screen stays as changed.
        let (node, _) = d.main_surface().find_tab(&Pane::Explorer).unwrap();
        if let Node::Horizontal { fraction, .. } = &mut d.main_surface_mut()[node.parent().unwrap()] { *fraction = 0.3; }
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        assert_eq!(right(&d), before);
        let (node, _) = d.main_surface().find_tab(&Pane::Explorer).unwrap();
        assert!(matches!(d.main_surface()[node.parent().unwrap()], Node::Horizontal { fraction, .. } if fraction == 0.3));
        // Explorer dragged under the graph: the window is another one now.
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        hide(&mut d, Pane::Explorer);
        let (node, _) = d.main_surface().find_tab(&Pane::Graph).unwrap();
        d.main_surface_mut().split_below(node, 0.5, vec![Pane::Explorer]);
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        assert!(has(&d, Pane::Explorer) && side_open(&d, NOMINAL_AREA, Side::Right));
        let (l, t) = (rect_of(&d, Pane::Labeling), rect_of(&d, Pane::EditTools));
        assert!((l.right() - t.left()).abs() < 1.0 && (l.top() - t.top()).abs() < 1.0, "still side by side: {l:?} {t:?}");
        assert_eq!(hidden, Hidden::default());
    }

    #[test]
    fn a_side_hidden_by_an_older_version_still_comes_back() {
        let text = "(left:None,bottom:None,right:Some((share:0.3,leaves:[(tabs:[Labeling],active:0,size:600.0),(tabs:[Selected,Devices],active:1,size:200.0)])))";
        let mut hidden: Hidden = ron::from_str(text).unwrap();
        let mut d = DockState::new(vec![Pane::View(0)]);
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
        let (a, b) = (rect_of(&d, Pane::Labeling), rect_of(&d, Pane::Devices));
        assert!((a.height() / b.height() - 3.0).abs() < 0.05 && (a.left() - b.left()).abs() < 1.0);
        assert_eq!(hidden, Hidden::default());
    }

    /// v0.98.1 reads settings with a hidden side: the new fields are passed over.
    #[test]
    fn older_versions_read_a_hidden_side_without_the_new_fields() {
        #[derive(serde::Deserialize)]
        struct OldStash { share: f32, leaves: Vec<StashLeaf> }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct OldHidden { left: Option<OldStash>, bottom: Option<OldStash>, right: Option<OldStash> }
        #[derive(serde::Deserialize)]
        struct OldSettings { hidden: OldHidden, after: u32 }
        #[derive(serde::Serialize)]
        struct NewSettings { hidden: Hidden, after: u32 }
        let (mut d, mut hidden) = (side_by_side(), Hidden::default());
        for side in [Side::Right, Side::Left, Side::Bottom] { toggle_side(&mut d, &mut hidden, NOMINAL_AREA, side); }
        assert!(hidden.whole.is_some());
        let text = ron::to_string(&NewSettings { hidden: hidden.clone(), after: 7 }).unwrap();
        let old: OldSettings = ron::from_str(&text).unwrap();
        let right = old.hidden.right.unwrap();
        assert_eq!((right.share, right.leaves), { let r = hidden.right.unwrap(); (r.share, r.leaves) });
        assert_eq!((old.hidden.left.unwrap().leaves.len(), old.hidden.bottom.unwrap().leaves.len(), old.after), (1, 1, 7));
    }
}
