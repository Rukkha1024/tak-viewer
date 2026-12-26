//! C3D export laid out as Motive 2.2.0 does. Rules, and what was compared with its files: `docs/c3d-export.md`.
//!
//! Layout: 512-byte header, parameter section, then one record per frame of little-endian
//! float32: x y z residual for each point, then the analog samples of that frame, all channels
//! of one sample before the next sample.

pub mod command;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::edit::DocumentSnapshot;
use crate::tak::nodes::ExportDevice;
use crate::tak::{self, err, MarkerKind, Result, Take, TakError, Trajectory, Uid};

/// Length unit of the points and plates. Moments follow it, forces stay in newtons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Units { #[default] Meters, Centimeters, Millimeters }

impl Units {
    pub const ALL: [Units; 3] = [Units::Meters, Units::Centimeters, Units::Millimeters];
    pub fn label(self) -> &'static str { match self { Units::Meters => "Meters", Units::Centimeters => "Centimeters", Units::Millimeters => "Millimeters" } }
    fn per_meter(self) -> f32 { match self { Units::Meters => 1.0, Units::Centimeters => 100.0, Units::Millimeters => 1000.0 } }
    fn short(self) -> &'static str { match self { Units::Meters => "m", Units::Centimeters => "cm", Units::Millimeters => "mm" } }
}

/// A file axis that a C3D axis is taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Axis { pub from: usize, pub negative: bool }

impl Axis {
    pub const ALL: [Axis; 6] = [axis(0, false), axis(0, true), axis(1, false), axis(1, true), axis(2, false), axis(2, true)];
    pub fn label(self) -> &'static str {
        match (self.negative, self.from) {
            (false, 0) => "Positive X", (false, 1) => "Positive Y", (false, _) => "Positive Z",
            (true, 0) => "Negative X", (true, 1) => "Negative Y", (true, _) => "Negative Z",
        }
    }
}

const fn axis(from: usize, negative: bool) -> Axis { Axis { from, negative } }
pub const MOTION_BUILDER: [Axis; 3] = [axis(0, true), axis(2, false), axis(1, false)];
pub const VISUAL_3D: [Axis; 3] = [axis(0, false), axis(2, true), axis(1, false)];

/// How a marker name carries its asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NameSyntax { #[default] Marker, AssetColonMarker, AssetUnderscoreMarker }

impl NameSyntax {
    pub const ALL: [NameSyntax; 3] = [NameSyntax::Marker, NameSyntax::AssetColonMarker, NameSyntax::AssetUnderscoreMarker];
    pub fn label(self) -> &'static str {
        match self { NameSyntax::Marker => "<Marker Name>", NameSyntax::AssetColonMarker => "<Asset Name>:<Marker Name>", NameSyntax::AssetUnderscoreMarker => "<Asset Name>_<Marker Name>" }
    }
}

/// The choices of Motive's C3D export form, with the values it starts with.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// Frames of the take, both ends included. `None` = the whole take. Not remembered.
    #[serde(skip)]
    pub frames: Option<(i64, i64)>,
    pub scale: f32,
    pub zero_based: bool,
    pub unlabeled: bool,
    pub rename_unlabeled: bool,
    pub units: Units,
    pub axes: [Axis; 3],
    pub names: NameSyntax,
}

impl Default for Options {
    fn default() -> Self {
        Options { frames: None, scale: 1.0, zero_based: true, unlabeled: false, rename_unlabeled: false,
            units: Units::Meters, axes: MOTION_BUILDER, names: NameSyntax::Marker }
    }
}

/// What was written, for the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report { pub frames: usize, pub markers: usize, pub analog_channels: usize, pub plates: usize }

/// A take with everything a C3D file needs.
pub struct Source {
    take: Take,
    /// `take.analog[i]` belongs to `devices[i]`.
    devices: Vec<ExportDevice>,
}

impl Source {
    /// Read a `.tak` or `.takm` (never written).
    pub fn read(path: &Path) -> Result<Source> {
        tak::with_streams(path, |size, nodes, channels, meta| {
            let take = tak::decode_streams(path, size, nodes, channels, meta)?;
            let devices = tak::export_devices(nodes, channels)?;
            if devices.len() != take.analog.len() {
                return err("힘판이나 근전도 자료를 읽을 수 없어요.");
            }
            Ok(Source { take, devices })
        })
    }

    pub fn take(&self) -> &Take { &self.take }

    /// Put the unsaved edits of the open document in place of the markers read from the file.
    pub fn apply(&mut self, edited: &DocumentSnapshot) {
        let groups: HashSet<Uid> = self.take.assets.iter().map(|asset| asset.uid).collect();
        let mut old: HashMap<Uid, Trajectory> = self.take.trajectories.drain(..).map(|t| (t.uid, t)).collect();
        self.take.trajectories = edited.track_order().iter().filter_map(|uid| edited.track(uid)).map(|track| {
            let parent = track.label.map(|label| label.parent);
            let frames: Vec<u32> = track.samples.iter().map(|sample| sample.frame()).collect();
            let xyz: Vec<[f32; 3]> = track.samples.iter().map(|sample| sample.xyz()).collect();
            let kind = match parent { None => MarkerKind::Unlabeled, Some(p) if groups.contains(&p) => MarkerKind::Template, Some(_) => MarkerKind::OtherParent };
            let before = old.remove(&track.uid);
            Trajectory {
                uid: track.uid, name: track.name.clone(), parent_uid: Some(parent.unwrap_or_default()),
                slot_raw: None, slot: track.label.map(|label| label.slot), kind,
                asset_uid: parent.filter(|p| groups.contains(p)), frames: frames.into(), xyz: xyz.into(),
                raw16_sha256: String::new(), lenient_membership: before.is_some_and(|t| t.lenient_membership),
            }
        }).collect();
    }

    /// Write a new `.c3d`, or replace one when the person agreed. Never a take, never inside the
    /// repository's `input/`. A failed export leaves the old file as it was.
    pub fn save(&self, options: &Options, path: &Path, replace: bool) -> Result<Report> {
        if !command::is_c3d(path) { return err("파일 이름 끝을 .c3d로 해 주세요."); }
        if tak::repo_root(path).is_some_and(|root| tak::in_repo_input(path, &root)) { return err("input/ 폴더에는 저장하지 않아요. 다른 폴더를 골라 주세요."); }
        if !replace && path.exists() { return err("같은 이름의 파일이 이미 있어요."); }
        let mut result = err("파일을 쓰지 못했어요.");
        crate::take_paths::replace_output(path, |file| {
            result = self.write(options, file);
            result.as_ref().map(|_| ()).map_err(|e| std::io::Error::other(e.to_string()))
        })?;
        result
    }

    pub fn write(&self, options: &Options, out: &mut impl Write) -> Result<Report> {
        let take = &self.take;
        let (first, last) = options.frames.unwrap_or((take.start_frame, take.end_frame));
        if first > last || first < take.start_frame || last > take.end_frame { return err("프레임 범위가 파일을 벗어났어요."); }
        let frames = usize::try_from(last - first + 1).map_err(|_| TakError("프레임이 너무 많아요.".into()))?;
        // The frame count and both header fields are 16-bit.
        let base = u16::from(!options.zero_based);
        let (Ok(count), Some(end)) = (u16::try_from(frames), u16::try_from(frames - 1).ok().and_then(|n| n.checked_add(base))) else {
            return err("C3D 파일 하나에는 65,535프레임까지만 담을 수 있어요. 구간을 나눠 주세요.");
        };
        if !options.scale.is_finite() || options.scale <= 0.0 { return err("크기 배율은 0보다 커야 해요."); }
        if (0..3).any(|a| !options.axes.iter().any(|axis| axis.from == a)) { return err("X, Y, Z축을 한 번씩만 골라 주세요."); }

        let points = self.points(options, first, last)?;
        if points.is_empty() { return err("이 구간에는 내보낼 마커가 없어요."); }
        let factor = options.units.per_meter() * options.scale;
        let place = |p: [f32; 3]| options.axes.map(|axis| p[axis.from] * if axis.negative { -factor } else { factor });

        // Other devices first, then the plates, each kind by its number in Motive.
        let mut order: Vec<usize> = (0..self.devices.len()).collect();
        order.sort_by_key(|&i| (self.devices[i].plate.is_some(), self.devices[i].order));
        let samples = self.devices.iter().filter_map(|d| d.sampling).map(|s| s.samples_per_frame).max().unwrap_or(0);
        let rate = self.devices.iter().filter_map(|d| d.sampling).map(|s| s.rate_hz).fold(0.0, f64::max);
        let mut analog = Vec::new();
        for &i in &order {
            let device = &self.devices[i];
            let sampling = device.sampling.ok_or_else(|| TakError("장치의 초당 측정 횟수를 알 수 없어요.".into()))?;
            for ((name, unit), channel) in device.channels.iter().zip(&self.take.analog[i].channels) {
                let moment = device.plate.is_some() && unit == "N m";
                analog.push(Analog {
                    label: format!("{name}{}", device.order),
                    unit: if moment { format!("N {}", options.units.short()) } else { unit.clone() },
                    // Motive writes the force on the person, the take holds the force on the plate.
                    factor: if device.plate.is_some() { -1.0 } else { 1.0 } * if moment { options.units.per_meter() } else { 1.0 },
                    samples: sampling.samples_per_frame, dim: channel.dim, frames: &channel.frames, values: &channel.values, at: 0,
                });
            }
        }
        let plates: Vec<_> = order.iter().filter_map(|&i| self.devices[i].plate.as_ref()).collect();

        let mut p = Parameters::default();
        let text = |names: &[String], width: usize| -> Vec<Vec<u8>> { names.iter().map(|name| padded(name.as_bytes(), width)).collect() };
        p.group("POINT");
        p.short("USED", &[], &[fit(points.len())?]);
        p.real("SCALE", &[], &[-1.0]);
        p.real("RATE", &[], &[take.frame_rate as f32]);
        let data_start_at = p.short("DATA_START", &[], &[0]);
        p.short("FRAMES", &[], &[count as i16]);
        let labels: Vec<String> = points.iter().map(|point| point.label.clone()).collect();
        p.texts("LABELS", &text(&labels, NAME_WIDTH), "Marker labels")?;
        p.text("UNITS", &padded(options.units.short().as_bytes(), 4));
        if !analog.is_empty() {
            let n = analog.len();
            p.group("ANALOG");
            p.short("USED", &[], &[fit(n)?]);
            p.texts("LABELS", &text(&analog.iter().map(|a| a.label.clone()).collect::<Vec<_>>(), NAME_WIDTH), "Analog labels")?;
            p.real("GEN_SCALE", &[], &[1.0]);
            p.real("SCALE", &[n], &vec![1.0; n]);
            p.short("OFFSET", &[n], &vec![0; n]);
            p.short("GAIN", &[n], &vec![1; n]);
            // Units are C strings in a four-byte field: the end mark stays, blanks follow.
            p.texts("UNITS", &analog.iter().map(|a| {
                let mut unit = a.unit.clone().into_bytes();
                if unit.len() < 4 { if unit.len() < 3 { unit.push(0); } unit.resize(4, b' '); }
                unit.truncate(4);
                unit
            }).collect::<Vec<_>>(), "")?;
            p.real("RATE", &[], &[rate as f32]);
        }
        if !plates.is_empty() {
            let n = plates.len();
            p.group("FORCE_PLATFORM");
            p.short("USED", &[], &[fit(n)?]);
            p.short("TYPE", &[n], &vec![2; n]);
            p.short("ZERO", &[2], &[0, 0]);
            p.real("CORNERS", &[3, 4, n], &plates.iter().flat_map(|plate| plate.corners).flat_map(place).collect::<Vec<_>>());
            p.real("ORIGIN", &[3, n], &vec![0.0; 3 * n]);
            let from = analog.len() - 6 * n;
            p.short("CHANNEL", &[6, n], &(from + 1..=analog.len()).map(fit).collect::<Result<Vec<_>>>()?);
        }
        p.group("MANUFACTURER");
        for (name, value) in [("COMPANY", "OptiTrack"), ("SOFTWARE", "Motive"), ("VERSION_LABEL", "2.2.0 Final")] { p.text(name, value.as_bytes()); }
        let subjects: Vec<String> = take.assets.iter().map(|asset| asset.name.clone()).collect();
        if let Some(width) = subjects.iter().map(|name| name.len() + 1).max() {
            p.group("SUBJECTS");
            p.texts("NAMES", &text(&subjects, width), "")?;
            p.texts("LABEL_PREFIXES", &vec![vec![b' '; width]; subjects.len()], "")?;
        }
        let blocks = p.blocks(points.len(), analog.len());
        let data_start = u8::try_from(blocks + 3).map_err(|_| TakError("마커나 채널이 너무 많아 C3D 파일 하나에 담을 수 없어요.".into()))?;
        p.bytes[data_start_at..data_start_at + 2].copy_from_slice(&u16::from(data_start).to_le_bytes());

        let mut out = BufWriter::with_capacity(1 << 20, out);
        let mut header = Vec::with_capacity(BLOCK);
        header.extend([2, 0x50]);
        let per_frame = u16::try_from(analog.len() * samples).map_err(|_| TakError("장치 자료가 너무 많아 C3D 파일 하나에 담을 수 없어요.".into()))?;
        for word in [fit(points.len())? as u16, per_frame, base, end, 0] { header.extend(word.to_le_bytes()); }
        header.extend((-1.0f32).to_le_bytes());
        for word in [u16::from(data_start), samples as u16] { header.extend(word.to_le_bytes()); }
        header.extend((take.frame_rate as f32).to_le_bytes());
        header.resize(BLOCK, 0);
        write_all(&mut out, &header)?;
        let mut section = vec![0, 0, blocks as u8, 84];
        section.append(&mut p.bytes);
        section.resize((usize::from(data_start) - 2) * BLOCK, 0);
        write_all(&mut out, &section)?;

        let mut points = points;
        let mut record: Vec<u8> = Vec::with_capacity(points.len() * 16 + usize::from(per_frame) * 4);
        let mut block = vec![0f32; analog.len() * samples];
        for frame in first..=last {
            record.clear();
            for point in &mut points {
                let sample = point.next(frame);
                let [x, y, z] = sample.map_or([0.0; 3], place);
                for value in [x, y, z, if sample.is_some() { 0.0 } else { -1.0 }] { record.extend(value.to_le_bytes()); }
            }
            let channels = analog.len();
            for (c, channel) in analog.iter_mut().enumerate() { channel.fill(frame, samples, channels, c, &mut block); }
            for value in &block { record.extend(value.to_le_bytes()); }
            write_all(&mut out, &record)?;
        }
        out.flush().map_err(TakError::from)?;
        Ok(Report { frames, markers: points.len(), analog_channels: analog.len(), plates: plates.len() })
    }

    /// Markers with at least one sample in the range, in the order of the take.
    fn points(&self, options: &Options, first: i64, last: i64) -> Result<Vec<Point<'_>>> {
        let assets: HashMap<Uid, &str> = self.take.assets.iter().map(|a| (a.uid, a.name.as_str()))
            .chain(self.take.label_groups.iter().map(|g| (g.uid, g.name.as_str()))).collect();
        let mut free = 0;
        let mut points = Vec::new();
        for t in &self.take.trajectories {
            let from = t.frames.partition_point(|&f| i64::from(f) < first);
            if t.frames.get(from).is_none_or(|&f| i64::from(f) > last) { continue; }
            let named = t.parent_uid.is_some_and(|parent| parent != Uid::default());
            if !named && !options.unlabeled { continue; }
            let asset = t.parent_uid.and_then(|parent| assets.get(&parent)).copied();
            let label = match (named, options.names, asset) {
                (false, ..) if options.rename_unlabeled => { free += 1; format!("_{free:04}") }
                (true, NameSyntax::AssetColonMarker, Some(asset)) => format!("{asset}:{}", t.name),
                (true, NameSyntax::AssetUnderscoreMarker, Some(asset)) => format!("{asset}_{}", t.name),
                _ => t.name.clone(),
            };
            points.push(Point { label, frames: &t.frames, xyz: &t.xyz, at: from });
        }
        Ok(points)
    }
}

const BLOCK: usize = 512;
const NAME_WIDTH: usize = 30;

struct Point<'a> { label: String, frames: &'a [u32], xyz: &'a [[f32; 3]], at: usize }

impl Point<'_> {
    fn next(&mut self, frame: i64) -> Option<[f32; 3]> {
        if self.frames.get(self.at).is_none_or(|&f| i64::from(f) != frame) { return None; }
        self.at += 1;
        Some(self.xyz[self.at - 1])
    }
}

struct Analog<'a> { label: String, unit: String, factor: f32, samples: usize, dim: usize, frames: &'a [u32], values: &'a [f32], at: usize }

impl Analog<'_> {
    /// The samples of one frame into column `c`. A frame without data is written as zeros, a
    /// slower device holds each sample.
    fn fill(&mut self, frame: i64, samples: usize, channels: usize, c: usize, block: &mut [f32]) {
        while self.frames.get(self.at).is_some_and(|&f| i64::from(f) < frame) { self.at += 1; }
        let here = self.frames.get(self.at).is_some_and(|&f| i64::from(f) == frame);
        let row = here.then(|| &self.values[self.at * self.dim..(self.at + 1) * self.dim]);
        for s in 0..samples {
            block[s * channels + c] = row.map_or(0.0, |row| row[s * self.samples / samples]) * self.factor;
        }
    }
}

fn write_all(out: &mut impl Write, bytes: &[u8]) -> Result<()> { out.write_all(bytes).map_err(TakError::from) }

fn fit(n: usize) -> Result<i16> { i16::try_from(n).map_err(|_| TakError("마커나 채널이 너무 많아 C3D 파일 하나에 담을 수 없어요.".into())) }

fn padded(text: &[u8], width: usize) -> Vec<u8> {
    let mut field = text[..text.len().min(width)].to_vec();
    field.resize(width, b' ');
    field
}

/// The parameter section after its four-byte head.
#[derive(Default)]
struct Parameters { bytes: Vec<u8>, group: i8 }

impl Parameters {
    fn group(&mut self, name: &str) {
        self.group += 1;
        self.head(name, -self.group);
        self.bytes.extend([3, 0, 0]);
    }

    fn head(&mut self, name: &str, id: i8) {
        self.bytes.push(name.len() as u8);
        self.bytes.push(id as u8);
        self.bytes.extend(name.as_bytes());
    }

    /// Returns where the data starts.
    fn put(&mut self, name: &str, kind: i8, dims: &[usize], data: &[u8], about: &str) -> usize {
        self.head(name, self.group);
        let size = 2 + 2 + dims.len() + data.len() + 1 + about.len();
        self.bytes.extend((size as u16).to_le_bytes());
        self.bytes.push(kind as u8);
        self.bytes.push(dims.len() as u8);
        self.bytes.extend(dims.iter().map(|&d| d as u8));
        let at = self.bytes.len();
        self.bytes.extend(data);
        self.bytes.push(about.len() as u8);
        self.bytes.extend(about.as_bytes());
        at
    }

    fn short(&mut self, name: &str, dims: &[usize], values: &[i16]) -> usize {
        self.put(name, 2, dims, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(), "")
    }

    fn real(&mut self, name: &str, dims: &[usize], values: &[f32]) {
        self.put(name, 4, dims, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(), "");
    }

    fn text(&mut self, name: &str, value: &[u8]) { self.put(name, -1, &[value.len()], value, ""); }

    /// Fields of one width. More than 255 go on in NAME2, NAME3, as the format asks.
    fn texts(&mut self, name: &str, fields: &[Vec<u8>], about: &str) -> Result<()> {
        for (k, part) in fields.chunks(255).enumerate() {
            let width = part[0].len();
            if width > 255 { return err("이름이 너무 길어 C3D 파일에 담을 수 없어요."); }
            let name = if k == 0 { name.to_owned() } else { format!("{name}{}", k + 1) };
            self.put(&name, -1, &[width, part.len()], &part.concat(), about);
        }
        Ok(())
    }

    /// Blocks named in the head of the section: Motive counts the two label tables, not the
    /// bytes, and starts the data one block later. `docs/c3d-export.md#section-size`
    fn blocks(&self, points: usize, channels: usize) -> usize {
        let counted = (points * NAME_WIDTH).div_ceil(BLOCK) + (channels * NAME_WIDTH).div_ceil(BLOCK) + 3;
        counted.max((4 + self.bytes.len()).div_ceil(BLOCK))
    }
}
