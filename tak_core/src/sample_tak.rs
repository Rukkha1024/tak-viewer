//! A small TAK built in memory (compound file, 512-byte sectors, 64-byte mini sectors) for
//! tests of this crate and of the viewer (`tak_viewer` tests turn it into a `.takm`). Not used
//! by the programs.

use crate::tak::channels::{CHANNELS_HEADER, TRANSLATION};
use crate::tak::container::{END, FREE, MAGIC as CFB_MAGIC};
use crate::tak::nodes::{MARKER_MIDDLE, MARKER_PREFIX};
use crate::tak::Uid;

fn chain(data: &[u8], unit: usize, sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>) -> u32 {
    if data.is_empty() {
        return END;
    }
    let first = sectors.len() as u32;
    let n = data.len().div_ceil(unit);
    for k in 0..n {
        let mut s = data[k * unit..((k + 1) * unit).min(data.len())].to_vec();
        s.resize(unit, 0);
        sectors.push(s);
        fat.push(if k + 1 < n { first + k as u32 + 1 } else { END });
    }
    first
}

fn words(w: &[u32], unit: usize) -> Vec<u8> {
    let mut b: Vec<u8> = w.iter().flat_map(|x| x.to_le_bytes()).collect();
    b.resize(b.len().div_ceil(unit).max(1) * unit, 0xff);
    b
}

/// Compound file holding `streams` (`Folder/Name` paths), siblings in the given order.
pub(crate) fn cfb(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    const SS: usize = 512;
    struct E {
        name: String,
        kind: u8,
        kids: Vec<usize>,
        data: Option<usize>,
        start: u32,
        size: u64,
    }
    let mut ents = vec![E { name: "Root Entry".into(), kind: 5, kids: vec![], data: None, start: END, size: 0 }];
    for (k, (path, _)) in streams.iter().enumerate() {
        let parts: Vec<&str> = path.split('/').collect();
        let mut parent = 0;
        for (j, part) in parts.iter().enumerate() {
            let last = j + 1 == parts.len();
            let found = ents[parent].kids.iter().copied().find(|&i| ents[i].name == *part);
            let i = found.unwrap_or_else(|| {
                ents.push(E { name: part.to_string(), kind: if last { 2 } else { 1 }, kids: vec![], data: None, start: END, size: 0 });
                let i = ents.len() - 1;
                ents[parent].kids.push(i);
                i
            });
            if last {
                ents[i].data = Some(k);
            }
            parent = i;
        }
    }
    let (mut sectors, mut fat) = (Vec::new(), Vec::new());
    let (mut mini, mut minifat) = (Vec::<u8>::new(), Vec::<u32>::new());
    for e in ents.iter_mut() {
        let Some(k) = e.data else { continue };
        let d = &streams[k].1;
        e.size = d.len() as u64;
        if d.len() >= 4096 {
            e.start = chain(d, SS, &mut sectors, &mut fat);
        } else if !d.is_empty() {
            let mut ms = Vec::new();
            e.start = chain(d, 64, &mut ms, &mut minifat);
            let base = (mini.len() / 64) as u32;
            for w in minifat.iter_mut().skip(base as usize) {
                if *w != END {
                    *w += base;
                }
            }
            e.start += base;
            mini.extend(ms.concat());
        }
    }
    ents[0].start = chain(&mini, SS, &mut sectors, &mut fat);
    ents[0].size = mini.len() as u64;
    let minifat_bytes = words(&minifat, SS);
    let n_minifat = if minifat.is_empty() { 0 } else { minifat_bytes.len() / SS };
    let minifat_start = if minifat.is_empty() { END } else { chain(&minifat_bytes, SS, &mut sectors, &mut fat) };
    let mut dir = Vec::new();
    for (i, e) in ents.iter().enumerate() {
        let mut b = [0u8; 128];
        let units: Vec<u16> = e.name.encode_utf16().collect();
        for (j, u) in units.iter().enumerate() {
            b[j * 2..j * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        b[64..66].copy_from_slice(&(((units.len() + 1) * 2) as u16).to_le_bytes());
        b[66] = e.kind;
        b[67] = 1;
        let parent_kids = ents.iter().find(|p| p.kids.contains(&i)).map(|p| p.kids.clone()).unwrap_or_default();
        let pos = parent_kids.iter().position(|&x| x == i);
        let right = pos.and_then(|p| parent_kids.get(p + 1)).map_or(FREE, |&x| x as u32);
        b[68..72].copy_from_slice(&FREE.to_le_bytes());
        b[72..76].copy_from_slice(&right.to_le_bytes());
        b[76..80].copy_from_slice(&e.kids.first().map_or(FREE, |&x| x as u32).to_le_bytes());
        b[116..120].copy_from_slice(&e.start.to_le_bytes());
        b[120..128].copy_from_slice(&e.size.to_le_bytes());
        dir.extend(b);
    }
    while dir.len() % SS != 0 {
        let mut b = [0u8; 128];
        b[68..80].copy_from_slice(&[0xff; 12]);
        dir.extend(b);
    }
    let dir_start = chain(&dir, SS, &mut sectors, &mut fat);
    let mut nfat = 1;
    while sectors.len() + nfat > nfat * 128 {
        nfat += 1;
    }
    let fat_first = sectors.len() as u32;
    fat.extend(std::iter::repeat_n(0xFFFF_FFFD, nfat));
    let fat_bytes = words(&fat, SS);
    assert_eq!(fat_bytes.len(), nfat * SS);
    let mut h = vec![0u8; SS];
    h[..8].copy_from_slice(&CFB_MAGIC);
    h[24..26].copy_from_slice(&0x3eu16.to_le_bytes());
    h[26..28].copy_from_slice(&3u16.to_le_bytes());
    h[28..30].copy_from_slice(&0xfffeu16.to_le_bytes());
    h[30..32].copy_from_slice(&9u16.to_le_bytes());
    h[32..34].copy_from_slice(&6u16.to_le_bytes());
    h[44..48].copy_from_slice(&(nfat as u32).to_le_bytes());
    h[48..52].copy_from_slice(&dir_start.to_le_bytes());
    h[56..60].copy_from_slice(&4096u32.to_le_bytes());
    h[60..64].copy_from_slice(&minifat_start.to_le_bytes());
    h[64..68].copy_from_slice(&(n_minifat as u32).to_le_bytes());
    h[68..72].copy_from_slice(&END.to_le_bytes());
    for k in 0..109 {
        let v = if k < nfat { fat_first + k as u32 } else { FREE };
        h[76 + k * 4..80 + k * 4].copy_from_slice(&v.to_le_bytes());
    }
    let mut out = h;
    for s in sectors {
        out.extend(s);
    }
    out.extend(fat_bytes);
    out
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

pub(crate) fn marker_node(name: &str, uid: u8) -> Vec<u8> {
    let mut r = b"\x06\x00Marker".to_vec();
    let text = format!(r#"{{"properties":[{{"name":"NodeName","value":"{name}"}}]}}"#);
    r.extend((text.encode_utf16().count() as u16).to_le_bytes());
    r.extend(utf16(&text));
    r.extend(MARKER_PREFIX);
    r.extend([uid; 16]);
    r.extend(MARKER_MIDDLE);
    r.extend([0u8; 16]);
    r.extend(0u32.to_le_bytes());
    r
}

fn translation(uid: u8, frames: impl Iterator<Item = u32>) -> Vec<u8> {
    let samples: Vec<u32> = frames.collect();
    let mut r = TRANSLATION.to_vec();
    r.extend([uid; 16]);
    r.extend([0u8; 12]);
    r.extend((samples.len() as u32).to_le_bytes());
    for f in samples {
        r.extend(f.to_le_bytes());
        for k in 0..3 {
            r.extend((f as f32 * 0.001 + uid as f32 * 0.1 + k as f32).to_le_bytes());
        }
    }
    r
}

#[cfg(test)]
pub(crate) fn marker_records(frames: std::ops::Range<u32>) -> (Vec<u8>, Vec<u8>) {
    (marker_node("LKNE", 66), translation(66, frames))
}

fn analog(n: usize, frames: u32) -> Vec<u8> {
    let mut r = 12u16.to_le_bytes().to_vec();
    r.extend(b"FloatChannel");
    r.push(4);
    let name = format!("AnalogChannel{n}");
    r.extend((name.len() as u16).to_le_bytes());
    r.extend(utf16(&name));
    r.extend([9u8; 16]);
    r.extend([0u8; 4]);
    r.extend(frames.to_le_bytes());
    for f in 0..frames {
        r.extend(f.to_le_bytes());
        r.extend((f as f32 * 0.5 + n as f32).to_le_bytes());
    }
    r
}

/// Plate order A,B. Device order B,A. Only A is loaded.
#[cfg(any(test, feature = "test-support"))]
pub fn reversed_plate_take(missing_b: bool) -> Vec<u8> {
    use crate::biomech::cop::{COMPONENTS, KNOWN_POLARITY};
    let mut nodes = marker_node("M", 66);
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((if missing_b { 7u32 } else { 13u32 }).to_le_bytes());
    channels.extend(translation(66, 0..100));
    let text = |buf: &mut Vec<u8>, s: &str| {
        buf.extend((s.encode_utf16().count() as u16).to_le_bytes());
        buf.extend(utf16(s));
    };
    for (i, x) in [-0.4f32, 0.4].into_iter().enumerate() {
        let props = [
            ("NodeName", KNOWN_POLARITY[i]), ("DeviceNode_DeviceType", "2"),
            ("DeviceNode_Order", if i == 0 { "1" } else { "2" }),
            ("DeviceNode_ChannelCount", "6"), ("DeviceNode_Rate", "100"),
            ("DeviceNode_Multiple", "1"), ("DeviceNode_UseWorldOrigin", "true"),
            ("DeviceNode_ElectricalOriginOffset", "0,0,0"),
        ];
        let mut rows: Vec<_> = props.into_iter().map(|(name,value)| serde_json::json!({ "name":name, "value":value })).collect();
        for (k, (dx, z)) in [(-0.2,0.3),(-0.2,-0.3),(0.2,-0.3),(0.2,0.3)].into_iter().enumerate() {
            rows.push(serde_json::json!({"name":format!("DeviceNode_Corner {k}"), "value":format!("{},0,{z}", x+dx)}));
        }
        nodes.extend(b"\x0a\x00ForcePlate");
        text(&mut nodes, &format!("{{\n    \"properties\": {}}}", serde_json::to_string(&rows).unwrap()));
        nodes.extend(MARKER_PREFIX);
        nodes.extend([10 + i as u8; 16]);
        nodes.push(5);
        nodes.extend(1u32.to_le_bytes());
        nodes.extend(6u32.to_le_bytes());
        for (k, (label, unit)) in COMPONENTS.into_iter().enumerate() {
            nodes.extend((k as u32).to_le_bytes());
            text(&mut nodes, label);
            text(&mut nodes, unit);
            nodes.extend([0; 20]);
        }
    }
    for id in [11, 10] {
        if id == 11 && missing_b { continue; }
        for k in 0..6 {
            let mut record = analog(k, 100);
            let first = record.len() - 800;
            record[first - 24..first - 8].fill(id);
            let value = if id == 10 && k == 2 { 200.0f32 } else { 0.0 };
            for row in record[first..].chunks_exact_mut(8) {
                row[4..].copy_from_slice(&value.to_le_bytes());
            }
            channels.extend(record);
        }
    }
    cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", walk_meta(100))])
}

fn noise(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

/// A TAK with 3 markers (one with a gap), 2 analog channels, a camera record and the other
/// streams of a real TAK, in a real TAK's order.
pub fn sample_tak() -> Vec<u8> {
    sample_tak_frames(0, 50..60)
}

#[cfg(test)]
pub(crate) fn sample_tak_for_ssh_preview() -> Vec<u8> {
    sample_tak_frames(1, 2..4)
}

fn sample_tak_frames(first_sample: u32, short: std::ops::Range<u32>) -> Vec<u8> {
    let mut nodes = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
    for (name, uid) in [("LKNE", 1u8), ("RKNE", 2), ("Unl", 3)] {
        nodes.extend(marker_node(name, uid));
    }
    let mut meta = vec![0u8; 6];
    meta.extend(utf16(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>299</value></property>\
         <property><name>FrameRate</name><value>100</value></property></properties>",
    ));
    let recs = [
        analog(0, 300),
        analog(1, 300),
        translation(1, first_sample..300),
        translation(2, (first_sample..300).filter(|f| !(100..140).contains(f))),
        translation(3, short),
    ];
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((recs.len() as u32).to_le_bytes());
    for r in &recs {
        channels.extend(r);
    }
    cfb(&[
        ("Nodes.dat", nodes),
        ("DeviceData/Track 0.trk", noise(20_000, 7)),
        ("DeviceData/Track 1.trk", noise(132, 8)),
        ("Channels.dat", channels),
        ("MetaData.dat", meta),
        ("Calibration.dat", noise(1000, 9)),
    ])
}

pub(crate) fn definition_text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.encode_utf16().count() as u16).to_le_bytes());
    out.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
}

// Independent fixture encoder. Color identifies the original row after a move.
pub(crate) fn definition_group(rows: &[(&str, u8)]) -> Vec<u8> {
    definition_group_with_id(rows, 90)
}

fn definition_group_with_id(rows: &[(&str, u8)], parent: u8) -> Vec<u8> {
    named_definition_group("Set", rows, parent)
}

fn named_definition_group(group: &str, rows: &[(&str, u8)], parent: u8) -> Vec<u8> {
    let mut b = b"\x0a\x00LabelGroup".to_vec();
    definition_text(
        &mut b,
        &format!(r#"{{"properties":[{{"name":"NodeName","value":"{group}"}}]}}"#),
    );
    b.extend([0; 16]);
    b.push(8);
    b.extend([parent; 16]);
    b.extend([0; 4]);
    definition_text(&mut b, group);
    b.extend((rows.len() as u32).to_le_bytes());
    for (i, (name, _)) in rows.iter().enumerate() {
        definition_text(&mut b, name);
        b.extend((i as u32).to_le_bytes());
    }
    b.extend([1, 0, 0, 0, 0]);
    b.extend((rows.len() as u32).to_le_bytes());
    for (i, (_, color)) in rows.iter().enumerate() {
        b.extend([parent; 16]);
        b.extend((i as u32).to_le_bytes());
        b.extend((*color as f32 / 4.).to_le_bytes());
        b.extend([0; 8]);
    }
    b
}

pub fn sample_tak_for_definitions() -> Vec<u8> {
    let raw = crate::sample_tak::sample_tak_for_label_assignments();
    with_definitions(raw, &[("Empty", 1), ("A", 2), ("B", 3)])
}

/// Moving skeleton for pattern fill, free track for releases and a separate empty marker set.
pub fn sample_tak_for_edit_list() -> Vec<u8> {
    let raw = sample_full_body_tak(500, |name, frame| {
        let mut xyz = standing_marker(name, 0.0);
        xyz[0] += frame as f32 * 0.001;
        if name == "LSHO" && frame == 320 { xyz[1] += 0.02; }
        Some(xyz)
    });
    with_definitions(raw, &[("RMKN", 1), ("Spare1", 2), ("Spare2", 3)])
}

/// Label names are unique within each set. Two sets may both have a Heel.
pub fn sample_duplicate_labels() -> Vec<u8> {
    let mut groups = definition_group(&[("Empty", 1), ("Heel", 2)]);
    groups.extend(definition_group_with_id(&[("Empty", 1), ("Spare", 2), ("Heel", 3)], 91));
    label_tracks_in_sets(&[("Heel", 1, None), ("Heel", 2, None)], None, groups, 2, |uid| 89 + uid)
}

fn with_definitions(raw: Vec<u8>, rows: &[(&str, u8)]) -> Vec<u8> {
    with_named_definitions(raw, "Set", rows)
}

fn with_named_definitions(raw: Vec<u8>, group: &str, rows: &[(&str, u8)]) -> Vec<u8> {
    with_group_bytes(raw, named_definition_group(group, rows, 90), 1)
}

fn with_group_bytes(raw: Vec<u8>, groups: Vec<u8>, count: u8) -> Vec<u8> {
    let c = crate::tak::container::Container::parse(&raw).unwrap();
    let mut streams = Vec::new();
    for (name, entry) in c.streams().unwrap() {
        let mut bytes = c.read_stream(entry).unwrap();
        if name == "Nodes.dat" {
            bytes[1] += count;
            bytes.splice(5..5, groups.iter().copied());
        }
        streams.push((name, bytes));
    }
    cfb(
        &streams
            .iter()
            .map(|(n, b)| (n.as_str(), b.clone()))
            .collect::<Vec<_>>(),
    )
}

/// Two structurally labeled points with one gap in A and no preexisting Unlabeled donor.
pub fn sample_tak_for_label_assignments() -> Vec<u8> {
    sample_label_tracks(&[("A", 1, Some(6)), ("B", 2, Some(4))], None)
}

/// Both markers named. A is editable but its property list is not an ordinary template.
pub fn unusual_label_target() -> Vec<u8> {
    let mut bytes = sample_tak_for_label_assignments();
    let at = bytes.windows(8).position(|s| s == b"t\0r\0u\0e\0").unwrap();
    bytes[at..at + 8].copy_from_slice(b"T\0R\0U\0E\0");
    bytes
}

/// Six labels plus an Unlabeled point for stepping and collision tests.
pub fn sample_tak_for_label_walk() -> Vec<u8> {
    sample_label_tracks(
        &[
            ("A", 1, Some(6)),
            ("B", 2, Some(4)),
            ("C", 3, Some(8)),
            ("D", 4, None),
            ("E", 5, Some(5)),
            ("F", 6, None),
        ],
        Some(("Unlabeled 001", 7)),
    )
}

/// Left and right leg names, side by side in file order, each with its own fill percentage.
pub fn sample_tak_for_legs() -> Vec<u8> {
    sample_label_tracks(
        &[
            ("LKNE", 1, Some(3)),
            ("RKNE", 2, None),
            ("LTIB", 3, None),
            ("RTIB", 4, Some(4)),
            ("LANK", 5, Some(5)),
            ("RANK", 6, None),
        ],
        Some(("Unlabeled 001", 7)),
    )
}

fn sample_label_tracks(labels: &[(&str, u8, Option<u32>)], unlabeled: Option<(&str, u8)>) -> Vec<u8> {
    label_tracks_in_sets(labels, unlabeled, Vec::new(), 0, |_| 90)
}

fn label_tracks_in_sets(labels: &[(&str, u8, Option<u32>)], unlabeled: Option<(&str, u8)>,
                        groups: Vec<u8>, group_count: u32, parent: impl Fn(u8) -> u8) -> Vec<u8> {
    let count = (labels.len() + usize::from(unlabeled.is_some())) as u32;
    let mut nodes = vec![2];
    nodes.extend((count + group_count).to_le_bytes());
    nodes.extend(groups);
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend(count.to_le_bytes());
    for (name, uid, gap, labeled) in labels.iter().map(|&(name, uid, gap)| (name, uid, gap, true))
        .chain(unlabeled.map(|(name, uid)| (name, uid, None, false)))
    {
        let mut node = marker_node(name, uid);
        let words = u16::from_le_bytes([node[8], node[9]]) as usize;
        let property_end = 10 + 2 * words;
        let suffix = r#",{"name":"NodeVisible","value":"true"}]}"#;
        node.splice(property_end - 4..property_end, utf16(suffix));
        let updated_words = (words - 2 + suffix.encode_utf16().count()) as u16;
        node[8..10].copy_from_slice(&updated_words.to_le_bytes());
        let size = node.len();
        if labeled {
            node[size - 20..size - 4].fill(parent(uid));
            node[size - 4..].copy_from_slice(&i32::from(uid).to_le_bytes());
        }
        nodes.extend(node);
        channels.extend(translation(uid, (0..=12).filter(|&frame| Some(frame) != gap)));
    }
    let mut meta = vec![0; 6];
    meta.extend(utf16(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>12</value></property>\
         <property><name>FrameRate</name><value>100</value></property></properties>",
    ));
    cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", meta)])
}

/// Node of a Skeleton with its joints, constraints and no sticks.
pub(crate) fn skeleton_node(asset: &crate::tak::SkeletonAsset) -> Vec<u8> {
    use crate::tak::skeleton::{SKELETON_SIGNATURE, STICK_MARKER, STICK_TAIL_GAP};
    use std::collections::BTreeMap;

    fn push_text(nodes: &mut Vec<u8>, text: &str) {
        nodes.extend((text.encode_utf16().count() as u16).to_le_bytes());
        nodes.extend(utf16(text));
    }
    let mut out = Vec::new();
    let nodes = &mut out;
    let mut properties = vec![serde_json::json!({"name":"NodeName", "value":asset.name})];
    if let Some(name) = &asset.markerset_name {
        properties.push(serde_json::json!({"name":"SkeletonMarkersetName", "value":name}));
    }
    nodes.extend(SKELETON_SIGNATURE);
    push_text(
        nodes,
        &serde_json::json!({"properties": properties}).to_string(),
    );
    nodes.extend([0; 19]);
    nodes.extend(asset.uid);
    let model = asset.model.as_ref().unwrap();
    nodes.extend(b"SKL");
    nodes.extend(model.serialization_version.to_le_bytes());
    nodes.extend(model.template_code.to_le_bytes());
    push_text(nodes, &asset.name);
    nodes.extend(0u16.to_le_bytes());
    nodes.extend(1.7f32.to_le_bytes());
    nodes.extend(asset.uid);
    let mut joints: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for constraint in &model.constraints {
        joints
            .entry(constraint.joint_id)
            .or_default()
            .push(constraint);
    }
    nodes.extend((joints.len() as u32).to_le_bytes());
    for (joint, constraints) in joints {
        nodes.extend(1u32.to_le_bytes());
        nodes.extend(joint.to_le_bytes());
        nodes.extend([0; 24]);
        nodes.extend(u32::from(joint != 1).to_le_bytes());
        nodes.extend((constraints.len() as u32).to_le_bytes());
        nodes.extend([0; 8]);
        for constraint in constraints {
            nodes.extend(asset.uid);
            nodes.extend(constraint.slot_raw.to_le_bytes());
            push_text(nodes, &constraint.name);
            nodes.extend([0; 28]);
            nodes.push(1);
            nodes.extend([0; 16]);
        }
        nodes.extend(0u32.to_le_bytes());
    }
    let count = (model.constraints.len() as u32).to_le_bytes();
    nodes.extend(count);
    for point in &model.constraints {
        nodes.extend(asset.uid);
        nodes.extend(point.slot_raw.to_le_bytes());
    }
    nodes.extend([0; STICK_TAIL_GAP]);
    nodes.extend(STICK_MARKER);
    nodes.extend(0u32.to_le_bytes());
    nodes.extend(count);
    for point in &model.constraints {
        nodes.extend(asset.uid);
        nodes.extend(point.slot_raw.to_le_bytes());
        nodes.extend([0; 12]);
    }
    nodes.extend(b"ENDS");
    out
}

const FULL_BODY: Uid = [39; 16];
/// Left, up and front of each marker, in centimetres. The right side mirrors the left.
const STANDING: [(&str, [i16; 3]); 24] = [
    ("C7", [0, 148, -6]), ("T10", [0, 126, -10]), ("CLAV", [0, 142, 8]), ("STRN", [0, 126, 11]),
    ("LFHD", [8, 172, 10]), ("LBHD", [8, 172, -8]), ("LSHO", [18, 146, 0]), ("LUPA", [24, 132, 0]),
    ("LELB", [28, 116, -2]), ("LFRM", [30, 104, 2]), ("LWRA", [30, 92, 6]), ("LWRB", [34, 92, 2]),
    ("LFIN", [32, 84, 6]), ("LASI", [12, 100, 9]), ("LPSI", [5, 102, -9]), ("LTHI", [18, 76, 2]),
    ("LKNE", [14, 50, 1]), ("LTIB", [15, 30, 0]), ("LANK", [13, 9, 0]), ("LHEE", [9, 4, -6]),
    ("LTOE", [9, 4, 14]), ("RBAK", [-9, 128, -8]), ("LKNE inner", [5, 50, 1]), ("LANK inner", [6, 9, 0]),
];
/// Inner markers. A static has them, a walking take may.
const INNER: [&str; 4] = ["LKNE inner", "RKNE inner", "LANK inner", "RANK inner"];

/// Where a marker of a person standing at the origin is, in metres and file axes (Y up).
/// `heading`: degrees from file +Z towards +X that the person faces.
pub fn standing_marker(name: &str, heading: f32) -> [f32; 3] {
    let find = |name: &str| STANDING.iter().find(|(n, _)| *n == name).map(|(_, at)| at.map(|v| f32::from(v) * 0.01));
    let [left, up, front] = find(name)
        .or_else(|| find(&name.replacen('R', "L", 1)).map(|[left, up, front]| [-left, up, front]))
        .unwrap_or_else(|| panic!("no such marker: {name}"));
    let (sin, cos) = heading.to_radians().sin_cos();
    [left * cos + front * sin, up, front * cos - left * sin]
}

/// One person of the Conventional Full Body set at 100 Hz: a Skeleton, its 39 labeled tracks and
/// one free track, all in a layout every reader and edit accepts. `at` = place of a marker in a
/// frame, `None` = not seen.
pub fn sample_full_body_tak(frames: u32, at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Vec<u8> {
    full_body(frames, &[], at)
}

/// The same with the inner knee and ankle markers left on: `LKNE inner`, `RANK inner` and so on.
pub fn sample_full_body_tak_with_inner(frames: u32, at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Vec<u8> {
    full_body(frames, &INNER, at)
}

/// Layout 1 of a walking person. The TAK writer of the tests ends at 7 MB, so the frames come here.
pub fn long_takm(frames: u32) -> Vec<u8> {
    use crate::{comments, tak, takm};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let small = sample_full_body_tak(1, |name, _| Some(standing_marker(name, 0.)));
    let mut raw = Vec::new();
    takm::write(&mut raw, &small, "speed.tak", "test").unwrap();
    let logical = takm::v2_write::Logical::parse(&raw[..raw.len() - comments::header_line().len()]).unwrap();
    let mut x = 1u64;
    let mut streams = Vec::new();
    let mut body = vec![0; takm::HEADER_LEN as usize];
    for row in &logical.index.streams {
        let mut bytes = logical.stream(row).to_vec();
        if row.name == "Channels.dat" {
            let mut all = bytes[..10].to_vec();
            for track in tak::channels::iter_channel_inventory(&bytes).unwrap() {
                all.extend_from_slice(&bytes[track.start..track.data_start - 4]);
                all.extend_from_slice(&frames.to_le_bytes());
                let at: [f32; 3] = std::array::from_fn(|i| f32::from_le_bytes(bytes[track.data_start + 4 + i * 4..][..4].try_into().unwrap()));
                for frame in 0..frames {
                    all.extend_from_slice(&frame.to_le_bytes());
                    for v in at {
                        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
                        all.extend_from_slice(&(v + (frame as f32 / 90.).sin() / 9. + (x % 1000) as f32 / 1e6).to_le_bytes());
                    }
                }
            }
            bytes = all;
        }
        if row.name == "MetaData.dat" { bytes = walk_meta(frames); }
        streams.push(json!({"name": row.name, "index": row.index, "offset": body.len(), "size": bytes.len()}));
        body.extend_from_slice(&bytes);
    }
    let mut table = logical.table.clone();
    table["streams"] = streams.into();
    let (at, text) = (body.len() as u64, serde_json::to_vec(&table).unwrap());
    body.extend_from_slice(&text);
    let fixed = body.len() as u64;
    body[..8].copy_from_slice(&takm::MAGIC);
    body[8..12].copy_from_slice(&takm::LAYOUT.to_le_bytes());
    for (n, value) in [at, text.len() as u64, fixed].into_iter().enumerate() { body[16 + n * 8..24 + n * 8].copy_from_slice(&value.to_le_bytes()); }
    let seal = Sha256::digest(&body);
    body.extend_from_slice(&seal);
    body.extend_from_slice(comments::header_line().as_bytes());
    body
}

/// The same person standing still, with the inner knee and ankle markers as extra Skeleton markers.
pub fn sample_full_body_static() -> Vec<u8> {
    full_body(20, &INNER, |name, _| Some(standing_marker(name, 0.0)))
}

fn full_body(frames: u32, extra: &[&'static str], at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Vec<u8> {
    body_with_free(frames, extra, &["Unlabeled 001"], |name, frame| {
        if name == "Unlabeled 001" { Some([1.5, 0.5, 1.5]) } else { at(name, frame) }
    })
}

/// Disjoint elbow fragments, 340 + 10 frames. All coordinates synthetic.
pub fn sample_additional_tracks() -> Vec<u8> {
    sample_additional_sets(&["Additional"])
}

pub fn sample_additional_sets(names: &[&str]) -> Vec<u8> {
    let raw = body_with_free(1000, &[], &["Unlabeled 5009", "Unlabeled 5010"], |name, frame| match name {
        "Unlabeled 5009" => (frame < 340).then_some([0.33, 1.17, -0.02]),
        "Unlabeled 5010" => (340..350).contains(&frame).then_some([0.33, 1.17, -0.02]),
        _ => Some(standing_marker(name, 0.0)),
    });
    if names.is_empty() { return raw; }
    let mut groups = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let rows: &[(&str, u8)] = if i == 0 { &[("LMKN", 1), ("LMML", 2), ("RMKN", 3), ("RMML", 4)] }
            else { &[("LWRM", 1), ("RWRM", 2)] };
        groups.extend(named_definition_group(name, rows, 90 + i as u8));
    }
    with_group_bytes(raw, groups, names.len() as u8)
}

fn body_with_free(frames: u32, extra: &[&'static str], free: &[&'static str], at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Vec<u8> {
    use crate::tak::{Constraint, SkeletonAsset, SkeletonModel};
    let profile = &crate::biomech::profile::PROFILES[0];
    let asset = SkeletonAsset {
        uid: FULL_BODY,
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
    let count = (profile.slots.len() + extra.len() + free.len()) as u32;
    let mut nodes = vec![2];
    nodes.extend((count + 1).to_le_bytes());
    nodes.extend(skeleton_node(&asset));
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend(count.to_le_bytes());
    // Name, slot, and whether the Skeleton owns it. An owned marker without a slot is an extra one.
    let tracks = profile.slots.iter().map(|&(slot, _, role)| (role.spec().id, slot as u32, true))
        .chain(extra.iter().map(|&name| (name, 0, true)))
        .chain(free.iter().map(|&name| (name, 0, false)));
    for (index, (name, slot, owned)) in tracks.enumerate() {
        let uid = index as u8 + 100;
        let mut node = marker_node(name, uid);
        let end = node.len();
        if owned {
            node[end - 20..end - 4].copy_from_slice(&FULL_BODY);
            node[end - 4..].copy_from_slice(&slot.to_le_bytes());
        }
        nodes.extend(node);
        let samples: Vec<_> = (0..frames)
            .filter_map(|f| Some((f, at(name, f)?)))
            .collect();
        channels.extend(TRANSLATION);
        channels.extend([uid; 16]);
        channels.extend([0; 12]);
        channels.extend((samples.len() as u32).to_le_bytes());
        for (f, xyz) in samples {
            channels.extend(f.to_le_bytes());
            channels.extend(xyz.iter().flat_map(|v| v.to_le_bytes()));
        }
    }
    cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", walk_meta(frames))])
}

fn walk_meta(frames: u32) -> Vec<u8> {
    let mut meta = vec![0; 6];
    meta.extend(utf16(&format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>\
         <property><name>FrameRate</name><value>100</value></property></properties>",
        frames - 1
    )));
    meta
}

/// Deterministic synthetic recording with a force plate and an embedded skeleton.
/// This is fabricated test data, not a captured Motive compatibility reference.
pub fn sample_tak_with_devices() -> Vec<u8> {
    sample_tak_with_unlabeled_frames(50..60)
}

/// The device fixture with the unnamed track sampled in a caller-selected range.
pub fn sample_tak_with_unlabeled_frames(frames: std::ops::Range<u32>) -> Vec<u8> {
    sample_with_device_layout(false, frames, false)
}

/// Device records with a six-channel plate and a separate analog box for C3D tests.
pub fn sample_tak_with_export_plate() -> Vec<u8> {
    sample_with_device_layout(false, 50..60, true)
}

/// Same samples with the counted marker suffix required for creating trajectories.
#[cfg(test)]
pub(crate) fn sample_tak_with_verified_marker_suffix() -> Vec<u8> {
    sample_with_device_layout(true, 50..60, false)
}

fn sample_with_device_layout(verified_marker_suffix: bool, frames: std::ops::Range<u32>, export_plate: bool) -> Vec<u8> {
    let text = |out: &mut Vec<u8>, value: &str| {
        out.extend((value.encode_utf16().count() as u16).to_le_bytes());
        out.extend(utf16(value));
    };
    let asset = [4u8; 16];
    let mut nodes = if verified_marker_suffix { vec![2, 5, 0, 0, 0] } else { vec![1, 2, 3, 4, 5, 6, 7, 8] };
    let mut marker_nodes = Vec::new();
    for (name, uid) in [("LKNE", 1u8), ("RKNE", 2), ("Unl", 3)] {
        let mut marker = marker_node(name, uid);
        if uid < 3 {
            let n = marker.len();
            marker[n - 20..n - 4].copy_from_slice(&asset);
            marker[n - 4..].copy_from_slice(&(uid as u32).to_le_bytes());
        }
        marker_nodes.extend(marker);
    }
    if !verified_marker_suffix { nodes.append(&mut marker_nodes); }
    nodes.extend(b"\x08\x00Skeleton");
    text(
        &mut nodes,
        r#"{"properties":[{"name":"NodeName","value":"Synthetic skeleton"},{"name":"SkeletonMarkersetName","value":"Synthetic (2)"}]}"#,
    );
    nodes.extend([0; 19]);
    nodes.extend(asset);
    nodes.extend(b"SKL");
    nodes.extend(123u32.to_le_bytes());
    nodes.extend(2039u32.to_le_bytes());
    text(&mut nodes, "Synthetic skeleton");
    nodes.extend(0u16.to_le_bytes());
    nodes.extend(1.7f32.to_le_bytes());
    nodes.extend(asset);
    nodes.extend(2u32.to_le_bytes());
    for (slot, name) in [(1u32, "LKNE"), (2, "RKNE")] {
        nodes.extend(1u32.to_le_bytes());
        nodes.extend(slot.to_le_bytes());
        for v in [0.0f32, 0.5, 0.0, 0.0, 0.0, 0.0] {
            nodes.extend(v.to_le_bytes());
        }
        nodes.extend((slot - 1).to_le_bytes());
        nodes.extend(1u32.to_le_bytes());
        nodes.extend([0; 8]); // finite joint span
        nodes.extend(asset);
        nodes.extend(slot.to_le_bytes());
        text(&mut nodes, name);
        nodes.extend([0; 16]);
        for v in [0.1f32, 0.0, 0.0] {
            nodes.extend(v.to_le_bytes());
        }
        nodes.push(1);
        nodes.extend([0; 16]); // finite constraint extras
        nodes.extend(0u32.to_le_bytes()); // no secondary constraints
    }
    nodes.extend(2u32.to_le_bytes());
    for slot in [1u32, 2] {
        nodes.extend(asset);
        nodes.extend(slot.to_le_bytes());
    }
    nodes.extend([0; crate::tak::skeleton::STICK_TAIL_GAP]);
    nodes.extend(crate::tak::skeleton::STICK_MARKER);
    nodes.extend(1u32.to_le_bytes());
    for slot in [1u32, 2] {
        nodes.extend(asset);
        nodes.extend(slot.to_le_bytes());
    }
    for v in [0.2f32, 0.8, 0.4] {
        nodes.extend(v.to_le_bytes());
    }
    nodes.extend(2u32.to_le_bytes());
    for slot in [1u32, 2] {
        nodes.extend(asset);
        nodes.extend(slot.to_le_bytes());
        for v in [0.2f32, 0.8, 0.4] {
            nodes.extend(v.to_le_bytes());
        }
    }
    nodes.extend(b"ENDS");
    // Plate discovery uses the four-space JSON prefix from the recorded format.
    let start = nodes.len();
    nodes.extend(utf16("{\n    \"properties\": [\n"));
    nodes.extend(utf16(
        r#"{"name":"NodeName","value":"Synthetic plate"},
{"name":"DeviceNode_DeviceType","value":2},
{"name":"DeviceNode_Corner 0","value":"0,0,1"},
{"name":"DeviceNode_Corner 1","value":"1,0,1"},
{"name":"DeviceNode_Corner 2","value":"1,0,3"},
{"name":"DeviceNode_Corner 3","value":"0,0,3"}]}"#,
    ));
    if export_plate {
        let properties = nodes.split_off(start);
        nodes.extend(b"\x0a\x00ForcePlate");
        nodes.extend(((properties.len() / 2) as u16).to_le_bytes());
        nodes.extend(properties);
        nodes.extend(MARKER_PREFIX);
        nodes.extend([9; 16]);
    }
    nodes.append(&mut marker_nodes);
    let mut recs: Vec<Vec<u8>> = (0..6).map(|n| analog(n, 300)).collect();
    recs.extend([analog(0, 300), analog(1, 300)]);
    if export_plate {
        for record in &mut recs[6..] {
            let owner = 2 + b"FloatChannel".len() + 1 + 2 + 2 * "AnalogChannel0".len();
            record[owner..owner + 16].fill(10);
        }
    }
    recs.extend([
        translation(1, 0..300),
        translation(2, (0..300).filter(|f| !(100..140).contains(f))),
        translation(3, frames),
    ]);
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((recs.len() as u32).to_le_bytes());
    for r in recs {
        channels.extend(r);
    }
    let original = sample_tak();
    let container =
        crate::tak::container::Container::parse(&original).expect("synthetic container");
    let streams = container
        .read_named(&[
            "Nodes.dat",
            "DeviceData/Track 0.trk",
            "DeviceData/Track 1.trk",
            "Channels.dat",
            "MetaData.dat",
            "Calibration.dat",
        ])
        .expect("synthetic streams");
    let streams: Vec<(&str, Vec<u8>)> = streams
        .iter()
        .map(|(name, bytes)| {
            (
                name.as_str(),
                match name.as_str() {
                    "Nodes.dat" => nodes.clone(),
                    "Channels.dat" => channels.clone(),
                    _ => bytes.clone(),
                },
            )
        })
        .collect();
    cfb(&streams)
}

#[cfg(test)]
mod tests {
    /// The release tools keep these bytes in a file to try an exe that was built elsewhere.
    const KEPT: &str = "e00aa88433236e288389048a08906b4b3602dc1d97a661e9af8ed4dc10d43b52";

    #[test]
    fn recording_is_the_one_the_release_tools_keep() {
        use sha2::{Digest, Sha256};
        assert_eq!(format!("{:x}", Sha256::digest(super::sample_tak())), KEPT);
    }
}
