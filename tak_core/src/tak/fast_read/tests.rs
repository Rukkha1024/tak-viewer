use super::*;
use crate::tak::channels::channel_dim;
use crate::tak::container::{utf16le_strict, END};

#[test]
fn parallel_reads_preserve_offsets_and_report_short_input() {
    // Read a stable small source file: this regression needs no writable fixture or
    // version-specific temporary-directory helper.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let bytes = std::fs::read(&path).unwrap();
    let file = File::open(&path).unwrap();
    let mut buffers = vec![[0u8; 16]; 16];
    let jobs = buffers.iter_mut().enumerate().map(|(i, out)| ((i * 3) as u64, out.as_mut_slice())).collect();
    read_parallel(&file, jobs).unwrap();
    for (i, actual) in buffers.iter().enumerate() {
        assert_eq!(actual.as_slice(), &bytes[i * 3..i * 3 + 16]);
    }
    let (mut valid, mut past_end) = ([0u8; 4], [0u8; 1]);
    assert!(read_parallel(&file, vec![(0, &mut valid), (bytes.len() as u64, &mut past_end)]).is_err());
    drop(file);
}

fn map(chain: Vec<u32>, len: u64) -> StreamMap {
    StreamMap { sector: 512, chain, len, flat: None }
}

#[test]
fn flat_pieces_are_one_run_cut_at_chunk_size() {
    let m = StreamMap { sector: 0, chain: Vec::new(), len: 3 * CHUNK as u64, flat: Some(1000) };
    assert_eq!(m.pieces(10, 20), vec![(1010, 10)]);
    assert_eq!(m.pieces(0, CHUNK as u64 + 5), vec![(1000, CHUNK), (1000 + CHUNK as u64, 5)]);
    assert!(m.pieces(7, 7).is_empty());
}

#[test]
fn pieces_merge_consecutive_sectors_and_split_elsewhere() {
    let m = map(vec![4, 5, 6, 9, 10], 5 * 512);
    // Sectors 4,5,6 are next to each other in the file; 9,10 too.
    assert_eq!(m.pieces(0, 5 * 512), vec![(5 * 512, 3 * 512), (10 * 512, 2 * 512)]);
    assert_eq!(m.pieces(100, 700), vec![(5 * 512 + 100, 600)]);
    assert_eq!(m.pieces(3 * 512 - 10, 3 * 512 + 10), vec![(8 * 512 - 10, 10), (10 * 512, 10)]);
}

#[test]
fn follow_stops_at_end_loop_and_bad_index() {
    assert_eq!(follow(&[1, END, 0], 0), vec![0, 1]);
    assert_eq!(follow(&[1, 0], 0), vec![0, 1]);
    assert_eq!(follow(&[5], 0), vec![0]);
    assert_eq!(follow(&[END], END), Vec::<u32>::new());
}

fn record(kind: &str, name: &str, dim: usize, samples: usize) -> Vec<u8> {
    let mut r = Vec::new();
    r.extend((kind.len() as u16).to_le_bytes());
    r.extend(kind.as_bytes());
    r.push(4);
    let units: Vec<u16> = name.encode_utf16().collect();
    r.extend((units.len() as u16).to_le_bytes());
    for u in units {
        r.extend(u.to_le_bytes());
    }
    r.extend([7u8; 16]);
    r.extend(vec![0u8; 4 * dim]);
    r.extend((samples as u32).to_le_bytes());
    for i in 0..samples {
        r.extend((i as u32).to_le_bytes());
        r.extend(vec![(i % 200) as u8; 4 * dim]);
    }
    r
}

#[test]
fn head_parses_record_and_asks_for_more_bytes() {
    let r = record("Vector3fChannel", "Translation", 3, 2);
    let Ok(header) = decode_header(&r) else { panic!("record not parsed") };
    let parsed = channel_record(0, header, &Default::default());
    assert_eq!(parsed.end, r.len() as u64);
    assert!(!parsed.analog);
    assert!(matches!(decode_header(&r[..5]), Err(HeaderError::Need(20, _))));
    let a = record("FloatChannel", "AnalogChannel3", 1, 1);
    let Ok(header) = decode_header(&a) else { panic!("analog record not parsed") };
    assert!(channel_record(0, header, &Default::default()).analog);
    assert!(matches!(decode_header(&record("NoSuchChannel", "x", 0, 0)), Err(HeaderError::Invalid(_))));
}

/// A file whose single stream is laid out over non-consecutive sectors, walked and read
/// back through the positional reader.
#[test]
fn walk_skips_analog_data_and_keeps_the_rest() {
    let mut stream = Vec::new();
    stream.extend_from_slice(&CHANNELS_HEADER);
    let recs = [
        record("FloatChannel", "Error", 1, 1),
        record("FloatChannel", "AnalogChannel0", 1, 300),
        record("FloatChannel", "AnalogChannel1", 1, 300),
        record("QuaternionChannel", "Rotation", 4, 0),
        record("Vector3fChannel", "Translation", 3, 5000),
        record("Vector3fChannel", "Translation", 3, 3),
    ];
    stream.extend((recs.len() as u32).to_le_bytes());
    for r in &recs {
        stream.extend(r);
    }
    // Sectors of the stream are stored in reverse order after one spare sector.
    let ss = 512usize;
    let n = stream.len().div_ceil(ss);
    let chain: Vec<u32> = (0..n as u32).rev().map(|i| i + 1).collect();
    let mut file_bytes = vec![0u8; (n + 2) * ss];
    for (k, &s) in chain.iter().enumerate() {
        let piece = &stream[k * ss..((k + 1) * ss).min(stream.len())];
        let off = (s as usize + 1) * ss;
        file_bytes[off..off + piece.len()].copy_from_slice(piece);
    }
    let _temp = crate::test_support::TempDir::new("tak_fast_read_test");
    let dir = _temp.join(format!("tak_fast_read_test_{}", std::process::id()));
    std::fs::write(&dir, &file_bytes).unwrap();
    let file = File::open(&dir).unwrap();
    let m = map(chain, stream.len() as u64);
    assert_eq!(m.read(&file, 0, stream.len() as u64).unwrap(), stream);
    let w = walk_channels(&file, &m, &std::collections::HashSet::new(), None).unwrap().expect("walked");
    let flags: Vec<bool> = w.records.iter().map(|r| r.analog).collect();
    assert_eq!(flags, [false, true, true, false, false, false]);
    for r in &w.records {
        let (a, b, analog) = (r.start, r.end, r.analog);
        let inside = w.kept.iter().any(|(o, v)| *o <= a && b <= *o + v.len() as u64);
        assert_eq!(inside, !analog, "record {a}..{b}");
        if let Some((o, v)) = w.kept.iter().find(|(o, v)| *o <= a && b <= *o + v.len() as u64) {
            assert_eq!(&v[(a - o) as usize..(b - o) as usize], &stream[a as usize..b as usize]);
        }
    }
    drop(file);
    let _ = std::fs::remove_file(&dir);
}
#[test]
fn recorded_device_name_is_metadata_only_and_never_changes_structural_kind() {
    let nodes=device_node([1;16],1,"NIDAQ USB-6351");
    let parsed=super::super::nodes::analog_device_nodes(&nodes).unwrap();
    assert_eq!(parsed[0].name.as_deref(),Some("NIDAQ USB-6351"));
    assert!(!parsed[0].forceplate);
}
fn device_node(uid: Uid, kind: u32, name: &str) -> Vec<u8> {
    device_node_with(uid, kind, name, &[])
}
fn device_node_with(uid: Uid, kind: u32, name: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let mut props = vec![
        serde_json::json!({"name":"NodeName", "value":name}),
        serde_json::json!({"name":"DeviceNode_DeviceType", "value":kind.to_string()}),
    ];
    if kind == 2 {
        for i in 0..4 {
            props.push(serde_json::json!({"name":format!("DeviceNode_Corner {i}"), "value":format!("{}, 0, {}", i % 2, i / 2)}));
        }
    }
    props.extend(more.iter().map(|(name, value)| serde_json::json!({"name":name, "value":value})));
    let text = format!("{{\n    \"properties\": {}\n}}", serde_json::to_string(&props).unwrap());
    let text = super::super::nodes::utf16(&text);
    let kind_name = if kind == 2 { "ForcePlate" } else { "class MoCapCore::cDeviceNode<float,16>" };
    let mut out = (kind_name.len() as u16).to_le_bytes().to_vec();
    out.extend(kind_name.as_bytes());
    out.extend(((text.len() / 2) as u16).to_le_bytes());
    out.extend(text);
    out.extend([0u8; 19]);
    out.extend(uid);
    out.extend([0u8; 33]);
    out
}

/// The full read and the quick read test device headers by different rules (`Numbering`,
/// `selective_layout_for_nodes`). Pins where they agree and what each says about a damaged file.
#[test]
fn quick_and_full_reads_describe_devices_alike_unless_headers_are_damaged() {
    let (plate, emg): (Uid, Uid) = ([1; 16], [2; 16]);
    let node = |uid, kind, name, count: &str, samples| device_node_with(uid, kind, name, &[
        ("DeviceNode_ChannelCount", count), ("DeviceNode_Rate", "1000"), ("DeviceNode_Multiple", samples)]);
    let channel = |uid, n: usize| with_uid(record("Float16Channel", &format!("AnalogChannel{n}"), 16, 2), uid);
    let (names, two) = (vec![Some("Plate"), Some("EMG")], vec![Some(10), Some(2)]);
    let sound = [(plate, 0), (plate, 1), (emg, 0), (emg, 1)];
    let reused = [(plate, 0), (plate, 1), (emg, 0), (emg, 1), (emg, 0), (emg, 1)];
    let three = vec![Some("Plate"), Some("EMG"), Some("EMG")];
    let skipped = [(plate, 0), (plate, 1), (emg, 0), (emg, 2)];
    // case, declared EMG channels, channels, full (names, samples per frame), quick (same), quick plate devices
    for (case, count, rows, full, quick, plates) in [
        ("sound", "2", &sound[..], (names.clone(), two.clone()), (names.clone(), two), Some(vec![0])),
        ("declared count differs", "3", &sound[..], (names.clone(), vec![Some(10), None]), (names.clone(), vec![None; 2]), None),
        ("device UID used twice", "2", &reused[..], (three.clone(), vec![]), (three, vec![None; 3]), None),
        ("channel number skipped", "2", &skipped[..], (names, vec![Some(10), None]), (vec![], vec![]), None),
    ] {
        let (marker_node, marker) = crate::sample_tak::marker_records(0..3);
        let nodes = [node(plate, 2, "Plate", "2", "10"), node(emg, 1, "EMG", count, "2"), marker_node].concat();
        let mut channels = CHANNELS_HEADER.to_vec();
        channels.extend((rows.len() as u32 + 2).to_le_bytes());
        // The quick read takes only a stream above the small-stream limit of 4,096 bytes.
        channels.extend(record("FloatChannel", "Padding", 1, 600));
        channels.extend(rows.iter().flat_map(|&(uid, n)| channel(uid, n)).chain(marker));
        let mut meta = vec![0; 6];
        meta.extend(super::super::nodes::utf16("<properties><property><name>StartFrame</name><value>0</value></property>\
            <property><name>EndFrame</name><value>9</value></property></properties>"));
        let temp = crate::test_support::TempDir::new("tak_device_readers");
        let path = temp.join("devices.tak");
        std::fs::write(&path, crate::sample_tak::cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", meta)])).unwrap();
        let described = |take: &Take| (
            take.device_names.clone(),
            take.device_sampling.iter().map(|s| s.map(|s| s.samples_per_frame)).collect::<Vec<_>>(),
        );
        let owned = |(names, samples): (Vec<Option<&str>>, Vec<Option<usize>>)| {
            (names.into_iter().map(|name| name.map(str::to_owned)).collect::<Vec<_>>(), samples)
        };
        let complete = super::super::read_take(&path).unwrap();
        assert_eq!(described(&complete), owned(full), "full read: {case}");
        let read = read_take_fast(&path, false).unwrap();
        assert_eq!(described(&read.take), owned(quick), "quick read: {case}");
        let job = read.analog.unwrap();
        assert_eq!(job.plate_devices().map(<[usize]>::to_vec), plates, "{case}");
        assert_same_analog(&complete.analog, &job.run().unwrap().0);
    }
}

#[test]
fn plate_reader_order_for_tak_and_both_takm_layouts() {
    use crate::view_data::ViewData;
    let dir = crate::test_support::TempDir::new("plate_reader");
    let tak = crate::sample_tak::reversed_plate_take(false);
    let mut legacy = vec![];
    crate::takm::write(&mut legacy, &tak, "pair.tak", "test").unwrap();
    let mut packed = vec![];
    crate::takm::write_v2_from_v1(&mut packed, &legacy).unwrap();
    let mut wrong = Vec::new();
    for (name, bytes) in [("pair.tak",tak), ("old.takm",legacy), ("new.takm",packed)] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let full = ViewData::build(crate::tak::read_take(&path).unwrap());
        let mut read = read_take_fast(&path, false).unwrap();
        let job = read.analog.unwrap();
        let map = job.plate_devices().map(<[usize]>::to_vec);
        read.take.analog = job.run().unwrap().0;
        let fast = ViewData::build_with_plate_devices(read.take, map);
        for (route, view) in [("full",full), ("fast",fast)] {
            let p = &view.plates;
            assert_eq!((p[0].number, p[1].number), (1,2));
            assert!(p[0].arrow(0,None,None).is_some() && p[1].arrow(0,None,None).is_none(), "{name} {route}");
            if p[0].fz[0] != 200.0 || p[1].fz[0] != 0.0 || view.devices[1].plate != Some(0) || view.devices[0].plate != Some(1) {
                wrong.push((name, route));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn plate_reader_missing_b_keeps_a() {
    let dir = crate::test_support::TempDir::new("plate_reader_missing");
    let path = dir.join("pair.tak");
    std::fs::write(&path, crate::sample_tak::reversed_plate_take(true)).unwrap();
    let mut read = read_take_fast(&path, false).unwrap();
    read.take.analog = read.analog.unwrap().run().unwrap().0;
    let view = crate::view_data::ViewData::build(read.take);
    assert!(view.plates[0].arrow(0,None,None).is_some());
    assert!(view.plates[1].arrow(0,None,None).is_none());
}

fn with_uid(mut bytes: Vec<u8>, uid: Uid) -> Vec<u8> {
    let kind = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
    let at = kind + 2;
    let chars = u16::from_le_bytes([bytes[at + 1], bytes[at + 2]]) as usize;
    let at = at + 3 + 2 * chars;
    bytes[at..at + 16].copy_from_slice(&uid);
    bytes
}

fn overlap(reads: &[(u64, u64)], ranges: &[(u64, u64)]) -> u64 {
    reads.iter().map(|&(a, b)| ranges.iter().map(|&(c, d)| b.min(d).saturating_sub(a.max(c))).sum::<u64>()).sum()
}

#[test]
fn exact_headers_and_proven_marker_ranges_never_read_analog_samples() {
    // EMG comes first and again after >64 KiB of marker bytes. Tiny analog records
    // catch both the former 4 KiB probe and the unexamined bulk-tail optimization.
    let recs = [
        with_uid(record("FloatChannel", "AnalogChannel0", 1, 1), [1; 16]),
        record("Vector3fChannel", "Translation", 3, 6000),
        with_uid(record("FloatChannel", "AnalogChannel0", 1, 2), [2; 16]),
        with_uid(record("FloatChannel", "AnalogChannel0", 1, 3), [3; 16]),
    ];
    let mut stream = CHANNELS_HEADER.to_vec();
    stream.extend((recs.len() as u32).to_le_bytes());
    for r in &recs {
        stream.extend(r);
    }
    let _temp = crate::test_support::TempDir::new("tak_selective_interleave");
    let path = _temp.join(format!("tak_selective_interleave_{}", std::process::id()));
    std::fs::write(&path, &stream).unwrap();
    let file = File::open(&path).unwrap();
    let trace = read_trace::start(&file);
    let map = StreamMap { sector: 0, chain: Vec::new(), len: stream.len() as u64, flat: Some(0) };
    let walked = walk_channels(&file, &map, &std::collections::HashSet::new(), None).unwrap().unwrap();
    let samples: Vec<_> = walked.records.iter().filter(|r| r.analog).map(|r| (r.data_start, r.end)).collect();
    assert_eq!(overlap(&trace.lock().unwrap(), &samples), 0);
    let (manifest, groups) = device_manifest(&walked.records).unwrap();
    // Names actively contradict types; plate is the middle analog device.
    let mut nodes = device_node([1; 16], 1, "Force Plate deceptive name");
    nodes.extend(device_node([2; 16], 2, "EMG deceptive name"));
    nodes.extend(device_node([3; 16], 1, "another ForcePlate"));
    let plates = selective_layout(&nodes, &walked.records, &groups).unwrap();
    assert_eq!(plates, [1]);
    let before = file_stamp::of(&file.metadata().unwrap());
    let job = AnalogJob {
        path: path.clone(),
        packed: None,
        before,
        grows: false,
        map,
        kept: walked.kept,
        analog: walked.records.iter().filter(|r| r.analog).map(|r| (r.start, r.end)).collect(),
        records: Arc::new(walked.records),
        manifest,
        device_records: Arc::new(groups),
        plate_devices: Some(plates),
        fallback: None,
        selected: None,
        indices: vec![0, 1, 2],
    };
    let (startup, lazy) = job.split();
    assert_eq!(startup.device_indices(), [1]);
    assert_eq!(lazy.as_ref().unwrap().device_indices(), [0, 2]);
    let (initial, warning) = startup.run().unwrap();
    assert!(warning.is_none());
    assert!(initial[0].channels[0].frames.is_empty());
    assert_eq!(initial[1].channels[0].frames.len(), 2);
    assert!(initial[2].channels[0].frames.is_empty());
    assert_eq!(overlap(&trace.lock().unwrap(), &[samples[0], samples[2]]), 0);
    trace.lock().unwrap().clear();
    let (loaded, warning) = lazy.unwrap().run().unwrap();
    assert!(warning.is_none());
    assert_eq!(loaded[0].channels[0].frames.len(), 1);
    assert!(loaded[1].channels[0].frames.is_empty());
    assert_eq!(loaded[2].channels[0].frames.len(), 3);
    assert_eq!(overlap(&trace.lock().unwrap(), &[samples[0], samples[2]]), 32);
    assert_eq!(overlap(&trace.lock().unwrap(), &[samples[1]]), 0);
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

fn assert_same_analog(a: &[AnalogDevice], b: &[AnalogDevice]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.channels.len(), b.channels.len());
        for (a, b) in a.channels.iter().zip(&b.channels) {
            assert_eq!((&a.name, &a.kind, a.dim, &a.frames), (&b.name, &b.kind, b.dim, &b.frames));
            assert_eq!(
                a.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                b.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
#[ignore = "needs TAK_SELECTIVE_TEST_FILE"]
fn real_tak_selective_read_and_unsplit_dump_match_full_reader() {
    for path in [crate::test_support::recording()] {
        let relative = path.display();
        let full = super::super::read_take(&path).unwrap();
        let read = read_take_fast(&path, true).unwrap();
        assert_eq!(read.take.device_sampling, full.device_sampling, "sampling descriptors must agree: {relative}");
        assert_eq!(read.take.device_names, full.device_names, "device names must agree: {relative}");
        for sampling in read.take.device_sampling.iter().flatten() {
            assert!((sampling.rate_hz - sampling.samples_per_frame as f64 * read.take.frame_rate).abs() <= sampling.rate_hz * 1e-6);
        }
        let job = read.analog.expect("reference must use marker-first path");
        assert!(job.fallback_reason().is_none(), "{relative}: {:?}", job.fallback_reason());
        let plate_map = job.plate_devices().unwrap().to_vec();
        let all = job.run().unwrap();
        assert!(all.1.is_none());
        assert_same_analog(&full.analog, &all.0);
        let mut complete = read.take;
        complete.analog = all.0;
        assert_eq!(crate::dump::to_json(&full), crate::dump::to_json(&complete), "dump parity: {relative}");
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let read = read_take_fast(&path, false).unwrap();
        let job = read.analog.unwrap();
        assert_eq!(read.take.analog.len(), full.analog.len());
        assert!(read
            .take
            .analog
            .iter()
            .flat_map(|d| &d.channels)
            .all(|c| c.frames.is_empty() && c.values.is_empty()));
        let nonplate_samples: Vec<(u64, u64)> = job
            .device_records
            .iter()
            .enumerate()
            .filter(|(di, _)| !plate_map.contains(di))
            .flat_map(|(_, rows)| rows.iter())
            .flat_map(|&ri| {
                let r = &job.records[ri];
                job.map.pieces(r.data_start, r.end).into_iter().map(|(off, n)| (off, off + n as u64))
            })
            .collect();
        let (startup, lazy) = job.split();
        let (mut initial, warning) = startup.run().unwrap();
        assert!(warning.is_none());
        assert_eq!(overlap(&trace.lock().unwrap(), &nonplate_samples), 0, "{relative}");
        let lazy = lazy.expect("reference has non-forceplate analog");
        let indices = lazy.device_indices().to_vec();
        let (mut loaded, warning) = lazy.run().unwrap();
        assert!(warning.is_none());
        for i in indices {
            initial[i] = std::mem::replace(&mut loaded[i], AnalogDevice { channels: vec![] });
        }
        assert_same_analog(&full.analog, &initial);
        read_trace::stop(&trace);
        eprintln!(
            "selective reference {relative}: {} devices, {} plates, 0 nonplate startup sample bytes",
            full.analog.len(),
            plate_map.len()
        );
    }
}

#[test]
fn structural_ambiguity_falls_back_without_guessing() {
    let r = Record {
        start: 0,
        end: 0,
        data_start: 0,
        analog: true,
        name: "AnalogChannel0".into(),
        kind: "FloatChannel".into(),
        uid: [1; 16],
        dim: 1,
    };
    let records = [r];
    let groups = vec![vec![0]];
    assert!(selective_layout(&[], &records, &groups).is_err());
    let mut duplicate = device_node([1; 16], 1, "a");
    duplicate.extend(device_node([1; 16], 1, "b"));
    assert!(selective_layout(&duplicate, &records, &groups).is_err());
    assert!(selective_layout(&device_node([1; 16], 9, "ForcePlate"), &records, &groups).is_err());
    assert!(selective_layout(&device_node([2; 16], 1, "a"), &records, &groups).is_err());
    let mut reused = records.to_vec();
    reused.push(reused[0].clone());
    assert!(selective_layout(&device_node([1; 16], 1, "a"), &reused, &[vec![0], vec![1]]).is_err());
}

fn test_job(path: &Path, map: StreamMap, nodes: &[u8], grows: bool) -> AnalogJob {
    let file = File::open(path).unwrap();
    let typed = super::super::nodes::analog_device_nodes(nodes).unwrap();
    let device_uids = typed.iter().map(|n| n.uid).collect();
    let walked = walk_channels(&file, &map, &device_uids, None).unwrap().unwrap();
    let (manifest, groups) = device_manifest(&walked.records).unwrap_or_default();
    let (plate_devices, fallback) = match selective_layout(nodes, &walked.records, &groups) {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e.0)),
    };
    let indices = (0..manifest.len()).collect();
    AnalogJob {
        path: path.to_path_buf(),
        packed: None,
        before: file_stamp::of(&file.metadata().unwrap()),
        grows,
        map,
        kept: walked.kept,
        analog: walked.records.iter().filter(|r| r.analog).map(|r| (r.start, r.end)).collect(),
        records: Arc::new(walked.records),
        manifest,
        device_records: Arc::new(groups),
        plate_devices,
        fallback,
        selected: None,
        indices,
    }
}

pub(crate) fn two_device_stream() -> Vec<u8> {
    let mut stream = CHANNELS_HEADER.to_vec();
    stream.extend(2u32.to_le_bytes());
    stream.extend(with_uid(record("FloatChannel", "AnalogChannel0", 1, 2), [1; 16]));
    stream.extend(with_uid(record("FloatChannel", "AnalogChannel0", 1, 3), [2; 16]));
    stream
}

fn refresh_channels(marker_samples: usize) -> Vec<u8> {
    let mut stream = CHANNELS_HEADER.to_vec();
    stream.extend(3u32.to_le_bytes());
    stream.extend(with_uid(record("FloatChannel", "AnalogChannel0", 1, 2), [1; 16]));
    stream.extend(with_uid(record("Vector3fChannel", "Translation", 3, marker_samples), [3; 16]));
    stream.extend(with_uid(record("FloatChannel", "AnalogChannel0", 1, 3), [2; 16]));
    stream
}

pub(crate) fn refresh_nodes() -> Vec<u8> {
    let mut nodes = device_node([1; 16], 2, "EMG misleading plate name");
    nodes.extend(device_node([2; 16], 1, "ForcePlate misleading device name"));
    nodes
}

/// A sealed stream-table fixture permits changes in stream order/size without reading
/// any original TAK. Its channel bytes use the production decoder's record format.
fn write_refresh_takm(path: &Path, streams: &[(&str, &[u8])]) -> crate::takm::Index {
    use sha2::{Digest, Sha256};
    let mut bytes = vec![0u8; crate::takm::HEADER_LEN as usize];
    let mut table_streams = Vec::new();
    for (index, (name, data)) in streams.iter().enumerate() {
        table_streams.push(serde_json::json!({"name":name, "index":index, "offset":bytes.len(), "size":data.len()}));
        bytes.extend_from_slice(data);
    }
    let table_at = bytes.len() as u64;
    let table = serde_json::to_vec(&serde_json::json!({
        "streams":table_streams, "dropped":[],
        "source":{"name":"fixture.tak", "size":0, "sha256":"0".repeat(64)},
        "made_by":"metadata refresh test", "made_at":"2026-11-16T00:00:00Z"
    })).unwrap();
    bytes.extend_from_slice(&table);
    let fixed = bytes.len() as u64;
    bytes[..8].copy_from_slice(&crate::takm::MAGIC);
    bytes[8..12].copy_from_slice(&crate::takm::LAYOUT.to_le_bytes());
    bytes[16..24].copy_from_slice(&table_at.to_le_bytes());
    bytes[24..32].copy_from_slice(&(table.len() as u64).to_le_bytes());
    bytes[32..40].copy_from_slice(&fixed.to_le_bytes());
    let seal = Sha256::digest(&bytes);
    bytes.extend_from_slice(&seal);
    std::fs::write(path, bytes).unwrap();
    crate::takm::read_index_path(path).unwrap()
}

fn refresh_sample_ranges(channels: &[u8], base: u64) -> Vec<(u64, u64)> {
    super::super::channels::iter_channel_inventory(channels).unwrap().iter()
        .map(|record| (base + record.data_start as u64, base + record.data_end as u64)).collect()
}

#[test]
fn post_save_metadata_refresh_skips_marker_plate_and_emg_sample_bytes() {
    use std::io::Write;
    let _temp = crate::test_support::TempDir::new("tak_refresh_metadata");
    let path = _temp.join(format!("tak_refresh_metadata_{}.takm", std::process::id()));
    let nodes = refresh_nodes();
    let channels = refresh_channels(6000);
    let index = write_refresh_takm(&path, &[("Nodes.dat", &nodes), ("Channels.dat", &channels)]);
    let samples = refresh_sample_ranges(&channels, index.unique("Channels.dat").unwrap().offset);
    let file = File::open(&path).unwrap();
    let trace = read_trace::start(&file);
    let lazy = deferred_job_after_save(&path).unwrap().unwrap();
    assert_eq!(lazy.device_indices(), [1]);
    assert!(lazy.fallback_reason().is_none());
    assert_eq!(overlap(&trace.lock().unwrap(), &samples), 0);
    assert!(trace.lock().unwrap().iter().map(|(start, end)| end - start).sum::<u64>() < 20_000);
    trace.lock().unwrap().clear();
    // Appended Comments do not invalidate the refreshed stream positions.
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"Comment tail\r\n").unwrap();
    let (loaded, warning) = lazy.run().unwrap();
    assert!(warning.is_none());
    assert!(loaded[0].channels[0].frames.is_empty());
    assert_eq!(loaded[1].channels[0].frames, [0, 1, 2]);
    assert_eq!(overlap(&trace.lock().unwrap(), &[samples[0], samples[1]]), 0);
    assert_eq!(overlap(&trace.lock().unwrap(), &[samples[2]]), 24);
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn post_save_refresh_rebuilds_stream_and_record_positions_after_takm_rewrite() {
    let _temp = crate::test_support::TempDir::new("tak_refresh_rewrite");
    let path = _temp.join(format!("tak_refresh_rewrite_{}.takm", std::process::id()));
    let nodes = refresh_nodes();
    let before = refresh_channels(1);
    write_refresh_takm(&path, &[("Nodes.dat", &nodes), ("Channels.dat", &before)]);
    let stale = deferred_job_after_save(&path).unwrap().unwrap();
    let old_base = stale.map.flat.unwrap();
    let old_emg = stale.records[stale.device_records[1][0]].start;
    // Saving changed marker counts can move the stream and every subsequent record.
    let after = refresh_channels(37);
    let padding = vec![0x55; 4096];
    let index = write_refresh_takm(&path, &[("Nodes.dat", &nodes), ("Calibration.dat", &padding), ("Channels.dat", &after)]);
    let samples = refresh_sample_ranges(&after, index.unique("Channels.dat").unwrap().offset);
    let file = File::open(&path).unwrap();
    let trace = read_trace::start(&file);
    let fresh = deferred_job_after_save(&path).unwrap().unwrap();
    assert_ne!(fresh.map.flat.unwrap(), old_base);
    assert_ne!(fresh.records[fresh.device_records[1][0]].start, old_emg);
    assert_eq!(overlap(&trace.lock().unwrap(), &samples), 0);
    let (loaded, warning) = fresh.run().unwrap();
    assert!(warning.is_none());
    let (reference, warning) = decode_analog(&after);
    assert!(warning.is_none());
    assert_same_analog(&loaded[1..], &reference[1..]);
    assert!(loaded[0].channels[0].frames.is_empty());
    assert!(stale.run().is_err(), "the old job must not remain usable after offset changes");
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn post_save_refresh_rejects_ambiguous_layout_without_reading_samples_or_fallback() {
    let _temp = crate::test_support::TempDir::new("tak_refresh_ambiguous");
    let path = _temp.join(format!("tak_refresh_ambiguous_{}.takm", std::process::id()));
    let channels = two_device_stream();
    let nodes = refresh_nodes();
    for (case, streams) in [
        ("missing device registry", vec![("Nodes.dat", &[][..]), ("Channels.dat", channels.as_slice())]),
        ("duplicate device registry", vec![("Nodes.dat", nodes.as_slice()), ("Nodes.dat", nodes.as_slice()), ("Channels.dat", channels.as_slice())]),
        ("duplicate channels", vec![("Nodes.dat", nodes.as_slice()), ("Channels.dat", channels.as_slice()), ("Channels.dat", channels.as_slice())]),
    ] {
        let index = write_refresh_takm(&path, &streams);
        let samples: Vec<_> = index.streams.iter().filter(|stream| stream.name == "Channels.dat")
            .flat_map(|stream| refresh_sample_ranges(&channels, stream.offset)).collect();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        assert!(deferred_job_after_save(&path).is_err(), "{case}");
        assert_eq!(overlap(&trace.lock().unwrap(), &samples), 0, "{case}");
        read_trace::stop(&trace);
        drop(file);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn post_save_refresh_returns_none_for_forceplate_only_and_requires_takm() {
    let _temp = crate::test_support::TempDir::new("tak_refresh_plate_only");
    let path = _temp.join(format!("tak_refresh_plate_only_{}.takm", std::process::id()));
    let nodes = device_node([1; 16], 2, "plate");
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend(1u32.to_le_bytes());
    channels.extend(with_uid(record("FloatChannel", "AnalogChannel0", 1, 3), [1; 16]));
    let index = write_refresh_takm(&path, &[("Nodes.dat", &nodes), ("Channels.dat", &channels)]);
    let samples = refresh_sample_ranges(&channels, index.unique("Channels.dat").unwrap().offset);
    let file = File::open(&path).unwrap();
    let trace = read_trace::start(&file);
    assert!(deferred_job_after_save(&path).unwrap().is_none());
    assert_eq!(overlap(&trace.lock().unwrap(), &samples), 0);
    assert!(deferred_job_after_save(&path.with_extension("tak")).err().unwrap().0.contains(".takm"));
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn unknown_structure_runs_existing_full_analog_fallback() {
    let stream = two_device_stream();
    let _temp = crate::test_support::TempDir::new("tak_unknown_analog");
    let path = _temp.join(format!("tak_unknown_analog_{}", std::process::id()));
    std::fs::write(&path, &stream).unwrap();
    let map = StreamMap { sector: 0, chain: vec![], len: stream.len() as u64, flat: Some(0) };
    let job = test_job(&path, map, &[], false);
    assert!(job.fallback_reason().unwrap().contains("structural device node"));
    let (job, lazy) = job.split();
    assert!(lazy.is_none());
    let expected = decode_analog(&stream);
    let actual = job.run().unwrap();
    assert_eq!(actual.1, expected.1);
    assert_same_analog(&actual.0, &expected.0);
    std::fs::remove_file(path).unwrap();
}

/// A file that cannot be read in parts is read whole, and the result says so and why.
#[test]
fn a_full_read_says_why() {
    let dir = crate::test_support::TempDir::new("full_read_reason");
    let read = |name: &str, bytes: Vec<u8>| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        read_take_fast(&path, false).unwrap()
    };
    let parts = read("parts.tak", crate::sample_tak::sample_tak());
    assert!(parts.analog.is_some() && parts.fallback.is_none());
    let whole = read("whole.tak", crate::sample_tak::sample_tak_with_devices());
    assert!(whole.analog.is_none());
    assert!(whole.fallback.is_some_and(|reason| !reason.is_empty()));
}

#[test]
fn deferred_read_rejects_changed_tak_and_accepts_only_takm_tail_growth() {
    use std::io::Write;
    let stream = two_device_stream();
    let _temp = crate::test_support::TempDir::new("tak_lazy_unchanged");
    let path = _temp.join(format!("tak_lazy_unchanged_{}", std::process::id()));
    std::fs::write(&path, &stream).unwrap();
    let map = StreamMap { sector: 0, chain: vec![], len: stream.len() as u64, flat: Some(0) };
    let mut nodes = device_node([1; 16], 2, "plate");
    nodes.extend(device_node([2; 16], 1, "other"));
    let strict = test_job(&path, map.clone(), &nodes, false).split().1.unwrap();
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"tail").unwrap();
    assert!(strict.run().unwrap_err().0.contains("changed"));
    std::fs::write(&path, &stream).unwrap();
    let grows = test_job(&path, map.clone(), &nodes, true).split().1.unwrap();
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"tail").unwrap();
    assert!(grows.run().is_ok());
    let shrinks = test_job(&path, map, &nodes, true).split().1.unwrap();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(stream.len() as u64 - 1).unwrap();
    assert!(shrinks.run().unwrap_err().0.contains("shorter"));
    std::fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "needs TAK_SELECTIVE_TEST_FILE, a TAK with EMG"]
fn actual_v1_takm_uses_same_selective_layout_and_all_analog_parity() {
    let path = crate::test_support::recording();
    let _temp = crate::test_support::TempDir::new("tak_selective_takm");
    let dir = _temp.join(format!("tak_selective_takm_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = crate::takm::path_for(&path, Some(&dir));
    crate::takm::write(
        &mut File::create(&out).unwrap(),
        &std::fs::read(&path).unwrap(),
        path.file_name().unwrap().to_str().unwrap(),
        "test",
    ).unwrap();
    let full = super::super::read_take(&out).unwrap();
    let read = read_take_fast(&out, true).unwrap();
    let job = read.analog.unwrap();
    assert!(job.fallback_reason().is_none(), "{:?}", job.fallback_reason());
    assert_same_analog(&full.analog, &job.run().unwrap().0);
    let file = File::open(&out).unwrap();
    let trace = read_trace::start(&file);
    let read = read_take_fast(&out, false).unwrap();
    let job = read.analog.unwrap();
    let nonplate: Vec<_> = job
        .device_records
        .iter()
        .enumerate()
        .filter(|(di, _)| !job.plate_devices().unwrap().contains(di))
        .flat_map(|(_, rs)| rs)
        .flat_map(|&ri| {
            let r = &job.records[ri];
            job.map.pieces(r.data_start, r.end).into_iter().map(|(off, n)| (off, off + n as u64))
        })
        .collect();
    let (startup, lazy) = job.split();
    startup.run().unwrap();
    assert_eq!(overlap(&trace.lock().unwrap(), &nonplate), 0);
    lazy.unwrap().run().unwrap();
    assert!(overlap(&trace.lock().unwrap(), &nonplate) > 0);
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn read_trace_keeps_equal_size_distinct_files_separate() {
    let _temp = crate::test_support::TempDir::new("tak_read_identity");
    let dir = _temp.join(format!("tak_read_identity_{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("a"); let second = dir.join("b");
    std::fs::write(&first, [1u8; 23]).unwrap();
    std::fs::write(&second, [2u8; 23]).unwrap();
    let first = File::open(first).unwrap(); let second = std::fs::OpenOptions::new().read(true).write(true).open(second).unwrap();
    // Same size and mtime cannot serve as a file identity.
    second.set_times(std::fs::FileTimes::new().set_modified(first.metadata().unwrap().modified().unwrap())).unwrap();
    assert_eq!(file_stamp::of(&first.metadata().unwrap()), file_stamp::of(&second.metadata().unwrap()));
    let a = read_trace::start(&first); let b = read_trace::start(&second);
    read_exact_at(&first,&mut [0u8;3],0).unwrap();
    read_exact_at(&second,&mut [0u8;5],1).unwrap();
    assert_eq!(*a.lock().unwrap(),vec![(0,3)]);
    assert_eq!(*b.lock().unwrap(),vec![(1,6)]);
    read_trace::stop(&a); read_trace::stop(&b);
    drop(first); drop(second);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn structurally_known_device_with_renamed_channel_skips_samples_and_reports_fallback() {
    for (kind, property) in [(1, "RenamedEMG"), (2, "RenamedForce")] {
        let uid = [kind as u8;16];
        let mut stream = CHANNELS_HEADER.to_vec();
        stream.extend(2u32.to_le_bytes());
        stream.extend(record("Vector3fChannel", "Translation", 3, 5000));
        stream.extend(with_uid(record("FloatChannel", property, 1, 4), uid));
        let _temp = crate::test_support::TempDir::new("tak_renamed_device");
        let path = _temp.join(format!("tak_renamed_device_{}_{}", std::process::id(), kind));
        std::fs::write(&path,&stream).unwrap();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let nodes = device_node(uid,kind,"unrelated human name");
        let map = StreamMap {sector:0,chain:vec![],len:stream.len() as u64,flat:Some(0)};
        let job = test_job(&path,map,&nodes,false);
        assert!(job.fallback_reason().unwrap().contains("unsupported structural device channel property"));
        let device = job.records.iter().find(|r|r.uid==uid).unwrap();
        assert!(device.analog);
        let samples = [(device.data_start,device.end)];
        assert_eq!(overlap(&trace.lock().unwrap(),&samples),0);
        let (full,lazy)=job.split();
        assert!(lazy.is_none());
        let expected=decode_analog(&stream);
        let actual=full.run().unwrap();
        assert_eq!(actual.1,expected.1);
        assert_same_analog(&actual.0,&expected.0);
        assert_eq!(overlap(&trace.lock().unwrap(),&samples),32);
        read_trace::stop(&trace);
        drop(file);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn invalid_device_registry_aborts_before_channel_payload_reads() {
    let stream=two_device_stream();
    let _temp = crate::test_support::TempDir::new("tak_invalid_device_registry");
    let path = _temp.join(format!("tak_invalid_device_registry_{}",std::process::id()));
    std::fs::write(&path,&stream).unwrap();
    let file=File::open(&path).unwrap();
    let trace=read_trace::start(&file);
    let mut malformed=device_node([1;16],1,"a");
    // Corrupt a known-signature JSON block without changing its declared length.
    let at=malformed.windows(2).position(|w|w==b"{\0").unwrap();
    malformed[at]=b'!';
    let mut unknown = device_node([1;16],1,"unknown class");
    unknown[2] = b'x'; // Valid type-1 JSON, unsupported device class signature.
    let mut escaped = unknown.clone();
    let sig_len = u16::from_le_bytes([escaped[0],escaped[1]]) as usize;
    let length_at = 2 + sig_len;
    let chars = u16::from_le_bytes([escaped[length_at],escaped[length_at+1]]) as usize;
    let json_at = length_at + 2;
    let old_end = json_at + chars * 2;
    let json = utf16le_strict(&escaped[json_at..old_end]).unwrap().replace("DeviceNode_DeviceType","DeviceNode_\\u0044eviceType");
    let encoded = super::super::nodes::utf16(&json);
    escaped[length_at..length_at+2].copy_from_slice(&((encoded.len()/2) as u16).to_le_bytes());
    escaped.splice(json_at..old_end,encoded);
    for nodes in [device_node([1;16],9,"unknown kind"),malformed,unknown,escaped] {
        trace.lock().unwrap().clear();
        let map=StreamMap {sector:0,chain:vec![],len:stream.len() as u64,flat:Some(0)};
        let before=file_stamp::of(&file.metadata().unwrap());
        let result=markers_from(&path,&file,(before,false),stream.len() as u64,&nodes,&[],map,0.0,false);
        assert!(result.is_err());
        assert!(trace.lock().unwrap().is_empty(),"registry rejection must precede channel header/payload reads");
    }
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn selected_decode_failure_is_an_error_but_full_decode_keeps_legacy_warning() {
    let mut stream = two_device_stream();
    let inventory = super::super::channels::iter_channel_inventory(&stream).unwrap();
    let second_frame = inventory[1].data_start + 8;
    // Duplicate the second device's frame 0. The first device remains valid.
    stream[second_frame..second_frame + 4].copy_from_slice(&0u32.to_le_bytes());
    let _temp = crate::test_support::TempDir::new("tak_selective_decode_error");
    let path = _temp.join(format!("tak_selective_decode_error_{}", std::process::id()));
    std::fs::write(&path, &stream).unwrap();
    let map = StreamMap { sector: 0, chain: vec![], len: stream.len() as u64, flat: Some(0) };
    let mut nodes = device_node([1;16], 2, "plate");
    nodes.extend(device_node([2;16], 1, "other"));
    let legacy = test_job(&path, map.clone(), &nodes, false).run().unwrap();
    assert!(legacy.0.is_empty());
    assert!(legacy.1.as_ref().unwrap().contains("Non-increasing channel frames"));
    let (startup, lazy) = test_job(&path, map.clone(), &nodes, false).split();
    assert!(startup.run().unwrap().1.is_none());
    let failure = lazy.unwrap().run().unwrap_err();
    assert!(failure.0.contains("Non-increasing channel frames"));
    // A selected stage must also reject an unexpected decoded device count.
    let mut inconsistent = test_job(&path, map, &nodes, false);
    Arc::make_mut(&mut inconsistent.device_records)[0].clear();
    let (startup, _) = inconsistent.split();
    assert!(startup.run().unwrap_err().0.contains("device decode count changed"));
    std::fs::remove_file(path).unwrap();
}

fn counted_tail_walk(records: &[Vec<u8>], expected_channels: usize, marker_uids: &[Uid], tag: &str) -> (Result<Option<Walked>>, Vec<(u64,u64)>, Vec<u8>) {
    let mut stream=CHANNELS_HEADER.to_vec();
    stream.extend((records.len() as u32).to_le_bytes());
    for r in records {stream.extend(r);}
    let _temp = crate::test_support::TempDir::new("tak_counted_tail");
    let path = _temp.join(format!("tak_counted_tail_{}_{}",std::process::id(),tag));
    std::fs::write(&path,&stream).unwrap();
    let file=File::open(&path).unwrap();
    let trace=read_trace::start(&file);
    let map=StreamMap {sector:0,chain:vec![],len:stream.len() as u64,flat:Some(0)};
    let plan=MarkerTailPlan {channels:std::collections::HashMap::from([([1;16],expected_channels)]),markers:marker_uids.iter().copied().collect()};
    let result=walk_channels(&file,&map,&std::collections::HashSet::from([[1;16]]),Some(&plan));
    let reads=trace.lock().unwrap().clone();
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
    (result,reads,stream)
}

#[test]
fn structural_device_counts_allow_bulk_marker_suffix_without_analog_reads() {
    let mut records=vec![with_uid(record("FloatChannel","AnalogChannel0",1,5),[1;16])];
    let markers:Vec<Uid>=(2..32).map(|n|[n;16]).collect();
    records.extend(markers.iter().map(|uid|with_uid(record("Vector3fChannel","Translation",3,100),*uid)));
    let (walked,reads,_)=counted_tail_walk(&records,1,&markers,"valid");
    let walked=walked.unwrap().unwrap();
    assert_eq!(walked.records.len(),31);
    assert!(reads.len()<15,"bulk suffix should avoid per-marker header roundtrips: {}",reads.len());
    let analog=&walked.records[0];
    assert_eq!(overlap(&reads,&[(analog.data_start,analog.end)]),0);
}

#[test]
fn interleaved_device_channels_wait_for_declared_count_before_marker_bulk() {
    let records=[
        with_uid(record("FloatChannel","AnalogChannel0",1,5),[1;16]),
        with_uid(record("Vector3fChannel","Translation",3,5000),[2;16]),
        with_uid(record("FloatChannel","AnalogChannel1",1,7),[1;16]),
        with_uid(record("Vector3fChannel","Translation",3,2),[3;16]),
    ];
    let (walked,reads,_)=counted_tail_walk(&records,2,&[[2;16],[3;16]],"interleaved");
    let walked=walked.unwrap().unwrap();
    let samples:Vec<_>=walked.records.iter().filter(|r|r.analog).map(|r|(r.data_start,r.end)).collect();
    assert_eq!(overlap(&reads,&samples),0);
}

#[test]
fn inconsistent_count_proof_or_marker_suffix_is_rejected_explicitly() {
    let analog=with_uid(record("FloatChannel","AnalogChannel0",1,5),[1;16]);
    let marker=with_uid(record("Vector3fChannel","Translation",3,5000),[2;16]);
    let extra_renamed=with_uid(record("FloatChannel","RenamedEMG",1,3),[1;16]);
    let (bad,_,_)=counted_tail_walk(&[analog.clone(),marker.clone(),extra_renamed],1,&[[2;16],[3;16]],"extra_renamed");
    assert!(bad.err().unwrap().0.contains("marker suffix"));
    let (bad,_,_)=counted_tail_walk(&[analog.clone(),marker.clone(),marker.clone()],1,&[[2;16],[3;16]],"duplicate_marker");
    assert!(bad.err().unwrap().0.contains("marker suffix"));
    let mut invalid=with_uid(record("Vector3fChannel","Translation",3,2),[3;16]);
    let kind_len=u16::from_le_bytes([invalid[0],invalid[1]]) as usize;
    invalid[2+kind_len]=3; // Unsupported record version inside a proposed suffix.
    let (bad,_,_)=counted_tail_walk(&[analog.clone(),marker.clone(),invalid],1,&[[2;16],[3;16]],"invalid_marker");
    assert!(bad.err().unwrap().0.contains("marker suffix"));
    // An extra channel changes the remaining-record count, preventing any bulk proof.
    // The subsequent manifest/metadata comparison must explicitly select full fallback.
    let records=[analog,marker,with_uid(record("FloatChannel","AnalogChannel1",1,2),[1;16]),with_uid(record("Vector3fChannel","Translation",3,2),[3;16])];
    let (walked,reads,_)=counted_tail_walk(&records,1,&[[2;16],[3;16]],"extra_channel");
    let walked=walked.unwrap().unwrap();
    let samples:Vec<_>=walked.records.iter().filter(|r|r.analog).map(|r|(r.data_start,r.end)).collect();
    assert_eq!(overlap(&reads,&samples),0);
    let (_,groups)=device_manifest(&walked.records).unwrap();
    let typed=[super::super::nodes::DeviceNode {uid:[1;16],name:None,forceplate:false,channel_count:Some(1),plate:None,sampling:None,arrow_corners:None}];
    assert!(selective_layout_for_nodes(&typed,&walked.records,&groups).unwrap_err().0.contains("channel count"));
}

#[test]
fn duplicate_node_marker_uids_cannot_prove_a_bulk_suffix() {
    use super::super::nodes::{tests::node,MARKER_SIGNATURES};
    let mut nodes=node(MARKER_SIGNATURES[0],"a",[2;16],[0;16],0);
    nodes.extend(node(MARKER_SIGNATURES[0],"a",[2;16],[0;16],0));
    let typed=[super::super::nodes::DeviceNode {uid:[1;16],name:None,forceplate:false,channel_count:Some(1),plate:None,sampling:None,arrow_corners:None}];
    let failure=marker_tail_plan(&nodes,&typed).err().unwrap();
    assert!(failure.0.contains("duplicate marker UID"));
}

#[test]
fn minimum_header_probe_skips_samples_for_shortest_supported_device_properties() {
    let recs=[
        with_uid(record("FloatChannel","",1,3),[1;16]),
        with_uid(record("FloatChannel","X",1,2),[1;16]),
        with_uid(record("Float16Channel","",16,1),[1;16]),
    ];
    let mut stream=CHANNELS_HEADER.to_vec();
    stream.extend((recs.len() as u32).to_le_bytes());
    for r in recs {stream.extend(r);}
    let _temp = crate::test_support::TempDir::new("tak_minimum_header");
    let path = _temp.join(format!("tak_minimum_header_{}",std::process::id()));
    std::fs::write(&path,&stream).unwrap();
    let file=File::open(&path).unwrap();
    let trace=read_trace::start(&file);
    let map=StreamMap {sector:0,chain:vec![],len:stream.len() as u64,flat:Some(0)};
    let walked=walk_channels(&file,&map,&std::collections::HashSet::from([[1;16]]),None).unwrap().unwrap();
    let sample_ranges:Vec<_>=walked.records.iter().map(|r|(r.data_start,r.end)).collect();
    assert!(walked.records.iter().all(|r|r.analog));
    assert_eq!(overlap(&trace.lock().unwrap(),&sample_ranges),0);
    assert_eq!(walked.records[0].data_start-walked.records[0].start,MIN_HEADER);
    read_trace::stop(&trace);
    drop(file);
    std::fs::remove_file(path).unwrap();
    for kind in ["FloatChannel","Float16Channel","Vector3fChannel","QuaternionChannel","class MoCapCore::cChannel<struct MoCapCore::sArrayChannelValues<float,16> >"] {
        let dim=channel_dim(kind).unwrap();
        let bytes=record(kind,"",dim,0);
        assert!(bytes.len() as u64>=MIN_HEADER);
    }
}

#[test]
fn unsupported_or_too_short_record_layout_requests_explicit_fallback() {
    for (tag,bytes) in [("unknown",record("X","",1,4)),("short",vec![0u8;30])] {
        let mut stream=CHANNELS_HEADER.to_vec();
        stream.extend(1u32.to_le_bytes());
        stream.extend(bytes);
        let _temp = crate::test_support::TempDir::new("tak_bad_minimum_header");
        let path = _temp.join(format!("tak_bad_minimum_header_{}_{}",std::process::id(),tag));
        std::fs::write(&path,&stream).unwrap();
        let file=File::open(&path).unwrap();
        let map=StreamMap {sector:0,chain:vec![],len:stream.len() as u64,flat:Some(0)};
        let failure=walk_channels(&file,&map,&std::collections::HashSet::new(),None).err().unwrap();
        assert!(failure.0.contains("unsupported structural channel")||failure.0.contains("shorter than"));
        drop(file);
        std::fs::remove_file(path).unwrap();
    }
}

