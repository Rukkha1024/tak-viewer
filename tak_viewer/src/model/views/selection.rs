//! What is picked and looked at in a view: markers, Comments, range, plate and the saved spot.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tak_core::tak::{MarkerKind, Uid};
use tak_core::view_data::MarkerView;

pub const UNCERTAIN_PICK: &str = "어느 마커인지 구별할 수 없어 선택하지 않았어요.";

/// Native UIDs survive reordering. Imported C3D IDs are only column numbers in one disk image.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum MarkerIdentity {
    Native { uid: Uid, parent: Option<Uid>, slot: Option<i32> },
    Column { digest: [u8; 32], number: usize },
    Unavailable,
}

impl MarkerIdentity {
    pub fn of(data: &ViewData, m: &MarkerView) -> Self {
        if let Some(handle) = &data.c3d {
            if let Ok(file) = handle.try_lock() {
                if let Some(number) = file.disk_column(m.uid) {
                    return Self::Column { digest: file.disk_digest(), number };
                }
            }
            return Self::Unavailable;
        }
        if tak_core::c3d::command::is_c3d(&data.take.path) { return Self::Unavailable; }
        Self::Native { uid: m.uid, parent: m.parent, slot: m.slot }
    }

    /// Keep the order of the picks that still identify exactly one marker.
    pub(crate) fn resolve(data: &ViewData, keys: &[Self]) -> Vec<usize> {
        let by_id = unique_indices(data.markers.iter().map(|m| Self::of(data, m)));
        keys.iter().filter(|&&id| id != Self::Unavailable)
            .filter_map(|id| by_id.get(id).copied().flatten()).collect()
    }
}

/// A second occurrence makes a key unusable, including repeated UID/parent/slot triples.
fn unique_indices<K: Eq + std::hash::Hash>(keys: impl Iterator<Item = K>) -> HashMap<K, Option<usize>> {
    let mut out = HashMap::new();
    for (i, key) in keys.enumerate() {
        out.entry(key).and_modify(|v| *v = None).or_insert(Some(i));
    }
    out
}

/// Remembered files (`Spot`), most recent first.
pub const MAX_SPOTS: usize = 50;

/// The selection of a view: the markers, the primary one (picked last) and the selected comment
/// (`View::picked`, v0.17.1). One undo part: a click on a comment changes them together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub selected: BTreeSet<usize>,
    pub order: Vec<usize>,
    pub primary: Option<usize>,
    pub comment: Option<u64>,
    pub comments: crate::model::comment_selection::CommentSelection,
    pub list_anchors: [panels::ListSelectionState; 2],
    pub armed_label: Option<LabelKey>,
    pub linked_pick: panels::LinkedLabelPick,
}

/// A frame range of a view's band strip (`View::range`).
pub type Range = Option<(i64, i64)>;

/// What the fit that waits for the 3D size frames (`View::fit_pending`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FitTo {
    #[default]
    Take,
    /// The selected markers at the current frame.
    Selected,
    /// The selected markers with the connected markers around them (`View::segment_bounds`).
    Segment,
}

/// Where a file was being viewed. Saved with the settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub path: String,
    pub frame: i64,
    pub pivot: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// 0 = no camera to come back to: `apply_spot` frames the file, as it does for a bad camera.
    pub distance: f32,
    pub fov_y: f32,
    /// Live layout history only. Recent-file opens and persisted settings reset the mode.
    #[serde(skip)]
    pub camera_mode: (Preset, bool),
    /// Selected marker names in selection order; `primary` = the one picked last.
    /// Older settings store Labels order; restoring them puts their primary last.
    pub selected: Vec<String>,
    pub primary: Option<String>,
    /// In click order, primary last. Older settings have names only.
    #[serde(default)]
    pub identities: Vec<MarkerIdentity>,
    /// Name of the chosen force plate (its graph floats over the 3D). Not in settings saved
    /// before v0.11.0.
    #[serde(default)]
    pub plate: Option<String>,
}

impl Spot {
    /// Without a camera of its own it takes the one of the file's older view. Frame, markers and
    /// plate stay its own.
    pub fn with_camera_of(self, older: Option<Spot>) -> Spot {
        match older {
            Some(older) if self.distance <= 0.0 =>
                Spot { frame: self.frame, selected: self.selected, primary: self.primary, identities: self.identities, plate: self.plate, ..older },
            _ => self,
        }
    }
}

/// What a view gets back when the file it opens arrives. `None` = nothing kept, the file starts there
/// as a new one. It belongs to that open: taken, handed on and dropped as a whole.
#[derive(Clone, Default)]
pub struct Restore {
    pub spot: Option<Spot>,
    pub range: Option<Range>,
    pub playback_controls: Option<PlaybackControls>,
    pub picked: Option<Option<u64>>,
    pub comment_selection: Option<crate::model::comment_selection::CommentSelection>,
    pub list_anchors: Option<[panels::ListSelectionState; 2]>,
    pub linked_pick: Option<panels::LinkedLabelPick>,
    /// The live edit document takes precedence over the on-disk identities.
    pub edit_selection: Option<EditSelection>,
    pub edit_document: Option<EditSession>,
}

impl From<Option<Spot>> for Restore {
    fn from(spot: Option<Spot>) -> Self { Restore { spot, ..Default::default() } }
}

impl Restore {
    /// The open failed or was given up. The document can be the last copy of long tracks.
    pub fn discard(&mut self) { drop_later(std::mem::take(self).edit_document); }
}

/// Keep `spot` as the newest entry of its file, at most `MAX_SPOTS` files. Without a camera of
/// its own it does not replace an older view of that file.
pub fn remember(list: &mut Vec<Spot>, mut spot: Spot) {
    if spot.distance == 0.0 {
        if let Some(older) = list.iter().find(|s| s.path == spot.path && s.distance > 0.0) { spot = older.clone(); }
    }
    spot.camera_mode = Default::default();
    list.retain(|s| s.path != spot.path);
    list.insert(0, spot);
    list.truncate(MAX_SPOTS);
}

pub fn recall<'a>(list: &'a [Spot], path: &Path) -> Option<&'a Spot> {
    let key = path.to_string_lossy();
    list.iter().find(|s| s.path == key)
}

impl View {
    /// Name-only launch options can drive a linked selection or a pinned graph.
    pub fn named_picks(&mut self, names: &str) -> Vec<usize> {
        let Some(d) = &self.data else { return Vec::new() };
        let by_name = unique_indices(d.markers.iter().map(|m| m.name.as_str()));
        names.split(',').map(str::trim).filter(|n| !n.is_empty()).filter_map(|n| {
            match by_name.get(n) {
                Some(Some(i)) => Some(*i),
                Some(None) => {
                    eprintln!("같은 마커 이름이 여러 개예요. {n} (--dump FILE OUT.json)");
                    self.pick_warning = true;
                    None
                }
                None => {
                    eprintln!("{} 마커를 찾을 수 없어요. {n} (--dump FILE OUT.json)", d.take.path.display());
                    None
                }
            }
        }).collect()
    }

    /// Where the file of `target` is looked at. While it is being read the file before it can
    /// still be on screen, and that position is not its own.
    pub fn target_spot(&self) -> Option<Spot> {
        let path = self.target()?.to_string_lossy();
        self.spot().into_iter().chain(self.restore.spot.clone()).find(|spot| spot.path == path)
    }

    /// An open is broken off here and starts again later: what the view gets back then. A first look at
    /// the file can be on screen already, with what the user did there.
    pub fn take_restore(&mut self) -> Restore {
        let spot = self.target_spot();
        let restore = std::mem::take(&mut self.restore);
        if self.path() != self.target() { return Restore { spot, ..restore }; }
        Restore {
            spot,
            range: Some(self.range),
            playback_controls: Some(self.pb.controls()),
            picked: Some(self.picked),
            comment_selection: Some(self.comment_selection.clone()),
            list_anchors: Some(self.labels.list_selection.clone()),
            linked_pick: Some(self.labels.linked_pick),
            edit_selection: Some(self.edit_selection_state()),
            edit_document: restore.edit_document,
        }
    }

    /// Where this view is looking now (None without a file). No camera while the first fit is
    /// still to be drawn: the one here is a default or belongs to the file before.
    pub fn spot(&self) -> Option<Spot> {
        let d = self.data.as_ref()?;
        let name = |m: usize| d.markers.get(m).map(|m| m.name.clone());
        let order = self.ordered_selection();
        let pivot = self.follow_target.filter(|_| self.cam.follow).unwrap_or(self.cam.pivot);
        Some(Spot {
            path: d.take.path.to_string_lossy().into_owned(),
            frame: self.pb.frame,
            pivot: [pivot.x, pivot.y, pivot.z],
            yaw: self.cam.yaw,
            pitch: self.cam.pitch,
            distance: if self.fit_pending || self.unmoved_preview() { 0.0 } else { self.cam.distance },
            fov_y: self.cam.fov_y,
            camera_mode: (self.cam.preset, self.cam.follow),
            identities: order.iter().filter_map(|&i| d.markers.get(i)).map(|m| MarkerIdentity::of(d, m)).collect(),
            selected: order.into_iter().filter_map(name).collect(),
            primary: self.primary.and_then(name),
            plate: self.plate.and_then(|p| d.plates.get(p)).map(|p| p.name.clone()),
        })
    }

    /// Use names only for old settings. A changed recording must never redirect a saved pick.
    /// A camera that does not make sense (old or damaged settings) is replaced by framing.
    pub fn apply_spot(&mut self, spot: &Spot, now: f64) {
        self.pb.set_frame(spot.frame, now);
        self.follow_target = None;
        let (preset, follow) = spot.camera_mode;
        let cam = Camera {
            preset,
            follow,
            pivot: Vec3::from_arr(spot.pivot),
            yaw: spot.yaw,
            pitch: spot.pitch,
            distance: spot.distance,
            fov_y: spot.fov_y,
        };
        let finite = spot.pivot.iter().chain([&spot.yaw, &spot.pitch, &spot.distance, &spot.fov_y]).all(|v| v.is_finite());
        if finite && cam.distance > 0.0 && cam.fov_y > 0.0 {
            self.cam = cam;
            self.fit_pending = false;
        } else {
            self.fit_pending = true;
        }
        let Some(d) = &self.data else { return };
        // Plates are known with the markers (their forces come later).
        self.plate = spot.plate.as_deref().and_then(|n| d.plates.iter().position(|p| p.name == n));
        self.apply_spot_markers(spot);
    }

    /// A closed view can join a new document without changing its own camera or time.
    pub(super) fn apply_spot_markers(&mut self, spot: &Spot) {
        let Some(d) = &self.data else { return };
        self.selection_order.clear();
        self.primary = None;
        self.pick_warning = false;
        if !spot.identities.is_empty() {
            self.selection_order = MarkerIdentity::resolve(d, &spot.identities);
            self.pick_warning = self.selection_order.len() != spot.identities.len();
        } else if !spot.selected.is_empty() {
            let names = unique_indices(d.markers.iter().map(|m| &m.name));
            for name in &spot.selected {
                match names.get(name) {
                    Some(Some(i)) => {
                        self.selection_order.push(*i);
                        if spot.primary.as_ref() == Some(name) { self.primary = Some(*i); }
                    }
                    _ => self.pick_warning = true,
                }
            }
        }
        self.selected = self.selection_order.iter().copied().collect();
        self.normalize_selection();
        self.labels.scroll_to = self.primary;
        self.restore_link = true;
        self.labels.linked_pick = Default::default();
    }

    /// Set the frame range from two ends in any order (kept inside the file's frames).
    pub fn set_range(&mut self, a: i64, b: i64) {
        self.range = Some(ordered_range(a, b, self.pb.first, self.pb.last));
    }

    /// `[`: the range starts at the current frame (no range yet: the current frame only).
    /// Start <= end is kept by swapping.
    pub fn range_start_here(&mut self) {
        let f = self.pb.frame;
        let end = self.range.map_or(f, |r| r.1);
        self.set_range(f, end);
    }

    /// `]`: the range ends at the current frame (no range yet: the current frame only).
    pub fn range_end_here(&mut self) {
        let f = self.pb.frame;
        let start = self.range.map_or(f, |r| r.0);
        self.set_range(start, f);
    }

    /// A click on comment `id`'s block on the band, or a double click on the `#` of its row in
    /// the COMMENTS pane (v0.27.3): `select_comment`, then go to its first frame (playback
    /// stops). The range stays.
    pub fn goto_comment(&mut self, id: u64, now: f64) {
        let Some(start) = self.select_comment(id) else { return };
        self.pb.playing = false;
        self.pb.set_frame(start, now);
    }

    /// A single click on comment `id`'s row in the COMMENTS pane (v0.27.3; also the first half of
    /// `goto_comment`): it becomes the selected comment (v0.17.1) and its markers are selected,
    /// found by name (names no longer in the file are skipped; the first one found is the
    /// primary). The frame, playback and the range stay. A comment without markers (v0.15.2)
    /// keeps the current marker selection. Returns its first frame (None: no such comment or no
    /// data, nothing done).
    pub fn select_comment(&mut self, id: u64) -> Option<i64> {
        let (Some(d), Some(c)) = (&self.data, self.comments.list.get(id)) else { return None };
        let found: Vec<usize> = c.markers.iter().filter_map(|n| d.markers.iter().position(|m| &m.name == n)).collect();
        let (start, markerless) = (c.start, c.markers.is_empty());
        self.picked = Some(id);
        self.comment_selection.single(id);
        if !markerless {
            self.edit_selection = None;
            self.selected = found.iter().copied().collect();
            self.selection_order = found.clone();
            self.primary = found.first().copied();
            self.normalize_selection();
            self.labels.scroll_to = self.primary;
        }
        Some(start)
    }

    /// Choose force plate `p` for this view, or un-choose it when it is the chosen one.
    pub fn toggle_plate(&mut self, p: usize) {
        self.plate = if self.plate == Some(p) { None } else { Some(p) };
    }

    /// Where the marker `uid` is in the list shown. With one id twice, the first.
    pub fn marker_of(&self, uid: &Uid) -> Option<usize> {
        self.data.as_ref()?.markers.iter().position(|m| m.uid == *uid)
    }

    pub(super) fn uid_selection(&self) -> EditSelection {
        let data = self.data.as_ref();
        EditSelection {
            selected: self.selected.iter().filter_map(|&i| data?.markers.get(i).map(|m| m.uid)).collect(),
            order: self.ordered_selection().into_iter().filter_map(|i| data?.markers.get(i).map(|m| m.uid)).collect(),
            primary: self.primary.and_then(|i| data?.markers.get(i).map(|m| m.uid)),
            armed_label: self.armed_label,
        }
    }

    pub fn edit_selection_state(&self) -> EditSelection {
        self.edit_selection.clone().unwrap_or_else(|| self.uid_selection())
    }

    pub fn apply_uid_selection(&mut self, selection: &EditSelection) {
        self.armed_label = selection.armed_label;
        let Some(data) = &self.data else { return };
        self.selected = data.markers.iter().enumerate().filter_map(|(i, m)| selection.selected.contains(&m.uid).then_some(i)).collect();
        self.selection_order = selection.order.iter().filter_map(|id| self.marker_of(id)).collect();
        self.primary = selection.primary.and_then(|id| self.marker_of(&id)).filter(|i| self.selected.contains(i));
        self.normalize_selection();
        self.labels.scroll_to = self.primary;
    }

    /// Current selection in click order. Public set/primary assignments and older snapshots
    /// are completed deterministically, with a valid primary last.
    pub fn ordered_selection(&self) -> Vec<usize> {
        let mut remaining = self.selected.clone();
        let mut order: Vec<_> = self.selection_order.iter().chain(self.selected.iter()).copied().filter(|m| remaining.remove(m)).collect();
        if let Some(primary) = self.primary.filter(|m| self.selected.contains(m)) {
            order.retain(|m| *m != primary);
            order.push(primary);
        }
        order
    }

    fn normalize_selection(&mut self) {
        self.selection_order = self.ordered_selection();
        self.primary = self.selection_order.last().copied();
    }

    pub fn select(&mut self, marker: usize, additive: bool) {
        for selection in &mut self.labels.list_selection { selection.end_range(); }
        self.clear_comment_selection();
        self.edit_selection = None;
        self.normalize_selection();
        if additive {
            if !self.selected.remove(&marker) {
                self.selected.insert(marker);
                self.selection_order.push(marker);
            } else {
                self.selection_order.retain(|m| *m != marker);
            }
        } else {
            self.selected.clear();
            self.selected.insert(marker);
            self.selection_order = vec![marker];
        }
        self.primary = self.selection_order.last().copied();
        self.labels.scroll_to = self.primary;
    }

    /// Box selection: replace the selection, or add to it with Ctrl. An empty box without
    /// Ctrl clears the selection (like a click on empty space).
    pub fn select_many(&mut self, mut markers: Vec<usize>, primary: Option<usize>, additive: bool) {
        for selection in &mut self.labels.list_selection { selection.end_range(); }
        self.clear_comment_selection();
        self.edit_selection = None;
        if !additive {
            self.clear_selection();
        } else {
            self.normalize_selection();
        }
        markers.sort_unstable();
        markers.dedup();
        for marker in markers {
            if self.selected.insert(marker) { self.selection_order.push(marker); }
        }
        if primary.is_some_and(|m| self.selected.contains(&m)) {
            self.primary = primary;
        } else {
            self.primary = self.selection_order.last().copied();
        }
        self.normalize_selection();
        self.labels.scroll_to = self.primary;
    }

    pub fn clear_comment_selection(&mut self) {
        if !self.comment_marker_draft {
            self.picked = None;
            self.comment_selection.clear();
        }
    }

    pub(crate) fn link_labeling_to_scene(&mut self, enabled: bool) {
        if !enabled { return; }
        self.labels.linked_pick = panels::LinkedLabelPick::default();
        let Some(index) = self.primary else { return };
        let Some(data) = self.data.as_ref() else { return };
        let Some(marker) = data.markers.get(index) else { return };
        let asset = marker.parent.filter(|uid| {
            !matches!(marker.kind, MarkerKind::Unlabeled | MarkerKind::Unknown)
                && (data.take.assets.iter().any(|a| a.uid == *uid)
                    || data.take.label_groups.iter().any(|a| a.uid == *uid))
        });
        self.labels.linked_pick = panels::LinkedLabelPick { asset, track: Some(marker.uid) };
        self.labels.collapsed.remove(&marker.group);
        self.labels.scroll_to = Some(index);
    }

    pub fn clear_selection(&mut self) {
        for selection in &mut self.labels.list_selection { selection.end_range(); }
        self.clear_comment_selection();
        self.edit_selection = None;
        self.selected.clear();
        self.selection_order.clear();
        self.primary = None;
    }

    /// The selection now (markers and the selected comment).
    pub fn selection(&self) -> Selection {
        Selection { selected: self.selected.clone(), order: self.ordered_selection(), primary: self.primary, comment: self.picked, comments: self.comment_selection.clone(), list_anchors: self.labels.list_selection.clone(), armed_label: self.armed_label, linked_pick: self.labels.linked_pick }
    }

    /// `selection() == *s`, compared in place: the undo history asks every frame.
    pub fn selection_is(&self, s: &Selection) -> bool {
        let Selection { selected, order, primary, comment, comments, list_anchors, armed_label, linked_pick } = s;
        self.selected == *selected && self.ordered_selection() == *order && self.primary == *primary && self.picked == *comment
            && self.comment_selection == *comments && self.labels.list_selection == *list_anchors
            && self.armed_label == *armed_label && self.labels.linked_pick == *linked_pick
    }

    /// Put a selection back (undo / redo) the way a click leaves it: Labels scrolls to the
    /// primary marker; the 3D, panes and graphs read `selected` / `primary` every frame.
    pub fn set_selection(&mut self, s: Selection) {
        self.edit_selection = None;
        self.selected = s.selected;
        self.selection_order = s.order;
        self.primary = s.primary;
        self.picked = s.comment;
        self.comment_selection = s.comments;
        self.labels.list_selection = s.list_anchors;
        self.armed_label = s.armed_label;
        self.labels.linked_pick = s.linked_pick;
        self.normalize_selection();
        self.labels.scroll_to = self.primary;
    }

    /// Names of the selected markers in Labels order (the order a new comment stores them in).
    pub fn selected_names(&self) -> Vec<String> {
        let Some(d) = &self.data else { return Vec::new() };
        self.selected.iter().filter_map(|&m| d.markers.get(m).map(|m| m.name.clone())).collect()
    }

    /// The markers comment `c` gets when the marker selection is changed by hand while it is
    /// selected (v0.17.1): the selected names in Labels order, then its names this file does
    /// not have (they cannot be chosen here, so they stay, in their order). None when that is
    /// the same set of names it has (its stored order is kept then).
    pub fn markers_for(&self, c: &comments::Comment) -> Option<Vec<String>> {
        let d = self.data.as_ref()?;
        let mut names = self.selected_names();
        names.extend(c.markers.iter().filter(|n| !d.markers.iter().any(|m| &m.name == *n)).cloned());
        let set = |v: &[String]| v.iter().cloned().collect::<BTreeSet<String>>();
        (set(&names) != set(&c.markers)).then_some(names)
    }

    /// Status bar words of the marker selection now: `Selection LKNE`, `Selection LKNE +2` (the
    /// primary marker's name first), `Selection cleared`.
    pub fn selection_words(&self) -> String {
        let Some(d) = &self.data else { return "Selection".into() };
        let first = self.primary.or_else(|| self.selected.iter().next().copied());
        match first.and_then(|m| d.markers.get(m)) {
            None => "Selection cleared".into(),
            Some(m) if self.selected.len() > 1 => format!("Selection {} +{}", m.name, self.selected.len() - 1),
            Some(m) => format!("Selection {}", m.name),
        }
    }

    /// Status bar words of the selected comment now (v0.17.1): `Comment 3 selected`,
    /// `Comment deselected`.
    pub fn picked_words(&self) -> String {
        match self.picked {
            Some(id) => format!("Comment {} selected", self.comments.list.number(id)),
            None => "Comment deselected".into(),
        }
    }

    /// Closest complete gap strictly ahead of or behind the playhead.
    pub(crate) fn jump_selected_gap(&mut self, forward: bool, now: f64) -> bool {
        let Some((first, last)) = self.next_selected_gap(forward) else { return false };
        self.set_range(first, last);
        let middle = first + (last - first) / 2;
        self.pb.step(middle - self.pb.frame, now);
        true
    }

    pub fn next_selected_gap(&self, forward: bool) -> Option<(i64, i64)> {
        let data = self.data.as_ref()?;
        let ranges = self.selected.iter().filter_map(|&index| Some(&data.markers.get(index)?.gaps));
        tak_core::view_data::closest_gap(ranges, self.pb.frame, forward)
    }

    /// Shift+F, done when the view is drawn next. Without marker positions there is nothing to
    /// fit, and a view turned by hand must not count as an untouched one.
    pub fn fit_all(&mut self) {
        if self.data.as_ref().is_some_and(|d| d.is_preview() || d.bounds.is_some()) { self.request_fit(FitTo::Take); }
    }

    /// Fit once the 3D size is known, when the view is drawn next. A hidden tab keeps it.
    pub fn request_fit(&mut self, to: FitTo) {
        self.fit_pending = true;
        self.fit_to = to;
    }

    fn bounds_of(&self, markers: impl IntoIterator<Item = usize>) -> Option<(Vec3, Vec3)> {
        let data = self.data.as_ref()?;
        let mut positions = markers.into_iter().filter_map(|index| data.markers.get(index)?.position(self.pb.frame));
        let first = positions.next()?;
        Some(positions.fold((first, first), |(lo, hi), point| (
            v3(lo.x.min(point.x), lo.y.min(point.y), lo.z.min(point.z)),
            v3(hi.x.max(point.x), hi.y.max(point.y), hi.z.max(point.z)),
        )))
    }

    /// Box of the selected points at the current frame.
    pub(crate) fn selected_bounds(&self) -> Option<(Vec3, Vec3)> {
        self.bounds_of(self.selected.iter().copied())
    }

    /// Box of the selected markers and the markers joined to them by sticks at the current frame,
    /// with room around it. One marker alone would fill the picture without telling what it
    /// belongs to. A marker that is missing here still leads to its neighbors. None: no marker of
    /// the group is at this frame.
    pub(crate) fn segment_bounds(&self) -> Option<(Vec3, Vec3)> {
        /// Diagonal in meters, about a foot with its shank. Smaller groups take in more neighbors.
        const SEGMENT: f32 = 0.45;
        const ROOM: f32 = 0.15;
        let data = self.data.as_ref()?;
        let mut group = self.selected.clone();
        let mut bounds;
        loop {
            let joined: Vec<usize> = data.sticks.iter().flat_map(|stick| {
                let meets = |end: &[usize]| end.iter().any(|index| group.contains(index));
                let (a, b) = (meets(&stick.a), meets(&stick.b));
                let other = if a == b { &[][..] } else if a { &stick.b } else { &stick.a };
                other.iter().copied()
            }).collect();
            let grown = !joined.is_empty();
            group.extend(joined);
            bounds = self.bounds_of(group.iter().copied());
            if !grown || bounds.is_some_and(|(lo, hi)| (hi - lo).length() >= SEGMENT) { break; }
        }
        let room = v3(ROOM, ROOM, ROOM);
        bounds.map(|(lo, hi)| (lo - room, hi + room))
    }

    /// Fit all selected points visible at the current frame.
    pub fn focus_selected(&mut self) {
        self.try_focus_selected();
    }

    pub(crate) fn try_focus_selected(&mut self) -> bool {
        if self.has_overlays() && !self.shown[0] { return false; }
        let Some((lo, hi)) = self.selected_bounds() else { return false };
        // Not drawn yet: the first fit replaces this camera, so it has to frame the same markers.
        if self.fit_pending { self.fit_to = FitTo::Selected; }
        let aspect = if self.scene_rect.is_positive() {
            self.scene_rect.width() / self.scene_rect.height().max(1.0)
        } else { 1.0 };
        self.cam.fit_box(lo, hi, aspect);
        true
    }
}
