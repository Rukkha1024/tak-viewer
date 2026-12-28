//! What a C3D file needs from a take: the markers, the devices with names, units and sampling,
//! and the names of the assets. Property names of Motive 2.0 and of later versions.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::tak::channels::{self, channel_dim};
use crate::tak::container::{find, find_all, u32_at, uid_from, utf16le_strict, Reader};
use crate::tak::metadata::{parse_properties, python_float, python_int};
use crate::tak::nodes::{self, parse_json, props_of, py_str, PropRecord};
use crate::tak::{self, err, skeleton, AnalogDevice, Result, Take, TakError, Uid};

/// One device of `Take::analog`.
#[derive(Clone, Debug)]
pub(super) struct Device {
    /// Number in Motive. It ends every channel label.
    pub order: u32,
    pub rate_hz: f64,
    pub samples_per_frame: usize,
    /// `Some` = force plate.
    pub corners: Option<[[f32; 3]; 4]>,
    /// Name and unit of each channel.
    pub channels: Vec<(String, String)>,
}

pub(super) struct Parts { pub take: Take, pub devices: Vec<Device>, pub assets: HashMap<Uid, String> }

pub(super) fn read(path: &Path, size: usize, nodes: &[u8], channels: &[u8], meta: &[u8]) -> Result<Parts> {
    let channels = &*without_marker_quality(channels);
    let take = if nodes::property_records(nodes, &nodes::MARKER_SIGNATURES)?.is_empty() {
        without_markers(path, size, nodes, channels, meta)?
    } else {
        tak::decode_streams(path, size, nodes, channels, meta)?
    };
    Ok(Parts { devices: devices(nodes, channels, &take)?, assets: assets(nodes, &take), take })
}

/// Motive writes how good the up to 32 markers of a rigid body are as `Float32Channel`, a type
/// the shared reader refuses together with the force plates beside it. Leave those records out.
fn without_marker_quality(channels: &[u8]) -> Cow<'_, [u8]> {
    const KIND: &[u8] = b"Float32Channel";
    const HEAD: usize = 10;
    let filtered = || {
        let (mut out, mut kept, mut at) = (channels.get(..HEAD)?.to_vec(), 0u32, HEAD);
        for _ in 0..u32_at(channels, 6).ok()? {
            let mut reader = Reader::new(channels, at).ok()?;
            let length = reader.u16().ok()?;
            let kind = reader.read(length.into()).ok()?;
            let quality = kind == KIND;
            let dim = if quality { 32 } else { channel_dim(std::str::from_utf8(kind).ok()?)? };
            reader.u8().ok()?;
            let name = reader.text().ok()?;
            reader.read(16 + 4 * dim).ok()?;
            let samples = reader.u32().ok()? as usize;
            reader.read(samples.checked_mul(4 + 4 * dim)?).ok()?;
            if !quality || name != "MarkerQuality" {
                out.extend_from_slice(&channels[at..reader.pos]);
                kept += 1;
            }
            at = reader.pos;
        }
        out.extend_from_slice(&channels[at..]);
        out[6..HEAD].copy_from_slice(&kept.to_le_bytes());
        Some(out)
    };
    // A stream that cannot be walked goes to the reader as it is. That one says what is wrong.
    if find(channels, KIND, 0).is_none() { return Cow::Borrowed(channels); }
    filtered().map_or(Cow::Borrowed(channels), Cow::Owned)
}

/// A recording of devices only, which the marker reader refuses.
fn without_markers(path: &Path, size: usize, nodes: &[u8], channels: &[u8], meta: &[u8]) -> Result<Take> {
    let metadata = parse_properties(meta)?;
    let value = |key: &str| metadata.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str()).unwrap_or_default();
    let (start_frame, end_frame) = (python_int(value("StartFrame"))?, python_int(value("EndFrame"))?);
    let frame_rate = python_float(value("FrameRate")).unwrap_or_default();
    let (analog, warning) = tak::decode_analog(channels);
    let mut warnings: Vec<String> = warning.into_iter().collect();
    Ok(Take {
        path: path.to_owned(), file_size: size as u64, frame_rate, start_frame, end_frame, trajectories: vec![],
        assets: skeleton::read_assets(nodes, &[], &mut warnings), label_groups: vec![], label_groups_unread: false, plates: vec![], analog,
        device_sampling: vec![], device_names: vec![], warnings, metadata,
    })
}

const DEVICES: [&[u8]; 3] = [
    b"\x0a\x00ForcePlate",
    b"\x0a\x00F\x00o\x00r\x00c\x00e\x00P\x00l\x00a\x00t\x00e\x00",
    b"\x26\x00class MoCapCore::cDeviceNode<float,16>",
];

fn devices(nodes: &[u8], channels: &[u8], take: &Take) -> Result<Vec<Device>> {
    let inventory = channels::iter_channel_inventory(channels)?;
    let owners: Vec<Uid> = inventory.iter().filter(|record| record.name == "AnalogChannel0").map(|record| record.uid).collect();
    if owners.len() != take.analog.len() { return err("힘판이나 근전도 자료가 망가져서 읽을 수 없어요."); }
    let records = nodes::property_records(nodes, &DEVICES)?;
    let mut devices: Vec<Device> = Vec::with_capacity(owners.len());
    // The place in the list of nodes decides which of two devices keeps a number.
    let place = |uid: &Uid| records.iter().position(|record| record.uid == *uid);
    let mut nodes_first: Vec<usize> = (0..owners.len()).collect();
    nodes_first.sort_by_key(|&i| place(&owners[i]).unwrap_or(records.len()));
    for (uid, analog) in owners.iter().zip(&take.analog) {
        let found = place(uid);
        let end = found.and_then(|at| records.get(at + 1)).map_or(nodes.len(), |next| next.start);
        devices.push(device(found.map(|at| (&records[at], nodes.get(records[at].end..end).unwrap_or_default())), analog, take.frame_rate)?);
    }
    // Two boxes of one take can both say that they are the first. Motive counts on.
    let mut taken = HashSet::new();
    for i in nodes_first {
        let device = &mut devices[i];
        while !taken.insert((device.corners.is_some(), device.order)) { device.order += 1; }
    }
    Ok(devices)
}

/// `node` = the properties and the bytes behind them. What a file does not say comes from the
/// stored values: every value of a frame, at the rate that this makes.
fn device(node: Option<(&PropRecord, &[u8])>, analog: &AnalogDevice, frame_rate: f64) -> Result<Device> {
    let text = |names: [&str; 2]| node.and_then(|(record, _)| names.iter().find_map(|name| record.props.get(*name))).map(py_str);
    let number = |names| text(names).and_then(|text| python_float(&text).ok()).filter(|n| n.is_finite() && *n > 0.0);
    let (declared, names) = node.and_then(|(_, tail)| descriptors(tail)).unwrap_or_default();
    let stored = analog.channels.iter().map(|channel| channel.dim).max().unwrap_or(1);
    let samples_per_frame = number(["DeviceNode_Multiple", "RateMultiple"]).filter(|n| n.fract() == 0.0).map(|n| n as usize)
        .into_iter().chain([declared]).find(|n| (1..=stored).contains(n)).unwrap_or(stored);
    let corners = if text(["DeviceNode_DeviceType", "DeviceType"]).as_deref() == Some("2") {
        let mut corners = [[0.0; 3]; 4];
        for (i, corner) in corners.iter_mut().enumerate() {
            let values = text([&format!("DeviceNode_Corner {i}"), &format!("Corner {i}")]).unwrap_or_default();
            *corner = values.split(',').map(|value| python_float(value).map(|n| n as f32)).collect::<Result<Vec<_>>>().ok()
                .and_then(|values| values.try_into().ok()).ok_or_else(|| TakError("힘판의 위치가 망가져서 읽을 수 없어요.".into()))?;
        }
        Some(corners)
    } else { None };
    Ok(Device {
        order: number(["DeviceNode_Order", "Order"]).map_or(1, |n| n as u32),
        rate_hz: number(["DeviceNode_Rate", "AcquisitionRate"]).unwrap_or(samples_per_frame as f64 * frame_rate),
        samples_per_frame, corners,
        channels: analog.channels.iter().enumerate().map(|(i, channel)| names.get(i).cloned().unwrap_or_else(|| (channel.name.clone(), String::new()))).collect(),
    })
}

/// Samples per frame, then name and unit of each recorded channel. `ChannelCount` of the
/// properties also counts channels that were switched off.
fn descriptors(tail: &[u8]) -> Option<(usize, Vec<(String, String)>)> {
    let mut reader = Reader::new(tail, 0).ok()?;
    if reader.read(19).ok()? != nodes::MARKER_PREFIX { return None; }
    reader.read(16).ok()?;
    if reader.u8().ok()? != 5 { return None; }
    let (samples, count) = (reader.u32().ok()?, reader.u32().ok()?);
    let channels = (0..count).map(|index| {
        if reader.u32().ok()? != index { return None; }
        let channel = (reader.text().ok()?, reader.text().ok()?);
        reader.read(20).ok()?;
        Some(channel)
    }).collect::<Option<_>>()?;
    Some((samples as usize, channels))
}

/// Names of everything a marker can belong to. The reader gives skeletons and label groups.
/// Rigid bodies, and groups it could not read, come from their own properties.
fn assets(nodes: &[u8], take: &Take) -> HashMap<Uid, String> {
    let mut names: HashMap<Uid, String> = take.assets.iter().map(|asset| (asset.uid, asset.name.clone()))
        .chain(take.label_groups.iter().map(|group| (group.uid, group.name.clone()))).collect();
    let all_named = take.trajectories.iter().filter_map(|track| track.parent_uid).all(|parent| parent == Uid::default() || names.contains_key(&parent));
    if all_named { return names; }
    for kind in ["RigidBody", "LabelGroup", "Skeleton"] {
        for bytes in [kind.as_bytes().to_vec(), nodes::utf16(kind)] {
            let signature = [&(kind.len() as u16).to_le_bytes(), &bytes[..]].concat();
            for at in find_all(nodes, &signature, 0) {
                if let Some((uid, name)) = node_name(nodes, at + signature.len()) { names.entry(uid).or_insert(name); }
            }
        }
    }
    names
}

fn node_name(nodes: &[u8], at: usize) -> Option<(Uid, String)> {
    let mut reader = Reader::new(nodes, at).ok()?;
    let length = usize::from(reader.u16().ok()?) * 2;
    let props = props_of(&parse_json(&utf16le_strict(reader.read(length).ok()?).ok()?).ok()?, false).ok()?;
    reader.read(19).ok()?;
    Some((uid_from(reader.read(16).ok()?), props.get("NodeName").map(py_str)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample_tak::{sample_tak_for_definitions, sample_tak_with_devices};

    fn text(text: &str) -> Vec<u8> { [&(text.encode_utf16().count() as u16).to_le_bytes()[..], &nodes::utf16(text)].concat() }

    /// A record of `Nodes.dat`: class, properties, identity, and what follows it.
    fn node(class: &[u8], uid: Uid, properties: &[(&str, &str)], tail: &[u8]) -> Vec<u8> {
        let list: Vec<_> = properties.iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect();
        [&(class.len() as u16).to_le_bytes()[..], class, &text(&serde_json::json!({"properties": list}).to_string()), &nodes::MARKER_PREFIX, &uid, tail].concat()
    }

    fn names(samples: u32, channels: &[(&str, &str)]) -> Vec<u8> {
        let mut tail = [&[5][..], &samples.to_le_bytes(), &(channels.len() as u32).to_le_bytes()].concat();
        for (i, (name, unit)) in channels.iter().enumerate() { tail.extend([&(i as u32).to_le_bytes()[..], &text(name), &text(unit), &[0; 20]].concat()); }
        tail
    }

    fn channel(kind: &str, dim: usize, name: &str, uid: Uid, frames: &[u32]) -> Vec<u8> {
        let mut out = [&(kind.len() as u16).to_le_bytes()[..], kind.as_bytes(), &[4], &text(name), &uid, &vec![0; 4 * dim], &(frames.len() as u32).to_le_bytes()].concat();
        for frame in frames { out.extend(frame.to_le_bytes()); for value in 0..dim { out.extend((value as f32).to_le_bytes()); } }
        out
    }

    fn stream(records: &[Vec<u8>]) -> Vec<u8> { [&b"\xf3\x0a\x39\x4c\x02\x00"[..], &(records.len() as u32).to_le_bytes(), &records.concat()].concat() }

    fn metadata() -> Vec<u8> {
        nodes::utf16("<properties><property name=\"StartFrame\" value=\"0\"/><property name=\"EndFrame\" value=\"1\"/><property name=\"FrameRate\" value=\"100\"/></properties>")
    }

    const BOX: &[u8] = b"class MoCapCore::cDeviceNode<float,16>";

    #[test]
    fn motive_2_0_devices_and_a_take_without_markers() {
        // Motive 2.0 has other property names and counts switched off channels.
        let properties = [("NodeName", "NIDAQ"), ("Order", "1"), ("ChannelCount", "8"), ("AcquisitionRate", "1000.000000"), ("RateMultiple", "10.000000"), ("DeviceType", "1")];
        let corners = [("NodeName", "AMTI"), ("Order", "1"), ("ChannelCount", "6"), ("AcquisitionRate", "1000"), ("RateMultiple", "10"), ("DeviceType", "2"),
            ("Corner 0", "1,2,3"), ("Corner 1", "4,5,6"), ("Corner 2", "7,8,9"), ("Corner 3", "-1,0,0.5")];
        let force = [("Fx", "N"), ("Fy", "N"), ("Fz", "N"), ("Mx", "N m"), ("My", "N m"), ("Mz", "N m")];
        let nodes = [node(BOX, [1; 16], &properties, &names(10, &[("SimDev1/ai0", "V")])), node(BOX, [6; 16], &properties, &names(10, &[("Dev1/ai0", "V")])), node(b"ForcePlate", [2; 16], &corners, &names(10, &force))].concat();
        let mut records: Vec<_> = (0..6).map(|i| channel("Float16Channel", 16, &format!("AnalogChannel{i}"), [2; 16], &[0, 1])).collect();
        records.push(channel("Float16Channel", 16, "AnalogChannel0", [6; 16], &[0]));
        records.push(channel("Float16Channel", 16, "AnalogChannel0", [1; 16], &[]));
        // A device that the file does not describe: stored values under the stored names.
        records.push(channel("FloatChannel", 1, "AnalogChannel0", [7; 16], &[1]));
        let parts = read(Path::new("a.tak"), 9, &nodes, &stream(&records), &metadata()).unwrap();
        assert_eq!((parts.take.trajectories.len(), parts.take.start_frame, parts.take.end_frame, parts.take.frame_rate, parts.take.analog.len()), (0, 0, 1, 100.0, 4));
        let [plate, second, first, unknown] = &parts.devices[..] else { panic!("four devices") };
        assert_eq!((plate.order, plate.rate_hz, plate.samples_per_frame, plate.corners.unwrap()[3], plate.channels[3].1.as_str()), (1, 1000.0, 10, [-1.0, 0.0, 0.5], "N m"));
        assert_eq!((first.order, first.samples_per_frame, first.corners, &first.channels[..]), (1, 10, None, &[("SimDev1/ai0".to_owned(), "V".to_owned())][..]));
        assert_eq!(second.order, 2, "two boxes with one number are counted on, as in Motive");
        assert_eq!((unknown.order, unknown.rate_hz, unknown.samples_per_frame, &unknown.channels[..]), (3, 100.0, 1, &[("AnalogChannel0".to_owned(), String::new())][..]));

        // Damage stays a read failure: a broken corner, frames that go back.
        let broken: Vec<_> = corners.iter().map(|&(name, value)| (name, if name == "Corner 2" { "7,8" } else { value })).collect();
        let bad = node(b"ForcePlate", [2; 16], &broken, &names(10, &force));
        assert!(read(Path::new("a.tak"), 9, &bad, &stream(&records[..6]), &metadata()).is_err());
        records.push(channel("FloatChannel", 1, "AnalogChannel1", [7; 16], &[1, 0]));
        assert!(read(Path::new("a.tak"), 9, &nodes, &stream(&records), &metadata()).is_err());
    }

    #[test]
    fn marker_quality_of_a_rigid_body_does_not_hide_the_devices() {
        let quality = channel("Float32Channel", 32, "MarkerQuality", [3; 16], &[0, 1]);
        let analog = channel("Float16Channel", 16, "AnalogChannel0", [1; 16], &[0, 1]);
        let with = stream(&[quality.clone(), analog.clone(), quality.clone()]);
        assert_eq!(*without_marker_quality(&with), stream(std::slice::from_ref(&analog)));
        let nodes = node(BOX, [1; 16], &[("DeviceNode_DeviceType", "1")], &names(10, &[("ai0", "V")]));
        assert_eq!(read(Path::new("a.tak"), 9, &nodes, &with, &metadata()).unwrap().devices.len(), 1);
        // Cut short, or of another use: left for the reader to refuse.
        for other in [with[..with.len() - 1].to_vec(), stream(&[channel("Float32Channel", 32, "AnalogChannel0", [1; 16], &[0])])] {
            assert_eq!(*without_marker_quality(&other), other);
            assert!(read(Path::new("a.tak"), 9, &nodes, &other, &metadata()).is_err());
        }
    }

    #[test]
    fn a_rigid_body_gives_its_name_to_its_markers() {
        let body = node(b"RigidBody", [8; 16], &[("NodeName", "Bag")], &[]);
        assert_eq!(node_name(&body, 2 + "RigidBody".len()), Some(([8; 16], "Bag".to_owned())));
        for tak in [sample_tak_for_definitions(), sample_tak_with_devices()] {
            let path = crate::test_support::TempDir::new("c3d_read");
            std::fs::write(path.join("a.tak"), tak).unwrap();
            let mut take = crate::c3d::Source::read(&path.join("a.tak")).unwrap().take;
            assert!(!assets(&body, &take).contains_key(&[8; 16]), "looked up only for a marker that needs it");
            take.trajectories[0].parent_uid = Some([8; 16]);
            assert_eq!(assets(&body, &take)[&[8; 16]], "Bag");
        }
    }
}
