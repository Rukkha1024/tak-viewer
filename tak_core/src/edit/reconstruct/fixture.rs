//! Synthetic takes for reconstruct tests. No real recordings.
use crate::biomech::profile::PROFILES;
use crate::edit::RawSample;
use crate::sample_tak;
use crate::tak::channels::{CHANNELS_HEADER, TRANSLATION};
use crate::tak::nodes::{MARKER_MIDDLE, MARKER_PREFIX};
use crate::tak::{Constraint, SkeletonAsset, SkeletonModel, Uid};
use std::path::{Path, PathBuf};

pub(crate) const ASSET: Uid = [39; 16];
pub(crate) const GROUP: Uid = [90; 16];
pub(crate) const RAW_GROUP: Uid = [80; 16];

pub(crate) struct Track {
    pub name: &'static str,
    pub uid: u8,
    pub parent: Option<Uid>,
    pub slot: i32,
    pub samples: Vec<RawSample>,
}

pub(crate) fn track(name: &'static str, uid: u8, parent: Option<Uid>, slot: i32, samples: Vec<RawSample>) -> Track {
    Track { name, uid, parent, slot, samples }
}

pub(crate) fn frames(range: std::ops::RangeInclusive<u32>, base: f32) -> Vec<RawSample> {
    range.map(|f| RawSample::new(f, [base + f as f32 * 0.001, base + 1.0, base + 2.0])).collect()
}

fn utf16(s: &str) -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() }

fn marker_node(name: &str, uid: u8) -> Vec<u8> {
    let mut r = b"\x06\x00Marker".to_vec();
    let text = format!(r#"{{"properties":[{{"name":"NodeName","value":"{name}"}},{{"name":"NodeVisible","value":"true"}}]}}"#);
    r.extend((text.encode_utf16().count() as u16).to_le_bytes());
    r.extend(utf16(&text));
    r.extend(MARKER_PREFIX);
    r.extend([uid; 16]);
    r.extend(MARKER_MIDDLE);
    r.extend([0u8; 16]);
    r.extend(0u32.to_le_bytes());
    r
}

fn asset_node() -> Vec<u8> {
    let profile = &PROFILES[0];
    let asset = SkeletonAsset {
        uid: ASSET,
        name: "Sample person".into(),
        markerset_name: Some(profile.name.into()),
        model: Some(SkeletonModel {
            serialization_version: 123,
            template_code: 2039,
            joints: vec![],
            inventory: vec![],
            constraints: profile.slots.iter().map(|&(slot, joint_id, role)| Constraint {
                joint_id, slot_raw: slot as u32, slot, name: role.spec().id.into(),
                local: [0.0; 3], enabled: true, primary: true,
            }).collect(),
        }),
        slot_comparison_model: None,
        sticks: vec![],
        marker_colors: vec![],
    };
    sample_tak::skeleton_node(&asset)
}

fn group_bytes(name: &str, parent: Uid, rows: &[(&str, u8)]) -> Vec<u8> {
    let mut b = b"\x0a\x00LabelGroup".to_vec();
    sample_tak::definition_text(&mut b, &format!(r#"{{"properties":[{{"name":"NodeName","value":"{name}"}}]}}"#));
    b.extend([0; 16]);
    b.push(8);
    b.extend(parent);
    b.extend([0; 4]);
    sample_tak::definition_text(&mut b, name);
    b.extend((rows.len() as u32).to_le_bytes());
    for (i, (label, _)) in rows.iter().enumerate() {
        sample_tak::definition_text(&mut b, label);
        b.extend((i as u32).to_le_bytes());
    }
    b.extend([1, 0, 0, 0, 0]);
    b.extend((rows.len() as u32).to_le_bytes());
    for (i, (_, color)) in rows.iter().enumerate() {
        b.extend(parent);
        b.extend((i as u32).to_le_bytes());
        b.extend((*color as f32 / 4.0).to_le_bytes());
        b.extend([0; 8]);
    }
    b
}

fn translation(uid: u8, samples: &[RawSample]) -> Vec<u8> {
    let mut r = TRANSLATION.to_vec();
    r.extend([uid; 16]);
    r.extend([0u8; 12]);
    r.extend((samples.len() as u32).to_le_bytes());
    for s in samples { r.extend_from_slice(&s.0); }
    r
}

fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..n).map(|_| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (x >> 24) as u8 }).collect()
}

/// TAK bytes with the given declarations and marker tracks in file order.
pub(crate) fn build_tak(
    fps: f64, start: u32, end: u32, asset: bool,
    groups: &[(&str, Uid, &[(&str, u8)])], tracks: &[Track], camera: bool,
) -> Vec<u8> {
    let count = usize::from(asset) + groups.len() + tracks.len();
    let mut nodes = vec![2u8];
    nodes.extend((count as u32).to_le_bytes());
    if asset { nodes.extend(asset_node()); }
    for (name, parent, rows) in groups { nodes.extend(group_bytes(name, *parent, rows)); }
    for t in tracks {
        let mut node = marker_node(t.name, t.uid);
        let end = node.len();
        if let Some(parent) = t.parent {
            node[end - 20..end - 4].copy_from_slice(&parent);
            node[end - 4..].copy_from_slice(&t.slot.to_le_bytes());
        }
        nodes.extend(node);
    }
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((tracks.len() as u32).to_le_bytes());
    for t in tracks { channels.extend(translation(t.uid, &t.samples)); }
    let mut meta = vec![0u8; 6];
    meta.extend(utf16(&format!(
        "<properties><property><name>StartFrame</name><value>{start}</value></property>\
         <property><name>EndFrame</name><value>{end}</value></property>\
         <property><name>FrameRate</name><value>{fps}</value></property></properties>"
    )));
    let mut streams: Vec<(&str, Vec<u8>)> = vec![
        ("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", meta),
    ];
    if camera {
        streams.push(("DeviceData/Track 0.trk", noise(2048, 7)));
        streams.push(("DeviceData/Track 1.trk", noise(128, 8)));
        streams.push(("Calibration.dat", noise(256, 9)));
    }
    sample_tak::cfb(&streams)
}

pub(crate) fn write(path: &Path, bytes: &[u8]) { std::fs::write(path, bytes).unwrap(); }

/// Layout 1 TAKM with the given TAK bytes as source.
pub(crate) fn layout1(tak: &Path, out: &Path) {
    let bytes = std::fs::read(tak).unwrap();
    let name = tak.file_name().unwrap().to_string_lossy();
    crate::takm::write(&mut std::fs::File::create(out).unwrap(), &bytes, &name, "test").unwrap();
}

/// Layout 2 TAKM through the ordinary conversion path.
pub(crate) fn layout2(tak: &Path, dir: &Path) -> PathBuf {
    crate::takm::convert(tak, Some(dir)).unwrap().out
}


/// Flip the first byte of the first marker trailer middle so membership is not recognized.
pub(crate) fn corrupt_marker_trailer(tak: &[u8]) -> Vec<u8> {
    let c = crate::tak::container::Container::parse(tak).unwrap();
    let mut streams = Vec::new();
    for (name, entry) in c.streams().unwrap() {
        let mut bytes = c.read_stream(entry).unwrap();
        if name == "Nodes.dat" {
            let at = bytes.windows(8).position(|w| w == b"\x06\x00Marker").unwrap();
            let words = u16::from_le_bytes([bytes[at + 8], bytes[at + 9]]) as usize;
            let end = at + 10 + words * 2;
            bytes[end + 35] ^= 0xff;
        }
        streams.push((name, bytes));
    }
    sample_tak::cfb(&streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>())
}
pub(crate) fn open_document(path: &Path) -> (crate::edit::EditDocument, crate::edit::rescue::Rescue, crate::edit::save::FileVersion) {
    let (input, version, rescue, _) = crate::edit::PreparedInput::read_local_edit_with_check(
        path, crate::takm::canonical_target(path).unwrap(), false).unwrap();
    let mut doc = crate::edit::EditDocument::unloaded(path.to_path_buf());
    doc.install_prepared(doc.revision(), input).unwrap();
    (doc, rescue, version)
}
