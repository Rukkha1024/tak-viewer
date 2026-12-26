use super::*;
use crate::tak::{AnalogChannel, AnalogDevice, SkeletonAsset};

const ASSET: Uid = [4; 16];
const OTHER: Uid = [5; 16];

/// What Motive's own form starts with. Its three files in `checks/` were made so.
fn motive() -> Options { Options { unlabeled: false, axes: MOTION_BUILDER, names: NameSyntax::Marker, ..Options::default() } }

fn marker(uid: u8, name: &str, named: bool, samples: &[(u32, [f32; 3])]) -> Trajectory {
    Trajectory { uid: [uid; 16], name: name.into(), parent_uid: Some(if named { ASSET } else { [0; 16] }), slot_raw: None, slot: None,
        kind: if named { MarkerKind::Template } else { MarkerKind::Unlabeled }, asset_uid: named.then_some(ASSET),
        frames: samples.iter().map(|s| s.0).collect::<Vec<_>>().into(), xyz: samples.iter().map(|s| s.1).collect::<Vec<_>>().into(),
        raw16_sha256: String::new(), lenient_membership: false }
}

/// Two channels per device kind, two samples per frame, frames 10 to 12 with frame 11 missing.
fn device(order: u32, plate: bool, first: f32) -> (AnalogDevice, Device) {
    let names: &[(&str, &str)] = if plate { &[("Fx", "N"), ("Fy", "N"), ("Fz", "N"), ("Mx", "N m"), ("My", "N m"), ("Mz", "N m")] } else { &[("Dev1/ai0", "V")] };
    let channels = names.iter().enumerate().map(|(i, _)| AnalogChannel { name: format!("AnalogChannel{i}"), kind: "Float16".into(), dim: 4,
        frames: vec![10, 12].into(), values: (0..8).map(|k| first + i as f32 * 10.0 + k as f32).collect::<Vec<_>>().into() }).collect();
    (AnalogDevice { channels }, Device { order, rate_hz: 200.0, samples_per_frame: 2,
        corners: plate.then_some([[0.1, 0.0, 0.2], [0.5, 0.0, 0.2], [0.5, 0.0, 0.8], [0.1, 0.0, 0.8]]),
        channels: names.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect() })
}

fn asset(uid: Uid, name: &str) -> SkeletonAsset {
    SkeletonAsset { uid, name: name.into(), markerset_name: None, model: None, slot_comparison_model: None, sticks: vec![], marker_colors: vec![] }
}

fn source(devices: Vec<(AnalogDevice, Device)>) -> Source {
    let (analog, devices): (Vec<_>, Vec<_>) = devices.into_iter().unzip();
    Source { devices, assets: HashMap::from([(ASSET, "Subject".into())]), take: Take { path: "a.tak".into(), file_size: 0, metadata: vec![], frame_rate: 100.0, start_frame: 10, end_frame: 12,
        trajectories: vec![marker(1, "LASI", true, &[(10, [1.0, 2.0, 3.0]), (12, [4.0, 5.0, 6.0])]), marker(2, "Unlabeled_7", false, &[(11, [7.0, 8.0, 9.0])]), marker(3, "Never", true, &[])],
        assets: vec![asset(ASSET, "Subject")], label_groups: vec![], plates: vec![], analog,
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
    // A reader may stop at the size that the head of the section names.
    assert!(at < 512 + usize::from(bytes[514]) * 512, "{at} is behind {} blocks", bytes[514]);
    File { points: word(2) as usize, analog: word(4) as usize, first: word(6), last: word(8), data_start, parameters,
        data: bytes[(data_start - 1) * 512..].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect() }
}

fn export(source: &Source, options: &Options) -> File {
    let mut bytes = Vec::new();
    source.write(options, &mut bytes).unwrap();
    read(&bytes)
}

fn floats(raw: &[u8]) -> Vec<f32> { raw.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect() }
fn shorts(raw: &[u8]) -> Vec<u16> { raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect() }

/// All labels of a group, from LABELS, LABELS2, …
fn labels(file: &File, group: &str) -> Vec<String> {
    (0..).map_while(|k| file.parameters.get(&format!("{group}.{}", numbered("LABELS", k)))).flat_map(|(dims, raw)| {
        assert_eq!(raw.len(), usize::from(dims[0]) * usize::from(dims[1]));
        raw.chunks(dims[0].into()).map(|field| std::str::from_utf8(field).unwrap().trim_end().to_owned()).collect::<Vec<_>>()
    }).collect()
}

#[test]
fn points_axes_units_and_missing_samples() {
    let take = source(vec![]);
    let file = export(&take, &motive());
    assert_eq!((file.points, file.analog, file.first, file.last), (1, 0, 0, 2));
    assert_eq!(file.data, [-1.0, 3.0, 2.0, 0.0, 0.0, 0.0, 0.0, -1.0, -4.0, 6.0, 5.0, 0.0]);
    assert_eq!(file.parameters["POINT.UNITS"].1, b"m   ");
    assert!(!file.parameters.keys().any(|key| key.starts_with("ANALOG") || key.starts_with("FORCE") || key.starts_with("TRIAL") || key == "POINT.LONG_FRAMES"));
    let file = export(&take, &Options { units: Units::Millimeters, axes: VISUAL_3D, zero_based: false, ..motive() });
    assert_eq!((file.first, file.last, &file.data[..4]), (1, 3, &[1000.0, -3000.0, 2000.0, 0.0][..]));
    assert_eq!(file.parameters["POINT.UNITS"].1, b"mm  ");
}

#[test]
fn names_unlabeled_markers_and_the_frame_range() {
    let take = source(vec![]);
    let labels = |options: &Options| labels(&export(&take, options), "POINT");
    let all = Options { unlabeled: true, ..motive() };
    assert_eq!(labels(&all), ["LASI", "Unlabeled_7"], "a marker without samples is left out");
    assert_eq!(labels(&Options { rename_unlabeled: true, names: NameSyntax::AssetColonMarker, ..all.clone() }), ["Subject:LASI", "_0001"]);
    assert_eq!(labels(&Options { names: NameSyntax::AssetUnderscoreMarker, ..motive() }), ["Subject_LASI"]);
    let one = Options { frames: Some((11, 11)), ..all };
    assert_eq!(labels(&one), ["Unlabeled_7"]);
    assert_eq!((export(&take, &one).first, export(&take, &one).last), (0, 0));
    for frames in [(9, 12), (12, 10), (10, 13)] {
        assert!(take.write(&Options { frames: Some(frames), ..Options::default() }, &mut Vec::new()).is_err());
    }
}

#[test]
fn the_standard_has_every_marker_visual3d_axes_and_no_two_equal_names() {
    let mut take = source(vec![]);
    let at = [(10, [1.0, 2.0, 3.0])];
    let second = |uid, name: &str, parent| Trajectory { parent_uid: Some(parent), ..marker(uid, name, true, &at) };
    take.assets.insert(OTHER, "Bag".into());
    take.take.trajectories.extend([second(4, "LASI", OTHER), second(5, "C7", OTHER), second(6, "C7", OTHER), second(7, "T10", OTHER), second(8, "T10", [9; 16])]);
    let file = export(&take, &Options::default());
    // LASI of both assets is told apart, C7 twice in one asset is numbered, T10 of an asset without a name keeps its own.
    assert_eq!(labels(&file, "POINT"), ["Subject_LASI", "Unlabeled_7", "Bag_LASI", "Bag_C7", "Bag_C7_2", "Bag_T10", "T10"]);
    assert_eq!(file.data[..4], [1.0, -3.0, 2.0, 0.0]);
    assert_eq!((file.first, file.parameters["POINT.UNITS"].1.as_slice()), (0, &b"m   "[..]));
    // Only what is in the file counts: without the second LASI the name stands alone.
    assert_eq!(labels(&export(&take, &Options { frames: Some((12, 12)), ..Options::default() }), "POINT"), ["LASI"]);
}

#[test]
fn devices_come_before_plates_and_plates_turn_their_sign() {
    let take = source(vec![device(1, true, 100.0), device(1, false, 0.5)]);
    let file = export(&take, &motive());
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
    let file = export(&take, &Options { units: Units::Millimeters, ..motive() });
    assert_eq!(&file.parameters["ANALOG.UNITS"].1[16..20], b"N mm");
    assert_eq!(file.data[4..9], [0.5, -100.0, -110.0, -120.0, -130_000.0], "forces stay in newtons");
}

#[test]
fn section_size_counts_the_label_tables() {
    let mut take = source(vec![device(1, true, 100.0), device(1, false, 0.5)]);
    assert_eq!(export(&take, &Options::default()).data_start, 1 + 1 + 3 + 3);
    let many = |n: u8| (0..n).map(|i| marker(i, &format!("M{i}"), true, &[(10, [0.0; 3])])).collect::<Vec<_>>();
    take.take.trajectories = many(39);
    assert_eq!(export(&take, &Options::default()).data_start, 3 + 1 + 3 + 3);
    // Markers, plates and other channels of Motive's own files, and the size they name.
    for (markers, plates, others, size) in [(39, 0, 0, 6), (39, 0, 16, 7), (39, 0, 17, 7), (39, 1, 16, 8), (39, 1, 17, 8), (16, 2, 0, 5), (39, 2, 16, 8), (45, 3, 16, 9), (52, 3, 16, 10)] {
        let mut devices: Vec<_> = (1..=plates).map(|i| device(i, true, 1.0)).collect();
        devices.extend((1..=others).map(|i| device(i, false, 1.0)));
        let mut take = source(devices);
        take.take.trajectories = many(markers);
        assert_eq!(export(&take, &motive()).data_start, size + 3, "{markers} markers, {plates} plates, {others} channels");
    }
}

#[test]
fn a_recording_longer_than_the_header_can_count() {
    for (frames, zero_based) in [(65_534, true), (65_534, false), (65_535, true), (65_536, true), (70_000, false)] {
        let mut take = source(vec![device(1, false, 0.5)]);
        let last = 9 + frames as u32;
        take.take.end_frame = last.into();
        take.take.trajectories = vec![marker(1, "LASI", true, &[(10, [1.0, 2.0, 3.0]), (last, [4.0, 5.0, 6.0])])];
        let mut bytes = Vec::new();
        let options = Options { zero_based, ..Options::default() };
        assert_eq!(take.write(&options, &mut bytes).unwrap().frames, frames);
        let file = read(&bytes);
        let counted = frames.min(65_535);
        assert_eq!(shorts(&file.parameters["POINT.FRAMES"].1), [counted as u16]);
        assert_eq!(usize::from(file.last) - usize::from(file.first) + 1, counted, "a header that says 65,535 is read to the end of the file");
        assert_eq!(file.data.len(), frames * 6);
        assert_eq!(file.data[(frames - 1) * 6..][..4], [4.0, -6.0, 5.0, 0.0]);
        if frames < 65_535 {
            assert_eq!(file.first, u16::from(!zero_based));
            assert!(!file.parameters.contains_key("POINT.LONG_FRAMES") && !file.parameters.keys().any(|key| key.starts_with("TRIAL")));
        } else {
            assert_eq!(floats(&file.parameters["POINT.LONG_FRAMES"].1), [frames as f32]);
            let field = |name: &str| { let words = shorts(&file.parameters[name].1); usize::from(words[0]) + usize::from(words[1]) * 65_536 };
            assert_eq!((file.first, field("TRIAL.ACTUAL_START_FIELD"), field("TRIAL.ACTUAL_END_FIELD")), (1, 1, frames));
        }
    }
}

#[test]
fn more_markers_and_channels_than_one_list_holds() {
    let mut take = source(vec![]);
    let many = |n: usize| (0..n).map(|i| Trajectory { name: format!("Unlabeled_{i}"), ..marker(1, "", false, &[(10, [i as f32, 0.0, 0.0])]) }).collect::<Vec<_>>();
    // The last count has no room for a label of every marker.
    for (count, kept, first) in [(255, 255, "Unlabeled_0"), (600, 600, "Unlabeled_0"), (6_000, 6_000, "Unlabeled_0"), (20_000, 20_000, "_0001"), (40_000, 21_000, "_0001")] {
        take.take.trajectories = many(count);
        let file = export(&take, &Options::default());
        let labels = labels(&file, "POINT");
        assert_eq!((file.points, labels[0].as_str(), shorts(&file.parameters["POINT.USED"].1)), (count, first, vec![count as u16]));
        assert!(labels.len() == count || (kept..count).contains(&labels.len()), "{count}: {}", labels.len());
        assert_eq!(labels.iter().collect::<HashSet<_>>().len(), labels.len(), "{count}");
        assert_eq!(file.data[(count - 1) * 4], (count - 1) as f32);
        assert_eq!(file.parameters.contains_key("POINT.LABELS2"), count > 255);
    }
    take.take.trajectories = many(65_536);
    assert!(take.write(&Options::default(), &mut Vec::new()).unwrap_err().0.contains("65,535"));

    let (mut analog, mut box300) = device(1, false, 0.5);
    analog.channels = vec![analog.channels[0].clone(); 300];
    box300.channels = (0..300).map(|i| (format!("ch{i}_"), "V".into())).collect();
    let mut plates: Vec<_> = (1..=2).map(|i| device(i, true, 100.0)).collect();
    plates.push((analog, box300));
    let file = export(&source(plates), &Options::default());
    assert_eq!(file.analog, 312 * 2);
    for (name, bytes) in [("LABELS", 30), ("SCALE", 4), ("OFFSET", 2), ("GAIN", 2), ("UNITS", 4)] {
        assert_eq!(file.parameters[&format!("ANALOG.{name}")].1.len(), 255 * bytes, "{name}");
        assert_eq!(file.parameters[&format!("ANALOG.{name}2")].1.len(), 57 * bytes, "{name}");
    }
    assert_eq!((labels(&file, "ANALOG")[299].as_str(), labels(&file, "ANALOG")[311].as_str()), ("ch299_1", "Mz2"));
    assert_eq!(shorts(&file.parameters["FORCE_PLATFORM.CHANNEL"].1), (301..=312).collect::<Vec<_>>());
}

#[test]
fn no_marker_in_the_range_still_gives_the_devices() {
    let mut take = source(vec![device(1, true, 100.0)]);
    let nothing = Options { frames: Some((11, 11)), ..motive() };
    for (options, devices) in [(nothing.clone(), true), (Options { frames: None, ..nothing }, false)] {
        if !devices { take = source(vec![]); take.take.trajectories.clear(); }
        let mut bytes = Vec::new();
        let report = take.write(&options, &mut bytes).unwrap();
        let file = read(&bytes);
        assert_eq!((report.markers, file.points, labels(&file, "POINT").len()), (0, 0, 0));
        assert_eq!(file.parameters["POINT.LABELS"].0, [30, 0]);
        assert_eq!((file.analog, file.data.len()), if devices { (12, 12) } else { (0, 0) });
    }
}

#[test]
fn long_names_stay_whole_or_are_cut_between_characters() {
    let mut take = source(vec![]);
    let long = |end: &str| "무릎".repeat(60) + end;
    take.take.trajectories = [long("안쪽"), long("바깥쪽"), "가운데 손가락 끝마디 뼈".into()].iter().map(|name| marker(1, name, true, &[(10, [0.0; 3])])).collect();
    take.take.assets = vec![asset(ASSET, &long("하나")), asset(OTHER, &long("둘"))];
    let file = export(&take, &Options::default());
    let names = labels(&file, "POINT");
    assert_eq!(file.parameters["POINT.LABELS"].0, [255, 3]);
    assert!(names[0] != names[1] && names[0].starts_with("무릎무릎") && names[1].ends_with("_2"), "{names:?}");
    assert_eq!(names[2], "가운데 손가락 끝마디 뼈");
    let (dims, subjects) = &file.parameters["SUBJECTS.NAMES"];
    assert_eq!(dims, &[255, 2]);
    assert_ne!(std::str::from_utf8(&subjects[..255]).unwrap(), std::str::from_utf8(&subjects[255..]).unwrap());
    take.take.trajectories.truncate(1);
    take.take.trajectories[0].name = "a_name_of_forty_one_letters_is_not_cut_ok".into();
    assert_eq!(labels(&export(&take, &Options::default()), "POINT"), ["a_name_of_forty_one_letters_is_not_cut_ok"]);
}

#[test]
fn an_unlabeled_marker_has_no_blank_in_its_name() {
    let mut take = source(vec![]);
    take.take.trajectories = [("Big toe", true), ("Unlabeled 5034", false), ("Active 256", false)].into_iter().zip(1..)
        .map(|((name, labeled), uid)| marker(uid, name, labeled, &[(10, [1.0; 3])])).collect();
    for names in [NameSyntax::Unique, NameSyntax::Marker] {
        assert_eq!(labels(&export(&take, &Options { names, ..Options::default() }), "POINT"), ["Big toe", "Unlabeled_5034", "Active_256"], "{names:?}");
    }
}

#[test]
fn label_prefixes_are_filled_only_when_every_name_carries_its_asset() {
    let mut take = source(vec![]);
    take.take.assets = vec![asset(ASSET, "Walker_ABC"), asset(OTHER, "Bar")];
    // As in Motive's files: as wide as the names, which end in a blank.
    for (names, prefixes) in [
        (NameSyntax::AssetUnderscoreMarker, "Walker_ABC_Bar_       "),
        (NameSyntax::AssetColonMarker, "Walker_ABC:Bar:       "),
        (NameSyntax::Marker, "                      "),
        (NameSyntax::Unique, "                      "),
    ] {
        let file = export(&take, &Options { names, ..motive() });
        assert_eq!(file.parameters["SUBJECTS.NAMES"], (vec![11, 2], b"Walker_ABC Bar        ".to_vec()));
        assert_eq!(file.parameters["SUBJECTS.LABEL_PREFIXES"], (vec![11, 2], prefixes.as_bytes().to_vec()), "{names:?}");
    }
}

#[test]
fn a_plate_without_six_channels_and_an_unknown_sampling_are_written() {
    let (mut analog, mut plate) = device(1, true, 100.0);
    analog.channels.truncate(4);
    plate.channels.truncate(4);
    plate.samples_per_frame = 16;
    let file = export(&source(vec![(analog, plate)]), &Options::default());
    assert!(!file.parameters.contains_key("FORCE_PLATFORM.USED"), "a plate in the file has six channels");
    assert_eq!(floats(&file.parameters["ANALOG.RATE"].1), [1600.0], "the rate fits the samples of a frame");
    assert_eq!((file.analog, labels(&file, "ANALOG")), (4 * 16, ["Fx1", "Fy1", "Fz1", "Mx1"].map(str::to_owned).to_vec()));
}

#[test]
fn saving_never_touches_a_take_or_an_existing_file() {
    let dir = crate::test_support::TempDir::new("c3d_save");
    let take = source(vec![]);
    let (path, standard) = (dir.join("a.c3d"), Options::default());
    let made = Report { frames: 3, markers: 2, analog_channels: 0, plates: 0 };
    assert_eq!(take.save(&standard, &path, Taken::Refuse).unwrap(), (path.clone(), made));
    let first = std::fs::read(&path).unwrap();
    assert!(take.save(&standard, &path, Taken::Refuse).unwrap_err().0.contains("이미 있어요"));
    assert_eq!(std::fs::read(&path).unwrap(), first);
    take.save(&Options { units: Units::Millimeters, ..Options::default() }, &path, Taken::Replace).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), first);
    assert!(take.save(&Options { frames: Some((0, 1)), ..Options::default() }, &path, Taken::Replace).is_err());
    assert!(take.save(&standard, &dir.join("a.takm"), Taken::Replace).is_err());
    let missing = take.save(&standard, &dir.join("no folder/a.c3d"), Taken::Number).unwrap_err();
    assert!(missing.0.starts_with("저장할 폴더를 찾을 수 없어요."), "{missing}");
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 1, "no half file is left");
}

#[test]
fn a_taken_name_gets_a_number_also_when_many_programs_write_at_once() {
    let dir = crate::test_support::TempDir::new("c3d_number");
    let path = dir.join("walk.v2.c3d");
    std::fs::write(&path, b"mine").unwrap();
    assert_eq!(free_names(&dir, &["walk.v2.c3d".into(), "walk.v2.c3d".into(), "new.c3d".into(), "NEW.c3d".into()]), ["walk.v2 (1).c3d", "walk.v2 (2).c3d", "new.c3d", "NEW (1).c3d"]);
    let take = |n: usize| { let mut take = source(vec![]); take.take.trajectories.truncate(1); take.take.trajectories[0].name = format!("M{n}"); take };
    let mut made: Vec<_> = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..8).map(|n| { let (path, take) = (&path, &take); scope.spawn(move || (take(n).save(&Options::default(), path, Taken::Number).unwrap().0, n)) }).collect();
        jobs.into_iter().map(|job| job.join().unwrap()).collect()
    });
    for (path, n) in &made { assert_eq!(labels(&read(&std::fs::read(path).unwrap()), "POINT"), [format!("M{n}")], "nobody wrote over it"); }
    made.sort();
    let mut names: Vec<_> = (1..=8).map(|n| dir.join(format!("walk.v2 ({n}).c3d"))).collect();
    names.sort();
    assert_eq!(made.into_iter().map(|(path, _)| path).collect::<Vec<_>>(), names);
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 9, "no half file is left");
    // The longest name a disk takes still has room for the number.
    let long = dir.join("n".repeat(251) + ".c3d");
    std::fs::write(&long, b"mine").unwrap();
    assert_eq!(take(0).save(&Options::default(), &long, Taken::Number).unwrap().0, dir.join("n".repeat(247) + " (1).c3d"));
}

#[test]
fn settings_of_an_earlier_version_do_not_bring_back_the_old_standard() {
    // Saved by v0.111.0: its defaults, with units and scale chosen by the person.
    let old = r#"{"scale":2.0,"zero_based":false,"unlabeled":false,"rename_unlabeled":true,"units":"Millimeters","axes":[{"from":0,"negative":true},{"from":2,"negative":false},{"from":1,"negative":false}],"names":"Marker"}"#;
    let read = |text: &str| serde_json::from_str::<Options>(text).unwrap();
    let kept = Options { scale: 2.0, zero_based: false, units: Units::Millimeters, ..Options::default() };
    assert_eq!(read(old), kept, "v0.111.0 wrote its own first axes, which nobody chose");
    // Any other axes of v0.111.0 were chosen.
    let turned = old.replacen(r#""from":0,"negative":true"#, r#""from":0,"negative":false"#, 1);
    assert_eq!(read(&turned).axes, [axis(0, false), axis(2, false), axis(1, false)]);
    // Chosen now, MotionBuilder stays.
    for axes in [MOTION_BUILDER, VISUAL_3D] {
        let chosen = Options { axes, ..kept.clone() };
        assert_eq!(read(&serde_json::to_string(&chosen).unwrap()), chosen);
    }
    assert_eq!(read("{}"), Options::default());
    let saved = serde_json::to_string(&Options { unlabeled: false, rename_unlabeled: true, names: NameSyntax::Marker, ..Options::default() }).unwrap();
    assert_eq!(serde_json::from_str::<Options>(&saved).unwrap(), Options::default());
}
