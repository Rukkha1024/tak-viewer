//! Absolute recording frames. User bindings use native channel indices, never GRAPH aliases.
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};
use tak_core::view_data::ViewData;

pub(crate) mod reader;
pub(crate) mod targets;
#[cfg(test)]
mod tests;

pub const JOINTS: [&str; 8] = ["LHip", "LKnee", "LAnkle", "RHip", "RKnee", "RAnkle", "Trunk", "Neck"];

pub type Speeds = tak_core::biomech::turn_speed::TurnSpeeds;

pub fn skeleton(take: &tak_core::tak::Take, name: &str) -> Result<tak_core::tak::Uid, String> {
    if let Some(a) = take.assets.iter().find(|a| tak_core::tak::uid_hex(&a.uid).eq_ignore_ascii_case(name)) {
        return Ok(a.uid);
    }
    let mut matches = take.assets.iter().filter(|a| a.name == name);
    match (matches.next(), matches.next()) {
        (Some(a), None) => Ok(a.uid),
        _ => Err("뼈대를 하나만 지정해 주세요.".into()),
    }
}

#[derive(Debug)]
pub struct Trace {
    pub first: i64,
    pub ratios: Vec<f32>,
    pub file_max: f64,
    pub peak_frame: i64,
}

impl Trace {
    pub fn at(&self, frame: i64) -> Strength {
        match frame.checked_sub(self.first).and_then(|i| usize::try_from(i).ok()).and_then(|i| self.ratios.get(i)) {
            Some(&r) if r.is_finite() => Strength::Value(r),
            _ => Strength::Missing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DeviceSignature {
    pub name: String,
    pub channels: Vec<ChannelSignature>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChannelSignature {
    pub name: String,
    pub kind: String,
    pub dim: usize,
    pub slots: usize,
    pub rate_millihz: u64,
}

impl DeviceSignature {
    /// Name and channels (name, kind, dim, slots, rate) as they stand in the file.
    fn header(data: &ViewData, device: usize) -> Option<(&str, impl Iterator<Item = (&str, &str, usize, usize, u64)>)> {
        let header = data.devices.get(device)?;
        if header.plate.is_some() || header.channels.is_empty() { return None; }
        let raw = &data.take.analog.get(device)?.channels;
        if header.channels.len() != raw.len() { return None; }
        let name = data.take.device_names.get(device).and_then(Option::as_deref).unwrap_or_default();
        Some((name, raw.iter().zip(&header.channels).map(|(c, v)| (c.name.as_str(), c.kind.as_str(), c.dim, v.samples_per_frame,
            (v.sample_rate_hz.unwrap_or_default() * 1000.).round() as u64))))
    }

    pub fn of(data: &ViewData, device: usize) -> Option<Self> {
        let (name, channels) = Self::header(data, device)?;
        Some(Self { name: name.to_owned(), channels: channels.map(|(name, kind, dim, slots, rate_millihz)|
            ChannelSignature { name: name.to_owned(), kind: kind.to_owned(), dim, slots, rate_millihz }).collect() })
    }
}

/// A channel and the muscle with its side. Short names are not here: they belong to the device, for everyone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub channel: usize,
    pub structure_id: String,
}

/// Effective rows only. The side is part of each target ID. Never serialize the person or the other tables.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedDevice {
    pub signature: DeviceSignature,
    pub rows: Vec<(Assignment, Option<String>)>,
}

impl RecordedDevice {
    pub fn capture(data: &ViewData, bindings: &Bindings, names: &super::graph_cells::ChannelNames) -> Vec<Self> {
        let who = person(data);
        let mut devices = Vec::new();
        for (index, header) in data.devices.iter().enumerate() {
            let Some(signature) = DeviceSignature::of(data, index) else { continue };
            if devices.iter().any(|d: &Self| d.signature == signature) { continue; }
            let rows = bindings.get(&signature, who.as_deref()).into_iter().map(|assignment| {
                let name = names.get(&header.title).and_then(|n| n.get(&assignment.channel)).cloned();
                (assignment, name)
            }).collect::<Vec<_>>();
            if !rows.is_empty() { devices.push(Self { signature, rows }); }
        }
        devices
    }

    pub fn restore(self, data: &ViewData, bindings: &mut Bindings, names: &mut super::graph_cells::ChannelNames) {
        let Some(index) = (0..data.devices.len()).find(|&i|
            DeviceSignature::of(data, i).as_ref() == Some(&self.signature)) else { return };
        let rows = self.rows.iter().map(|(row, _)| row.clone()).collect();
        if bindings.save(self.signature, None, rows).is_err() { return; }
        for (row, name) in self.rows {
            if let Some(name) = name {
                names.entry(data.devices[index].title.clone()).or_default().insert(row.channel, name);
            }
        }
    }
}

/// The channels of one device: everyone's table, and for each person only what differs from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub device: DeviceSignature,
    #[serde(default)]
    pub everyone: BTreeMap<usize, String>,
    /// `None` = this person has no electrode there.
    #[serde(default)]
    pub people: BTreeMap<String, BTreeMap<usize, Option<String>>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bindings(pub Vec<Binding>);

impl Bindings {
    fn of(&self, device: &DeviceSignature) -> Option<&Binding> { self.0.iter().find(|b| &b.device == device) }

    /// The table in use: everyone's, with this person's own rows over it.
    pub fn get(&self, device: &DeviceSignature, person: Option<&str>) -> Vec<Assignment> {
        let Some(binding) = self.of(device) else { return Vec::new() };
        let own = person.and_then(|who| binding.people.get(who));
        let mine = |id: &String| own.is_some_and(|own| own.values().flatten().any(|o| o == id));
        // A muscle in a row of their own is measured there, not where everyone else has it.
        let mut rows: BTreeMap<usize, &String> = binding.everyone.iter()
            .filter(|(channel, id)| !own.is_some_and(|own| own.contains_key(channel)) && !mine(id))
            .map(|(channel, id)| (*channel, id)).collect();
        rows.extend(own.into_iter().flatten().filter_map(|(channel, id)| Some((*channel, id.as_ref()?))));
        rows.into_iter().map(|(channel, id)| Assignment { channel, structure_id: id.clone() }).collect()
    }

    /// Rows of this person that do not follow everyone's table.
    pub fn own(&self, device: &DeviceSignature, person: &str) -> Option<&BTreeMap<usize, Option<String>>> {
        self.of(device)?.people.get(person)
    }

    /// Everyone with rows of their own.
    pub fn people(&self, device: &DeviceSignature) -> impl Iterator<Item = &str> {
        self.of(device).into_iter().flat_map(|b| b.people.keys().map(String::as_str))
    }

    /// Muscles that more than one device of a file names. They get no value: nobody can say which signal is theirs.
    pub fn twice<'a>(&self, devices: impl Iterator<Item = &'a DeviceSignature>, person: Option<&str>) -> BTreeSet<String> {
        let (mut once, mut twice) = (BTreeSet::new(), BTreeSet::new());
        for a in devices.flat_map(|device| self.get(device, person)) {
            if !once.insert(a.structure_id.clone()) { twice.insert(a.structure_id); }
        }
        twice
    }

    /// `rows` is the whole table as it was on screen. `None` replaces everyone's and leaves the rows of single
    /// people alone. With a person only the changed rows become theirs, and one that is as everyone's follows it again.
    /// Their table is `rows` afterwards, no more and no less.
    pub fn save(&mut self, device: DeviceSignature, person: Option<&str>, rows: Vec<Assignment>) -> Result<(), String> {
        for (i, a) in rows.iter().enumerate() {
            targets::lookup(&a.structure_id)?;
            if a.channel >= device.channels.len()
                || rows[..i].iter().any(|b| b.channel == a.channel || b.structure_id == a.structure_id) {
                return Err("채널과 근육을 한 번씩만 연결해 주세요.".into());
            }
        }
        let table = |rows: Vec<Assignment>| rows.into_iter().map(|a| (a.channel, a.structure_id)).collect::<BTreeMap<_, _>>();
        let (before, rows) = (table(self.get(&device, person)), table(rows));
        let at = self.0.iter().position(|b| b.device == device).unwrap_or_else(|| {
            self.0.push(Binding { device, everyone: BTreeMap::new(), people: BTreeMap::new() });
            self.0.len() - 1
        });
        let binding = &mut self.0[at];
        if let Some(who) = person {
            let own = binding.people.entry(who.to_owned()).or_default();
            for channel in 0..binding.device.channels.len() {
                let row = rows.get(&channel);
                if row == before.get(&channel) { continue; }
                if row == binding.everyone.get(&channel) { own.remove(&channel); } else { own.insert(channel, row.cloned()); }
            }
            // A muscle that left one of their rows would now come back where everyone has it. That row was empty on
            // screen, so it stays empty for them.
            let back = self.get(&self.0[at].device, person).into_iter().map(|a| a.channel).filter(|ch| !rows.contains_key(ch));
            let back: Vec<_> = back.collect();
            if let Some(own) = self.0[at].people.get_mut(who) { own.extend(back.into_iter().map(|ch| (ch, None))); }
        } else { binding.everyone = rows; }
        self.tidy();
        Ok(())
    }

    /// This person follows everyone's table again.
    pub fn follow(&mut self, device: &DeviceSignature, person: &str) {
        for b in self.0.iter_mut().filter(|b| &b.device == device) { b.people.remove(person); }
        self.tidy();
    }

    fn tidy(&mut self) {
        for b in &mut self.0 { b.people.retain(|_, own| !own.is_empty()); }
        self.0.retain(|b| !b.everyone.is_empty() || !b.people.is_empty());
    }
}

/// The EMG devices of the file on screen. Compared with the file for every picture, copied only when they differ,
/// so nobody has to know when a file, its later parts or another pane came.
#[derive(Default)]
pub struct FileDevices {
    file: Option<(usize, std::path::PathBuf)>,
    pub person: Option<String>,
    /// With the title that keys the short names.
    pub devices: Vec<(String, Arc<DeviceSignature>)>,
    counted: Option<(Bindings, [usize; 2])>,
}

impl FileDevices {
    fn is(&self, id: usize, data: &ViewData) -> bool {
        if !self.file.as_ref().is_some_and(|(file, path)| *file == id && *path == data.take.path) { return false; }
        let mut known = self.devices.iter();
        (0..data.devices.len()).filter_map(|d| Some((&data.devices[d].title, DeviceSignature::header(data, d)?)))
            .all(|(title, (name, channels))| known.next().is_some_and(|(t, s)| t == title && s.name == name
                && channels.eq(s.channels.iter().map(|c| (c.name.as_str(), c.kind.as_str(), c.dim, c.slots, c.rate_millihz)))))
            && known.next().is_none()
    }

    /// True when it is another file or it has other devices now.
    pub fn read(&mut self, file: Option<(usize, &Arc<ViewData>)>) -> bool {
        if file.map_or(self.file.is_none(), |(id, data)| self.is(id, data)) { return false; }
        *self = Self::default();
        if let Some((id, data)) = file {
            self.file = Some((id, data.take.path.clone()));
            self.person = person(data);
            self.devices = (0..data.devices.len()).filter_map(|d|
                Some((data.devices[d].title.clone(), Arc::new(DeviceSignature::of(data, d)?)))).collect();
        }
        true
    }

    pub fn channels(&self) -> usize { self.devices.iter().map(|(_, s)| s.channels.len()).sum() }

    /// Channels with a muscle, left and right.
    pub fn used(&mut self, bindings: &Bindings) -> [usize; 2] {
        if let Some((_, used)) = self.counted.as_ref().filter(|(b, _)| b == bindings) { return *used; }
        let rows = self.devices.iter().flat_map(|(_, s)| bindings.get(s, self.person.as_deref()));
        let used = sides(rows.map(|a| a.structure_id));
        self.counted = Some((bindings.clone(), used));
        used
    }
}

/// How many are on the left and on the right.
pub fn sides(ids: impl Iterator<Item = impl AsRef<str>>) -> [usize; 2] {
    ids.fold([0; 2], |mut n, id| { n[usize::from(id.as_ref().ends_with("_r"))] += 1; n })
}

/// Existing session parser supplies the explicit subject key. The day is deliberately omitted.
pub fn person(data: &ViewData) -> Option<String> {
    tak_core::biomech::static_find::session_key(&data.take.path).map(|(_, code)| code)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Generation {
    pub analog: u64,
    pub bindings: u64,
    pub traces: u64,
    pub speeds: u64,
}

pub use tak_core::anatomy::back::Strength;

#[derive(Clone, Debug)]
pub struct Activity {
    pub generation: Generation,
    pub speeds: [f32; 8],
    /// Trunk then neck in file coordinates, metres.
    pub anchors: [[f32; 3]; 2],
    pub strengths: Arc<[Strength]>,
    /// Left then right. Each side holds L4, T10, C4 in ascending order.
    pub places: [[Strength; 3]; 2],
    pub pending: bool,
    pub error: Option<Arc<str>>,
    /// IDs, also of the places, that two devices of this file name. Only these have no value for it.
    pub twice: Arc<BTreeSet<String>>,
}

impl Default for Activity {
    fn default() -> Self {
        Self { generation: Generation::default(), speeds: [f32::NAN; 8], anchors: [[f32::NAN; 3]; 2], strengths: Arc::from([]),
            places: Default::default(), pending: false, error: None, twice: Default::default() }
    }
}

impl Activity {
    pub fn back(&self, side: usize) -> [Strength; 3] {
        self.places.get(side).copied().unwrap_or_default()
    }

    pub fn strength(&self, structure: usize) -> Strength {
        self.strengths.get(structure).copied().unwrap_or_default()
    }
}
