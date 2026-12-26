//! Graph cells and their arrangement. Indexed channels; legacy name cells remain readable.
//! No samples or file paths are persisted.
//!
//! A `Layout` stores its cells in reading order (row by row). While the user has not picked a
//! shape (`chosen` = false) the cells are a stack: one column that fills top to bottom, then
//! the next column.
use crate::ui::graph::float::LaneSet;
use serde::{Deserialize, Serialize};
use tak_core::biomech::direction::Horizontal;
use tak_core::edit::Revision;
use tak_core::tak::{MarkerKind, Uid};
use tak_core::view_data::ViewData;

/// Most rows and most columns.
pub const SIDE: usize = 4;
pub const MAX_CELLS: usize = SIDE * SIDE;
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
            _ => self.device().unwrap_or_default(),
        }
    }
    pub fn device(&self) -> Option<&str> {
        match self {
            Self::Plate { device, .. }
            | Self::Channel { device, .. }
            | Self::ChannelIndex { device, .. } => Some(device),
            Self::Selected { .. } | Self::Marker { .. } | Self::Combined | Self::Tracks
            | Self::Com { .. } | Self::Joint { .. } => None,
        }
    }
    /// Device and channels of a device cell. Marker cells: `marker`.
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
            Self::Selected { .. } | Self::Marker { .. } | Self::Combined | Self::Tracks
            | Self::Com { .. } | Self::Joint { .. } => {
                return None
            }
        };
        Some((di, channels))
    }
    /// The marker of a `Marker` cell: UID, else group and name, else a name used once. Several
    /// equal matches give `None`. Scans the marker list; every frame use `MarkerLookup`.
    /// This only finds what to draw, it never decides a marker's kind.
    pub fn marker(&self, data: &ViewData) -> Option<usize> {
        let Self::Marker { name, group, uid, .. } = self else {
            return None;
        };
        if let Some(uid) = uid {
            let found = match data.marker_order_handle().get() {
                Some(order) => order.marker_by_uid.get(uid).copied(),
                None => data.markers.iter().position(|m| {
                    m.uid == *uid && (m.kind != MarkerKind::Unlabeled || m.n_samples != 0)
                }),
            };
            if found.is_some() {
                return found;
            }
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
    /// This file has what the cell shows.
    pub fn fits(&self, data: &ViewData) -> bool {
        match self {
            Self::Selected { .. } | Self::Combined | Self::Tracks => true,
            Self::Marker { .. } => self.marker(data).is_some(),
            // Body values need a Skeleton. The cell itself says what else is missing.
            Self::Com { .. } | Self::Joint { .. } => !data.take.assets.is_empty(),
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
            (
                Self::Marker { name: an, group: ag, uid: au, axes: x },
                Self::Marker { name: bn, group: bg, uid: bu, axes: y },
            ) => {
                let same = match (au, bu) {
                    (Some(a), Some(b)) => a == b,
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
            Self::Plate { lanes, .. } => lanes.iter().collect(),
            _ => vec![0],
        }
    }
    /// The same thing, maybe with other lines.
    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Selected { .. }, Self::Selected { .. }) => true,
            (Self::Plate { device: a, .. }, Self::Plate { device: b, .. }) => a == b,
            (Self::Marker { name: an, group: ag, uid: au, .. }, Self::Marker { name: bn, group: bg, uid: bu, .. }) => {
                an == bn && ag == bg && au == bu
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
        axes,
    })
}

/// `Cell::marker` for drawing: one scan per cell after the file or its markers change. Keep one
/// per view.
#[derive(Default)]
pub struct MarkerLookup {
    key: Option<(usize, usize, Option<Revision>, usize)>,
    /// Name, group and UID asked for, then the marker found with its UID.
    found: Vec<((String, String, Option<Uid>), Option<(usize, Uid)>)>,
    /// Names not found because several markers have them.
    several: Vec<(String, String)>,
    #[cfg(test)]
    scans: usize,
}
impl MarkerLookup {
    /// Why `find` just gave nothing.
    pub fn why(&self, cell: &Cell) -> &'static str {
        match cell {
            Cell::Marker { name, group, .. } if self.several.iter().any(|(n, g)| n == name && g == group) => "Several markers have this name",
            _ => "Not in this file",
        }
    }
    pub fn find(&mut self, data: &std::sync::Arc<ViewData>, file_id: usize, cell: &Cell) -> Option<usize> {
        let Cell::Marker { name, group, uid, .. } = cell else {
            return None;
        };
        let key = (file_id, std::sync::Arc::as_ptr(data) as usize, data.edit_revision, data.markers.len());
        if self.key != Some(key) {
            self.key = Some(key);
            self.found.clear();
            self.several.clear();
        }
        let known = self.found.iter().find(|((n, g, u), _)| n == name && g == group && u == uid);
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
        if found.is_none() && data.markers.iter().filter(|m| m.kind != MarkerKind::Unlabeled && m.name == *name).count() > 1 {
            self.several.push((name.clone(), group.clone()));
        }
        self.found.push((
            (name.clone(), group.clone(), *uid),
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
        if data.is_preview() || data.analog_pending && missing.any(|c| c.device().is_some()) {
            return None;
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
    /// Without marker UIDs, which mean nothing in another file.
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
                probe.size = Some(match value.as_str() {
                    "1x1" => 1,
                    "2x2" => 2,
                    "3x3" => 3,
                    "4x4" => 4,
                    _ => return Err("Grid must be 1x1, 2x2, 3x3 or 4x4".into()),
                })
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

/// `--graph-cells 4x1:sel:y,plate:0:2,ch:3:0`, `--graph-list open`, `--graph-enlarge N`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphProbe {
    cells: Option<(usize, usize, Vec<String>)>,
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
    const CELLS: &str = "Cells: ROWSxCOLS:cell,... with sel[:xyz], marker:NAME[:xyz], com[:xyz], combined, tracks, plate:N[:lane], ch:device:channel, empty, missing";
    let mut probe = GraphProbe::default();
    let mut i = 1;
    while i < args.len() {
        if !matches!(args[i].as_str(), "--graph-cells" | "--graph-list" | "--graph-enlarge" | "--graph-open") {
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
fn is_graph_word(word: &str) -> bool {
    matches!(word, "sel" | "com" | "combined" | "tracks" | "empty" | "missing")
        || joint_word(word).is_some()
        || word.strip_prefix("sel:").or(word.strip_prefix("com:")).is_some_and(|a| axes_word(a).is_some())
        || marker_word(word).is_some()
        || is_device_word(word)
}
impl GraphProbe {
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
                    Cell::Marker { name: name.into(), group: String::new(), uid: None, axes }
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
pub(crate) mod tests {
    use super::*;
    fn cell(i: usize) -> Cell {
        Cell::Channel {
            device: "D".into(),
            channel: i.to_string(),
        }
    }
    fn analog(count: usize) -> ViewData {
        let mut take = crate::model::views::sample_data("a", &["M"]).take;
        take.analog.push(tak_core::tak::AnalogDevice {
            channels: (0..count)
                .map(|i| tak_core::tak::AnalogChannel {
                    name: format!("AnalogChannel{i}"),
                    kind: "Analog".into(),
                    dim: 1,
                    frames: vec![].into(),
                    values: vec![].into(),
                })
                .collect(),
        });
        ViewData::build(take)
    }
    #[test]
    fn native_device_name_keeps_layout_and_names_when_device_order_changes() {
        let mut first = analog(16).take;
        first.device_names = vec![Some("NIDAQ USB-6351".into())];
        let a = ViewData::build(first.clone());
        let cell = channel(&a, 0, 0).unwrap();
        let mut names = ChannelNames::default();
        names
            .entry("NIDAQ USB-6351".into())
            .or_default()
            .insert(0, "L TA".into());
        first.analog.insert(0, first.analog[0].clone());
        first.device_names.insert(0, Some("Other device".into()));
        let b = ViewData::build(first);
        assert_eq!(cell.resolve(&b), Some((1, vec![0])));
        assert_eq!(display_name(&names, &b, 1, 0), "L TA");
        let mut legacy = Layout::default();
        legacy.cells[0] = Some(Cell::Channel {
            device: "아날로그 장치 2".into(),
            channel: "AnalogChannel0".into(),
        });
        legacy.canonicalize(&b);
        assert_eq!(legacy.cells[0], Some(cell));
    }
    #[test]
    fn fill_smallest_square_caps_channels_and_preserves_order() {
        for (count, size) in [(16, 4), (8, 3), (20, 4)] {
            let data = analog(count);
            let mut layout = Layout::default();
            layout.fill_device(&data, 0);
            assert_eq!((layout.rows, layout.cols), (size, size));
            assert_eq!(layout.cells.iter().flatten().count(), count.min(16));
            for (ci, cell) in layout.cells.iter().flatten().enumerate() {
                assert_eq!(cell.resolve(&data), Some((0, vec![ci])));
            }
        }
    }
    #[test]
    fn swap_move_replace_preview_agree_and_invalid_source_is_noop() {
        let mut layout = Layout::default();
        layout.cells = vec![Some(cell(0)), Some(cell(1)), None, None];
        layout.move_or_swap(0, 1);
        assert_eq!(layout.cells[..2], [Some(cell(1)), Some(cell(0))]);
        layout.move_or_swap(1, 2);
        assert_eq!(layout.cells[1], None);
        assert_eq!(layout.cells[2], Some(cell(0)));
        let before = layout.clone();
        layout.move_or_swap(1, 3);
        layout.move_or_swap(99, 3);
        assert_eq!(layout, before);
        assert_eq!(layout.destinations(0, 3), vec![0, 1, 3]);
        layout.place(0, &[cell(8), cell(9), cell(10)]);
        assert_eq!(
            layout.cells,
            vec![Some(cell(8)), Some(cell(9)), Some(cell(0)), Some(cell(10))]
        );
    }
    #[test]
    fn names_fallback_and_index_layout_survives_file_and_user_rename() {
        let mut data = analog(2);
        let mut legacy = Layout::default();
        legacy.cells[0] = Some(Cell::Channel {
            device: data.devices[0].title.clone(),
            channel: "AnalogChannel1".into(),
        });
        legacy.canonicalize(&data);
        assert!(matches!(
            legacy.cells[0],
            Some(Cell::ChannelIndex { index: 1, .. })
        ));
        let mut names = ChannelNames::default();
        let cell = channel(&data, 0, 1).unwrap();
        assert_eq!(display_name(&names, &data, 0, 1), "AnalogChannel1");
        names
            .entry(data.devices[0].title.clone())
            .or_default()
            .insert(1, " L TA ".into());
        data.devices[0].channels[1].name = "Changed file name".into();
        assert_eq!(display_name(&names, &data, 0, 1), "L TA");
        let copy: Cell = ron::from_str(&ron::to_string(&cell).unwrap()).unwrap();
        assert_eq!(copy.resolve(&data), Some((0, vec![1])));
        names
            .get_mut(&data.devices[0].title)
            .unwrap()
            .insert(1, "  ".into());
        assert_eq!(display_name(&names, &data, 0, 1), "Changed file name");
    }
    #[test]
    fn resize_retains_reading_order_and_drops_tail() {
        let mut l = Layout::default();
        l.resize(4);
        l.cells = (0..16).map(|i| Some(cell(i))).collect();
        l.resize(2);
        assert_eq!(l.cells, (0..4).map(|i| Some(cell(i))).collect::<Vec<_>>());
        l.resize(3);
        assert_eq!(l.cells[3], Some(cell(3)));
        assert!(l.cells[4..].iter().all(Option::is_none));
        l.resize(99);
        assert_eq!((l.rows, l.cols, l.cells.len()), (4, 4, 16));
    }
    #[test]
    fn drop_replaces_target_then_only_following_empty_cells() {
        let mut l = Layout::default();
        l.cells[1] = Some(cell(9));
        l.place(0, &[cell(0), cell(1), cell(2), cell(3)]);
        assert_eq!(
            l.cells,
            vec![Some(cell(0)), Some(cell(9)), Some(cell(1)), Some(cell(2))]
        );
        l.place(99, &[cell(4)]);
        l.place(0, &[]);
        assert_eq!(l.cells[0], Some(cell(0)));
    }
    #[test]
    fn saved_roundtrip_preserves_missing_cells_and_clamps_untrusted_size() {
        let mut l = Layout::default();
        l.name = "Gait".into();
        l.cells[1] = Some(cell(42));
        let text = ron::to_string(&l).unwrap();
        let copy: Layout = ron::from_str(&text).unwrap();
        assert_eq!(l, copy);
        let data = crate::model::views::sample_data("a", &["M"]);
        assert!(copy.cells[1].as_ref().unwrap().resolve(&data).is_none());
        let mut empty = Layout::default();
        empty.name = "Empty workspace".into();
        empty.resize(4);
        assert_eq!(
            Layout::first(&empty, &data),
            Some(Layout { name: String::new(), ..empty }),
            "an explicitly saved empty grid is applicable too"
        );
        let mut bad = copy;
        bad.rows = usize::MAX;
        bad.cols = 0;
        bad.normalize();
        assert_eq!(bad.cells.len(), 4);
    }
    #[test]
    fn defaults_and_drop_items_use_structural_plate_then_analog_channels() {
        let mut data = crate::model::views::sample_data("a", &["M"]);
        let mut take = data.take;
        for _ in 0..2 {
            take.analog.push(tak_core::tak::AnalogDevice {
                channels: (0..6)
                    .map(|i| tak_core::tak::AnalogChannel {
                        name: format!("C{i}"),
                        kind: "Analog".into(),
                        dim: 1,
                        frames: vec![].into(),
                        values: vec![].into(),
                    })
                    .collect(),
            });
        }
        data = ViewData::build(take);
        data.devices[1].plate = Some(0);
        let l = Layout::default_for(&data);
        assert_eq!(l.rows, 3);
        assert!(matches!(&l.cells[0],Some(Cell::Plate{lanes,..}) if *lanes==LaneSet::default()));
        assert_eq!(l.cells[1], Some(channel(&data, 0, 0).unwrap()));
        assert_eq!(items(&data, 0).len(), 6);
        assert_eq!(items(&data, 1).len(), 1);
        let single = channel(&data, 1, 4).unwrap();
        assert_eq!(single.resolve(&data), Some((1, vec![4])));
        assert_eq!(Layout::first(&l, &data), Some(l.clone()));
        assert_eq!(
            Layout::default_for(&crate::model::views::sample_data("empty", &["M"])).rows,
            2
        );
    }

    const SEL: usize = usize::MAX;
    /// Two plates (devices 0 and 1), one 16-channel EMG device (2), four markers of a set and
    /// one unlabeled marker.
    pub(crate) fn gait() -> ViewData {
        let mut take = crate::model::views::sample_with_plates("walk", &["LHEE", "RHEE", "LTOE", "RANK", "Unlabeled 1"]).take;
        take.analog.extend(analog(16).take.analog);
        in_group(&mut take, [90; 16], "Set", 0..4);
        let mut data = ViewData::build(take);
        for di in 0..3 {
            data.devices[di].plate = (di < 2).then_some(di);
        }
        data
    }
    fn in_group(take: &mut tak_core::tak::Take, uid: Uid, name: &str, markers: std::ops::Range<usize>) {
        take.label_groups.push(tak_core::tak::LabelGroup { uid, name: name.into(), labels: vec![], member_rgb: vec![] });
        for t in &mut take.trajectories[markers] {
            t.parent_uid = Some(uid);
            t.kind = MarkerKind::OtherParent;
        }
    }
    fn index(data: &ViewData, name: &str) -> usize {
        data.markers.iter().position(|m| m.name == name).unwrap()
    }
    /// List control of a marker (or the `Selected` row): its name, or one letter.
    fn mark(data: &ViewData, marker: usize, line: Option<usize>) -> Cell {
        let axes = line.map_or(Axes::default(), Axes::only);
        if marker == SEL { Cell::Selected { axes } } else { marker_cell(data, marker, axes).unwrap() }
    }
    fn emg(data: &ViewData, ci: usize) -> Cell {
        channel(data, 2, ci).unwrap()
    }
    fn shape(l: &Layout) -> (usize, usize, bool) {
        (l.rows, l.cols, l.chosen)
    }
    fn filled(l: &Layout) -> Vec<Cell> {
        l.cells.iter().flatten().cloned().collect()
    }
    #[test]
    fn click_adds_one_cell_and_keeps_selected() {
        let data = gait();
        let mut l = Layout::channels();
        assert_eq!(shape(&l), (1, 1, false));
        let heel = mark(&data, 0, None);
        assert_eq!(l.click(&heel), Ok(Clicked::Added(1)));
        assert_eq!(l.click(&emg(&data, 0)), Ok(Clicked::Added(2)));
        assert_eq!(filled(&l), [mark(&data, SEL, None), heel.clone(), emg(&data, 0)]);
        assert_eq!(l.click(&heel), Ok(Clicked::Closed(1)), "a lit name closes its cell");
        assert_eq!(filled(&l), [mark(&data, SEL, None), emg(&data, 0)]);
        // The same source twice comes from dragging: the first in reading order goes.
        l.drop_on(0, &[emg(&data, 0)]);
        assert_eq!(l.click(&emg(&data, 0)), Ok(Clicked::Closed(0)));
        assert_eq!(filled(&l), [emg(&data, 0)]);
        l.close(0);
        assert!(l.is_empty());
        assert_eq!(shape(&l), (1, 1, false));
    }
    #[test]
    fn selected_letters_switch_lines_and_the_last_one_removes_the_cell() {
        let data = gait();
        let lines = |l: &Layout| match &l.cells[0] {
            Some(Cell::Selected { axes }) => axes.iter().collect::<Vec<_>>(),
            _ => vec![],
        };
        let mut l = Layout::channels();
        assert!((0..3).all(|k| l.lit(&mark(&data, SEL, Some(k))) == Some(0)));
        assert_eq!(l.click(&mark(&data, SEL, Some(0))), Ok(Clicked::Lines(0)));
        assert_eq!(l.click(&mark(&data, SEL, Some(2))), Ok(Clicked::Lines(0)));
        assert_eq!(lines(&l), [1]);
        assert_eq!(l.lit(&mark(&data, SEL, Some(0))), None);
        assert_eq!(l.lit(&mark(&data, SEL, None)), Some(0), "the name stays lit with one line");
        assert_eq!(l.click(&mark(&data, SEL, Some(0))), Ok(Clicked::Lines(0)));
        assert_eq!(lines(&l), [0, 1]);
        l.click(&mark(&data, SEL, Some(0))).unwrap();
        assert_eq!(l.click(&mark(&data, SEL, Some(1))), Ok(Clicked::Closed(0)));
        assert!(l.is_empty());
        assert_eq!(l.click(&mark(&data, SEL, Some(1))), Ok(Clicked::Added(0)));
        assert_eq!(lines(&l), [1], "a letter adds the cell with that line");
        assert_eq!(l.click(&mark(&data, SEL, None)), Ok(Clicked::Closed(0)));
        l.click(&mark(&data, SEL, None)).unwrap();
        assert_eq!(lines(&l), [0, 1, 2]);
    }
    #[test]
    fn whole_and_one_line_cells_light_different_controls() {
        let data = gait();
        let plate = items(&data, 0).remove(0);
        for (whole, line) in [
            (mark(&data, 0, None), mark(&data, 0, Some(1))),
            (plate.clone(), channel(&data, 0, 2).unwrap()),
        ] {
            let mut l = Layout::stacked(vec![whole.clone()]);
            assert_eq!((l.lit(&whole), l.lit(&line)), (Some(0), None));
            assert_eq!(l.click(&line), Ok(Clicked::Added(1)), "the letter adds, X and Z stay");
            assert_eq!((l.lit(&whole), l.lit(&line)), (Some(0), Some(1)));
            l.click(&whole).unwrap();
            assert_eq!((l.lit(&whole), l.lit(&line)), (None, Some(0)));
        }
        // `Lanes` changes a whole cell; its name still stands for it.
        let Cell::Plate { device, .. } = &plate else { panic!() };
        let l = Layout::stacked(vec![Cell::Plate { device: device.clone(), lanes: LaneSet::first(6) }]);
        assert_eq!(l.lit(&plate), Some(0));
        assert_eq!(l.lit(&items(&data, 1)[0]), None, "another plate");
        assert_eq!(Layout::channels().lit(&mark(&data, 0, None)), None);
    }
    #[test]
    fn stack_grows_and_shrinks_with_its_cells() {
        let mut l = Layout::stacked(vec![]);
        for n in 1..=4 {
            assert_eq!(l.add(cell(n)), Ok(n - 1));
            assert_eq!(shape(&l), (n, 1, false));
        }
        l.close(1);
        assert_eq!((shape(&l), filled(&l)), ((3, 1, false), vec![cell(1), cell(3), cell(4)]));
        l.move_cell(0, 2);
        assert_eq!(filled(&l), [cell(4), cell(3), cell(1)]);
        l.close(99);
        assert_eq!(l.cells.len(), 3);
    }
    #[test]
    fn fifth_cell_opens_a_second_column_and_moves_nothing() {
        let mut l = Layout::stacked((0..4).map(cell).collect());
        let place = |l: &Layout, i: usize| l.cells.iter().position(|c| *c == Some(cell(i))).map(|at| (at / l.cols, at % l.cols));
        for n in 4..16 {
            let before: Vec<_> = (0..n).map(|i| place(&l, i)).collect();
            let at = l.add(cell(n)).unwrap();
            assert_eq!(l.cells[at], Some(cell(n)));
            assert_eq!(shape(&l), (4, n / 4 + 1, false));
            assert_eq!((0..n).map(|i| place(&l, i)).collect::<Vec<_>>(), before);
            assert_eq!(place(&l, n), Some((n % 4, n / 4)));
        }
        for n in (4..16).rev() {
            l.close(l.cells.iter().position(|c| *c == Some(cell(n))).unwrap());
            assert_eq!(l.cols, n.div_ceil(4));
        }
        assert_eq!(l, Layout::stacked((0..4).map(cell).collect()));
        // In two columns a move to an empty place puts the cell last, without a hole.
        l.add(cell(4)).unwrap();
        l.move_cell(0, 7);
        assert_eq!(l, Layout::stacked([1, 2, 3, 4, 0].map(cell).to_vec()));
    }
    #[test]
    fn chosen_shape_fills_from_top_left_and_stays_after_close() {
        let mut l = Layout::stacked(vec![]);
        l.reshape(3, 2);
        assert_eq!((shape(&l), l.is_empty()), ((3, 2, true), true));
        for n in 0..3 {
            assert_eq!(l.add(cell(n)), Ok(n));
        }
        l.close(1);
        assert_eq!((shape(&l), &l.cells[..3]), ((3, 2, true), &[Some(cell(0)), None, Some(cell(2))][..]));
        assert_eq!(l.add(cell(9)), Ok(1));
        l.move_cell(0, 5);
        assert_eq!((l.cells[0].clone(), l.cells[5].clone()), (None, Some(cell(0))));
        l.reshape(1, 2);
        assert_eq!((shape(&l), filled(&l)), ((1, 2, true), vec![cell(9), cell(2)]), "reading order, the rest dropped");
        l.reshape(9, 0);
        assert_eq!(shape(&l), (4, 1, true));
    }
    #[test]
    fn full_chosen_shape_adds_a_row_then_a_column() {
        let mut l = Layout::stacked((0..4).map(cell).collect());
        l.reshape(2, 2);
        let place = |l: &Layout, i: usize| l.cells.iter().position(|c| *c == Some(cell(i))).map(|at| (at / l.cols, at % l.cols));
        assert_eq!(l.add(cell(4)), Ok(4));
        assert_eq!(shape(&l), (3, 2, true));
        for n in 5..8 {
            l.add(cell(n)).unwrap();
        }
        assert_eq!(shape(&l), (4, 2, true));
        let before: Vec<_> = (0..8).map(|i| place(&l, i)).collect();
        assert_eq!(l.add(cell(8)), Ok(2), "top of the new column");
        assert_eq!(shape(&l), (4, 3, true));
        assert_eq!((0..8).map(|i| place(&l, i)).collect::<Vec<_>>(), before);
        assert_eq!(l.cells.len(), 12);
    }
    #[test]
    fn seventeenth_cell_is_refused() {
        for chosen in [false, true] {
            let mut l = Layout { chosen, ..Layout::stacked((0..16).map(cell).collect()) };
            let before = l.clone();
            assert_eq!(l.click(&cell(16)), Err(FULL));
            assert_eq!(l, before);
        }
    }
    #[test]
    fn dropped_names_replace_then_append_or_fill_and_tracks_stays_single() {
        let mut l = Layout::stacked((0..3).map(cell).collect());
        l.drop_on(1, &[cell(7), cell(8), cell(9)]);
        assert_eq!(l, Layout::stacked([0, 7, 2, 8, 9].map(cell).to_vec()));
        l.drop_on(7, &(20..40).map(cell).collect::<Vec<_>>());
        assert_eq!((shape(&l), l.cells.iter().flatten().count()), ((4, 4, false), 16));
        let mut l = Layout::stacked(vec![]);
        l.drop_on(0, &[cell(1), cell(2)]);
        assert_eq!(l, Layout::stacked(vec![cell(1), cell(2)]));
        l.reshape(2, 2);
        l.drop_on(0, &[cell(3), cell(4), cell(5), cell(6)]);
        assert_eq!(filled(&l), [cell(3), cell(2), cell(4), cell(5)], "as in the Devices grid");
        l.drop_on(0, &[Cell::Tracks]);
        l.drop_on(3, &[Cell::Tracks]);
        assert_eq!(l.cells, [None, Some(cell(2)), Some(cell(4)), Some(Cell::Tracks)]);
        assert_eq!(l.add(Cell::Tracks), Ok(3));
        l.cells[0] = Some(Cell::Tracks);
        l.normalize();
        assert_eq!(l.cells[3], None);
        assert_eq!(l.click(&Cell::Tracks), Ok(Clicked::Closed(0)));
    }
    /// Clicks of the Round 4 table of the approved board, with the counts it lists. Enlarging
    /// changes no cell and belongs to the pane.
    #[test]
    fn board_examples_1_to_7() {
        let data = gait();
        let count = |l: &Layout| l.cells.iter().flatten().count();
        let fz = channel(&data, 0, 2).unwrap();
        let m = |name: &str, line| mark(&data, index(&data, name), line);
        let start = Layout::channels;
        let click = |l: &mut Layout, controls: &[Cell]| {
            for c in controls {
                assert!(matches!(l.click(c), Ok(Clicked::Added(_))));
            }
        };
        // Steps 1 to 4: open, click, shape, save and load again.
        let mut l = start();
        assert_eq!(count(&l), 1);
        click(&mut l, &[fz.clone()]);
        assert_eq!((count(&l), shape(&l)), (2, (2, 1, false)));
        l.reshape(2, 1);
        l.name = "Heel".into();
        assert_eq!(l.loaded(&data), l);
        assert_eq!(count(&l), 2);
        // 1 spike
        let mut l = start();
        click(&mut l, &[fz.clone(), emg(&data, 0), emg(&data, 1)]);
        assert_eq!(l, Layout::stacked(vec![mark(&data, SEL, None), fz.clone(), emg(&data, 0), emg(&data, 1)]));
        assert_eq!(shape(&l), (4, 1, false));
        // 2 fill
        let mut l = start();
        click(&mut l, &[m("RHEE", Some(1)), m("RANK", Some(1))]);
        assert_eq!(count(&l), 3);
        l.close(0);
        assert_eq!((shape(&l), filled(&l)), ((2, 1, false), vec![m("RHEE", Some(1)), m("RANK", Some(1))]));
        // 3 heel strike
        let mut l = start();
        click(&mut l, &[m("LHEE", Some(1)), m("LTOE", Some(1)), fz.clone()]);
        assert_eq!(count(&l), 4);
        l.close(0);
        assert_eq!((shape(&l), filled(&l)), ((3, 1, false), vec![m("LHEE", Some(1)), m("LTOE", Some(1)), fz.clone()]));
        // 4 left and right
        let mut l = start();
        l.close(0);
        assert_eq!(count(&l), 0);
        l.reshape(3, 2);
        assert_eq!((count(&l), l.cells.len()), (0, 6));
        let six = [m("LHEE", Some(1)), m("RHEE", Some(1)), fz.clone(), channel(&data, 1, 2).unwrap(), emg(&data, 0), emg(&data, 8)];
        click(&mut l, &six);
        assert_eq!((shape(&l), filled(&l)), ((3, 2, true), six.to_vec()));
        // 5 EMG
        l.fill_grid(&data, 2);
        assert_eq!((shape(&l), filled(&l)), ((4, 4, true), (0..16).map(|ci| emg(&data, ci)).collect()));
        // 6 plates
        let mut l = start();
        l.close(0);
        l.reshape(1, 2);
        assert_eq!((count(&l), l.cells.len()), (0, 2));
        let plates = [items(&data, 0).remove(0), items(&data, 1).remove(0)];
        click(&mut l, &plates);
        assert_eq!((shape(&l), filled(&l)), ((1, 2, true), plates.to_vec()));
        assert_eq!(filled(&Layout::plates(&data)), plates, "the menu item gives the same cells");
        // 7 window
        let mut l = start();
        for k in [0, 2] {
            assert_eq!(l.click(&mark(&data, SEL, Some(k))), Ok(Clicked::Lines(0)));
        }
        assert_eq!(count(&l), 1);
        click(&mut l, &[fz.clone(), emg(&data, 0), emg(&data, 1)]);
        assert_eq!((shape(&l), filled(&l)), ((4, 1, false), vec![mark(&data, SEL, Some(1)), fz, emg(&data, 0), emg(&data, 1)]));
    }
    #[test]
    fn a_moved_cell_is_found_again_and_a_new_one_is_not() {
        let data = gait();
        let line = |k| mark(&data, 0, Some(k));
        let all = Cell::Selected { axes: Axes::default() };
        let some = |cells: &[&Cell]| cells.iter().map(|&c| Some(c.clone())).collect::<Vec<_>>();
        let (y, z, emg0, emg1) = (line(1), line(2), emg(&data, 0), emg(&data, 1));
        // The upper of two cells of one marker closes: the lower one is itself, not the closed one.
        assert_eq!(moved(&some(&[&y, &z]), &some(&[&z])), [Some(1)]);
        assert_eq!(moved(&some(&[&all, &emg0, &emg1]), &some(&[&all, &emg1])), [Some(0), Some(2)]);
        // One stack column becomes two.
        let four = Layout::stacked(vec![all.clone(), y.clone(), z.clone(), emg0.clone()]);
        let mut five = four.clone();
        five.add(emg1).unwrap();
        assert_eq!(moved(&four.cells, &five.cells),
            [Some(0), None, Some(1), None, Some(2), None, Some(3), None]);
        // Lines switched in place, and another marker dropped there.
        let xz = Cell::Selected { axes: Axes::default().toggled(1).unwrap() };
        assert_eq!(moved(&some(&[&all]), &some(&[&xz])), [Some(0)]);
        assert_eq!((all.lines(), xz.lines()), (vec![0, 1, 2], vec![0, 2]));
        assert_eq!(moved(&some(&[&y]), &some(&[&mark(&data, 1, None)])), [None]);
        // The same cell twice: each once.
        assert_eq!(moved(&some(&[&y, &y]), &some(&[&y, &emg0, &y])), [Some(0), None, Some(1)]);
    }
    #[test]
    fn fixed_marker_follows_its_uid_after_an_edit() {
        let data = std::sync::Arc::new(gait());
        let heel = mark(&data, index(&data, "LHEE"), Some(1));
        let mut lookup = MarkerLookup::default();
        for _ in 0..3 {
            assert_eq!(lookup.find(&data, 1, &heel), Some(index(&data, "LHEE")));
        }
        assert_eq!(lookup.scans, 1, "no scan per frame");
        // Renamed, and the names LHEE and RHEE changed places.
        let mut take = data.take.clone();
        take.trajectories[0].name = "RHEE".into();
        take.trajectories[1].name = "LHEE".into();
        take.trajectories.swap(0, 3);
        let edited = std::sync::Arc::new(ViewData::build(take));
        let at = lookup.find(&edited, 1, &heel).unwrap();
        assert_eq!((edited.markers[at].uid, edited.markers[at].name.as_str()), ([1; 16], "RHEE"));
        edited.prepare_marker_order();
        assert_eq!(heel.marker(&edited), Some(at), "same with the prepared index");
        let mut l = Layout::stacked(vec![heel.clone()]);
        l.canonicalize(&edited);
        assert_eq!(l.cells[0].as_ref().unwrap().saved_name(), "RHEE");
        // Saved text has no UID: the next file is searched by name.
        let saved: Cell = ron::from_str(&ron::to_string(&heel).unwrap()).unwrap();
        assert!(matches!(&saved, Cell::Marker { uid: None, .. }));
        assert_eq!(edited.markers[saved.marker(&edited).unwrap()].name, "LHEE");
    }
    #[test]
    fn ambiguous_name_stays_unresolved() {
        let mut take = crate::model::views::sample_take("a", &["LHEE", "LHEE", "LHEE", "RHEE", "RHEE", "Loose"]);
        in_group(&mut take, [90; 16], "A", 0..1);
        in_group(&mut take, [91; 16], "B", 1..5);
        let data = std::sync::Arc::new(ViewData::build(take));
        let title = |i: usize| group_title(&data, i).to_owned();
        let find = |name: &str, group: &str| {
            Cell::Marker { name: name.into(), group: group.into(), uid: None, axes: Axes::default() }.marker(&data)
        };
        assert_eq!(find("LHEE", &title(0)), Some(0), "group and name");
        assert_eq!(find("LHEE", "Other"), None);
        assert_eq!(find("LHEE", &title(1)), None, "twice in one group");
        assert_eq!(find("RHEE", "Other"), None);
        assert_eq!(find("Loose", ""), None, "an unlabeled marker is never found by name");
        assert_eq!(marker_cell(&data, 5, Axes::default()).unwrap().marker(&data), Some(5));
        let mut lookup = MarkerLookup::default();
        let missing = Cell::Marker { name: "RHEE".into(), group: String::new(), uid: None, axes: Axes::default() };
        assert_eq!((lookup.find(&data, 1, &missing), lookup.find(&data, 1, &missing)), (None, None));
        assert_eq!(lookup.scans, 1);
    }
    #[test]
    fn first_arrangement_waits_for_devices_then_falls_back_to_selected() {
        let data = gait();
        let mut start = Layout::stacked(vec![mark(&data, 0, None), emg(&data, 3)]);
        start.name = "Saved".into();
        let first = Layout::first(&start, &data).unwrap();
        assert_eq!((first.name.as_str(), &first.cells), ("", &start.cells));
        let mut loading = crate::model::views::sample_data("b", &["LHEE"]);
        loading.analog_pending = true;
        assert_eq!(Layout::first(&start, &loading), None, "decide when the devices are known");
        assert_eq!(Layout::first(&Layout::channels(), &loading), Some(Layout::channels()));
        assert_eq!(Layout::first(&Layout::stacked(vec![mark(&data, 3, None)]), &loading), Some(Layout::channels()));
        loading.analog_pending = false;
        assert_eq!(Layout::first(&start, &loading), Some(Layout::channels()));
        assert_eq!(Layout::first(&Layout::stacked(vec![Cell::Tracks]), &loading), Some(Layout::stacked(vec![Cell::Tracks])));
    }
    #[test]
    fn com_letters_stand_for_file_axes_and_keep_their_direction_in_another_file() {
        let com = |axis: usize, front| Cell::com(Axes::only(axis), front);
        let (x, z) = (Some(Horizontal::X), Some(Horizontal::Z));
        // The same letter before and after the names are known.
        let mut l = Layout::channels();
        assert_eq!(l.click(&com(0, None)), Ok(Clicked::Added(1)));
        assert_eq!((l.lit(&com(0, x)), l.lit(&com(2, x)), l.lit(&com(1, None))), (Some(1), None, None));
        assert_eq!(l.lit(&Cell::com(Axes::default(), None)), None, "one line does not light the name");
        assert_eq!(l.click(&com(0, x)), Ok(Clicked::Closed(1)));
        // AP of a perturbation take (file X) is AP of a gait take (file Z); up-down stays.
        let ap = com(0, x);
        let l = Layout::stacked(vec![ap.clone()]);
        assert_eq!((l.lit(&com(2, z)), l.lit(&com(0, z)), l.lit(&com(0, x))), (Some(0), None, Some(0)));
        assert_eq!((ap.com_axes(z), ap.com_axes(x), ap.com_axes(None)), (Axes::only(2), Axes::only(0), Axes::only(0)));
        assert_eq!(com(1, x), com(1, z));
        assert_eq!(Cell::com(Axes::default(), x), Cell::com(Axes::default(), None));
        // Saved: with the axis that named it.
        let data = gait();
        let early = Layout::stacked(vec![com(0, None), Cell::com(Axes::default(), None)]);
        assert_eq!(filled(&early.remembered(&data, x)), [com(0, x), Cell::com(Axes::default(), None)]);
        assert_eq!(filled(&early.remembered(&data, None)), filled(&early));
        let text = ron::to_string(&early.remembered(&data, x)).unwrap();
        assert_eq!(filled(&ron::from_str::<Layout>(&text).unwrap()), [com(0, x), Cell::com(Axes::default(), None)]);
        assert_eq!(ap.saved_name(), "Center of Mass");
        assert!(!ap.fits(&data), "no Skeleton: the next file opens with `Selected` instead");
    }
    #[test]
    fn a_joint_name_works_both_sides_and_fill_grid_makes_two_rows_of_three() {
        let [left, right] = Joint::Knee.sides();
        let mut l = Layout::stacked(vec![]);
        assert_eq!(l.click(&right), Ok(Clicked::Added(0)));
        assert_eq!(l.click_joint(Joint::Knee), Ok(Clicked::Added(1)), "only the missing side");
        assert_eq!(filled(&l), [right.clone(), left.clone()]);
        assert!(matches!(l.click_joint(Joint::Knee), Ok(Clicked::Closed(_))));
        assert!(l.is_empty());
        assert_eq!(l.click_joint(Joint::Hip), Ok(Clicked::Added(1)));
        l.fill_joints();
        assert_eq!(shape(&l), (2, 3, true));
        assert_eq!(filled(&l).iter().map(Cell::saved_name).collect::<Vec<_>>(), ["L Hip", "L Knee", "L Ankle", "R Hip", "R Knee", "R Ankle"]);
        let mut full = Layout::stacked((0..15).map(cell).collect());
        let before = full.clone();
        assert_eq!((full.click_joint(Joint::Hip), full.clone()), (Err(FULL), before));
        for (joint, side, about) in [
            (Joint::Knee, Side::L, "Left shank relative to left thigh · order X-Y-Z · deg"),
            (Joint::Hip, Side::R, "Right thigh relative to pelvis · order X-Y-Z · deg"),
            (Joint::Ankle, Side::R, "Right foot relative to right shank · order X-Y-Z · deg"),
        ] {
            assert_eq!(joint_about(joint, side), about);
        }
    }
    #[test]
    fn graph_probe_words_make_a_chosen_arrangement() {
        let data = gait();
        let parse = |text: &str| {
            let mut args: Vec<String> = text.split(' ').map(str::to_owned).collect();
            take_graph_probe(&mut args).map(|p| (p, args.join(" ")))
        };
        let (probe, rest) = parse("exe a.takm --graph-cells 4x2:sel:y,plate:0:2,ch:2:0,empty,marker:LHEE:xz,tracks --graph-list open --graph-enlarge 1 --screenshot x.png").unwrap();
        assert_eq!(rest, "exe a.takm --screenshot x.png");
        let probe = probe.unwrap();
        assert_eq!((probe.list_open, probe.enlarge), (true, Some(1)));
        let l = probe.layout(&data).unwrap();
        assert_eq!(shape(&l), (4, 2, true));
        let heel = marker_cell(&data, index(&data, "LHEE"), Axes(0b101)).unwrap();
        assert_eq!(l.cells[..6], [
            Some(mark(&data, SEL, Some(1))), channel(&data, 0, 2), Some(emg(&data, 0)), None, Some(heel), Some(Cell::Tracks),
        ]);
        assert_eq!(parse("exe --bench a.takm").unwrap(), (None, "exe --bench a.takm".into()));
        assert_eq!(marker_word("marker:A:B"), Some(("A:B", Axes::default())));
        let (probe, _) = parse("exe --graph-cells 1x2:com,com:y --bench a").unwrap();
        assert_eq!(filled(&probe.unwrap().layout(&data).unwrap()), [Cell::com(Axes::default(), None), Cell::com(Axes::only(1), None)]);
        let (probe, _) = parse("exe --graph-cells 1x2:marker:NONE,missing --bench a").unwrap();
        assert!(probe.unwrap().layout(&data).unwrap().cells.iter().flatten().all(|c| !c.fits(&data)));
        for bad in [
            "exe --graph-cells 1x1:sel", "exe --screenshot --graph-cells", "exe --screenshot --graph-cells 5x1:sel",
            "exe --screenshot --graph-cells 1x1:sel,sel", "exe --screenshot --graph-cells 1x1:sel:w",
            "exe --screenshot --graph-cells 1x1:sel:xx", "exe --screenshot --graph-cells 1x1:plate:a",
            "exe --screenshot --graph-cells 1x1:marker:", "exe --screenshot --graph-list shut",
            "exe --screenshot --graph-enlarge 0", "exe --screenshot --graph-cells 1x1:sel --graph-enlarge 1",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
