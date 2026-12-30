//! Graph cells and their arrangement. Indexed channels; legacy name cells remain readable.
//! No samples or file paths are persisted.
//!
//! A `Layout` stores its cells in reading order (row by row). While the user has not picked a
//! shape (`chosen` = false) the cells are a stack: one column that fills top to bottom, then
//! the next column.
use crate::ui::graph::float::LaneSet;
use crate::model::views::MarkerIdentity;
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use tak_core::biomech::direction::Horizontal;
use tak_core::edit::Revision;
use tak_core::tak::{MarkerKind, Uid};
use tak_core::view_data::ViewData;

/// Most rows and most columns.
pub const SIDE: usize = 4;
pub const MAX_CELLS: usize = SIDE * SIDE;
pub const UNCERTAIN_GRAPH: &str = "어느 마커인지 구별할 수 없어요.";
pub const FULL: &str = "16 cells is the most. Close one with × first.";

/// X / Y / Z lines of a marker cell: bit k = axis k. Never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub struct Axes(u8);

impl Default for Axes {
    fn default() -> Self {
        Self(0b111)
    }
}
impl From<u8> for Axes {
    fn from(bits: u8) -> Self {
        match bits & 0b111 {
            0 => Self::default(),
            bits => Self(bits),
        }
    }
}
impl From<Axes> for u8 {
    fn from(axes: Axes) -> u8 {
        axes.0
    }
}
impl Axes {
    /// Axis `k` (0 = X, 1 = Y, 2 = Z) alone.
    pub fn only(k: usize) -> Self {
        assert!(k < 3);
        Self(1 << k)
    }
    pub fn has(self, k: usize) -> bool {
        k < 3 && self.0 & (1 << k) != 0
    }
    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }
    pub fn iter(self) -> impl Iterator<Item = usize> {
        (0..3).filter(move |&k| self.has(k))
    }
    /// X and Z changed places.
    fn turned(self) -> Self {
        Self(self.0 & 0b010 | (self.0 & 0b001) << 2 | (self.0 & 0b100) >> 2)
    }
    /// Line `k` switched; `None` when that was the last one.
    pub fn toggled(self, k: usize) -> Option<Self> {
        match self.0 ^ Self::only(k).0 {
            0 => None,
            bits => Some(Self(bits)),
        }
    }
}

/// The graph preset travels between files. Compare paths without putting a file address in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerBinding {
    file: [u8; 32],
    point: MarkerIdentity,
}

fn file_key(data: &ViewData) -> [u8; 32] {
    Sha256::digest(data.take.path.as_os_str().as_encoded_bytes()).into()
}

/// Saved inside app.ron. `Settings::device_layouts` is also read by v0.98.1 and older, which
/// know only the first three variants: never put another one there. `graph_layouts` and
/// `graph_start` are saved with `value_text` / `layouts_text`, so new variants are safe there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cell {
    Plate { device: String, lanes: LaneSet },
    Channel { device: String, channel: String },
    ChannelIndex { device: String, index: usize },
    /// Follows the selected (or locked) markers.
    Selected { axes: Axes },
    /// One fixed marker. `uid` finds it in the open file, also after a rename. Other files look up
    /// `group` (title) and `name`: the same UID is often another marker there, so a cell that
    /// leaves its file goes without (`Layout::by_name`).
    Marker {
        name: String,
        group: String,
        #[serde(skip)]
        uid: Option<Uid>,
        #[serde(default)]
        binding: Option<Box<MarkerBinding>>,
        axes: Axes,
    },
    /// The selected markers, X / Y / Z in one lane.
    Combined,
    Tracks,
    /// Center of mass. `axes`: file axes, whatever their lanes are called. `front`: the
    /// front-back axis of the file they were picked in, so AP stays AP in a file where the
    /// person faces along another axis (`com_axes`).
    Com { axes: Axes, #[serde(default)] front: Option<Horizontal> },
    /// Angle of one joint, X / Y / Z.
    Joint { joint: Joint, side: Side },
    /// Force of the ticked plates added up (`plates::Ticks`): some of Fx, Fy, Fz. Follows the
    /// ticks as `Selected` follows the selection.
    PlateSum {
        #[serde(deserialize_with = "force_lanes")]
        lanes: LaneSet,
    },
    /// Center of pressure of one plate, or with `None` of the ticked plates together.
    Cop { device: Option<String>, #[serde(default)] view: CopView },
}

/// How a COP cell shows its values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CopView {
    /// X above Y, over time.
    #[default]
    Time,
    /// Seen from above, with the plates. Its row is twice as high.
    Floor,
}
impl CopView {
    pub const ALL: [Self; 2] = [Self::Time, Self::Floor];
    pub fn name(self) -> &'static str {
        match self { Self::Time => "Time", Self::Floor => "Floor" }
    }
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.name().eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Joint { Hip, Knee, Ankle }
impl Joint {
    pub const ALL: [Self; 3] = [Self::Hip, Self::Knee, Self::Ankle];
    pub fn name(self) -> &'static str {
        match self { Self::Hip => "Hip", Self::Knee => "Knee", Self::Ankle => "Ankle" }
    }
    /// Its left and right cell.
    pub fn sides(self) -> [Cell; 2] {
        Side::ALL.map(|side| Cell::Joint { joint: self, side })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side { L, R }
impl Side {
    pub const ALL: [Self; 2] = [Self::L, Self::R];
    pub fn letter(self) -> &'static str {
        match self { Self::L => "L", Self::R => "R" }
    }
}

/// `L Knee`.
pub fn joint_name(joint: Joint, side: Side) -> &'static str {
    match (side, joint) {
        (Side::L, Joint::Hip) => "L Hip", (Side::L, Joint::Knee) => "L Knee", (Side::L, Joint::Ankle) => "L Ankle",
        (Side::R, Joint::Hip) => "R Hip", (Side::R, Joint::Knee) => "R Knee", (Side::R, Joint::Ankle) => "R Ankle",
    }
}

/// What the angle of a joint is. No word for the directions of X, Y and Z.
pub fn joint_about(joint: Joint, side: Side) -> String {
    let side = match side { Side::L => "left", Side::R => "right" };
    let (part, base) = match joint {
        Joint::Hip => ("thigh", "pelvis".to_owned()),
        Joint::Knee => ("shank", format!("{side} thigh")),
        Joint::Ankle => ("foot", format!("{side} shank")),
    };
    format!("{}{} {part} relative to {base} · order X-Y-Z · deg", side[..1].to_uppercase(), &side[1..])
}

pub const COM: &str = "Center of Mass";

/// Force only: a saved set with other lines keeps its force lines, or shows all three.
fn force_lanes<'de, D: serde::Deserializer<'de>>(from: D) -> Result<LaneSet, D::Error> {
    let saved: LaneSet = Deserialize::deserialize(from)?;
    Ok(saved.shown(LaneSet::first(3)))
}

impl Cell {
    /// COM lanes on these file axes, picked while the file's front-back axis was `front`.
    pub fn com(axes: Axes, front: Option<Horizontal>) -> Self {
        // All three, or up-down alone: the same lanes whichever axis is the front.
        let front = front.filter(|_| axes.has(0) != axes.has(2));
        Self::Com { axes, front }
    }
    /// File axes of a COM cell in a file whose front-back axis is `now`.
    pub fn com_axes(&self, now: Option<Horizontal>) -> Axes {
        match *self {
            Self::Com { axes, front } if front.is_some() && now.is_some() && front != now => axes.turned(),
            Self::Com { axes, .. } => axes,
            _ => Axes::default(),
        }
    }
    /// The saved device or marker name, for a cell this file cannot show.
    pub fn saved_name(&self) -> &str {
        match self {
            Self::Marker { name, .. } => name,
            Self::Selected { .. } => "Selected",
            Self::Combined => "Combined",
            Self::Tracks => "Tracks",
            Self::Com { .. } => COM,
            Self::Joint { joint, side } => joint_name(*joint, *side),
            Self::PlateSum { .. } | Self::Cop { device: None, .. } => "Combined plates",
            _ => self.device().unwrap_or_default(),
        }
    }
    pub fn device(&self) -> Option<&str> {
        match self {
            Self::Plate { device, .. }
            | Self::Channel { device, .. }
            | Self::ChannelIndex { device, .. } => Some(device),
            Self::Cop { device, .. } => device.as_deref(),
            Self::Selected { .. } | Self::Marker { .. } | Self::Combined | Self::Tracks
            | Self::Com { .. } | Self::Joint { .. } | Self::PlateSum { .. } => None,
        }
    }
    /// It shows samples of force plates or other devices, which arrive after the markers.
    fn needs_devices(&self) -> bool {
        matches!(self, Self::PlateSum { .. } | Self::Cop { .. }) || self.device().is_some()
    }
    /// The floor seen from above.
    pub fn is_floor(&self) -> bool {
        matches!(self, Self::Cop { view: CopView::Floor, .. })
    }
    /// Device and channels of a device cell, no channels for a COP cell. Marker cells: `marker`.
    pub fn resolve(&self, data: &ViewData) -> Option<(usize, Vec<usize>)> {
        let device = self.device()?;
        // Ambiguous names must not silently bind to an unrelated device/channel.
        let mut matches = data.devices.iter().enumerate().filter(|(di, d)| {
            d.title == device
                || (d.plate.is_none() && device == format!("아날로그 장치 {}", di + 1))
        });
        let (di, d) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let channels = match self {
            Self::Plate { lanes, .. } => {
                d.plate?;
                let channels: Vec<_> = lanes.iter().collect();
                if channels.is_empty() || channels.iter().any(|&ci| ci >= d.channels.len()) {
                    return None;
                }
                channels
            }
            Self::ChannelIndex { index, .. } => {
                d.channels.get(*index)?;
                vec![*index]
            }
            Self::Channel { channel, .. } => {
                let mut matches = d
                    .channels
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.name == *channel);
                let (ci, _) = matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                vec![ci]
            }
            Self::Cop { .. } => {
                d.plate?;
                vec![]
            }
            Self::Selected { .. } | Self::Marker { .. } | Self::Combined | Self::Tracks
            | Self::Com { .. } | Self::Joint { .. } | Self::PlateSum { .. } => {
                return None
            }
        };
        Some((di, channels))
    }
    /// The marker of a `Marker` cell: UID, else group and name, else a name used once. Several
    /// equal matches give `None`. Scans the marker list; every frame use `MarkerLookup`.
    /// This only finds what to draw, it never decides a marker's kind.
    pub fn marker(&self, data: &ViewData) -> Option<usize> {
        let Self::Marker { name, group, uid, binding, .. } = self else {
            return None;
        };
        if let Some(uid) = uid {
            return match data.marker_order_handle().get() {
                Some(order) => order.marker_by_uid.get(uid).copied(),
                None => data.markers.iter().position(|m| {
                    m.uid == *uid && (m.kind != MarkerKind::Unlabeled || m.n_samples != 0)
                }),
            };
        }
        if let Some(saved) = binding.as_ref().filter(|b| b.file == file_key(data)) {
            if saved.point == MarkerIdentity::Unavailable { return None; }
            let mut matches = data.markers.iter().enumerate().filter(|(_, m)| {
                (m.kind != MarkerKind::Unlabeled || m.n_samples != 0) && MarkerIdentity::of(data, m) == saved.point
            });
            let (i, _) = matches.next()?;
            return matches.next().is_none().then_some(i);
        }
        let named: Vec<_> = (0..data.markers.len())
            .filter(|&i| {
                let marker = &data.markers[i];
                marker.kind != MarkerKind::Unlabeled && marker.name == *name
            })
            .collect();
        let grouped: Vec<_> = named
            .iter()
            .copied()
            .filter(|&i| group_title(data, i) == group)
            .collect();
        match (&grouped[..], &named[..]) {
            ([one], _) | ([], [one]) => Some(*one),
            _ => None,
        }
    }
    /// Keep a refused pin visible instead of silently switching to the selection graph.
    fn uncertain(&self, data: &ViewData) -> bool {
        let Self::Marker { name, binding, .. } = self else { return false };
        binding.as_ref().is_some_and(|b| b.file == file_key(data))
            || data.markers.iter().filter(|m| m.kind != MarkerKind::Unlabeled && m.name == *name).nth(1).is_some()
    }
    /// This file has what the cell shows.
    pub fn fits(&self, data: &ViewData) -> bool {
        match self {
            Self::Selected { .. } | Self::Combined | Self::Tracks => true,
            Self::Marker { .. } => self.marker(data).is_some(),
            // Body values need a Skeleton. The cell itself says what else is missing.
            Self::Com { .. } | Self::Joint { .. } => !data.take.assets.is_empty(),
            Self::PlateSum { .. } | Self::Cop { device: None, .. } => crate::model::plates::usable(data).len() > 1,
            _ => self.resolve(data).is_some(),
        }
    }
    /// This cell lights `control` (what a click on a list name, letter or checkbox would add).
    /// A whole cell lights its name only, a one-line cell its letter only, so every lit control
    /// stands for one cell. `Selected` is the exception: its letters show its lines.
    fn lights(&self, control: &Self) -> bool {
        match (self, control) {
            (Self::Plate { device: a, lanes: x }, Self::Plate { device: b, lanes: y }) => {
                a == b && if y.len() == 1 { x == y } else { x.len() != 1 }
            }
            (Self::PlateSum { lanes: x }, Self::PlateSum { lanes: y }) => if y.len() == 1 { x == y } else { x.len() != 1 },
            (Self::Cop { device: a, .. }, Self::Cop { device: b, .. }) => a == b,
            (
                Self::Marker { name: an, group: ag, uid: au, axes: x, binding: ab },
                Self::Marker { name: bn, group: bg, uid: bu, axes: y, binding: bb },
            ) => {
                let same = match (au, bu) {
                    (Some(a), Some(b)) => a == b,
                    _ if ab.is_some() || bb.is_some() => ab == bb,
                    _ => an == bn && ag == bg,
                };
                same && if y.len() == 1 { x == y } else { x.len() != 1 }
            }
            (Self::Selected { axes: x }, Self::Selected { axes: y }) => {
                y.len() != 1 || y.iter().all(|k| x.has(k))
            }
            // A list control stands for lines of the file on screen.
            (Self::Com { .. }, Self::Com { axes: y, front }) => {
                let x = self.com_axes(*front);
                if y.len() == 1 { x == *y } else { x.len() != 1 }
            }
            _ => self == control,
        }
    }
}

impl Cell {
    /// Which line each lane of this cell shows: axis or plate channel.
    pub fn lines(&self) -> Vec<usize> {
        match self {
            Self::Selected { axes } | Self::Marker { axes, .. } | Self::Com { axes, .. } => axes.iter().collect(),
            Self::Joint { .. } => vec![0, 1, 2],
            Self::Plate { lanes, .. } | Self::PlateSum { lanes } => lanes.iter().collect(),
            Self::Cop { .. } => vec![0, 1],
            _ => vec![0],
        }
    }
    /// The same thing, maybe with other lines.
    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Selected { .. }, Self::Selected { .. }) | (Self::PlateSum { .. }, Self::PlateSum { .. }) => true,
            (Self::Cop { device: a, .. }, Self::Cop { device: b, .. }) => a == b,
            (Self::Plate { device: a, .. }, Self::Plate { device: b, .. }) => a == b,
            (Self::Marker { name: an, group: ag, uid: au, binding: ab, .. }, Self::Marker { name: bn, group: bg, uid: bu, binding: bb, .. }) => {
                an == bn && ag == bg && au == bu && ab == bb
            }
            _ => self == other,
        }
    }
}

/// For each new place, the old place of the same cell. Places change when a stack shrinks or
/// opens a column, so curves, value zoom and the enlarged cell are carried over with this.
pub fn moved(old: &[Option<Cell>], new: &[Option<Cell>]) -> Vec<Option<usize>> {
    let mut used = vec![false; old.len()];
    let mut from = vec![None; new.len()];
    let steps: [fn(usize, usize, &Cell, &Cell) -> bool; 3] = [
        |at, was, new, old| at == was && new == old,
        |_, _, new, old| new == old,
        // Another line switched on or off in place.
        |at, was, new, old| at == was && new.same_source(old),
    ];
    for step in steps {
        for (at, cell) in new.iter().enumerate() {
            let Some(cell) = cell.as_ref().filter(|_| from[at].is_none()) else { continue };
            let found = (0..old.len()).find(|&was| !used[was] && old[was].as_ref().is_some_and(|o| step(at, was, cell, o)));
            if let Some(was) = found {
                used[was] = true;
                from[at] = found;
            }
        }
    }
    from
}

fn group_title(data: &ViewData, marker: usize) -> &str {
    data.groups
        .get(data.markers[marker].group)
        .map_or("", |g| g.title.as_str())
}

/// A fixed cell for `marker`.
pub fn marker_cell(data: &ViewData, marker: usize, axes: Axes) -> Option<Cell> {
    let m = data.markers.get(marker)?;
    Some(Cell::Marker {
        name: m.name.clone(),
        group: group_title(data, marker).to_owned(),
        uid: Some(m.uid),
        binding: Some(Box::new(MarkerBinding { file: file_key(data), point: MarkerIdentity::of(data, m) })),
        axes,
    })
}

/// `Cell::marker` for drawing: one scan per cell after the file or its markers change. Keep one
/// per view.
#[derive(Default)]
pub struct MarkerLookup {
    key: Option<(usize, usize, Option<Revision>, usize)>,
    /// Include the saved point so two unresolved cells never share a lookup by name.
    found: Vec<(Cell, Option<(usize, Uid)>)>,
    /// Names not found because several markers have them.
    several: Vec<(String, String)>,
    #[cfg(test)]
    scans: usize,
}
impl MarkerLookup {
    /// Why `find` just gave nothing.
    pub fn why(&self, cell: &Cell) -> &'static str {
        match cell {
            Cell::Marker { name, group, .. } if self.several.iter().any(|(n, g)| n == name && g == group) => UNCERTAIN_GRAPH,
            _ => "Not in this file",
        }
    }
    pub fn find(&mut self, data: &std::sync::Arc<ViewData>, file_id: usize, cell: &Cell) -> Option<usize> {
        let Cell::Marker { name, group, .. } = cell else {
            return None;
        };
        let key = (file_id, std::sync::Arc::as_ptr(data) as usize, data.edit_revision, data.markers.len());
        if self.key != Some(key) {
            self.key = Some(key);
            self.found.clear();
            self.several.clear();
        }
        let known = self.found.iter().find(|(key, _)| key == cell);
        if let Some((_, found)) = known {
            match found {
                None => return None,
                Some((i, uid)) if data.markers.get(*i).is_some_and(|m| m.uid == *uid) => return Some(*i),
                Some(_) => self.found.clear(),
            }
        }
        #[cfg(test)]
        {
            self.scans += 1;
        }
        let found = cell.marker(data);
        if found.is_none() && cell.uncertain(data) {
            self.several.push((name.clone(), group.clone()));
        }
        self.found.push((
            cell.clone(),
            found.map(|i| (i, data.markers[i].uid)),
        ));
        found
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Option<Cell>>,
    /// The user picked this shape: it stays, with empty cells, when cells close.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
}

/// What a click on a list control did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clicked {
    /// Cell added here.
    Added(usize),
    /// The cell that was here is gone.
    Closed(usize),
    /// A line of the `Selected` cell here was switched.
    Lines(usize),
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            name: String::new(),
            rows: 2,
            cols: 2,
            cells: vec![None; 4],
            chosen: false,
        }
    }
}
/// Cell places in the order a stack fills: down each column, then the next column.
fn stack_order(rows: usize, cols: usize) -> impl Iterator<Item = usize> {
    (0..cols).flat_map(move |col| (0..rows).map(move |row| row * cols + col))
}
/// The arrangement rules of the GRAPH pane. Each call is one user gesture, so one undo step.
impl Layout {
    /// How many cells high each row is: a floor seen from above takes two.
    pub fn row_units(&self) -> [usize; SIDE] {
        std::array::from_fn(|row| {
            let cells = self.cells.iter().skip(row * self.cols).take(self.cols);
            1 + usize::from(row < self.rows && cells.flatten().any(Cell::is_floor))
        })
    }
    /// Cells without a chosen shape; the first sixteen.
    pub fn stacked(cells: Vec<Cell>) -> Self {
        let rows = cells.len().clamp(1, SIDE);
        let cols = cells.len().div_ceil(SIDE).clamp(1, SIDE);
        let mut out = Self {
            name: String::new(),
            rows,
            cols,
            cells: vec![None; rows * cols],
            chosen: false,
        };
        for (at, cell) in stack_order(rows, cols).zip(cells) {
            out.cells[at] = Some(cell);
        }
        out
    }
    /// Shape menu `Channels`, and the first GRAPH ever opened.
    pub fn channels() -> Self {
        Self::stacked(vec![Cell::Selected { axes: Axes::default() }])
    }
    /// The three GRAPH layouts from before the cells.
    pub fn of(old: crate::ui::graph::tracks::Layout) -> Self {
        use crate::ui::graph::tracks::Layout as Old;
        match old {
            Old::Channels => Self::channels(),
            Old::Combined => Self::stacked(vec![Cell::Combined]),
            Old::Tracks => Self::stacked(vec![Cell::Tracks]),
        }
    }
    /// Shape menu `Force plates`: every plate, one cell each.
    pub fn plates(data: &ViewData) -> Self {
        Self::stacked(
            (0..data.devices.len())
                .filter(|&di| data.devices[di].plate.is_some())
                .flat_map(|di| items(data, di))
                .collect(),
        )
    }
    /// `Fill grid`: the device's first sixteen channels replace all cells.
    pub fn fill_grid(&mut self, data: &ViewData, di: usize) {
        self.fill_device(data, di);
        self.chosen = true;
    }
    /// What a view shows first: the last used arrangement when this file has all of it, else
    /// the selected markers. `None` = devices or markers are still loading, ask again later.
    pub fn first(start: &Layout, data: &ViewData) -> Option<Self> {
        let mut layout = start.clone().by_name();
        layout.normalize();
        layout.name.clear();
        let mut missing = layout.cells.iter().flatten().filter(|c| !c.fits(data)).peekable();
        if missing.peek().is_none() {
            layout.canonicalize(data);
            return Some(layout);
        }
        if data.is_preview() || data.analog_pending && missing.any(Cell::needs_devices) {
            return None;
        }
        if layout.cells.iter().flatten().any(|cell| cell.uncertain(data) && !cell.fits(data)) {
            layout.canonicalize(data);
            return Some(layout);
        }
        Some(Self::channels())
    }
    /// A saved layout, ready to show. Its shape counts as chosen.
    pub fn loaded(&self, data: &ViewData) -> Self {
        let mut out = self.clone().by_name();
        out.normalize();
        out.canonicalize(data);
        out.chosen = true;
        out
    }
    /// To keep beyond this file: markers under the names they have now, COM lanes with the
    /// front-back axis `front` that names them.
    pub fn remembered(&self, data: &ViewData, front: Option<Horizontal>) -> Self {
        let mut out = self.clone();
        out.canonicalize(data);
        for cell in out.cells.iter_mut().flatten() {
            if matches!(cell, Cell::Com { .. }) && front.is_some() { *cell = Cell::com(cell.com_axes(front), front); }
        }
        out.by_name()
    }
    /// Drop the live editor UID. A file-scoped binding can still identify the original point.
    pub fn by_name(mut self) -> Self {
        for cell in self.cells.iter_mut().flatten() {
            if let Cell::Marker { uid, .. } = cell { *uid = None; }
        }
        self
    }
    /// The first cell, in reading order, that lights this list control. For the letters of the
    /// `Selected` row too.
    pub fn lit(&self, control: &Cell) -> Option<usize> {
        self.cells
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.lights(control)))
    }
    /// Click on a list name, letter or checkbox. `control` = the cell it stands for: whole
    /// (`Axes::default()`, `items`) for a name, one line for a letter. Lit → its cell goes, dark →
    /// one cell is added. Letters of the `Selected` row switch lines instead. `Err` = the note.
    pub fn click(&mut self, control: &Cell) -> Result<Clicked, &'static str> {
        if let Cell::Selected { axes: line } = control {
            let here = self.cells.iter().position(|c| matches!(c, Some(Cell::Selected { .. })));
            if let (1, Some(at)) = (line.len(), here) {
                let Some(Cell::Selected { axes }) = &mut self.cells[at] else { unreachable!() };
                let next = line.iter().next().and_then(|k| axes.toggled(k));
                if let Some(next) = next {
                    *axes = next;
                    return Ok(Clicked::Lines(at));
                }
                self.close(at);
                return Ok(Clicked::Closed(at));
            }
        }
        if let Some(at) = self.lit(control) {
            self.close(at);
            return Ok(Clicked::Closed(at));
        }
        self.add(control.clone()).map(Clicked::Added)
    }
    /// Click on the name of a joint: both sides, as its two letters would. Both lit → both close.
    pub fn click_joint(&mut self, joint: Joint) -> Result<Clicked, &'static str> {
        let dark: Vec<_> = joint.sides().into_iter().filter(|side| self.lit(side).is_none()).collect();
        if self.cells.iter().flatten().count() + dark.len() > MAX_CELLS { return Err(FULL); }
        let mut last = None;
        if dark.is_empty() {
            for side in joint.sides() { last = Some(self.click(&side)?); }
        } else {
            for side in dark { last = Some(Clicked::Added(self.add(side)?)); }
        }
        Ok(last.expect("a joint has two sides"))
    }
    /// `Fill grid` of the joint angles: hip, knee and ankle, left above right.
    pub fn fill_joints(&mut self) {
        let cells = Side::ALL.into_iter().flat_map(|side| Joint::ALL.map(|joint| Some(Cell::Joint { joint, side }))).collect();
        *self = Self { name: std::mem::take(&mut self.name), rows: 2, cols: 3, cells, chosen: true };
    }
    /// Add one cell and return its place. A stack grows by one; a chosen shape fills its first
    /// empty cell, then gets a row (up to 4), then a column (up to 4), and no cell moves.
    /// `Err` = the note to show; nothing changed. A second Tracks cell is not added.
    pub fn add(&mut self, cell: Cell) -> Result<usize, &'static str> {
        if cell == Cell::Tracks {
            if let Some(at) = self.lit(&cell) {
                return Ok(at);
            }
        }
        if self.cells.iter().flatten().count() >= MAX_CELLS {
            return Err(FULL);
        }
        if !self.chosen {
            let mut cells = self.take_stack();
            cells.push(cell);
            let last = cells.len() - 1;
            self.stack(cells);
            return Ok(stack_order(self.rows, self.cols).nth(last).unwrap());
        }
        if self.cells.iter().all(Option::is_some) {
            if self.rows < SIDE {
                self.rows += 1;
                self.cells.resize(self.rows * self.cols, None);
            } else {
                for row in (0..self.rows).rev() {
                    self.cells.insert((row + 1) * self.cols, None);
                }
                self.cols += 1;
            }
        }
        let at = self.cells.iter().position(Option::is_none).unwrap();
        self.cells[at] = Some(cell);
        Ok(at)
    }
    /// × on a cell. A stack closes the gap; a chosen shape keeps an empty cell.
    pub fn close(&mut self, at: usize) {
        if let Some(slot) = self.cells.get_mut(at) {
            *slot = None;
            self.restack();
        }
    }
    /// A square of the shape menu. Filled cells keep their reading order from the top left; what
    /// does not fit is dropped.
    pub fn reshape(&mut self, rows: usize, cols: usize) {
        self.rows = rows.clamp(1, SIDE);
        self.cols = cols.clamp(1, SIDE);
        self.chosen = true;
        self.cells = std::mem::take(&mut self.cells).into_iter().flatten().map(Some).collect();
        self.cells.resize(self.rows * self.cols, None);
    }
    /// Dragged names let go on cell `at`: the first replaces it. More channels of one device go
    /// to later empty cells of a chosen shape (`destinations`), or to the end of a stack, up to
    /// sixteen cells.
    pub fn drop_on(&mut self, at: usize, items: &[Cell]) {
        if at >= self.cells.len() || items.is_empty() {
            return;
        }
        if items.contains(&Cell::Tracks) {
            for (i, slot) in self.cells.iter_mut().enumerate() {
                if i != at && *slot == Some(Cell::Tracks) {
                    *slot = None;
                }
            }
        }
        if self.chosen {
            self.place(at, items);
            return;
        }
        let mut rest = items;
        if self.cells[at].is_some() {
            self.cells[at] = Some(items[0].clone());
            rest = &items[1..];
        }
        let mut cells = self.take_stack();
        cells.extend_from_slice(rest);
        self.stack(cells);
    }
    /// A cell's chip let go on another cell: swap, or move into an empty one.
    pub fn move_cell(&mut self, from: usize, to: usize) {
        self.move_or_swap(from, to);
        self.restack();
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.cells.iter().all(Option::is_none)
    }
    fn take_stack(&mut self) -> Vec<Cell> {
        let order: Vec<_> = stack_order(self.rows, self.cols).collect();
        order.into_iter().filter_map(|at| self.cells.get_mut(at)?.take()).collect()
    }
    fn stack(&mut self, cells: Vec<Cell>) {
        let name = std::mem::take(&mut self.name);
        *self = Self { name, ..Self::stacked(cells) };
    }
    fn restack(&mut self) {
        if !self.chosen {
            let cells = self.take_stack();
            self.stack(cells);
        }
    }
}
impl Layout {
    pub fn normalize(&mut self) {
        self.rows = self.rows.clamp(1, SIDE);
        self.cols = self.cols.clamp(1, SIDE);
        self.cells.resize(self.rows * self.cols, None);
        // All Tracks cells would share one state: keep the first.
        for slot in self.cells.iter_mut().filter(|c| **c == Some(Cell::Tracks)).skip(1) {
            *slot = None;
        }
    }
    pub fn resize(&mut self, n: usize) {
        self.rows = n;
        self.cols = n;
        self.normalize();
    }
    /// Force plates, then other channels, up to sixteen cells: what benchmarks show.
    pub fn default_for(data: &ViewData) -> Self {
        let mut out = Self::default();
        let items: Vec<_> = data
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.plate.is_some())
            .flat_map(|(di, _)| items(data, di))
            .chain(
                data.devices
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.plate.is_none())
                    .flat_map(|(di, _)| items(data, di)),
            )
            .take(16)
            .collect();
        out.resize(if items.len() <= 4 {
            2
        } else if items.len() <= 9 {
            3
        } else {
            4
        });
        for (cell, item) in out.cells.iter_mut().zip(items) {
            *cell = Some(item);
        }
        out
    }
    /// Upgrade resolvable legacy identities when loading/saving; retain absent identities.
    /// Fixed markers take the UID, name and group they have in this file now.
    pub fn canonicalize(&mut self, data: &ViewData) {
        for slot in &mut self.cells {
            if let Some(cell @ Cell::Marker { axes, .. }) = slot.as_ref() {
                if let Some(marker) = cell.marker(data) {
                    *slot = marker_cell(data, marker, *axes);
                }
                continue;
            }
            if let Some(cell @ Cell::Channel { .. }) = slot.as_ref() {
                if let Some((di, channels)) = cell.resolve(data) {
                    *slot = Some(Cell::ChannelIndex {
                        device: data.devices[di].title.clone(),
                        index: channels[0],
                    });
                }
            }
        }
    }
    /// Same destination plan drives paint and release; occupied later cells stay untouched.
    pub fn destinations(&self, at: usize, count: usize) -> Vec<usize> {
        if at >= self.cells.len() || count == 0 {
            return vec![];
        }
        std::iter::once(at)
            .chain((at + 1..self.cells.len()).filter(|&i| self.cells[i].is_none()))
            .take(count)
            .collect()
    }
    pub fn move_or_swap(&mut self, from: usize, to: usize) {
        if from < self.cells.len() && to < self.cells.len() && self.cells[from].is_some() {
            self.cells.swap(from, to);
        }
    }
    pub fn fill_device(&mut self, data: &ViewData, di: usize) {
        let items = items(data, di);
        let count = items.len().min(16);
        let n = (1..=4).find(|n| n * n >= count).unwrap_or(4);
        self.resize(n);
        self.cells.fill(None);
        for (slot, item) in self.cells.iter_mut().zip(items) {
            *slot = Some(item);
        }
    }
    /// First item replaces the target, later items fill following empty cells only.
    pub fn place(&mut self, at: usize, items: &[Cell]) {
        if at >= self.cells.len() || items.is_empty() {
            return;
        }
        for (at, item) in self.destinations(at, items.len()).into_iter().zip(items) {
            self.cells[at] = Some(item.clone());
        }
    }
}

/// `Settings::graph_layouts`: every layout is saved as its own text. One bad value inside app.ron
/// makes the whole file unreadable, and the app then starts with default settings, without the
/// user's folders. As text, a cell kind this version does not know costs that layout only.
pub mod layouts_text {
    use super::Layout;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(layouts: &Option<Vec<Layout>>, s: S) -> Result<S::Ok, S::Error> {
        let texts = layouts.as_ref().map(|l| l.iter().map(ron::to_string).collect::<Result<Vec<_>, _>>());
        texts.transpose().map_err(serde::ser::Error::custom)?.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Layout>>, D::Error> {
        let texts = Option::<Vec<String>>::deserialize(d)?;
        Ok(texts.map(|t| t.iter().filter_map(|t| ron::from_str(t).ok()).collect()))
    }
}
/// One value of a setting (`graph_start`, `graph_place`), saved like `layouts_text`. Anything that
/// is not such a text, or a text this version does not know, reads as `None`.
pub mod value_text {
    use serde::{de, de::DeserializeOwned, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(value: &Option<T>, s: S) -> Result<S::Ok, S::Error> {
        value.as_ref().map(ron::to_string).transpose().map_err(serde::ser::Error::custom)?.serialize(s)
    }
    pub fn deserialize<'de, T: DeserializeOwned, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
        Ok(d.deserialize_any(Text)?.and_then(|text| ron::from_str(&text).ok()))
    }

    struct Text;
    impl<'de> de::Visitor<'de> for Text {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a saved value") }
        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> { Ok(Some(v.to_owned())) }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> { Ok(None) }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> { Ok(None) }
        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> { d.deserialize_any(self) }
        fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(de::IgnoredAny).map(|_| None)
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_element::<de::IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_entry::<de::IgnoredAny, de::IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
}

pub fn items(data: &ViewData, di: usize) -> Vec<Cell> {
    let Some(d) = data.devices.get(di) else {
        return vec![];
    };
    if d.plate.is_some() && !d.channels.is_empty() {
        vec![Cell::Plate {
            device: d.title.clone(),
            lanes: LaneSet::default().shown(LaneSet::first(d.channels.len())),
        }]
    } else {
        d.channels
            .iter()
            .enumerate()
            .map(|(index, _)| Cell::ChannelIndex {
                device: d.title.clone(),
                index,
            })
            .collect()
    }
}
pub fn channel(data: &ViewData, di: usize, ci: usize) -> Option<Cell> {
    let d = data.devices.get(di)?;
    if d.plate.is_some() && ci < 6 {
        Some(Cell::Plate {
            device: d.title.clone(),
            lanes: LaneSet::only(ci),
        })
    } else {
        d.channels.get(ci)?;
        Some(Cell::ChannelIndex {
            device: d.title.clone(),
            index: ci,
        })
    }
}

/// Small metadata only; app.ron never contains samples or modified file channel names.
pub type ChannelNames =
    std::collections::BTreeMap<String, std::collections::BTreeMap<usize, String>>;
pub fn display_name<'a>(
    names: &'a ChannelNames,
    data: &'a ViewData,
    di: usize,
    ci: usize,
) -> &'a str {
    names
        .get(&data.devices[di].title)
        .and_then(|n| n.get(&ci))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(&data.devices[di].channels[ci].name)
}

#[derive(Default)]
pub struct Probe {
    pub size: Option<usize>,
    pub fill: Option<usize>,
    pub names: Vec<(usize, usize, String)>,
    pub drag: Option<(usize, usize)>,
    pub cells: Option<String>,
    pub folded: bool,
    pub pane: Option<[f32; 2]>,
}
pub static PROBE: std::sync::OnceLock<Probe> = std::sync::OnceLock::new();
pub const DEVICE_GRIDS: [&str; 4] = ["1x1", "2x2", "3x3", "4x4"];
pub fn take_probe(args: &mut Vec<String>) -> Result<(), String> {
    let mut probe = Probe::default();
    let mut i = 1;
    while i < args.len() {
        let flag = args[i].as_str();
        if !matches!(
            flag,
            "--device-grid"
                | "--device-cells"
                | "--device-list"
                | "--device-pane-size"
                | "--device-fill"
                | "--channel-names"
                | "--device-drag"
        ) {
            i += 1;
            continue;
        }
        let value = args.get(i + 1).ok_or("Missing device grid argument")?;
        match flag {
            "--device-fill" => {
                probe.fill = Some(value.parse().map_err(|_| "Fill device index required")?);
                probe.size.get_or_insert(4);
            }
            "--channel-names" => {
                for item in value.split(',') {
                    let (key, name) = item
                        .split_once('=')
                        .ok_or("Names: device:channel=Name,...")?;
                    let (di, ci) = key
                        .split_once(':')
                        .ok_or("Names: device:channel=Name,...")?;
                    probe.names.push((
                        di.parse().map_err(|_| "Invalid device")?,
                        ci.parse().map_err(|_| "Invalid channel")?,
                        name.to_owned(),
                    ));
                }
            }
            "--device-drag" => {
                let (di, at) = value.split_once(':').ok_or("Drag: device:target-cell")?;
                probe.drag = Some((
                    di.parse().map_err(|_| "Invalid device")?,
                    at.parse().map_err(|_| "Invalid target")?,
                ));
            }
            "--device-grid" => {
                probe.size = Some(DEVICE_GRIDS.iter().position(|s| *s == value.as_str())
                    .ok_or("Grid must be 1x1, 2x2, 3x3 or 4x4")? + 1)
            }
            "--device-cells" => {
                for part in value.split(',') {
                    if matches!(part, "empty" | "missing") {
                        continue;
                    }
                    if !is_device_word(part) {
                        return Err(
                            "Cells: plate:N[:lane], ch:device:channel, empty, missing".into()
                        );
                    }
                }
                probe.cells = Some(value.clone());
            }
            "--device-list" if value == "folded" => probe.folded = true,
            "--device-pane-size" => {
                let (w, h) = value.split_once('x').ok_or("Pane size: WIDTHxHEIGHT")?;
                let size = [
                    w.parse::<f32>().map_err(|_| "Invalid width")?,
                    h.parse::<f32>().map_err(|_| "Invalid height")?,
                ];
                if size
                    .iter()
                    .any(|v| !v.is_finite() || *v < 100.0 || *v > 4096.0)
                {
                    return Err("Pane size must be 100..4096".into());
                }
                probe.pane = Some(size);
            }
            _ => return Err("Use --device-list folded".into()),
        }
        args.drain(i..i + 2);
    }
    if (probe.size.is_some()
        || probe.cells.is_some()
        || probe.folded
        || probe.pane.is_some()
        || !probe.names.is_empty()
        || probe.drag.is_some())
        && !args
            .iter()
            .any(|a| matches!(a.as_str(), "--bench" | "--screenshot"))
    {
        return Err("Device grid probe requires --bench or --screenshot".into());
    }
    let _ = PROBE.set(probe);
    Ok(())
}
/// `plate:N[:lane]` or `ch:device:channel`.
fn is_device_word(word: &str) -> bool {
    let p: Vec<_> = word.split(':').collect();
    (p[0] == "plate" && (p.len() == 2 || p.len() == 3) || p[0] == "ch" && p.len() == 3)
        && p[1..].iter().all(|n| n.parse::<usize>().is_ok())
}
/// The cell of a checked device word; a cell no file has when the word is `missing` or this file
/// lacks it.
fn device_word(data: &ViewData, word: &str) -> Cell {
    let p: Vec<_> = word.split(':').collect();
    let n = |k: usize| p.get(k).and_then(|n| n.parse::<usize>().ok());
    let found = match (p[0], n(1), n(2)) {
        ("plate", Some(plate), lane) => data
            .devices
            .iter()
            .position(|d| d.plate == Some(plate))
            .and_then(|di| match lane {
                Some(lane) => Some(lane).filter(|&ci| ci < 6).and_then(|ci| channel(data, di, ci)),
                None => items(data, di).into_iter().next(),
            }),
        ("ch", Some(di), Some(ci)) => channel(data, di, ci),
        _ => None,
    };
    found.unwrap_or_else(|| Cell::Channel {
        device: "Missing device".into(),
        channel: "Missing channel".into(),
    })
}

/// `--graph-cells 4x1:sel:y,plate:0:2,ch:3:0`, `--graph-list open`, `--graph-enlarge N`,
/// `--combine 1,2`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphProbe {
    cells: Option<(usize, usize, Vec<String>)>,
    /// Floor numbers of the ticked plates.
    combine: Option<Vec<u32>>,
    pub list_open: bool,
    /// Cell to enlarge, counted from 0 in reading order.
    pub enlarge: Option<usize>,
    /// A menu or box to draw open.
    pub open: Option<Open>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Shape,
    Save,
    Filter,
}
/// The cell options of this run (`main`).
pub static GRAPH_PROBE: std::sync::OnceLock<GraphProbe> = std::sync::OnceLock::new();
/// Take the cell options out of `args`; `None` when there are none.
pub fn take_graph_probe(args: &mut Vec<String>) -> Result<Option<GraphProbe>, String> {
    const CELLS: &str = "Cells: ROWSxCOLS:cell,... with sel[:xyz], marker:NAME[:xyz], com[:xyz], combined, tracks, plate:N[:lane], plates[:lane], cop[:N][:time|floor], ch:device:channel, empty, missing";
    let mut probe = GraphProbe::default();
    let mut i = 1;
    while i < args.len() {
        if !matches!(args[i].as_str(), "--graph-cells" | "--graph-list" | "--graph-enlarge" | "--graph-open" | "--combine") {
            i += 1;
            continue;
        }
        let value = args.get(i + 1).ok_or("Missing graph cell argument")?;
        match args[i].as_str() {
            "--graph-cells" => {
                let (shape, words) = value.split_once(':').ok_or(CELLS)?;
                let [rows, cols] = tak_core::cli_args::size(shape)
                    .filter(|[r, c]| (1..=SIDE).contains(r) && (1..=SIDE).contains(c))
                    .ok_or("Graph shape must be 1x1 to 4x4, rows first")?;
                let words: Vec<String> = words.split(',').map(str::to_owned).collect();
                if words.len() > rows * cols {
                    return Err("More cells than the graph shape holds".into());
                }
                if !words.iter().all(|w| is_graph_word(w)) {
                    return Err(CELLS.into());
                }
                probe.cells = Some((rows, cols, words));
            }
            "--combine" => {
                let numbers = tak_core::cli_args::plate_numbers(value);
                probe.combine = Some(numbers.ok_or("--combine 뒤에 서로 다른 힘판 번호를 써 주세요. 예: 1,2")?);
            }
            "--graph-list" if value == "open" => probe.list_open = true,
            "--graph-list" => return Err("Use --graph-list open".into()),
            "--graph-open" => {
                probe.open = Some(match value.as_str() {
                    "shape" => Open::Shape,
                    "save" => Open::Save,
                    "filter" => Open::Filter,
                    _ => return Err("Use --graph-open shape, save or filter".into()),
                })
            }
            _ => probe.enlarge = Some(value.parse().map_err(|_| "Enlarge: cell number from 0")?),
        }
        args.drain(i..i + 2);
    }
    if probe == GraphProbe::default() {
        return Ok(None);
    }
    if !args.iter().any(|a| matches!(a.as_str(), "--bench" | "--screenshot" | "--bench-value-zoom" | "--bench-time-zoom" | "--bench-pan" | "--bench-paging")) {
        return Err("Graph cell options require --bench, a graph gesture benchmark or --screenshot".into());
    }
    if let Some(at) = probe.enlarge {
        if !probe.cells.as_ref().is_some_and(|(rows, cols, _)| at < rows * cols) {
            return Err("--graph-enlarge needs --graph-cells with that cell".into());
        }
    }
    Ok(Some(probe))
}
/// `xy` → those lines; `None` when it is anything else.
fn axes_word(word: &str) -> Option<Axes> {
    let mut bits = 0;
    for letter in word.chars() {
        let bit = 1 << "xyz".find(letter)?;
        if bits & bit != 0 {
            return None;
        }
        bits |= bit;
    }
    (bits != 0).then_some(Axes(bits))
}
/// Marker name and lines. A name may hold `:`; only a last part made of x, y, z names lines.
fn marker_word(word: &str) -> Option<(&str, Axes)> {
    let word = word.strip_prefix("marker:").filter(|w| !w.is_empty())?;
    Some(match word.rsplit_once(':') {
        Some((name, axes)) if !name.is_empty() && axes_word(axes).is_some() => {
            (name, axes_word(axes).unwrap())
        }
        _ => (word, Axes::default()),
    })
}
/// `lknee` → that joint-angle cell.
fn joint_word(word: &str) -> Option<Cell> {
    Joint::ALL.into_iter().flat_map(Joint::sides).find(|cell| cell.saved_name().replace(' ', "").eq_ignore_ascii_case(word))
}
/// `plates`, `plates:2`: force of the ticked plates or one line of it. `cop`, `cop:floor`: their
/// center of pressure. `cop:0`, `cop:0:floor`: that of one plate, counted as in `plate:0`.
enum PlateWord {
    Sum(LaneSet),
    Cop(Option<usize>, CopView),
}
fn plates_word(word: &str) -> Option<PlateWord> {
    let mut parts = word.split(':');
    let first = parts.next()?;
    let rest: Vec<_> = parts.collect();
    Some(match (first, &rest[..]) {
        ("plates", []) => PlateWord::Sum(LaneSet::first(3)),
        ("plates", [lane]) => PlateWord::Sum(LaneSet::only(lane.parse().ok().filter(|&lane| lane < 3)?)),
        ("cop", []) => PlateWord::Cop(None, CopView::Time),
        ("cop", [one]) => CopView::parse(one).map_or_else(|| Some(PlateWord::Cop(Some(one.parse().ok()?), CopView::Time)), |view| Some(PlateWord::Cop(None, view)))?,
        ("cop", [plate, name]) => PlateWord::Cop(Some(plate.parse().ok()?), CopView::parse(name)?),
        _ => return None,
    })
}
/// The cell of such a word in this file.
pub fn plates_cell(data: &ViewData, word: &str) -> Option<Cell> {
    Some(match plates_word(word)? {
        PlateWord::Sum(lanes) => Cell::PlateSum { lanes },
        PlateWord::Cop(plate, view) => Cell::Cop { view, device: plate.map(|plate| {
            let device = data.devices.iter().find(|d| d.plate == Some(plate));
            device.map_or("Missing device".into(), |d| d.title.clone())
        }) },
    })
}
fn is_graph_word(word: &str) -> bool {
    matches!(word, "sel" | "com" | "combined" | "tracks" | "empty" | "missing")
        || joint_word(word).is_some()
        || word.strip_prefix("sel:").or(word.strip_prefix("com:")).is_some_and(|a| axes_word(a).is_some())
        || marker_word(word).is_some()
        || plates_word(word).is_some()
        || is_device_word(word)
}
impl GraphProbe {
    /// The plates `--combine` ticks in this file.
    pub fn ticks(&self, data: &ViewData) -> Option<Result<crate::model::plates::Ticks, String>> {
        Some(crate::model::plates::titles(data, self.combine.as_ref()?))
    }
    pub fn has_cells(&self) -> bool {
        self.cells.is_some()
    }
    /// The asked arrangement in this file, shape chosen. `None` without `--graph-cells`.
    pub fn layout(&self, data: &ViewData) -> Option<Layout> {
        let (rows, cols, words) = self.cells.as_ref()?;
        let mut layout = Layout::stacked(vec![]);
        layout.reshape(*rows, *cols);
        for (slot, word) in layout.cells.iter_mut().zip(words) {
            *slot = match word.as_str() {
                "empty" => None,
                "sel" => Some(Cell::Selected { axes: Axes::default() }),
                "com" => Some(Cell::com(Axes::default(), None)),
                "combined" => Some(Cell::Combined),
                "tracks" => Some(Cell::Tracks),
                word => Some(if let Some(joint) = joint_word(word) {
                    joint
                } else if let Some(axes) = word.strip_prefix("sel:").and_then(axes_word) {
                    Cell::Selected { axes }
                } else if let Some(axes) = word.strip_prefix("com:").and_then(axes_word) {
                    Cell::com(axes, None)
                } else if let Some((name, axes)) = marker_word(word) {
                    Cell::Marker { name: name.into(), group: String::new(), uid: None, binding: None, axes }
                } else if let Some(cell) = plates_cell(data, word) {
                    cell
                } else {
                    device_word(data, word)
                }),
            };
        }
        layout.normalize();
        layout.canonicalize(data);
        Some(layout)
    }
}

pub fn apply_probe(view: &mut crate::model::views::View) -> bool {
    let Some(probe) = PROBE.get().filter(|p| p.size.is_some()) else {
        return false;
    };
    let Some(data) = &view.data else { return false };
    let mut layout = Layout::default_for(data);
    layout.resize(probe.size.unwrap());
    if let Some(di) = probe.fill {
        layout.fill_device(data, di);
    }
    if let Some(cells) = &probe.cells {
        layout.cells.fill(None);
        for (at, part) in cells.split(',').take(layout.cells.len()).enumerate() {
            if part == "empty" {
                continue;
            }
            layout.cells[at] = Some(device_word(data, part));
        }
    }
    layout.chosen = true;
    view.graph.layout = Some(layout);
    view.graph.list_open = !(probe.folded || probe.pane.is_some());
    true
}

pub fn apply_names(data: &ViewData, names: &mut ChannelNames) {
    if let Some(probe) = PROBE.get() {
        for (di, ci, name) in &probe.names {
            if let Some(d) = data.devices.get(*di).filter(|d| *ci < d.channels.len()) {
                names
                    .entry(d.title.clone())
                    .or_default()
                    .insert(*ci, name.clone());
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
