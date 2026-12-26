use super::*;
use crate::tak::{AnalogChannel, AnalogDevice, DeviceSampling, ForcePlate, SkeletonAsset};

const ASSET: Uid = [4; 16];

fn marker(uid: u8, name: &str, named: bool, samples: &[(u32, [f32; 3])]) -> Trajectory {
    Trajectory { uid: [uid; 16], name: name.into(), parent_uid: Some(if named { ASSET } else { [0; 16] }), slot_raw: None, slot: None,
        kind: if named { MarkerKind::Template } else { MarkerKind::Unlabeled }, asset_uid: named.then_some(ASSET),
        frames: samples.iter().map(|s| s.0).collect::<Vec<_>>().into(), xyz: samples.iter().map(|s| s.1).collect::<Vec<_>>().into(),
        raw16_sha256: String::new(), lenient_membership: false }
}

/// Two channels per device kind, two samples per frame, frames 10 to 12 with frame 11 missing.
fn device(order: u32, plate: bool, first: f32) -> (AnalogDevice, ExportDevice) {
    let names: &[(&str, &str)] = if plate { &[("Fx", "N"), ("Fy", "N"), ("Fz", "N"), ("Mx", "N m"), ("My", "N m"), ("Mz", "N m")] } else { &[("Dev1/ai0", "V")] };
    let channels = names.iter().enumerate().map(|(i, _)| AnalogChannel { name: format!("AnalogChannel{i}"), kind: "Float16".into(), dim: 4,
        frames: vec![10, 12].into(), values: (0..8).map(|k| first + i as f32 * 10.0 + k as f32).collect::<Vec<_>>().into() }).collect();
    (AnalogDevice { channels }, ExportDevice { uid: [order as u8 + 50; 16], order, sampling: Some(DeviceSampling { rate_hz: 200.0, samples_per_frame: 2 }),
        plate: plate.then(|| ForcePlate { name: "P".into(), corners: [[0.1, 0.0, 0.2], [0.5, 0.0, 0.2], [0.5, 0.0, 0.8], [0.1, 0.0, 0.8]] }),
        channels: names.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect() })
}

fn source(devices: Vec<(AnalogDevice, ExportDevice)>) -> Source {
    let (analog, devices): (Vec<_>, Vec<_>) = devices.into_iter().unzip();
    Source { devices, take: Take { path: "a.tak".into(), file_size: 0, metadata: vec![], frame_rate: 100.0, start_frame: 10, end_frame: 12,
        trajectories: vec![marker(1, "LASI", true, &[(10, [1.0, 2.0, 3.0]), (12, [4.0, 5.0, 6.0])]), marker(2, "Unlabeled_7", false, &[(11, [7.0, 8.0, 9.0])]), marker(3, "Never", true, &[])],
        assets: vec![SkeletonAsset { uid: ASSET, name: "Subject".into(), markerset_name: None, model: None, slot_comparison_model: None, sticks: vec![], marker_colors: vec![] }], label_groups: vec![], plates: vec![], analog,
        device_sampling: vec![], device_names: vec![], warnings: vec![] } }
}

/// Header words, then every parameter by GROUP.NAME, then the data as float32.
struct File { points: usize, analog: usize, first: u16, last: u16, data_start: usize, parameters: HashMap<String, (Vec<u8>, Vec<u8>)>, data: Vec<f32> }

fn read(bytes: &[u8]) -> File {
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    assert_eq!((bytes[0], bytes[1], bytes[515]), (2, 0x50, 84));
    let (mut at, mut groups, mut parameters) = (516, HashMap::new(), HashMap::new());
    while bytes[at] != 0 {
        let (n, id) = (bytes[at] as usize, bytes[at + 1] as i8);
        let name = String::from_utf8(bytes[at + 2..at + 2 + n].to_vec()).unwrap();
        let q = at + 2 + n;
        if id < 0 { groups.insert(-id, name); } else {
            let (size, rank) = (bytes[q + 2] as i8, bytes[q + 3] as usize);
            let dims = bytes[q + 4..q + 4 + rank].to_vec();
            let len = dims.iter().map(|&d| d as usize).product::<usize>() * size.unsigned_abs() as usize;
            parameters.insert(format!("{}.{name}", groups[&id]), (dims, bytes[q + 4 + rank..q + 4 + rank + len].to_vec()));
        }
        at = q + word(q) as usize;
    }
    let data_start = word(16) as usize;
    assert!(at < (data_start - 1) * 512);
    File { points: word(2) as usize, analog: word(4) as usize, first: word(6), last: word(8), data_start, parameters,
        data: bytes[(data_start - 1) * 512..].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect() }
}

fn export(source: &Source, options: &Options) -> File {
    let mut bytes = Vec::new();
    source.write(options, &mut bytes).unwrap();
    read(&bytes)
}

fn floats(raw: &[u8]) -> Vec<f32> { raw.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect() }

#[test]
fn points_axes_units_and_missing_samples() {
    let take = source(vec![]);
    let file = export(&take, &Options::default());
    assert_eq!((file.points, file.analog, file.first, file.last), (1, 0, 0, 2));
    assert_eq!(file.data, [-1.0, 3.0, 2.0, 0.0, 0.0, 0.0, 0.0, -1.0, -4.0, 6.0, 5.0, 0.0]);
    assert_eq!(file.parameters["POINT.UNITS"].1, b"m   ");
    assert!(!file.parameters.keys().any(|key| key.starts_with("ANALOG") || key.starts_with("FORCE")));
    let file = export(&take, &Options { units: Units::Millimeters, axes: VISUAL_3D, zero_based: false, ..Options::default() });
    assert_eq!((file.first, file.last, &file.data[..4]), (1, 3, &[1000.0, -3000.0, 2000.0, 0.0][..]));
    assert_eq!(file.parameters["POINT.UNITS"].1, b"mm  ");
}

#[test]
fn names_unlabeled_markers_and_the_frame_range() {
    let take = source(vec![]);
    let labels = |options: &Options| String::from_utf8(export(&take, options).parameters["POINT.LABELS"].1.clone()).unwrap().split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let all = Options { unlabeled: true, ..Options::default() };
    assert_eq!(labels(&all), ["LASI", "Unlabeled_7"], "a marker without samples is left out");
    assert_eq!(labels(&Options { rename_unlabeled: true, names: NameSyntax::AssetColonMarker, ..all.clone() }), ["Subject:LASI", "_0001"]);
    assert_eq!(labels(&Options { names: NameSyntax::AssetUnderscoreMarker, ..Options::default() }), ["Subject_LASI"]);
    let one = Options { frames: Some((11, 11)), ..all };
    assert_eq!(labels(&one), ["Unlabeled_7"]);
    assert_eq!((export(&take, &one).first, export(&take, &one).last), (0, 0));
    for frames in [(9, 12), (12, 10), (10, 13)] {
        assert!(take.write(&Options { frames: Some(frames), ..Options::default() }, &mut Vec::new()).is_err());
    }
}

#[test]
fn devices_come_before_plates_and_plates_turn_their_sign() {
    let take = source(vec![device(1, true, 100.0), device(1, false, 0.5)]);
    let file = export(&take, &Options::default());
    assert_eq!((file.points, file.analog), (1, 14));
    let labels = String::from_utf8(file.parameters["ANALOG.LABELS"].1.clone()).unwrap();
    assert_eq!(labels.split_whitespace().collect::<Vec<_>>(), ["Dev1/ai01", "Fx1", "Fy1", "Fz1", "Mx1", "My1", "Mz1"]);
    assert_eq!(file.parameters["ANALOG.UNITS"].1, b"V\0  N\0  N\0  N\0  N m N m N m ");
    assert_eq!(file.parameters["FORCE_PLATFORM.CHANNEL"], (vec![6, 1], [2u16, 3, 4, 5, 6, 7].iter().flat_map(|v| v.to_le_bytes()).collect()));
    assert_eq!(floats(&file.parameters["FORCE_PLATFORM.CORNERS"].1)[..3], [-0.1, 0.2, 0.0]);
    // Frame 10: two samples of all seven channels after the point.
    assert_eq!(file.data[4..18], [0.5, -100.0, -110.0, -120.0, -130.0, -140.0, -150.0, 1.5, -101.0, -111.0, -121.0, -131.0, -141.0, -151.0]);
    // Frame 11 has no analog record: zeros, as Motive writes them.
    assert!(file.data[22..36].iter().all(|&v| v == 0.0));
    let file = export(&take, &Options { units: Units::Millimeters, ..Options::default() });
    assert_eq!(&file.parameters["ANALOG.UNITS"].1[16..20], b"N mm");
    assert_eq!(file.data[4..9], [0.5, -100.0, -110.0, -120.0, -130_000.0], "forces stay in newtons");
}

#[test]
fn section_size_counts_the_label_tables() {
    let mut take = source(vec![device(1, true, 100.0), device(1, false, 0.5)]);
    assert_eq!(export(&take, &Options::default()).data_start, 1 + 1 + 3 + 3);
    take.take.trajectories = (0..39).map(|i| marker(i, &format!("M{i}"), true, &[(10, [0.0; 3])])).collect();
    assert_eq!(export(&take, &Options::default()).data_start, 3 + 1 + 3 + 3);
}

#[test]
fn saving_never_touches_a_take_or_an_existing_file() {
    let dir = crate::test_support::TempDir::new("c3d_save");
    let take = source(vec![]);
    let path = dir.join("a.c3d");
    assert_eq!(take.save(&Options::default(), &path, false).unwrap(), Report { frames: 3, markers: 1, analog_channels: 0, plates: 0 });
    let first = std::fs::read(&path).unwrap();
    assert!(take.save(&Options::default(), &path, false).is_err());
    take.save(&Options { units: Units::Millimeters, ..Options::default() }, &path, true).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), first);
    assert!(take.save(&Options { frames: Some((0, 1)), ..Options::default() }, &path, true).is_err());
    assert!(take.save(&Options::default(), &dir.join("a.takm"), true).is_err());
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 1, "no half file is left");
}
