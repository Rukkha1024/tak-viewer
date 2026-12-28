//! Motive Intel float files. Keep original words alongside the editable metre view.
mod devices;
mod parameters;
mod records;
mod save;
pub use save::{SaveChoice, SaveTarget};
use super::{axis, Axis, Source, Units, VISUAL_3D};
use crate::tak::{self, err, LabelGroup, MarkerKind, Result, TakError, Take, Trajectory};
use parameters::{float, word, Params};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

fn bad() -> TakError {
    TakError("C3D 파일이 손상됐거나 중간에 끊겼어요.".into())
}
const GROUP: [u8; 16] = [90; 16];

pub(crate) fn imported(take: &Take) -> bool {
    super::command::is_c3d(&take.path)
        || take.label_groups.as_slice().first().is_some_and(|g| g.uid == GROUP && g.name == "C3D")
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened").field("path", &self.take().path).finish_non_exhaustive()
    }
}

pub struct Opened {
    archive_source: Option<crate::takm::Source>,
    resolved: Option<PathBuf>,
    disk_digest: [u8; 32],
    /// Appended columns use editor UIDs until the file is opened afresh.
    saved_columns: HashMap<tak::Uid, usize>,
    pub(super) source: Source,
    original: Vec<u8>,
    saved: Option<(PathBuf, Vec<u8>)>,
    start: usize,
    stride: usize,
    units: Units,
    axes: [Axis; 3],
    pub subjects: Vec<String>,
    pub prefixes: Vec<String>,
    pub version: String,
}
pub fn read(path: &Path) -> Result<Take> {
    Ok(open(path)?.source.take)
}
pub fn open(path: &Path) -> Result<Opened> {
    if crate::takm::is_takm_path(path) {
        let motion = crate::takm::Motion::read(path)?;
        let mut opened = decode(path, motion.image)?;
        opened.archive_source = Some(motion.source);
        opened.resolved = Some(fs::canonicalize(path)?);
        opened.source.take.file_size = fs::metadata(path)?.len();
        if let Some(n) = motion.progress {
            opened.source.take.metadata.push(("Progress".into(), n.to_string()));
        }
        return Ok(opened);
    }
    if !super::command::is_c3d(path) {
        return err("C3D 파일을 골라 주세요.");
    }
    let failed = |_| TakError("C3D 파일을 읽지 못했어요.".into());
    let resolved = fs::canonicalize(path).map_err(failed)?;
    let bytes = fs::read(&resolved).map_err(failed)?;
    let mut file = decode(path, bytes)?;
    file.resolved = Some(resolved);
    Ok(file)
}

/// Reject lossy edits before creating an undo entry.
pub fn definition_error(action: &crate::edit::DefinitionEdit) -> Option<&'static str> {
    use crate::edit::DefinitionEdit::*;
    match action {
        MoveTo(_) => Some("C3D에서는 마커 순서를 바꿀 수 없어요."),
        Rename(name) if name.ends_with(' ') => Some("C3D 마커 이름 끝의 공백을 지워 주세요."),
        Rename(name) if name.len() > 255 => Some("C3D 마커 이름이 너무 길어요."),
        Rename(name) if unnamed(name) => Some("이름 없는 점에 쓰는 이름이에요. 다른 이름을 써 주세요."),
        _ => None,
    }
}

fn unnamed(s: &str) -> bool {
    s.is_empty()
        || ["Unlabeled ", "Unlabeled_", "_"].iter().any(|prefix| {
            s.strip_prefix(prefix).is_some_and(|n| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (*prefix != "_" || n.len() >= 4)
            })
        })
}
fn position(bytes: &[u8], axes: [Axis; 3], factor: f32) -> [f32; 3] {
    let mut point = [0.; 3];
    for (a, b) in axes.iter().zip(bytes.chunks_exact(4)) {
        point[a.from] = float(b) / if a.negative { -factor } else { factor };
    }
    point
}
impl Opened {
    /// Computed on the reader or save worker. Do not scan bytes on the screen thread.
    pub fn disk_digest(&self) -> [u8; 32] { self.disk_digest }
    /// One-based column in the last successfully written image, if this track is on disk.
    pub fn disk_column(&self, uid: tak::Uid) -> Option<usize> {
        let n = u128::from_le_bytes(uid);
        if n > 0 && n <= self.take().trajectories.len() as u128 {
            Some(n as usize)
        } else {
            self.saved_columns.get(&uid).copied()
        }
    }
    pub fn export_source(&self) -> Source { self.source.clone() }

    pub fn take(&self) -> &Take {
        self.source.take()
    }
    pub fn axes(&self) -> [Axis; 3] {
        self.axes
    }
    pub fn units(&self) -> Units {
        self.units
    }
}
pub(crate) fn decode(path: &Path, b: Vec<u8>) -> Result<Opened> {
    if !b.starts_with(&[2, 80]) {
        return err("C3D 파일이 아니에요.");
    }
    if b.len() < 516 {
        return Err(bad());
    }
    if b[515] != 84 {
        return err("Intel 방식으로 저장한 C3D만 열 수 있어요.");
    }
    if float(&b[12..]) >= 0. {
        return err("정수로 저장한 C3D는 열 수 없어요.");
    }
    let start = word(&b, 16)?.checked_sub(1).ok_or_else(bad)? * 512;
    if start < 1024 || start != (b[514] as usize + 2) * 512 {
        return err("Motive에서 저장한 C3D 형식이 아니에요.");
    }
    let p = Params::parse(b.get(..start).ok_or_else(bad)?)?;
    if p.text("MANUFACTURER.SOFTWARE").as_deref().ok() != Some("Motive")
        || p.text("MANUFACTURER.COMPANY").as_deref().ok() != Some("OptiTrack")
    {
        return err("Motive에서 저장한 C3D만 열 수 있어요.");
    }
    let version = p.text("MANUFACTURER.VERSION_LABEL")?;
    let n = word(&b, 2)?;
    let analog = word(&b, 4)?;
    let stride = n * 16 + analog * 4;
    let (first, last) = p.frames()?;
    let count = (last - first) as usize + 1;
    let rate = p.real("POINT.RATE")?;
    if !rate.is_finite()
        || rate <= 0.
        || float(&b[20..]) != rate
        || p.short("POINT.USED")? != n
        || p.short("POINT.DATA_START")? != word(&b, 16)?
        || p.real("POINT.SCALE")? != -1.
        || float(&b[12..]) != -1.
        || stride.checked_mul(count) != Some(b.len() - start)
        || stride == 0 && count > 65535
    {
        return Err(bad());
    }
    let units = match p.text("POINT.UNITS")?.to_ascii_lowercase().as_str() {
        "m" => Units::Meters,
        "cm" => Units::Centimeters,
        "mm" => Units::Millimeters,
        _ => return err("길이 단위를 알 수 없어요."),
    };
    let subjects = p.strings("SUBJECTS.NAMES")?;
    let prefixes = p.strings("SUBJECTS.LABEL_PREFIXES")?;
    let mut names = p.strings("POINT.LABELS")?;
    if names.len() > n || n > 0 && names.is_empty() {
        return Err(bad());
    }
    names.resize(n, String::new());
    // Edit metadata is parsed as f64. Format the same widened value the view holds.
    let rate = f64::from(rate);
    let mut take = Take {
        path: path.into(),
        file_size: b.len() as u64,
        frame_rate: rate,
        start_frame: first.into(),
        end_frame: last.into(),
        metadata: vec![
            ("FrameRate".into(), rate.to_string()),
            ("StartFrame".into(), first.to_string()),
            ("EndFrame".into(), last.to_string()),
        ],
        trajectories: vec![],
        assets: vec![],
        label_groups: vec![],
        label_groups_unread: false,
        plates: vec![],
        analog: vec![],
        device_sampling: vec![],
        device_names: vec![],
        warnings: vec![],
    };
    let (devices, axes) = devices::decode(&p, &mut take, &b[start..], stride, units.per_meter())?;
    let mut group = LabelGroup {
        uid: GROUP,
        name: "C3D".into(),
        labels: vec![],
        member_rgb: vec![],
    };
    let mut slots = HashMap::new();
    for (i, mut name) in names.into_iter().enumerate() {
        let (parent, slot) = if unnamed(&name) {
            if name.is_empty() {
                name = format!("Unlabeled {}", i + 1)
            }
            ([0; 16], 0)
        } else {
            let slot = *slots.entry(name.clone()).or_insert_with(|| {
                let slot = group.labels.len() as u32;
                group.labels.push((name.clone(), slot));
                group.member_rgb.push((slot, [0.5; 3]));
                slot
            });
            (GROUP, slot)
        };
        let mut frames = Vec::new();
        let mut xyz = Vec::new();
        for (k, row) in b[start..].chunks_exact(stride).enumerate() {
            let sample = &row[i * 16..][..16];
            let residual = float(&sample[12..]);
            if !residual.is_finite() {
                return Err(bad());
            }
            if residual < 0. {
                continue;
            }
            let point = position(sample, axes, units.per_meter());
            if !point.iter().all(|v| v.is_finite()) {
                return Err(bad());
            }
            frames.push(first + k as u32);
            xyz.push(point);
        }
        take.trajectories.push(Trajectory {
            uid: ((i + 1) as u128).to_le_bytes(),
            name,
            parent_uid: Some(parent),
            slot_raw: Some(slot),
            slot: Some(slot as i32),
            kind: if parent == GROUP {
                MarkerKind::OtherParent
            } else {
                MarkerKind::Unlabeled
            },
            asset_uid: None,
            frames: frames.into(),
            xyz: xyz.into(),
            raw16_sha256: String::new(),
            lenient_membership: false,
        });
    }
    take.label_groups.push(group);
    use sha2::Digest;
    Ok(Opened {
        archive_source: None,
        resolved: None,
        disk_digest: sha2::Sha256::digest(&b).into(),
        saved_columns: HashMap::new(),
        source: Source {
            take,
            devices,
            assets: HashMap::new(),
            subjects: subjects.iter().enumerate().map(|(i, name)|
                (name.clone(), prefixes.get(i).cloned().unwrap_or_default())).collect(),
        },
        original: b,
        saved: None,
        start,
        stride,
        units,
        axes,
        subjects,
        prefixes,
        version,
    })
}
