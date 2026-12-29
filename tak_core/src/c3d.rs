//! C3D export laid out as Motive 2.2.0 does. Rules, and what was compared with its files: `docs/c3d-export.md`.
//!
//! Layout: 512-byte header, parameter section, then one record per frame of little-endian
//! float32: x y z residual for each point, then the analog samples of that frame, all channels
//! of one sample before the next sample.

pub mod command;
mod import;
pub(crate) use import::{decode, imported};

pub fn uses_c3d(path: &Path) -> bool {
    command::is_c3d(path) || crate::takm::is_embedded_c3d(path)
}

/// C3D extension or an embedded C3D packed archive already opened by the caller.
pub fn uses_c3d_opened(path: &Path, archive: Option<&crate::takm::v2::Archive<'_>>) -> bool {
    command::is_c3d(path) || match archive {
        Some(archive) => crate::takm::is_embedded_c3d_archive(archive),
        None => crate::takm::is_embedded_c3d(path),
    }
}
pub use import::{definition_error, open, read, Opened, SaveChoice, SaveTarget};
mod labels;
mod place;
mod read;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::edit::DocumentSnapshot;
use crate::tak::{self, err, MarkerKind, Result, Take, TakError, Trajectory, Uid};
use labels::Name;
pub use place::free_names;
use place::write_error;
use read::Device;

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NameSyntax {
    /// The marker name alone. Names that come more than once in the file are written as
    /// `<Asset Name>_<Marker Name>`, all of them, so that every name in the file is different.
    #[default]
    Unique,
    Marker,
    AssetColonMarker,
    AssetUnderscoreMarker,
}

impl NameSyntax {
    /// The choices of the window. `Marker`, which leaves equal names equal, is for commands only.
    pub const IN_WINDOW: [NameSyntax; 3] = [NameSyntax::Unique, NameSyntax::AssetColonMarker, NameSyntax::AssetUnderscoreMarker];
    pub fn label(self) -> &'static str {
        match self {
            NameSyntax::Unique | NameSyntax::Marker => "<Marker Name>",
            NameSyntax::AssetColonMarker => "<Asset Name>:<Marker Name>",
            NameSyntax::AssetUnderscoreMarker => "<Asset Name>_<Marker Name>",
        }
    }
}

/// The choices of Motive's C3D export form. They start as the user's standard for our files.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Options {
    /// Frames of the take, both ends included. `None` = the whole take.
    pub frames: Option<(i64, i64)>,
    pub scale: f32,
    pub zero_based: bool,
    pub unlabeled: bool,
    pub rename_unlabeled: bool,
    pub units: Units,
    pub axes: [Axis; 3],
    pub names: NameSyntax,
}

/// What the settings remember. The standard decides the rest, not what an earlier version saved.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Saved {
    scale: f32,
    zero_based: bool,
    units: Units,
    axes: [Axis; 3],
    /// The person had the present first axes before them. v0.111.0 and v0.112.0 did not write
    /// this. They saved their own first axes, MotionBuilder, with every export.
    axes_chosen: bool,
}

impl Default for Saved {
    fn default() -> Self { Saved { axes_chosen: false, ..Options::default().into() } }
}

impl From<Options> for Saved {
    fn from(o: Options) -> Self { Saved { scale: o.scale, zero_based: o.zero_based, units: o.units, axes: o.axes, axes_chosen: true } }
}

impl From<Saved> for Options {
    fn from(s: Saved) -> Self {
        let first = Options::default();
        let axes = if !s.axes_chosen && s.axes == MOTION_BUILDER { first.axes } else { s.axes };
        Options { scale: s.scale, zero_based: s.zero_based, units: s.units, axes, ..first }
    }
}

impl Default for Options {
    fn default() -> Self {
        Options { frames: None, scale: 1.0, zero_based: true, unlabeled: true, rename_unlabeled: false,
            units: Units::Meters, axes: VISUAL_3D, names: NameSyntax::Unique }
    }
}

impl Options {
    /// What the next export starts with: the person's choices of the window, and the standard for
    /// the frames, the names and the unlabeled markers.
    pub fn remembered(&self) -> Options {
        Options { scale: self.scale, zero_based: self.zero_based, units: self.units, axes: self.axes, ..Options::default() }
    }
}

/// What was written, for the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report { pub frames: usize, pub markers: usize, pub analog_channels: usize, pub plates: usize }

/// What to do when the name of the new file is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Refuse,
    /// The person agreed to replace the file.
    Replace,
    /// Take the next free name: `walk (1).c3d`.
    Number,
}

/// A take with everything a C3D file needs.
#[derive(Clone)]
pub struct Source {
    take: Take,
    /// `take.analog[i]` belongs to `devices[i]`.
    devices: Vec<Device>,
    /// Names of everything a marker can belong to.
    assets: HashMap<Uid, String>,
    /// C3D export metadata only. Never part of the structural Take.
    subjects: Vec<(String, String)>,
}

/// One resolved directory per export job. Only leaf names may vary between files.
pub struct ExportFolder(PathBuf);

impl ExportFolder {
    pub fn new(dir: &Path) -> Result<Self> {
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        let real = dir.canonicalize().map_err(write_error)?;
        if !real.is_dir() { return err("저장할 폴더를 찾을 수 없어요."); }
        if [dir, &real].iter().any(|p| tak::repo_root(p).is_some_and(|root| tak::in_repo_input(p, &root))) {
            return err("input/ 폴더에는 저장하지 않아요. 다른 폴더를 골라 주세요.");
        }
        Ok(Self(real))
    }

    fn destination(&self, requested: &Path, taken: Taken) -> Result<PathBuf> {
        let name = requested.file_name().ok_or_else(|| TakError("파일 이름을 적어 주세요.".into()))?;
        let path = self.0.join(name);
        if cfg!(windows) && name.to_string_lossy().contains(':') { return err("파일 이름을 확인해 주세요."); }
        if !command::is_c3d(&path) || crate::take_paths::protected_c3d_destination(&path) { return err("파일 이름 끝을 .c3d로 해 주세요."); }
        if taken == Taken::Refuse && path.is_symlink() { return err("새 C3D 파일을 골라 주세요."); }
        if taken == Taken::Refuse && path.try_exists().map_err(write_error)? { return Err(write_error(std::io::ErrorKind::AlreadyExists.into())); }
        Ok(path)
    }

    pub fn save_numbered(&self, source: &Source, options: &Options, requested: &Path) -> Result<(PathBuf, Report)> {
        source.save_checked(options, &self.destination(requested, Taken::Number)?, Taken::Number)
    }
}

impl Source {
    /// Read a local TAK, TAKM or Motive C3D.
    pub fn read(path: &Path) -> Result<Source> {
        if uses_c3d(path) {return Ok(open(path)?.source)}
        tak::with_streams(path, |size, nodes, channels, meta| Self::decode(path, size, nodes, channels, meta))
    }

    fn decode(path: &Path, size: usize, nodes: &[u8], channels: &[u8], meta: &[u8]) -> Result<Self> {
        let read::Parts { take, devices, assets } = read::read(path, size, nodes, channels, meta)?;
        Ok(Source { take, devices, assets, subjects: vec![] })
    }

    /// Local open document. C3D (including embedded C3D) already has a resident source.
    pub fn read_open(path: &Path, mut file: std::fs::File, expected: crate::file_stamp::FileStamp,
        version: Option<&crate::edit::save::FileVersion>, packed: Option<(u64, [u8; 32])>) -> Result<Self> {
        use std::io::Read;
        let check = |file: &std::fs::File| {
            if expected.1.is_none() || crate::file_stamp::of(&file.metadata()?) != expected {
                return err("Source changed");
            }
            Ok(())
        };
        check(&file)?;
        let decode = |size, nodes: &[u8], channels: &[u8], meta: &[u8]| Self::decode(path, size, nodes, channels, meta);
        let source = if let Some(version) = version {
            version.export_streams(&file, decode).map_err(|e| TakError(e.to_string()))?
        } else if crate::takm::is_takm_path(path) {
            let identity = crate::takm::verify_open_seal(&file)?;
            if packed.is_some_and(|old| old != identity) { return err("Archive changed"); }
            crate::takm::with_open_streams(&file, decode)?
        } else {
            let mut bytes = Vec::with_capacity(expected.0 as usize);
            file.read_to_end(&mut bytes)?;
            tak::with_data_streams(&bytes, decode)?
        };
        check(&file)?;
        Ok(source)
    }

    /// Empty channels in a fast view are deferred. Keep every sample already loaded.
    pub fn use_open_devices(&mut self, shown: &Take) -> bool {
        if self.take.analog.len() != shown.analog.len() || self.take.plates.len() != shown.plates.len()
            || self.take.start_frame != shown.start_frame || self.take.end_frame != shown.end_frame
            || self.take.frame_rate.to_bits() != shown.frame_rate.to_bits() { return false; }
        for (plate, old) in self.take.plates.iter().zip(&shown.plates) {
            if plate.corners.map(|p| p.map(f32::to_bits)) != old.corners.map(|p| p.map(f32::to_bits)) { return false; }
        }
        for (device, old) in self.take.analog.iter_mut().zip(&shown.analog) {
            if device.channels.len() != old.channels.len() { return false; }
            for (channel, loaded) in device.channels.iter_mut().zip(&old.channels) {
                if channel.name != loaded.name || channel.kind != loaded.kind || channel.dim != loaded.dim { return false; }
                if !loaded.frames.is_empty() {
                    if !loaded.frames.iter().eq(channel.frames.iter())
                        || !loaded.values.iter().map(|x| x.to_bits()).eq(channel.values.iter().map(|x| x.to_bits())) { return false; }
                    *channel = loaded.clone();
                }
            }
        }
        true
    }

    /// No edit session yet. Compare the displayed original, including exact float bits.
    pub fn matches_original(&self, original: &Take) -> bool {
        let take = self.take();
        take.start_frame == original.start_frame && take.end_frame == original.end_frame
            && take.frame_rate.to_bits() == original.frame_rate.to_bits()
            && take.trajectories.len() == original.trajectories.len()
            && take.trajectories.iter().zip(&original.trajectories).all(|(a,b)|
                a.uid == b.uid && a.name == b.name && a.parent_uid == b.parent_uid && a.slot == b.slot
                && a.frames.iter().eq(b.frames.iter())
                && a.xyz.iter().map(|p| p.map(f32::to_bits)).eq(b.xyz.iter().map(|p| p.map(f32::to_bits))))
    }

    pub fn take(&self) -> &Take { &self.take }

    /// Put the unsaved edits of the open document in place of the markers read from the file.
    pub fn apply(&mut self, edited: &DocumentSnapshot) {
        // Unsaved sets qualify duplicate and asset-prefixed export names.
        if let Ok(current) = edited.definition_groups() {
            for old in &self.take.label_groups { self.assets.remove(&old.uid); }
            self.assets.extend(current.iter().map(|g| (g.uid, g.name.clone())));
            self.take.label_groups = current;
        }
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

    /// Write a `.c3d` and return its name. Never a take, never inside the repository's `input/`.
    /// A failed export leaves the old file as it was.
    pub fn save(&self, options: &Options, path: &Path, taken: Taken) -> Result<(PathBuf, Report)> {
        let checked = Self::destination(path, taken)?;
        let (saved, report) = self.save_checked(options, &checked, taken)?;
        Ok((path.with_file_name(saved.file_name().unwrap()), report))
    }

    fn destination(path: &Path, taken: Taken) -> Result<PathBuf> {
        ExportFolder::new(path.parent().unwrap_or(Path::new(".")))?.destination(path, taken)
    }

    fn save_checked(&self, options: &Options, path: &Path, taken: Taken) -> Result<(PathBuf, Report)> {
        // Checked again at the end. Here it only saves the work.
        if taken == Taken::Refuse && path.exists() { return Err(write_error(std::io::ErrorKind::AlreadyExists.into())); }
        let mut report = None;
        let fill = |file: &mut std::fs::File| {
            let result = report.insert(self.write(options, file));
            result.as_ref().map(|_| ()).map_err(|e| std::io::Error::other(e.to_string()))
        };
        let placed = match taken {
            Taken::Replace => crate::take_paths::replace_c3d(path, fill).map(|()| path.to_owned()),
            _ => place::write_new(path, taken == Taken::Number, fill),
        };
        let report = report.transpose()?;
        let path = placed.map_err(write_error)?;
        report.map(|report| (path, report)).ok_or_else(|| write_error(std::io::ErrorKind::Other.into()))
    }

    pub fn write(&self, options: &Options, out: &mut impl Write) -> Result<Report> {
        let take = &self.take;
        let (first, last) = options.frames.unwrap_or((take.start_frame, take.end_frame));
        if first > last || first < take.start_frame || last > take.end_frame { return err("프레임 범위가 파일을 벗어났어요."); }
        let frames = usize::try_from(last - first + 1).map_err(|_| TakError("프레임이 너무 많아요.".into()))?;
        // The frame count and both header fields are 16-bit. A file that reaches their end says
        // 65,535 there, has the real count in parameters of its own and always counts from 1: only
        // then do readers that look at the header go on to the end of the file.
        let long = frames >= usize::from(u16::MAX);
        let count = u16::try_from(frames).unwrap_or(u16::MAX);
        let base = u16::from(long || !options.zero_based);
        if !options.scale.is_finite() || options.scale <= 0.0 { return err("크기 배율은 0보다 커야 해요."); }
        if (0..3).any(|a| !options.axes.iter().any(|axis| axis.from == a)) { return err("X, Y, Z축을 한 번씩만 골라 주세요."); }

        let (names, mut points): (Vec<Name>, Vec<Point>) = self.points(options, first, last).into_iter().unzip();
        let factor = options.units.per_meter() * options.scale;
        let place = |p: [f32; 3]| options.axes.map(|axis| p[axis.from] * if axis.negative { -factor } else { factor });

        // Other devices first, then the plates, each kind by its number in Motive.
        let mut order: Vec<usize> = (0..self.devices.len()).collect();
        let on_platform = |device: &Device| device.corners.is_some() && device.channels.len() == 6;
        order.sort_by_key(|&i| (on_platform(&self.devices[i]), self.devices[i].order));
        let samples = self.devices.iter().map(|d| d.samples_per_frame).max().unwrap_or(0);
        let rate = self.devices.iter().map(|d| d.rate_hz).fold(0.0, f64::max);
        // Readers divide this rate by the frame rate to find the samples of a frame. A few takes
        // carry a device rate that disagrees with the samples they hold.
        let by_frames = samples as f64 * take.frame_rate;
        let rate = if by_frames > 0.0 && (rate - by_frames).abs() > by_frames * 1e-3 { by_frames } else { rate };
        let mut analog = Vec::new();
        for &i in &order {
            let device = &self.devices[i];
            for ((name, unit), channel) in device.channels.iter().zip(&self.take.analog[i].channels) {
                let moment = device.corners.is_some() && unit == "N m";
                analog.push(Analog {
                    // Imported C3D channels already include the exact device suffix.
                    label: if imported(take) {
                        channel.name.clone()
                    } else {
                        format!("{name}{}", device.order)
                    },
                    unit: if moment { format!("N {}", options.units.short()) } else { unit.clone() },
                    // Motive writes the force on the person, the take holds the force on the plate.
                    factor: if device.corners.is_some() { -1.0 } else { 1.0 } * if moment { options.units.per_meter() } else { 1.0 },
                    samples: device.samples_per_frame.min(channel.dim), dim: channel.dim, frames: &channel.frames, values: &channel.values, at: 0,
                });
            }
        }
        // One list holds 255 plates. The channels of any further plate stay in the file.
        let plates: Vec<_> = order.iter().map(|&i| &self.devices[i]).filter(|device| on_platform(device)).collect();
        let first_plate_channel = analog.len() - 6 * plates.len() + 1;
        let plates: Vec<_> = plates.into_iter().filter_map(|device| device.corners).take(labels::PER_LIST).collect();
        let too_many = || TakError(format!("장치 채널 {}개는 C3D 파일 하나에 담을 수 없어요. 채널은 약 10,000개, 한 프레임의 값은 65,535개까지만 들어가요.", analog.len()));
        let per_frame = u16::try_from(analog.len() * samples).map_err(|_| too_many())?;
        let used = u16::try_from(points.len()).map_err(|_| TakError(format!("마커 {}개는 C3D 파일 하나에 담을 수 없어요. 65,535개까지만 들어가요.", points.len())))?;

        let section = |points: &(Vec<String>, usize), channels: &(Vec<String>, usize)| -> (Parameters, usize) {
            let mut p = Parameters::default();
            p.group("POINT");
            p.short("USED", &[], &[used as i16]);
            p.real("SCALE", &[], &[-1.0]);
            p.real("RATE", &[], &[take.frame_rate as f32]);
            let data_start_at = p.short("DATA_START", &[], &[0]);
            p.short("FRAMES", &[], &[count as i16]);
            p.texts("LABELS", points.1, &points.0, "Marker labels");
            p.text("UNITS", &padded(options.units.short().as_bytes(), 4));
            if long { p.real("LONG_FRAMES", &[], &[frames as f32]); }
            if !analog.is_empty() {
                let n = analog.len();
                p.group("ANALOG");
                p.short("USED", &[], &[n as i16]);
                p.texts("LABELS", channels.1, &channels.0, "Analog labels");
                p.real("GEN_SCALE", &[], &[1.0]);
                for (k, part) in lists(n) { p.real(&numbered("SCALE", k), &[part], &vec![1.0; part]); }
                for (k, part) in lists(n) { p.short(&numbered("OFFSET", k), &[part], &vec![0; part]); }
                for (k, part) in lists(n) { p.short(&numbered("GAIN", k), &[part], &vec![1; part]); }
                // Units are C strings in a four-byte field: the end mark stays, blanks follow.
                p.texts("UNITS", 4, &analog.iter().map(|a| {
                    let mut unit = a.unit[..a.unit.floor_char_boundary(4)].to_owned();
                    if unit.len() < 3 { unit.push('\0'); }
                    unit
                }).collect::<Vec<_>>(), "");
                p.real("RATE", &[], &[rate as f32]);
            }
            if !plates.is_empty() {
                let n = plates.len();
                p.group("FORCE_PLATFORM");
                p.short("USED", &[], &[n as i16]);
                p.short("TYPE", &[n], &vec![2; n]);
                p.short("ZERO", &[2], &[0, 0]);
                p.real("CORNERS", &[3, 4, n], &plates.iter().flatten().copied().flat_map(place).collect::<Vec<_>>());
                p.real("ORIGIN", &[3, n], &vec![0.0; 3 * n]);
                p.short("CHANNEL", &[6, n], &(first_plate_channel..).take(6 * n).map(|c| c as i16).collect::<Vec<_>>());
            }
            p.group("MANUFACTURER");
            for (name, value) in [("COMPANY", "OptiTrack"), ("SOFTWARE", "Motive"), ("VERSION_LABEL", "2.2.0 Final")] { p.text(name, value.as_bytes()); }
            let names = if self.subjects.is_empty() {
                take.assets.iter().map(|asset| asset.name.clone()).collect()
            } else {
                self.subjects.iter().map(|(name, _)| name.clone()).collect()
            };
            let subjects = labels::distinct(names, labels::LONGEST - 1, false);
            if let Some(width) = subjects.iter().map(|name| name.len() + 1).max() {
                p.group("SUBJECTS");
                p.texts("NAMES", width, &subjects, "");
                // Filled as Motive does, when every name of an asset starts with it.
                p.texts("LABEL_PREFIXES", width, &subjects.iter().map(|name| match options.names {
                    NameSyntax::AssetColonMarker => format!("{name}:"),
                    NameSyntax::AssetUnderscoreMarker => format!("{name}_"),
                    NameSyntax::Unique | NameSyntax::Marker => String::new(),
                }).collect::<Vec<_>>(), "");
            }
            if long {
                p.group("TRIAL");
                for (name, frame) in [("ACTUAL_START_FIELD", 1), ("ACTUAL_END_FIELD", frames as u32)] {
                    p.short(name, &[2], &[frame as i16, (frame >> 16) as i16]);
                }
            }
            (p, data_start_at)
        };
        // Everything but the labels, then the labels in the room that is left.
        let empty = (vec![], labels::WIDTH);
        let room = (SECTION * BLOCK).saturating_sub(4 + section(&empty, &empty).0.bytes.len());
        let all = options.names == NameSyntax::Unique;
        let channel_labels = labels::fit(analog.iter().map(|a| a.label.clone()).collect(), |_| false, room / 2, false);
        let marker_labels = labels::fit(labels::written(&names, options.names), |i| !names[i].labeled,
            room - labels::size(channel_labels.0.len(), channel_labels.1).min(room), all);
        let (mut p, data_start_at) = section(&marker_labels, &channel_labels);
        let blocks = u8::try_from(p.blocks(points.len() * marker_labels.1, analog.len() * channel_labels.1, analog.len())).map_err(|_| too_many())?;
        let data_start = u16::from(blocks) + 3;
        p.bytes[data_start_at..data_start_at + 2].copy_from_slice(&data_start.to_le_bytes());

        let mut out = BufWriter::with_capacity(1 << 20, out);
        let mut header = Vec::with_capacity(BLOCK);
        header.extend([2, 0x50]);
        for word in [used, per_frame, base, base + (count - 1), 0] { header.extend(word.to_le_bytes()); }
        header.extend((-1.0f32).to_le_bytes());
        for word in [data_start, samples as u16] { header.extend(word.to_le_bytes()); }
        header.extend((take.frame_rate as f32).to_le_bytes());
        header.resize(BLOCK, 0);
        write_all(&mut out, &header)?;
        let mut section = vec![0, 0, blocks, 84];
        section.append(&mut p.bytes);
        section.resize((usize::from(data_start) - 2) * BLOCK, 0);
        write_all(&mut out, &section)?;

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
        out.flush().map_err(write_error)?;
        Ok(Report { frames, markers: points.len(), analog_channels: analog.len(), plates: plates.len() })
    }

    /// Markers with at least one sample in the range, in the order of the take.
    fn subject_name(&self, label: &str) -> (String, Option<String>) {
        let mut best = None;
        for (name, prefix) in &self.subjects {
            if prefix.is_empty() { continue; }
            let bare = label.strip_prefix(prefix.as_str()).or_else(|| {
                // Motive replaces the first underscore, even inside an asset name.
                if prefix != &format!("{name}:") { return None; }
                let legacy = format!("{name}_").replacen('_', ":", 1);
                label.strip_prefix(legacy.as_str())
            });
            if let Some(bare) = bare.filter(|s| !s.is_empty()) {
                if best.is_none_or(|(old, _): (&str, &String)| bare.len() < old.len()) {
                    best = Some((bare, name));
                }
            }
        }
        if let Some((bare, name)) = best {
            (bare.to_owned(), Some(name.clone()))
        } else {
            let single = match self.subjects.as_slice() {
                [(name, _)] if !name.is_empty() => Some(name.clone()),
                _ => None,
            };
            (label.to_owned(), single)
        }
    }

    fn points(&self, options: &Options, first: i64, last: i64) -> Vec<(Name, Point<'_>)> {
        let mut free = 0;
        let mut points = Vec::new();
        for t in &self.take.trajectories {
            let from = t.frames.partition_point(|&f| i64::from(f) < first);
            if t.frames.get(from).is_none_or(|&f| i64::from(f) > last) { continue; }
            let labeled = t.parent_uid.is_some_and(|parent| parent != Uid::default());
            if !labeled && !options.unlabeled { continue; }
            let own = match (labeled, options.rename_unlabeled) {
                (true, _) => t.name.clone(),
                (false, true) => { free += 1; format!("_{free:04}") }
                // `Unlabeled 5034` in the take, `Unlabeled_5034` in Motive's file.
                (false, false) => t.name.replace(' ', "_"),
            };
            let (own, asset) = if labeled && !self.subjects.is_empty() {
                self.subject_name(&own)
            } else {
                (own, t.parent_uid.and_then(|parent| self.assets.get(&parent)).cloned())
            };
            points.push((Name { own, asset, labeled }, Point { frames: &t.frames, xyz: &t.xyz, at: from }));
        }
        points
    }
}

const BLOCK: usize = 512;
/// The head of the parameter section counts its blocks in one byte.
const SECTION: usize = 255;

struct Point<'a> { frames: &'a [u32], xyz: &'a [[f32; 3]], at: usize }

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

fn write_all(out: &mut impl Write, bytes: &[u8]) -> Result<()> { out.write_all(bytes).map_err(write_error) }

/// NAME, NAME2, NAME3: a list of more than 255 goes on in the next one.
fn numbered(name: &str, list: usize) -> String { if list == 0 { name.to_owned() } else { format!("{name}{}", list + 1) } }

/// Number and length of each list for `n` values.
fn lists(n: usize) -> impl Iterator<Item = (usize, usize)> { (0..n.div_ceil(labels::PER_LIST)).map(move |k| (k, (n - k * labels::PER_LIST).min(labels::PER_LIST))) }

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

    /// Fields of one width, filled up with blanks. No field at all is an empty list.
    fn texts(&mut self, name: &str, width: usize, fields: &[String], about: &str) {
        if fields.is_empty() { self.put(name, -1, &[width, 0], &[], about); }
        for (k, part) in fields.chunks(labels::PER_LIST).enumerate() {
            let data: Vec<u8> = part.iter().flat_map(|field| padded(field.as_bytes(), width)).collect();
            self.put(&numbered(name, k), -1, &[width, part.len()], &data, about);
        }
    }

    /// Blocks named in the head of the section, as in every Motive file seen: whole blocks for
    /// the marker labels, for the channel labels and for the rest of `ANALOG` (140 bytes and 12
    /// for each channel, also without a device), and two more. The data starts one block later.
    /// `docs/c3d-export.md#section-size`
    fn blocks(&self, marker_labels: usize, channel_labels: usize, channels: usize) -> usize {
        let counted = marker_labels.div_ceil(BLOCK) + channel_labels.div_ceil(BLOCK) + (140 + 12 * channels).div_ceil(BLOCK) + 2;
        counted.min(SECTION).max((4 + self.bytes.len()).div_ceil(BLOCK))
    }
}
