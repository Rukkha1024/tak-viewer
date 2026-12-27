//! The order in which the app goes over its views, in one place: the four slots of the active tab,
//! then those of every hidden tab from left to right. Only a caller that asks for every view gets
//! the recently closed ones too, oldest first. Files laid over a view follow it by their number.
//!
//! `TabModel::tabs_mut` marks every hidden layout for a new look. A walk that may change views
//! therefore opens the hidden tabs only when the search did not end in the active one.
use crate::app::*;
use layout_tabs::{ClosedItem, TabId, TabModel};
use marker_edit::MarkerUi;

pub(in crate::app) type LayoutTabs = TabModel<Option<LayoutRuntime>, ClosedLayoutView>;
type ClosedLayout = ClosedItem<Option<LayoutRuntime>, ClosedLayoutView>;

/// Where a live view is. Views on screen carry the active tab, or None before the first tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct ViewPlace {
    pub tab: Option<TabId>,
    pub slot: usize,
}

/// Layouts behind the active tab. The active one has its views in `TakViewerApp::views`.
pub(in crate::app) fn hidden(tabs: &LayoutTabs) -> impl Iterator<Item = (TabId, &LayoutRuntime)> {
    tabs.tabs().iter().filter_map(|tab| Some((tab.id, tab.layout.as_ref()?)))
}

pub(in crate::app) fn hidden_mut(tabs: &mut LayoutTabs) -> impl Iterator<Item = (TabId, &mut LayoutRuntime)> {
    std::iter::once(tabs).flat_map(LayoutTabs::tabs_mut).filter_map(|tab| Some((tab.id, tab.layout.as_mut()?)))
}

pub(in crate::app) fn live<'a>(views: &'a [View; MAX_VIEWS], tabs: &'a LayoutTabs) -> impl Iterator<Item = (ViewPlace, &'a View)> {
    let placed = |tab, views: &'a [View; MAX_VIEWS]| views.iter().enumerate().map(move |(slot, view)| (ViewPlace { tab, slot }, view));
    placed(tabs.active_id(), views).chain(hidden(tabs).flat_map(move |(id, layout)| placed(Some(id), &layout.views)))
}

pub(in crate::app) fn live_mut<'a>(views: &'a mut [View; MAX_VIEWS], tabs: &'a mut LayoutTabs) -> impl Iterator<Item = (ViewPlace, &'a mut View)> {
    let placed = |tab, views: &'a mut [View; MAX_VIEWS]| views.iter_mut().enumerate().map(move |(slot, view)| (ViewPlace { tab, slot }, view));
    placed(tabs.active_id(), views).chain(hidden_mut(tabs).flat_map(move |(id, layout)| placed(Some(id), &mut layout.views)))
}

/// The views one closed entry keeps, by slot, each with its unfinished marker work.
pub(in crate::app) fn closed_views_mut(item: &mut ClosedLayout) -> impl Iterator<Item = (&mut View, &mut MarkerUi)> {
    let (views, ui): (&mut [View], &mut [MarkerUi]) = match item {
        ClosedItem::View { view, .. } => (std::slice::from_mut(&mut view.view), std::slice::from_mut(&mut view.marker_ui)),
        ClosedItem::Tab(closed) => match &mut closed.tab.layout {
            Some(layout) => (&mut layout.views, &mut layout.marker_ui),
            None => (&mut [], &mut []),
        },
        ClosedItem::Batch { .. } => unreachable!("closed_items_mut exposes leaves"),
    };
    views.iter_mut().zip(ui)
}

/// A view, then the files laid over it.
pub(in crate::app) fn with_owners(host: &mut View, mut visit: impl FnMut(&mut View)) {
    visit(host);
    for owner in host.overlay_owners_mut() { visit(owner); }
}

/// Every view there is, closed ones too, each with the files laid over it. Never ends early.
pub(in crate::app) fn visit_every(views: &mut [View; MAX_VIEWS], tabs: &mut LayoutTabs, mut visit: impl FnMut(&mut View)) {
    for (_, host) in live_mut(views, tabs) { with_owners(host, &mut visit); }
    for (host, _) in tabs.closed_items_mut().flat_map(closed_views_mut) { with_owners(host, &mut visit); }
}

/// The view of this host that `owns` means: the host itself, else the first file laid over it.
pub(in crate::app) fn owner_in(host: &mut View, owns: impl Fn(&View) -> bool) -> Option<&mut View> {
    if owns(host) { return Some(host); }
    host.overlay_owners_mut().find(|owner| owns(owner))
}

/// One view taken out of its row, and the others in slot order.
pub(in crate::app) fn split_out<T>(row: &mut [T], slot: usize) -> (&mut T, impl Iterator<Item = (usize, &mut T)>) {
    let (before, rest) = row.split_at_mut(slot);
    let (own, after) = rest.split_first_mut().expect("slot of the row");
    (own, before.iter_mut().enumerate().chain((slot + 1..).zip(after)))
}

/// One closed view and no other: a file opened again in the same place has a new number.
pub(in crate::app) struct ClosedKey<'a> {
    pub tab: Option<TabId>,
    pub slot: usize,
    pub file_id: usize,
    pub path: Option<&'a Path>,
}

impl ClosedKey<'_> {
    pub fn find<'v>(&self, item: &'v ClosedLayout) -> Option<&'v ClosedLayoutView> {
        match item {
            ClosedItem::View { tab_id, index, view } if Some(*tab_id) == self.tab && *index == self.slot
                && view.view.file_id == self.file_id && view.view.target() == self.path => Some(view),
            _ => None,
        }
    }
}

impl TakViewerApp {
    /// Slot `slot` of the active tab.
    pub(in crate::app) fn view_place(&self, slot: usize) -> ViewPlace { ViewPlace { tab: self.layout_tabs.active_id(), slot } }

    pub(in crate::app) fn live_places(&self) -> impl Iterator<Item = (ViewPlace, &View)> { live(&self.views, &self.layout_tabs) }

    pub(in crate::app) fn live_views(&self) -> impl Iterator<Item = &View> { self.live_places().map(|(_, view)| view) }

    /// Live views without the one in `slot` of the active tab.
    pub(in crate::app) fn other_views(&self, slot: usize) -> impl Iterator<Item = &View> {
        let own = self.view_place(slot);
        self.live_places().filter(move |(place, _)| *place != own).map(|(_, view)| view)
    }
}
