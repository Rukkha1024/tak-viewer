//! Devices became part of GRAPH: what happens to a saved Devices tab. Runs on every start before
//! undo history begins; a dock without Devices is left alone.
use super::graph_home::panel_node;
use super::places::PanelPlace;
use super::sides::Place;
use super::*;

/// A place at least this large can show GRAPH. The start layout's strip under Labeling cannot.
const GRAPH_LEAST: egui::Vec2 = egui::vec2(250.0, 200.0);

/// Devices alone in a large enough place or in a window: GRAPH takes that place, nothing moves.
/// Otherwise the Devices tab goes, and without any GRAPH a tab of it waits behind EXPLORER.
pub fn merge_devices(dock: &mut DockState<Pane>, hidden: &mut Hidden, place: &mut Option<PanelPlace>) {
    let docked = has(dock, Pane::Devices);
    let stashed = hidden.panes().any(|p| p == Pane::Devices);
    if docked || stashed {
        let graph = has(dock, Pane::Graph) || hidden.panes().any(|p| p == Pane::Graph);
        if !graph && docked && alone_on_screen(dock) {
            for (_, pane) in dock.iter_all_tabs_mut() {
                if *pane == Pane::Devices { *pane = Pane::Graph; }
            }
            hidden.rename_devices();
        } else if !graph && !docked && hidden.devices_alone() {
            hidden.rename_devices();
        } else if !graph && place.is_none() {
            let tree = dock.main_surface_mut();
            if let Some(node) = panel_node(tree, Pane::Explorer) {
                if let Node::Leaf { tabs, .. } = &mut tree[node] { tabs.push(Pane::Graph); }
                // Also in the arrangement a hidden side returns to, or it would not fit any more.
                hidden.whole = hidden.whole.as_ref().and_then(|w| w.only(true, &|p| p != Pane::Graph));
                if let Some(whole) = &mut hidden.whole { whole.add_tab(Pane::Explorer, Pane::Graph); }
                *place = Some(PanelPlace::BesideExplorer);
            }
        }
        while let Some(at) = dock.find_tab(&Pane::Devices) { dock.remove_tab(at); }
        hidden.forget(Pane::Devices);
    }
    // Places remembered for later name it too.
    let without = |place: &Place, editor: bool| place.only(editor, &|p| p != Pane::Devices);
    hidden.whole = hidden.whole.as_ref().and_then(|w| without(w, true));
    for stash in [&mut hidden.left, &mut hidden.bottom, &mut hidden.right].into_iter().flatten() {
        stash.arrangement = stash.arrangement.as_ref().and_then(|a| without(a, false));
    }
    match place {
        Some(PanelPlace::Docked { whole, .. }) => if let Some(kept) = without(whole, true) { *whole = kept; },
        Some(PanelPlace::Window { mates, .. }) => mates.retain(|p| *p != Pane::Devices),
        _ => {}
    }
}

fn alone_on_screen(dock: &DockState<Pane>) -> bool {
    let Some((surface, node, _)) = dock.find_tab(&Pane::Devices) else { return false };
    if dock[surface][node].tabs().is_none_or(|t| t.len() != 1) { return false; }
    if surface != SurfaceIndex::main() { return true; }
    let tree = dock.main_surface();
    let window = tree[NodeIndex::root()].rect().filter(|r| r.is_finite() && r.is_positive()).unwrap_or(NOMINAL_AREA);
    leaf_rects(tree, window).iter().any(|(n, r)| *n == node && r.width() >= GRAPH_LEAST.x && r.height() >= GRAPH_LEAST.y)
}

impl Hidden {
    /// Devices has a place of its own on a hidden side. Its length along the side is known.
    fn devices_alone(&self) -> bool {
        let on = |stash: &Option<Stash>, least: f32| stash.iter().flat_map(|s| &s.leaves).any(|l| l.tabs == [Pane::Devices] && l.size >= least);
        on(&self.left, GRAPH_LEAST.y) || on(&self.right, GRAPH_LEAST.y) || on(&self.bottom, GRAPH_LEAST.x)
    }

    fn rename_devices(&mut self) {
        // The whole may still name a GRAPH that was closed since.
        self.whole = self.whole.as_ref().and_then(|w| w.only(true, &|p| p != Pane::Graph));
        if let Some(whole) = &mut self.whole { whole.rename(Pane::Devices, Pane::Graph); }
        for stash in [&mut self.left, &mut self.bottom, &mut self.right].into_iter().flatten() {
            if let Some(place) = &mut stash.arrangement { place.rename(Pane::Devices, Pane::Graph); }
            stash.leaves.iter_mut().flat_map(|l| &mut l.tabs).filter(|p| **p == Pane::Devices).for_each(|p| *p = Pane::Graph);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDES: [Side; 3] = [Side::Left, Side::Bottom, Side::Right];

    /// Explorer | view over `below` | Labeling over `lower`; the right column split at `share`.
    fn dock_with(below: &[Pane], lower: &[Pane], share: f32) -> DockState<Pane> {
        let mut d = default_layout();
        for p in [Pane::Graph, Pane::Selected] { hide(&mut d, p); }
        if !lower.is_empty() {
            let (node, _) = d.main_surface().find_tab(&Pane::Labeling).unwrap();
            d.main_surface_mut().split_below(node, share, lower.to_vec());
        }
        if !below.is_empty() {
            let (node, _) = d.main_surface().find_tab(&Pane::View(0)).unwrap();
            d.main_surface_mut().split_below(node, 0.7, below.to_vec());
        }
        d
    }

    fn read(d: &DockState<Pane>) -> Place { Place::read(d.main_surface(), NodeIndex::root()).unwrap() }

    /// The merge with nothing hidden, and with every side hidden before and shown after it.
    /// Both must end the same.
    fn merged(d: &DockState<Pane>) -> (DockState<Pane>, Option<PanelPlace>) {
        let (mut shown, mut place) = (d.clone(), None);
        merge_devices(&mut shown, &mut Hidden::default(), &mut place);
        let again = (read(&shown), place.clone());
        merge_devices(&mut shown, &mut Hidden::default(), &mut place);
        assert_eq!((read(&shown), place.clone()), again, "a second run changes nothing");
        for sides in [&SIDES[2..], &SIDES[1..2]] {
            let (mut d, mut hidden, mut later) = (d.clone(), Hidden::default(), None);
            for side in sides { if side_open(&d, NOMINAL_AREA, *side) { toggle_side(&mut d, &mut hidden, NOMINAL_AREA, *side); } }
            merge_devices(&mut d, &mut hidden, &mut later);
            assert!(!ron::to_string(&(&d, &hidden, &later)).unwrap().contains("Devices"));
            for side in sides { if hidden.slot(*side).is_some() { toggle_side(&mut d, &mut hidden, NOMINAL_AREA, *side); } }
            assert_eq!((read(&d), later), again, "hidden {sides:?}");
            assert_eq!(hidden, Hidden::default());
        }
        (shown, place)
    }

    #[test]
    fn merge_devices_graph_exists_so_devices_goes() {
        let d = dock_with(&[Pane::Graph], &[Pane::Selected, Pane::Devices], 0.87);
        let (after, place) = merged(&d);
        assert_eq!(read(&after), read(&dock_with(&[Pane::Graph], &[Pane::Selected], 0.87)));
        assert_eq!(place, None);
    }

    #[test]
    fn merge_devices_alone_in_a_large_place_becomes_graph() {
        for (below, lower) in [(vec![Pane::Devices], vec![Pane::Selected]), (vec![], vec![Pane::Devices])] {
            let named = |v: &[Pane]| v.iter().map(|p| if *p == Pane::Devices { Pane::Graph } else { *p }).collect::<Vec<_>>();
            let (after, place) = merged(&dock_with(&below, &lower, 0.5));
            assert_eq!(read(&after), read(&dock_with(&named(&below), &named(&lower), 0.5)), "same place, same sizes");
            assert_eq!(place, None);
        }
        let mut d = dock_with(&[], &[Pane::Selected], 0.87);
        d.add_window(vec![Pane::Devices]);
        let text = ron::to_string(&d).unwrap();
        merge_devices(&mut d, &mut Hidden::default(), &mut None);
        assert_eq!(ron::to_string(&d).unwrap(), text.replace("Devices", "Graph"), "its window stays");
    }

    #[test]
    fn merge_devices_as_a_tab_leaves_graph_waiting_behind_explorer() {
        for front in 0..2 {
            let mut d = dock_with(&[], &[Pane::Selected, Pane::Devices], 0.87);
            let (node, _) = d.main_surface().find_tab(&Pane::Devices).unwrap();
            if let Node::Leaf { active, .. } = &mut d.main_surface_mut()[node] { *active = TabIndex(front); }
            let (after, place) = merged(&d);
            let mut want = dock_with(&[], &[Pane::Selected], 0.87);
            let (node, _) = want.main_surface().find_tab(&Pane::Explorer).unwrap();
            if let Node::Leaf { tabs, .. } = &mut want.main_surface_mut()[node] { tabs.push(Pane::Graph); }
            assert_eq!(read(&after), read(&want), "no size changes, EXPLORER and Marker Info in front");
            assert_eq!(place, Some(PanelPlace::BesideExplorer));
        }
    }

    #[test]
    fn merge_devices_alone_in_the_thin_strip_does_not_put_graph_there() {
        let (after, place) = merged(&dock_with(&[], &[Pane::Devices], 0.87));
        assert_eq!(after.find_tab(&Pane::Graph).map(|t| t.1), after.find_tab(&Pane::Explorer).map(|t| t.1));
        assert_eq!(place, Some(PanelPlace::BesideExplorer));
    }

    #[test]
    fn merge_devices_without_either_panel_changes_nothing() {
        let d = dock_with(&[], &[Pane::Selected], 0.87);
        let (after, place) = merged(&d);
        assert_eq!((read(&after), place), (read(&d), None));
    }

    #[test]
    fn merge_devices_keeps_the_place_where_graph_was_closed() {
        let mut d = dock_with(&[Pane::Graph, Pane::Devices], &[Pane::Selected], 0.87);
        let before = d.clone();
        let mut place = places::place_now(&d, Pane::Graph, NOMINAL_AREA);
        hide(&mut d, Pane::Graph);
        hide(&mut d, Pane::Devices);
        let (node, _) = d.main_surface().find_tab(&Pane::Selected).unwrap();
        d.main_surface_mut()[node].append_tab(Pane::Devices);
        merge_devices(&mut d, &mut Hidden::default(), &mut place);
        assert!(!has(&d, Pane::Graph), "closed by the user: stays closed");
        assert!(!ron::to_string(&place).unwrap().contains("Devices"));
        graph_home::show_graph(&mut d, place.as_ref(), NOMINAL_AREA);
        let mut want = before;
        hide(&mut want, Pane::Devices);
        assert_eq!(leaf_rects(d.main_surface(), NOMINAL_AREA), leaf_rects(want.main_surface(), NOMINAL_AREA));
        let mut window = Some(PanelPlace::Window { mates: vec![Pane::Devices, Pane::Comments], rect: NOMINAL_AREA, whole: None });
        merge_devices(&mut d, &mut Hidden::default(), &mut window);
        assert_eq!(window, Some(PanelPlace::Window { mates: vec![Pane::Comments], rect: NOMINAL_AREA, whole: None }));
    }
}
