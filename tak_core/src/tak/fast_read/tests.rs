use super::*;
use super::read_count;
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

fn hybrid_v2_from_tak(tak: &[u8]) -> Vec<u8> {
    let mut legacy = Vec::new();
    crate::takm::write(&mut legacy, tak, "fixture.tak", "test").unwrap();
    let mut packed = Vec::new();
    crate::takm::write_v2_from_v1(&mut packed, &legacy).unwrap();
    packed
}

#[test]
fn staged_open_parses_marker_metadata_and_devices_once() {
    let _temp = crate::test_support::TempDir::new("tak_parse_once");
    let path = _temp.join(format!("parse_once_{}.takm", std::process::id()));
    std::fs::write(&path, hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false))).unwrap();
    super::super::reset_parse_counts();
    let _read = read_take_staged(&path, false, |_| Ok(())).unwrap();
    assert_eq!(
        super::super::parse_counts(),
        (1, 1),
        "a staged open parses marker metadata and device nodes once"
    );
    super::super::reset_parse_counts();
    let _fast = read_take_fast(&path, false).unwrap();
    assert_eq!(
        super::super::parse_counts(),
        (1, 1),
        "a fast packed open parses marker metadata and device nodes once"
    );
    super::super::reset_parse_counts();
    let _local = read_take_staged_local(&path, false, |_| Ok(()), || Ok(())).unwrap();
    assert_eq!(
        super::super::parse_counts(),
        (1, 1),
        "a local staged open parses marker metadata and device nodes once"
    );
}

fn v2_path(temp: &crate::test_support::TempDir, name: &str, tak: &[u8]) -> PathBuf {
    let path = temp.join(name);
    std::fs::write(&path, hybrid_v2_from_tak(tak)).unwrap();
    path
}

fn read_staged(path: &Path, sha: bool) -> (FastRead, Vec<(LocalStageKind, Take)>) {
    let mut stages = Vec::new();
    let read = read_take_staged(path, sha, |stage| {
        stages.push((stage.kind, stage.take));
        Ok(())
    }).unwrap();
    (read, stages)
}

fn complete_staged(mut read: FastRead) -> Take {
    if let Some(job) = read.analog {
        let (analog, warning) = job.run().unwrap();
        read.take.analog = analog;
        if let Some(warning) = warning {
            read.take.warnings.push(warning);
        }
    }
    read.take
}

fn staged_error(path: &Path, context: &str) -> String {
    match read_take_staged(path, false, |_| panic!("{context}: unexpected stage")) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("{context}: expected refusal"),
    }
}

fn fast_error(path: &Path, context: &str) -> String {
    match read_take_fast(path, false) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("{context}: expected refusal"),
    }
}

fn trajectory_for(take: &Take, uid: Uid) -> &crate::tak::Trajectory {
    take.trajectories.iter().find(|t| t.uid == uid).unwrap()
}

fn f3_bits(v: &[f32; 3]) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

fn assert_skeleton_model_eq(got: &Option<crate::tak::SkeletonModel>, want: &Option<crate::tak::SkeletonModel>, context: &str) {
    match (got, want) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            assert_eq!(a.inventory, b.inventory, "{context}: skeleton inventory");
            assert_eq!((a.serialization_version, a.template_code), (b.serialization_version, b.template_code), "{context}: skeleton profile");
            assert_eq!(a.joints.len(), b.joints.len(), "{context}: skeleton joints");
            for (x, y) in a.joints.iter().zip(&b.joints) {
                assert_eq!((x.id, x.parent, f3_bits(&x.offset)), (y.id, y.parent, f3_bits(&y.offset)), "{context}: skeleton joint");
            }
            assert_eq!(a.constraints.len(), b.constraints.len(), "{context}: skeleton constraints");
            for (x, y) in a.constraints.iter().zip(&b.constraints) {
                assert_eq!(
                    (x.joint_id, x.slot_raw, x.slot, &x.name, f3_bits(&x.local), x.enabled, x.primary),
                    (y.joint_id, y.slot_raw, y.slot, &y.name, f3_bits(&y.local), y.enabled, y.primary),
                    "{context}: skeleton constraint"
                );
            }
        }
        _ => panic!("{context}: skeleton model presence differs"),
    }
}

fn assert_assets_eq(got: &[crate::tak::SkeletonAsset], want: &[crate::tak::SkeletonAsset], context: &str) {
    assert_eq!(got.len(), want.len(), "{context}: asset count");
    for (a, b) in got.iter().zip(want) {
        assert_eq!((a.uid, &a.name, &a.markerset_name), (b.uid, &b.name, &b.markerset_name), "{context}: asset identity");
        assert_skeleton_model_eq(&a.model, &b.model, context);
        assert_skeleton_model_eq(&a.slot_comparison_model, &b.slot_comparison_model, context);
        assert_eq!(a.sticks.len(), b.sticks.len(), "{context}: stick count");
        for (x, y) in a.sticks.iter().zip(&b.sticks) {
            assert_eq!((x.slot_a, x.slot_b, f3_bits(&x.rgb)), (y.slot_a, y.slot_b, f3_bits(&y.rgb)), "{context}: stick");
        }
        assert_eq!(a.marker_colors.len(), b.marker_colors.len(), "{context}: marker color count");
        for ((sa, ca), (sb, cb)) in a.marker_colors.iter().zip(&b.marker_colors) {
            assert_eq!((sa, f3_bits(ca)), (sb, f3_bits(cb)), "{context}: marker color");
        }
    }
}

fn assert_label_groups_eq(got: &[crate::tak::LabelGroup], want: &[crate::tak::LabelGroup], context: &str) {
    assert_eq!(got.len(), want.len(), "{context}: label group count");
    for (a, b) in got.iter().zip(want) {
        assert_eq!((a.uid, &a.name, &a.labels), (b.uid, &b.name, &b.labels), "{context}: label group identity");
        assert_eq!(a.member_rgb.len(), b.member_rgb.len(), "{context}: label group color count");
        for ((sa, ca), (sb, cb)) in a.member_rgb.iter().zip(&b.member_rgb) {
            assert_eq!((sa, f3_bits(ca)), (sb, f3_bits(cb)), "{context}: label group color");
        }
    }
}

fn assert_plates_geometry_eq(got: &[crate::tak::ForcePlate], want: &[crate::tak::ForcePlate], context: &str) {
    assert_eq!(got.len(), want.len(), "{context}: plate count");
    for (a, b) in got.iter().zip(want) {
        assert_eq!(
            (&a.name, a.order, a.arrow_size.map(f32::to_bits), a.minimum_force.map(f32::to_bits)),
            (&b.name, b.order, b.arrow_size.map(f32::to_bits), b.minimum_force.map(f32::to_bits)),
            "{context}: plate geometry"
        );
        assert_eq!(a.corners.map(|c| f3_bits(&c)), b.corners.map(|c| f3_bits(&c)), "{context}: plate corners");
    }
}

fn assert_take_equal(got: &Take, want: &Take, context: &str) {
    assert_eq!(got.path, want.path, "{context}: path");
    assert_eq!(got.file_size, want.file_size, "{context}: file_size");
    assert_eq!(got.metadata, want.metadata, "{context}: metadata");
    assert_eq!(got.frame_rate.to_bits(), want.frame_rate.to_bits(), "{context}: frame_rate");
    assert_eq!((got.start_frame, got.end_frame), (want.start_frame, want.end_frame), "{context}: frame range");
    assert_eq!(got.trajectories.len(), want.trajectories.len(), "{context}: trajectory count");
    for (a, b) in got.trajectories.iter().zip(&want.trajectories) {
        assert_eq!(
            (a.uid, &a.name, a.parent_uid, a.slot_raw, a.slot, a.kind, a.asset_uid, a.lenient_membership),
            (b.uid, &b.name, b.parent_uid, b.slot_raw, b.slot, b.kind, b.asset_uid, b.lenient_membership),
            "{context}: trajectory identity {}", a.name
        );
        assert_eq!(a.frames.as_slice(), b.frames.as_slice(), "{context}: trajectory frames {}", a.name);
        assert_eq!(a.xyz.len(), b.xyz.len(), "{context}: trajectory xyz length {}", a.name);
        for (x, y) in a.xyz.iter().zip(&b.xyz) {
            assert_eq!(f3_bits(x), f3_bits(y), "{context}: trajectory xyz {}", a.name);
        }
        assert_eq!(a.raw16_sha256, b.raw16_sha256, "{context}: trajectory sha {}", a.name);
    }
    assert_assets_eq(&got.assets, &want.assets, context);
    assert_label_groups_eq(&got.label_groups, &want.label_groups, context);
    assert_eq!(got.label_groups_unread, want.label_groups_unread, "{context}: label_groups_unread");
    assert_plates_geometry_eq(&got.plates, &want.plates, context);
    for (a, b) in got.plates.iter().zip(&want.plates) {
        assert_eq!((a.device, a.can_draw_arrow), (b.device, b.can_draw_arrow), "{context}: plate binding {}", a.name);
    }
    assert_eq!(got.analog.len(), want.analog.len(), "{context}: analog device count");
    for (di, (a, b)) in got.analog.iter().zip(&want.analog).enumerate() {
        assert_eq!(a.channels.len(), b.channels.len(), "{context}: analog device {di} channels");
        for (x, y) in a.channels.iter().zip(&b.channels) {
            assert_eq!((&x.name, &x.kind, x.dim, x.frames.as_slice()), (&y.name, &y.kind, y.dim, y.frames.as_slice()), "{context}: analog channel {}", x.name);
            assert_eq!(x.values.len(), y.values.len(), "{context}: analog value count {}", x.name);
            assert_eq!(
                x.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                y.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                "{context}: analog values {}", x.name
            );
        }
    }
    assert_eq!(got.device_sampling, want.device_sampling, "{context}: device_sampling");
    assert_eq!(got.device_names, want.device_names, "{context}: device_names");
    assert_eq!(got.warnings, want.warnings, "{context}: warnings");
}

fn assert_stage_matches_ordinary(stage: &Take, ordinary: &Take, kind: LocalStageKind, context: &str) {
    assert_eq!(stage.path, ordinary.path, "{context}: path");
    assert_eq!(stage.file_size, ordinary.file_size, "{context}: file_size");
    assert_eq!(stage.metadata, ordinary.metadata, "{context}: metadata");
    assert_eq!(stage.frame_rate.to_bits(), ordinary.frame_rate.to_bits(), "{context}: frame_rate");
    assert_eq!((stage.start_frame, stage.end_frame), (ordinary.start_frame, ordinary.end_frame), "{context}: frame range");
    let first = ordinary.trajectories.iter().filter_map(|t| t.frames.first().copied()).min()
        .unwrap_or(ordinary.start_frame as u32);
    let start = ordinary.start_frame as u32;
    assert_eq!(stage.trajectories.len(), ordinary.trajectories.len(), "{context}: trajectory count");
    for (a, b) in stage.trajectories.iter().zip(&ordinary.trajectories) {
        assert_eq!(
            (a.uid, &a.name, a.parent_uid, a.slot_raw, a.slot, a.kind, a.asset_uid, a.lenient_membership),
            (b.uid, &b.name, b.parent_uid, b.slot_raw, b.slot, b.kind, b.asset_uid, b.lenient_membership),
            "{context}: trajectory identity {}", a.name
        );
        assert!(a.raw16_sha256.is_empty(), "{context}: stage sha must be empty");
        let expected: Vec<u32> = b.frames.iter().copied().filter(|&f| match kind {
            LocalStageKind::FirstPose => f == first,
            LocalStageKind::Preview => f == first || f % 8 == start % 8,
        }).collect();
        assert_eq!(a.frames.as_slice(), expected.as_slice(), "{context}: stage frames {}", a.name);
        let want: Vec<[f32; 3]> = expected.iter().map(|&f| b.xyz[b.frames.binary_search(&f).unwrap()]).collect();
        assert_eq!(a.xyz.len(), want.len(), "{context}: stage xyz length {}", a.name);
        for (x, y) in a.xyz.iter().zip(&want) {
            assert_eq!(f3_bits(x), f3_bits(y), "{context}: stage xyz {}", a.name);
        }
    }
    assert_assets_eq(&stage.assets, &ordinary.assets, context);
    assert_label_groups_eq(&stage.label_groups, &ordinary.label_groups, context);
    assert_eq!(stage.label_groups_unread, ordinary.label_groups_unread, "{context}: label_groups_unread");
    assert_plates_geometry_eq(&stage.plates, &ordinary.plates, context);
    for plate in &stage.plates {
        assert_eq!((plate.device, plate.can_draw_arrow), (None, false), "{context}: stage plate binding must stay unset");
    }
    assert!(stage.analog.is_empty() && stage.device_names.is_empty() && stage.device_sampling.is_empty(), "{context}: stage device fields must stay empty");
    assert_eq!(stage.warnings, ordinary.warnings, "{context}: warnings");
}

fn assert_staged_fixture_matches(tak: &[u8], name: &str, sha: bool) {
    let temp = crate::test_support::TempDir::new("tak_staged_equiv");
    let path = v2_path(&temp, name, tak);
    let ordinary = super::super::read_take(&path).unwrap();
    let (read, stages) = read_staged(&path, sha);
    let plate_map = read.analog.as_ref().and_then(|job| job.plate_devices().map(<[usize]>::to_vec));
    let staged = complete_staged(read);
    assert_take_equal(&staged, &ordinary, &format!("{name}: exact"));
    if let Some(map) = plate_map {
        let want: Vec<usize> = ordinary.plates.iter().map(|p| p.device.unwrap_or(usize::MAX)).collect();
        assert_eq!(map, want, "{name}: plate_devices mapping");
    }
    assert_eq!(stages.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [LocalStageKind::FirstPose, LocalStageKind::Preview], "{name}: stage order");
    for (kind, stage) in &stages {
        assert_stage_matches_ordinary(stage, &ordinary, *kind, &format!("{name}: {kind:?}"));
    }
}

#[test]
fn staged_exact_matches_ordinary_reader_on_fixtures() {
    assert_staged_fixture_matches(&crate::sample_tak::reversed_plate_take(false), "reversed.takm", true);
    assert_staged_fixture_matches(&crate::sample_tak::sample_tak_for_label_assignments(), "labels.takm", true);
    assert_staged_fixture_matches(&crate::sample_tak::sample_tak_for_definitions(), "defs.takm", true);
    // Untyped device fixture converts to opaque-v1 and uses the ordinary full-read fallback.
    let temp = crate::test_support::TempDir::new("tak_staged_opaque");
    let path = v2_path(&temp, "devices.takm", &crate::sample_tak::sample_tak_with_devices());
    let ordinary = super::super::read_take(&path).unwrap();
    let (read, stages) = read_staged(&path, true);
    assert!(stages.is_empty(), "opaque-v1 publishes no preview stages");
    assert!(read.analog.is_none());
    assert_take_equal(&read.take, &ordinary, "devices.takm: fallback");
}

fn translation_for(uid: Uid, frames: &[u32], value_offset: f32) -> Vec<u8> {
    let mut r = crate::tak::channels::TRANSLATION.to_vec();
    r.extend(uid);
    r.extend([0u8; 12]);
    r.extend((frames.len() as u32).to_le_bytes());
    for &f in frames {
        r.extend(f.to_le_bytes());
        for k in 0..3 {
            r.extend((f as f32 * 0.001 + f32::from(uid[0]) * 0.1 + k as f32 + value_offset).to_le_bytes());
        }
    }
    r
}

fn lenient_variant(name: &str, uid: Uid, parent: Uid, slot: u32) -> Vec<u8> {
    let mut n = super::super::nodes::tests::node(
        super::super::nodes::MARKER_SIGNATURES[0], name, uid, parent, slot,
    );
    let m = n.len() - 33;
    n[m + 5..m + 9].copy_from_slice(&2u32.to_le_bytes());
    n
}

fn synthetic_skeleton(asset: Uid, names: &[(&str, u32)]) -> Vec<u8> {
    use crate::tak::{Constraint, Joint, SkeletonAsset, SkeletonModel};
    let constraints: Vec<Constraint> = names.iter().map(|&(name, slot)| Constraint {
        joint_id: 1,
        slot_raw: slot,
        slot: slot as i32,
        name: name.to_string(),
        local: [0.0; 3],
        enabled: true,
        primary: true,
    }).collect();
    let model = SkeletonModel {
        inventory: names.iter().map(|&(_, slot)| slot as i32).collect(),
        serialization_version: 123,
        template_code: 2039,
        joints: vec![Joint { id: 1, parent: 0, offset: [0.0; 3] }],
        constraints,
    };
    let asset = SkeletonAsset {
        uid: asset,
        name: "Subject".into(),
        markerset_name: Some(format!("Synthetic ({})", names.len())),
        model: Some(model),
        slot_comparison_model: None,
        sticks: Vec::new(),
        marker_colors: Vec::new(),
    };
    crate::sample_tak::skeleton_node(&asset)
}

fn made_up_take(label: &str, rate: Option<&str>, value_offset: f32) -> Vec<u8> {
    use crate::tak::nodes::{tests::node, MARKER_SIGNATURES, SKELETON_SIGNATURES};
    let asset: Uid = [4; 16];
    let mut nodes = synthetic_skeleton(asset, &[("A", 1), ("B", 2), ("F", 3)]);
    nodes.extend(node(SKELETON_SIGNATURES[0], &format!("NoModel {label}"), [5; 16], [0; 16], 0));
    nodes.extend(device_node_with([10; 16], 2, &format!("Plate {label}"), &[
        ("DeviceNode_ChannelCount", "2"), ("DeviceNode_Rate", "100"), ("DeviceNode_Multiple", "1"),
    ]));
    nodes.extend(device_node_with([11; 16], 1, &format!("EMG {label}"), &[
        ("DeviceNode_ChannelCount", "2"), ("DeviceNode_Rate", "1000"), ("DeviceNode_Multiple", "1"),
    ]));
    let marker_uids: [Uid; 6] = [[21; 16], [22; 16], [23; 16], [24; 16], [25; 16], [26; 16]];
    let marker_frames: [&[u32]; 6] = [
        &[0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12],
        &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        &[1, 4, 8, 12],
        &[0, 8, 12],
        &[3, 7, 11],
        &[4, 8, 12],
    ];
    nodes.extend(node(MARKER_SIGNATURES[0], &format!("A {label}"), marker_uids[0], asset, 1));
    nodes.extend(node(MARKER_SIGNATURES[0], &format!("B {label}"), marker_uids[1], asset, 2));
    nodes.extend(node(MARKER_SIGNATURES[0], &format!("C {label}"), marker_uids[2], asset, u32::MAX));
    nodes.extend(node(MARKER_SIGNATURES[0], &format!("D {label}"), marker_uids[3], [0; 16], 0));
    nodes.extend(node(MARKER_SIGNATURES[0], &format!("E {label}"), marker_uids[4], [99; 16], 5));
    nodes.extend(lenient_variant(&format!("F {label}"), marker_uids[5], asset, 3));
    nodes.extend(crate::sample_tak::definition_group(&[("Empty", 1), ("A", 2), ("F", 3)]));
    let mut channels = CHANNELS_HEADER.to_vec();
    let marker_records: Vec<Vec<u8>> = marker_uids.iter().zip(marker_frames)
        .map(|(&uid, frames)| translation_for(uid, frames, value_offset))
        .collect();
    let analog_records = vec![
        with_uid(record("FloatChannel", "AnalogChannel0", 1, 13), [10; 16]),
        with_uid(record("FloatChannel", "AnalogChannel1", 1, 13), [10; 16]),
        with_uid(record("FloatChannel", "AnalogChannel0", 1, 13), [11; 16]),
        with_uid(record("FloatChannel", "AnalogChannel1", 1, 13), [11; 16]),
    ];
    channels.extend(((analog_records.len() + marker_records.len()) as u32).to_le_bytes());
    for r in analog_records.into_iter().chain(marker_records) {
        channels.extend(r);
    }
    let mut meta = vec![0u8; 6];
    let rate_xml = match rate {
        Some(rate) => format!("<property><name>FrameRate</name><value>{rate}</value></property>"),
        None => String::new(),
    };
    let progress = if label == "A" { "001" } else { "002" };
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>12</value></property>\
         <property><name>Progress</name><value>{progress}</value></property>{rate_xml}</properties>"
    );
    meta.extend(super::super::nodes::utf16(&xml));
    crate::sample_tak::cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", meta)])
}

fn zstd_pack(raw: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    writer.include_checksum(true).unwrap();
    writer.set_pledged_src_size(Some(raw.len() as u64)).unwrap();
    writer.write_all(raw).unwrap();
    writer.finish().unwrap()
}

fn manifest_blobs(raw: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let len = u64::from_le_bytes(rest[..8].try_into().unwrap()) as usize;
        out.push(rest[8..8 + len].to_vec());
        rest = &rest[8 + len..];
    }
    out
}

fn encode_manifest_blobs(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(&(part.len() as u64).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

fn ustar_member(name: &str, data: &[u8]) -> Vec<u8> {
    let mut header = tar::Header::new_ustar();
    header.set_path(name).unwrap();
    header.set_mode(0o644);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(0);
    header.set_size(data.len() as u64);
    header.set_entry_type(tar::EntryType::Regular);
    header.set_cksum();
    let mut out = header.as_bytes().to_vec();
    out.extend_from_slice(data);
    out.extend(std::iter::repeat_n(0u8, (512 - data.len() % 512) % 512));
    out
}

fn read_ustar_members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    let mut archive = tar::Archive::new(bytes);
    let mut out = Vec::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = String::from_utf8(entry.path_bytes().to_vec()).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        out.push((name, data));
    }
    out
}

fn rebuild_v2_manifest(base: &[u8], edit: impl FnOnce(&mut Vec<Vec<u8>>)) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let members = read_ustar_members(base);
    let member = |name: &str| members.iter().find(|(n, _)| n == name).map(|(_, d)| d.clone()).unwrap();
    let mut catalog: serde_json::Value = serde_json::from_slice(&member("takm.json")).unwrap();
    let expanded = catalog["parts"]["manifest"][2].as_u64().unwrap() as usize;
    let packed_manifest = member("manifest.bin.zst");
    let mut parts = manifest_blobs(
        &crate::takm::v2::expand_frame(&packed_manifest, expanded).ok().expect("expanded manifest"),
    );
    edit(&mut parts);
    let new_manifest = encode_manifest_blobs(&parts);
    let new_packed = zstd_pack(&new_manifest);
    catalog["parts"]["manifest"][2] = serde_json::json!(new_manifest.len());
    catalog["parts"]["manifest"][3] = serde_json::json!(format!("{:x}", Sha256::digest(&new_packed)));
    let object = catalog.as_object_mut().unwrap();
    let _ = object.remove("tar_comment_header");
    let _ = object.remove("tar_comment_size");
    let catalog_bytes = serde_json::to_vec(&catalog).unwrap();
    let mut before_seal = Vec::new();
    let mut after_seal = Vec::new();
    let mut sealed = false;
    for (name, data) in &members {
        match name.as_str() {
            "takm.json" => before_seal.extend(ustar_member(name, &catalog_bytes)),
            "manifest.bin.zst" => before_seal.extend(ustar_member(name, &new_packed)),
            "seal.sha256" => {
                sealed = true;
                let seal = Sha256::digest(&before_seal).to_vec();
                after_seal.extend(ustar_member(name, &seal));
            }
            _ if sealed => after_seal.extend(ustar_member(name, data)),
            _ => before_seal.extend(ustar_member(name, data)),
        }
    }
    let mut out = before_seal;
    out.extend(after_seal);
    out.extend_from_slice(&[0u8; 1024]);
    out
}

fn replace_utf16(bytes: &mut Vec<u8>, old: &str, new: &str) {
    let old = super::super::nodes::utf16(old);
    let new = super::super::nodes::utf16(new);
    assert_eq!(old.len(), new.len(), "same-length UTF-16 replacement");
    let at = bytes.windows(old.len()).position(|w| w == old).expect("UTF-16 pattern");
    bytes[at..at + old.len()].copy_from_slice(&new);
}

#[test]
fn staged_made_up_take_matches_ordinary_reader() {
    assert_staged_fixture_matches(&made_up_take("A", Some("120"), 0.0), "made_up.takm", true);
}

#[test]
fn staged_damaged_framerate_matches_ordinary_reader() {
    let temp = crate::test_support::TempDir::new("tak_staged_rate");
    for (name, rate, expected) in [
        ("missing", None, "FrameRate missing; frame_rate set to 0"),
        ("bad", Some("abc"), "FrameRate unreadable (could not convert string to float: \"abc\"); frame_rate set to 0"),
    ] {
        let path = v2_path(&temp, &format!("{name}.takm"), &made_up_take("A", rate, 0.0));
        let ordinary = super::super::read_take(&path).unwrap();
        assert_eq!(ordinary.frame_rate.to_bits(), 0.0f64.to_bits(), "{name}");
        assert!(ordinary.warnings.contains(&expected.to_string()), "{name}: {:?}", ordinary.warnings);
        let (read, stages) = read_staged(&path, true);
        let staged = complete_staged(read);
        assert_take_equal(&staged, &ordinary, name);
        for (kind, stage) in &stages {
            assert_stage_matches_ordinary(stage, &ordinary, *kind, &format!("{name}: {kind:?}"));
        }
    }
}

#[test]
fn staged_same_uid_files_opened_one_after_another_do_not_mix() {
    let temp = crate::test_support::TempDir::new("tak_same_uid");
    let path_a = v2_path(&temp, "same_a.takm", &made_up_take("A", Some("120"), 1.0));
    let path_b = v2_path(&temp, "same_b.takm", &made_up_take("B", Some("60"), 100.0));
    let ordinary_a = super::super::read_take(&path_a).unwrap();
    let ordinary_b = super::super::read_take(&path_b).unwrap();
    let (read_a, stages_a) = read_staged(&path_a, true);
    let (read_b, stages_b) = read_staged(&path_b, true);
    let staged_a = complete_staged(read_a);
    let staged_b = complete_staged(read_b);
    assert_take_equal(&staged_a, &ordinary_a, "same UID A");
    assert_take_equal(&staged_b, &ordinary_b, "same UID B");
    for (kind, stage) in &stages_a {
        assert_stage_matches_ordinary(stage, &ordinary_a, *kind, "same UID A stage");
    }
    for (kind, stage) in &stages_b {
        assert_stage_matches_ordinary(stage, &ordinary_b, *kind, "same UID B stage");
    }
    assert_eq!(trajectory_for(&staged_a, [21; 16]).name, "A A");
    assert_eq!(trajectory_for(&staged_b, [21; 16]).name, "A B");
    assert_eq!(staged_a.device_names, vec![Some("Plate A".to_string()), Some("EMG A".to_string())]);
    assert_eq!(staged_b.device_names, vec![Some("Plate B".to_string()), Some("EMG B".to_string())]);
    assert_eq!(staged_a.metadata, ordinary_a.metadata);
    assert_eq!(staged_b.metadata, ordinary_b.metadata);
    assert_ne!(staged_a.metadata, staged_b.metadata);
    assert_ne!(
        trajectory_for(&staged_a, [21; 16]).xyz[0][0].to_bits(),
        trajectory_for(&staged_b, [21; 16]).xyz[0][0].to_bits()
    );
    assert!(staged_a.trajectories.iter().all(|t| !t.name.contains(" B")));
    assert!(staged_b.trajectories.iter().all(|t| !t.name.contains(" A")));
}

#[test]
fn staged_damaged_metadata_matches_ordinary_reader() {
    fn remove_markers(parts: &mut Vec<Vec<u8>>) {
        let sig = b"\x0a\x00ForcePlate";
        let at = parts[1].windows(sig.len()).position(|w| w == sig).unwrap();
        parts[1] = parts[1][at..].to_vec();
    }
    let temp = crate::test_support::TempDir::new("tak_staged_damaged");
    let base = hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false));
    for (name, old, new) in [
        ("bad_start", "<name>StartFrame</name>", "<name>StartFramX</name>"),
        ("bad_end", "<name>EndFrame</name>", "<name>EndFramX</name>"),
    ] {
        let bytes = rebuild_v2_manifest(&base, |parts| replace_utf16(&mut parts[2], old, new));
        let path = temp.join(format!("{name}.takm"));
        std::fs::write(&path, bytes).unwrap();
        let ordinary = super::super::read_take(&path).unwrap_err().to_string();
        assert_eq!(ordinary, "TAKM2 frame bounds disagree with metadata", "{name}");
        let staged = staged_error(&path, &format!("{name}: damaged frame bounds"));
        assert_eq!(staged, ordinary, "{name}");
        let fast = fast_error(&path, &format!("{name}: damaged frame bounds"));
        assert_eq!(fast, ordinary, "{name}: fast fallback refusal");
    }
    let path = temp.join("bad_marker.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, remove_markers)).unwrap();
    let ordinary = super::super::read_take(&path).unwrap_err().to_string();
    assert_eq!(ordinary, "No Marker nodes found");
    let staged = staged_error(&path, "bad marker");
    assert_eq!(staged, ordinary);
    let path = temp.join("bad_device.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, |parts| {
        parts[1] = device_node_with([10; 16], 9, "bad", &[]);
    })).unwrap();
    let ordinary = super::super::read_take(&path).unwrap_err().to_string();
    assert_eq!(ordinary, "unknown structural analog device type");
    let staged = staged_error(&path, "bad device");
    assert_eq!(staged, ordinary);
    let path = temp.join("dual_device.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, |parts| {
        parts[1] = device_node_with([10; 16], 9, "bad", &[]);
        replace_utf16(&mut parts[2], "<name>EndFrame</name>", "<name>EndFramX</name>");
    })).unwrap();
    let ordinary = super::super::read_take(&path).unwrap_err().to_string();
    assert_eq!(ordinary, "unknown structural analog device type");
    let staged = staged_error(&path, "dual device");
    assert_eq!(staged, ordinary);
    let path = temp.join("dual_marker.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, |parts| {
        remove_markers(parts);
        replace_utf16(&mut parts[2], "<name>EndFrame</name>", "<name>EndFramX</name>");
    })).unwrap();
    let ordinary = super::super::read_take(&path).unwrap_err().to_string();
    assert_eq!(ordinary, "No Marker nodes found");
    let staged = staged_error(&path, "dual marker");
    assert_eq!(staged, ordinary);
    let path = temp.join("bad_labels.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, |parts| parts[1].extend_from_slice(b"\x0a\x00LabelGroup"))).unwrap();
    let ordinary = super::super::read_take(&path).unwrap();
    let (read, stages) = read_staged(&path, true);
    let staged = complete_staged(read);
    assert_take_equal(&staged, &ordinary, "bad labels");
    assert!(ordinary.warnings.iter().any(|w| w.starts_with("label groups not loaded: ")), "{:?}", ordinary.warnings);
    for (kind, stage) in &stages {
        assert_stage_matches_ordinary(stage, &ordinary, *kind, "bad labels stage");
    }
    let plate_text = "{\n    \"properties\": [oops";
    let mut framed = (plate_text.encode_utf16().count() as u16).to_le_bytes().to_vec();
    framed.extend(super::super::nodes::utf16(plate_text));
    let path = temp.join("bad_plates.takm");
    std::fs::write(&path, rebuild_v2_manifest(&base, |parts| parts[1].extend_from_slice(&framed))).unwrap();
    let ordinary = super::super::read_take(&path).unwrap();
    let (read, stages) = read_staged(&path, true);
    let staged = complete_staged(read);
    assert_take_equal(&staged, &ordinary, "bad plates");
    assert!(ordinary.warnings.iter().any(|w| w.starts_with("plates: node_json: ")), "{:?}", ordinary.warnings);
    for (kind, stage) in &stages {
        assert_stage_matches_ordinary(stage, &ordinary, *kind, "bad plates stage");
    }
}

#[test]
fn decoder_exposes_typed_metadata_and_clears_only_derived_cache() {
    let temp = crate::test_support::TempDir::new("tak_decoder_cache");
    let path = v2_path(&temp, "cache.takm", &crate::sample_tak::reversed_plate_take(false));
    let file = File::open(&path).unwrap();
    let len = file.metadata().unwrap().len();
    let archive = Archive::open(&file, len).unwrap();
    super::super::reset_parse_counts();
    let mut decoder = archive.decoder().unwrap();
    assert_eq!(super::super::parse_counts(), (1, 1));
    assert_eq!(decoder.devices().len(), 2);
    assert_eq!(decoder.marker_metadata().markers.len(), 1);
    assert_eq!(
        decoder.marker_metadata().props.iter().find(|(k, _)| k == "FrameRate").map(|(_, v)| v.as_str()),
        Some("100")
    );
    assert!(!decoder.nodes().is_empty() && !decoder.metadata().is_empty());
    let heads: Vec<Vec<u8>> = decoder.record_heads().map(|(h, _)| h.to_vec()).collect();
    assert!(!heads.is_empty());
    decoder.clear_parsed_metadata();
    assert!(decoder.devices().is_empty());
    assert!(decoder.marker_metadata().markers.is_empty() && decoder.marker_metadata().props.is_empty() && decoder.marker_metadata().assets.is_empty());
    assert!(!decoder.nodes().is_empty() && !decoder.metadata().is_empty());
    assert_eq!(decoder.record_heads().map(|(h, _)| h.to_vec()).collect::<Vec<_>>(), heads);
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

fn staged_comment_event(id: u64, text: &str, label: &str) -> crate::comments::Event {
    crate::comments::Event {
        time: "2026-11-14T10:00:00+09:00".into(),
        kind: crate::comments::Kind::Add,
        id,
        markers: vec!["LKNE".into()],
        start: 10,
        end: 20,
        comment_type: "Note".into(),
        text: text.into(),
        shown_a: "1".into(),
        shown_b: String::new(),
        file_a: label.into(),
        file_b: String::new(),
        shown_c: String::new(),
        file_c: String::new(),
        operation: None,
        expected: None,
    }
}

/// Two archives with the same fixed body and the same size, but different Comment text.
fn same_size_comment_pair(dir: &crate::test_support::TempDir) -> (PathBuf, PathBuf) {
    let base = hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false));
    let (a, b) = (dir.join("first.takm"), dir.join("second.takm"));
    std::fs::write(&a, &base).unwrap();
    std::fs::write(&b, &base).unwrap();
    let label = format!("pair.takm|{}", crate::takm::fixed_len(&a).unwrap());
    crate::takm::append_events(&a, &[staged_comment_event(1, "note A", &label)]).unwrap();
    crate::takm::append_events(&b, &[staged_comment_event(1, "note B", &label)]).unwrap();
    assert_eq!(std::fs::metadata(&a).unwrap().len(), std::fs::metadata(&b).unwrap().len());
    assert_ne!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let identity = |path: &Path| {
        let file = File::open(path).unwrap();
        Archive::open(&file, file.metadata().unwrap().len()).unwrap().fixed_identity().unwrap()
    };
    assert_eq!(identity(&a), identity(&b), "only the Comment tail differs");
    (a, b)
}

#[test]
fn staged_same_size_replacement_between_still_and_exact_is_noticed() {
    let dir = crate::test_support::TempDir::new("staged_same_size_replace");
    let (a, b) = same_size_comment_pair(&dir);
    let file = File::open(&a).unwrap();
    let hook_path = a.clone();
    let replacement = b.clone();
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        let tmp = hook_path.with_extension("replacement");
        std::fs::copy(&replacement, &tmp).unwrap();
        std::fs::rename(&tmp, &hook_path).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&a, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("a same-size replacement between still and exact must be noticed");
    assert!(error.0.contains("TAKM2 changed during staged read"), "{error:?}");
    assert_eq!(stages, [LocalStageKind::FirstPose]);
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
}

#[cfg(unix)]
#[test]
fn staged_replacement_through_a_changed_link_is_noticed() {
    use std::os::unix::fs::symlink;
    let dir = crate::test_support::TempDir::new("staged_changed_link");
    let (a, b) = same_size_comment_pair(&dir);
    let link = dir.join("link.takm");
    symlink(&a, &link).unwrap();
    let file = File::open(&link).unwrap();
    let hook_link = link.clone();
    let replacement = b.clone();
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        std::fs::remove_file(&hook_link).unwrap();
        symlink(&replacement, &hook_link).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&link, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("a changed link between still and exact must be noticed");
    assert!(error.0.contains("TAKM2 changed during staged read"), "{error:?}");
    assert_eq!(stages, [LocalStageKind::FirstPose]);
}

#[test]
fn staged_takm_cut_file_keeps_refusal_text() {
    let dir = crate::test_support::TempDir::new("staged_cut_refusal");
    let base = hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false));
    let path = dir.join("cut.takm");
    std::fs::write(&path, &base).unwrap();
    let fixed = crate::takm::fixed_len(&path).unwrap();
    for cut in [5usize, 100, 600, (fixed / 2) as usize, (fixed + 100) as usize] {
        let bytes = &base[..cut.min(base.len())];
        std::fs::write(&path, bytes).unwrap();
        let ordinary = super::super::read_take(&path).err().map(|e| e.to_string());
        assert!(ordinary.is_some(), "cut {cut}: the ordinary reader must refuse");
        let staged = read_take_staged(&path, false, |_| Ok(())).err().map(|e| e.to_string());
        assert_eq!(staged, ordinary, "cut {cut}: staged refusal text");
        if bytes.len() >= 8 {
            let file = File::open(&path).unwrap();
            let opened = Archive::open(&file, bytes.len() as u64).err().map(|e| e.0);
            assert_eq!(opened, ordinary, "cut {cut}: opened refusal text");
        }
    }
}

#[test]
fn staged_cut_between_still_and_exact_is_noticed() {
    let dir = crate::test_support::TempDir::new("staged_cut_dynamic");
    let base = hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false));
    let path = dir.join("cut.takm");
    std::fs::write(&path, &base).unwrap();
    let fixed = crate::takm::fixed_len(&path).unwrap();
    let file = File::open(&path).unwrap();
    let hook_path = path.clone();
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        std::fs::OpenOptions::new().write(true).open(&hook_path).unwrap().set_len(fixed / 2).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&path, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("a cut between still and exact must be noticed");
    assert_eq!(stages, [LocalStageKind::FirstPose]);
    assert!(!error.0.is_empty());
}

fn noisy_comment_text(seed: u64, len: usize) -> String {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678_9abc_def0;
    (0..len).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        char::from(b'a' + (x % 26) as u8)
    }).collect()
}

#[test]
fn staged_takm_long_and_torn_comments_keep_all_complete_rows() {
    let dir = crate::test_support::TempDir::new("staged_long_torn_comments");
    let path = dir.join("long.takm");
    std::fs::write(&path, hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false))).unwrap();
    let fixed = crate::takm::fixed_len(&path).unwrap();
    let label = crate::comments::file_label(&path, fixed);
    let mut id = 1u64;
    for batch in 0..20u64 {
        let events: Vec<_> = (0..20).map(|_| {
            let event = staged_comment_event(id, &noisy_comment_text(batch * 100 + id, 1200), &label);
            id += 1;
            event
        }).collect();
        crate::takm::append_events(&path, &events).unwrap();
    }
    let mut bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() as u64 - fixed > 256 * 1024, "long journal takes the overlap branch");
    bytes.truncate(bytes.len() - 1024 - 37);
    std::fs::write(&path, &bytes).unwrap();
    let ordinary = super::super::read_take(&path).unwrap();
    let comments = crate::takm::read_comments(&path).unwrap();
    assert!(comments.cut, "torn journal reports a cut");
    assert!(comments.events.len() >= 380, "complete earlier rows remain: {}", comments.events.len());
    let mut stage_comments = None;
    let read = read_take_staged(&path, true, |stage| {
        if stage.kind == LocalStageKind::FirstPose { stage_comments = Some(stage.comments.clone()); }
        Ok(())
    }).unwrap();
    let staged = complete_staged(read);
    assert_take_equal(&staged, &ordinary, "long torn comments");
    let stage_comments = stage_comments.expect("first pose stage");
    assert_eq!(stage_comments.events, comments.events);
    assert_eq!(stage_comments.cut, comments.cut);
}

#[test]
fn staged_takm_damaged_header_and_catalog_keep_refusal_text() {
    let dir = crate::test_support::TempDir::new("staged_damaged_header_catalog");
    let base = hybrid_v2_from_tak(&crate::sample_tak::reversed_plate_take(false));
    let path = dir.join("damaged.takm");
    let version_at = base.windows(8).position(|window| window == b"\"takm\":2").expect("catalog version");
    let mut bad_version = base.clone();
    bad_version[version_at + 7] = b'3';
    let mut bad_json = base.clone();
    bad_json[version_at] = b'}';
    let mut bad_header = base.clone();
    bad_header[200] ^= 0xff;
    let mut bad_type = base.clone();
    bad_type[156] = b'x';
    for (name, bytes, expected) in [
        ("bad_version", bad_version, "Invalid TAKM2 version or profile"),
        ("bad_json", bad_json, "Invalid TAKM2 data:"),
        ("bad_header", bad_header, "TAKM2 USTAR header checksum mismatch"),
        ("bad_type", bad_type, "TAKM2 expected an ordinary USTAR member"),
    ] {
        std::fs::write(&path, &bytes).unwrap();
        let ordinary = super::super::read_take(&path).unwrap_err().to_string();
        assert!(ordinary.starts_with(expected), "{name}: ordinary {ordinary}");
        let staged = staged_error(&path, name);
        assert_eq!(staged, ordinary, "{name}: staged refusal text");
        let file = File::open(&path).unwrap();
        let opened = match Archive::open(&file, bytes.len() as u64) {
            Err(error) => Some(error.0),
            Ok(_) => None,
        };
        assert_eq!(opened.as_deref(), Some(ordinary.as_str()), "{name}: opened refusal text");
    }
}

fn noisy_float(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    f32::from_bits(0x3f00_0000 | (*seed as u32 & 0x007f_ffff))
}

fn noisy_translation(uid: Uid, frames: u32) -> Vec<u8> {
    let mut record = crate::tak::channels::TRANSLATION.to_vec();
    record.extend(uid);
    record.extend([0u8; 12]);
    record.extend(frames.to_le_bytes());
    let mut seed = u64::from(uid[0]).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    for frame in 0..frames {
        record.extend(frame.to_le_bytes());
        for _ in 0..3 { record.extend(noisy_float(&mut seed).to_le_bytes()); }
    }
    record
}

/// A large hybrid take: one marker over many frames, a six-channel plate and a two-channel EMG.
fn large_plate_take(frames: u32) -> Vec<u8> {
    use crate::biomech::cop::{COMPONENTS, KNOWN_POLARITY};
    let text = |buf: &mut Vec<u8>, value: &str| {
        buf.extend((value.encode_utf16().count() as u16).to_le_bytes());
        buf.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
    };
    let mut nodes = crate::sample_tak::marker_node("LKNE", 66);
    let props = [
        ("NodeName", KNOWN_POLARITY[0]), ("DeviceNode_DeviceType", "2"),
        ("DeviceNode_Order", "1"), ("DeviceNode_ChannelCount", "6"),
        ("DeviceNode_Rate", "100"), ("DeviceNode_Multiple", "1"),
        ("DeviceNode_UseWorldOrigin", "true"), ("DeviceNode_ElectricalOriginOffset", "0,0,0"),
    ];
    let mut rows: Vec<_> = props.into_iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect();
    for (k, (dx, z)) in [(-0.2, 0.3), (-0.2, -0.3), (0.2, -0.3), (0.2, 0.3)].into_iter().enumerate() {
        rows.push(serde_json::json!({"name": format!("DeviceNode_Corner {k}"), "value": format!("{},0,{z}", -0.4 + dx)}));
    }
    nodes.extend(b"\x0a\x00ForcePlate");
    text(&mut nodes, &format!("{{\n    \"properties\": {}}}", serde_json::to_string(&rows).unwrap()));
    nodes.extend(crate::tak::nodes::MARKER_PREFIX);
    nodes.extend([10u8; 16]);
    nodes.push(5);
    nodes.extend(1u32.to_le_bytes());
    nodes.extend(6u32.to_le_bytes());
    for (k, (label, unit)) in COMPONENTS.into_iter().enumerate() {
        nodes.extend((k as u32).to_le_bytes());
        text(&mut nodes, label);
        text(&mut nodes, unit);
        nodes.extend([0; 20]);
    }
    nodes.extend(device_node_with([11; 16], 1, "EMG", &[
        ("DeviceNode_ChannelCount", "2"), ("DeviceNode_Rate", "100"), ("DeviceNode_Multiple", "1"),
    ]));
    let mut channels = super::super::channels::CHANNELS_HEADER.to_vec();
    channels.extend(9u32.to_le_bytes());
    channels.extend(noisy_translation([66; 16], frames));
    for k in 0..6 {
        channels.extend(with_uid(record("FloatChannel", &format!("AnalogChannel{k}"), 1, frames as usize), [10; 16]));
    }
    for k in 0..2 {
        channels.extend(with_uid(record("FloatChannel", &format!("AnalogChannel{k}"), 1, frames as usize), [11; 16]));
    }
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>\
         <property><name>FrameRate</name><value>100</value></property></properties>",
        frames - 1
    );
    let mut meta = vec![0; 6];
    meta.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    crate::sample_tak::cfb(&[("Nodes.dat", nodes), ("Channels.dat", channels), ("MetaData.dat", meta)])
}

fn v2_member_payloads(bytes: &[u8]) -> Vec<(String, u64, u64)> {
    let mut members = Vec::new();
    let mut pos = 0usize;
    while pos + 512 <= bytes.len() {
        let header = &bytes[pos..pos + 512];
        if header.iter().all(|&byte| byte == 0) { break; }
        let name_end = header[..100].iter().position(|&byte| byte == 0).unwrap_or(100);
        let name = String::from_utf8_lossy(&header[..name_end]).into_owned();
        let size = std::str::from_utf8(&header[124..136]).unwrap()
            .trim_matches(|c: char| c == '\0' || c == ' ');
        let size = u64::from_str_radix(size, 8).unwrap_or(0);
        let data = (pos + 512) as u64;
        members.push((name, data, data + size));
        pos += 512 + (size as usize).div_ceil(512) * 512;
    }
    members
}

#[test]
fn staged_takm_no_deferred_device_read_before_first_picture() {
    let dir = crate::test_support::TempDir::new("staged_deferred_reads");
    let path = dir.join("large.takm");
    let packed = hybrid_v2_from_tak(&large_plate_take(20_000));
    std::fs::write(&path, &packed).unwrap();
    let members = v2_member_payloads(&packed);
    let deferred: Vec<(u64, u64)> = ["plates.xor.zst", "analog.pco.parts", "recovery.bin.zst"]
        .into_iter()
        .map(|name| {
            let (_, start, end) = members.iter().find(|(member, _, _)| member == name)
                .unwrap_or_else(|| panic!("missing member {name}"));
            assert!(*end > *start, "{name} payload must not be empty");
            assert!(*start >= 64 * 1024, "{name} must lie beyond the front piece");
            (*start, *end)
        })
        .collect();
    let file = File::open(&path).unwrap();
    let len = file.metadata().unwrap().len();
    let archive = Archive::open(&file, len).unwrap();
    let trace = read_count::start(&file);
    let read = read_take_staged_local_opened(&path, &file, &archive, false, |_| Ok(()), || Ok(())).unwrap();
    let still_reads = trace.reads_before(read_count::Mark::Still);
    let exact_reads = trace.reads_before(read_count::Mark::Exact);
    assert!(!still_reads.is_empty(), "the open must have read the front and headers");
    assert_eq!(overlap(&still_reads, &deferred), 0, "deferred payload read before first picture: {still_reads:?}");
    assert_eq!(overlap(&exact_reads, &deferred), 0, "deferred payload read before exact: {exact_reads:?}");
    // The deferred device job reads the plates and analog payloads on demand afterwards.
    let (_, _) = read.analog.expect("deferred analog job").run().unwrap();
    let all_reads = trace.reads();
    read_count::stop(&trace);
    assert!(overlap(&all_reads, &deferred) > 0, "deferred payloads are read on demand");
}

fn compact_slice_ranges(bytes: &[u8]) -> Vec<(String, usize, usize)> {
    let members = v2_member_payloads(bytes);
    let cat_member = members.iter().find(|m| m.0 == "takm.json").expect("catalog member");
    let catalog: serde_json::Value =
        serde_json::from_slice(&bytes[cat_member.1 as usize..cat_member.2 as usize]).unwrap();
    let body = members.iter().find(|m| m.0 == "compact.bin").expect("bundle member");
    let keys = ["manifest", "presence", "first", "preview", "exact", "plates", "analog", "recovery", "first_points"];
    let mut at = body.1 as usize;
    keys.iter()
        .map(|key| {
            let len = catalog["parts"][key][1].as_u64().unwrap() as usize;
            let start = at;
            at += len;
            (key.to_string(), start, at)
        })
        .collect()
}

fn compact_pair_with_tail(dir: &crate::test_support::TempDir, tag: &str) -> (PathBuf, PathBuf) {
    let ordinary = dir.join(format!("{tag}_ordinary.takm"));
    std::fs::write(&ordinary, crate::takm::v2::compact_pair_hybrid(30)).unwrap();
    let fixed = crate::takm::fixed_len(&ordinary).unwrap();
    let label = crate::comments::file_label(&ordinary, fixed);
    crate::takm::append_events(&ordinary, &[staged_comment_event(1, "compact pair note", &label)]).unwrap();
    let action = "@AR1,action,0000019abc1234560123456789abcdef0123456789abcdef,0,5000,end,zstd,3,45ced8db35428120508657ee4f080dbf14bba0f42d0ea27505e56f2bdab22534,KLUv/SADGQAAe30K,,";
    crate::takm::append_lines(&ordinary, &[action.to_string()]).unwrap();
    let hybrid = std::fs::read(&ordinary).unwrap();
    let compact = crate::takm::v2::compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Recorded).unwrap();
    let new = dir.join(format!("{tag}_new.takm"));
    std::fs::write(&new, compact).unwrap();
    (ordinary, new)
}

fn assert_take_data_equal(got: &Take, want: &Take, context: &str) {
    let got = got.clone();
    let mut want = want.clone();
    want.path = got.path.clone();
    want.file_size = got.file_size;
    assert_take_equal(&got, &want, context);
}

fn assert_stage_matches_ordinary_norm(stage: &Take, ordinary: &Take, kind: LocalStageKind, context: &str) {
    let mut stage = stage.clone();
    let ordinary = ordinary.clone();
    stage.path = ordinary.path.clone();
    stage.file_size = ordinary.file_size;
    assert_stage_matches_ordinary(&stage, &ordinary, kind, context);
}

fn vbits(v: crate::geom::Vec3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

fn assert_view_data_equal(a: &crate::view_data::ViewData, b: &crate::view_data::ViewData, context: &str) {
    assert_eq!((a.start_frame, a.end_frame), (b.start_frame, b.end_frame), "{context}: frame range");
    assert_eq!(a.unit_scale.to_bits(), b.unit_scale.to_bits(), "{context}: unit scale");
    assert_eq!(
        a.bounds.map(|(lo, hi)| (vbits(lo), vbits(hi))),
        b.bounds.map(|(lo, hi)| (vbits(lo), vbits(hi))),
        "{context}: bounds"
    );
    assert_eq!(a.markers.len(), b.markers.len(), "{context}: marker count");
    for (x, y) in a.markers.iter().zip(&b.markers) {
        assert_eq!(x.uid, y.uid, "{context}: marker uid");
        assert_eq!(x.name, y.name, "{context}: marker name");
        assert_eq!(
            (x.traj, x.kind, x.slot, x.parent, x.color, x.group, x.span, x.n_samples, x.fill_pct.to_bits()),
            (y.traj, y.kind, y.slot, y.parent, y.color, y.group, y.span, y.n_samples, y.fill_pct.to_bits()),
            "{context}: marker {}",
            x.name
        );
        assert_eq!(x.gaps, y.gaps, "{context}: marker {} gaps", x.name);
        assert_eq!(&x.segments[..], &y.segments[..], "{context}: marker {} segments", x.name);
        for frame in a.start_frame..=a.end_frame {
            assert_eq!(
                x.position(frame).map(vbits),
                y.position(frame).map(vbits),
                "{context}: marker {} frame {frame}",
                x.name
            );
        }
    }
    assert_eq!(a.groups.len(), b.groups.len(), "{context}: groups");
    for (x, y) in a.groups.iter().zip(&b.groups) {
        assert_eq!((&x.title, x.kind, x.color, &x.members, x.asset), (&y.title, y.kind, y.color, &y.members, y.asset), "{context}: group");
    }
    assert_eq!(a.sticks.len(), b.sticks.len(), "{context}: sticks");
    for (x, y) in a.sticks.iter().zip(&b.sticks) {
        assert_eq!((&x.a, &x.b, x.color, x.standard), (&y.a, &y.b, y.color, y.standard), "{context}: stick");
    }
    assert_eq!(a.plates.len(), b.plates.len(), "{context}: plates");
    for (x, y) in a.plates.iter().zip(&b.plates) {
        assert_eq!(x.name, y.name, "{context}: plate name");
        assert_eq!(x.corners.map(vbits), y.corners.map(vbits), "{context}: plate corners");
        assert_eq!((x.number, x.arrow_size.to_bits(), x.minimum_force.to_bits()), (y.number, y.arrow_size.to_bits(), y.minimum_force.to_bits()), "{context}: plate display");
        assert_eq!(x.fz.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), y.fz.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), "{context}: plate fz");
        assert_eq!(x.vector.is_some(), y.vector.is_some(), "{context}: plate vector");
    }
    assert_eq!(a.devices.len(), b.devices.len(), "{context}: devices");
    for (x, y) in a.devices.iter().zip(&b.devices) {
        assert_eq!((&x.title, x.plate, x.channels.len()), (&y.title, y.plate, y.channels.len()), "{context}: device");
        for (cx, cy) in x.channels.iter().zip(&y.channels) {
            assert_eq!((&cx.name, cx.dim, cx.sample_rate_hz.map(f64::to_bits), cx.samples_per_frame), (&cy.name, cy.dim, cy.sample_rate_hz.map(f64::to_bits), cy.samples_per_frame), "{context}: channel");
            assert_eq!(cx.per_frame.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), cy.per_frame.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), "{context}: channel samples");
        }
    }
    assert_eq!(a.occlusion.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), b.occlusion.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), "{context}: occlusion");
}

#[test]
fn compact_and_ordinary_made_up_take_match_in_every_stage() {
    let dir = crate::test_support::TempDir::new("compact_equiv");
    let (ordinary, compact) = compact_pair_with_tail(&dir, "equiv");
    let ordinary_full = crate::tak::read_take(&ordinary).unwrap();
    let compact_full = crate::tak::read_take(&compact).unwrap();
    assert_take_data_equal(&compact_full, &ordinary_full, "full read");
    assert_eq!(compact_full.meta("Progress"), Some("7"));
    let compact_fixed = crate::takm::fixed_len(&compact).unwrap();
    let compact_file = File::open(&compact).unwrap();
    let compact_len = compact_file.metadata().unwrap().len();
    assert_eq!(compact_fixed, Archive::open(&compact_file, compact_len).unwrap().fixed_len());
    assert!(compact_fixed > 0 && compact_fixed < compact_len, "compact fixed length inside the file");
    assert!(crate::comments::file_label(&compact, compact_fixed).ends_with(&format!("|{compact_fixed}")));
    assert_eq!(crate::tak::progress::read(&compact_file, compact_len, || true).unwrap().0, Some(7));
    let comments_old = crate::takm::read_comments(&ordinary).unwrap();
    let comments_new = crate::takm::read_comments(&compact).unwrap();
    assert_eq!(comments_new.events, comments_old.events, "comments");
    assert_eq!(comments_new.cut, comments_old.cut, "comment tail cut");
    let actions_old = crate::takm::actions::list(&ordinary).unwrap();
    let actions_new = crate::takm::actions::list(&compact).unwrap();
    assert_eq!(actions_new, actions_old, "recorded actions");
    assert!(!actions_old.is_empty(), "fixture has a recorded action");
    for action in &actions_old {
        assert_eq!(
            crate::takm::actions::read(&compact, &action.id).unwrap(),
            crate::takm::actions::read(&ordinary, &action.id).unwrap(),
            "action {}",
            action.id
        );
    }
    let (read_old, stages_old) = read_staged(&ordinary, true);
    let (read_new, stages_new) = read_staged(&compact, true);
    let compact_facts = read_new.first_points;
    assert!(compact_facts.is_some(), "compact open keeps first-points facts");
    assert!(read_old.first_points.is_none(), "ordinary open has no first-points facts");
    assert_eq!(
        stages_new.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        stages_old.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        "stage kinds"
    );
    for ((kind_new, take_new), (kind_old, _take_old)) in stages_new.iter().zip(&stages_old) {
        assert_eq!(kind_new, kind_old);
        assert_stage_matches_ordinary_norm(take_new, &ordinary_full, *kind_new, "stage");
        assert_eq!(take_new.meta("Progress"), Some("7"));
    }
    assert_take_data_equal(&read_new.take, &read_old.take, "exact take");
    assert_eq!(read_new.first_points, compact_facts);
    let view_old = crate::view_data::ViewData::build(read_old.take);
    let view_new = crate::view_data::ViewData::build(read_new.take).with_first_points(compact_facts);
    assert_view_data_equal(&view_new, &view_old, "view data");
    assert_eq!(view_new.first_points, compact_facts, "view data facts");
    assert!(view_old.first_points.is_none(), "ordinary view data has no facts");
}

#[test]
fn compact_first_points_facts_stay_in_document_and_view_data() {
    let dir = crate::test_support::TempDir::new("compact_facts");
    let path = dir.join("facts.takm");
    std::fs::write(&path, crate::takm::v2::compact_pair_archive(30)).unwrap();
    let (prepared, take) = crate::edit::PreparedInput::read_from_path(&path).unwrap();
    let expected = prepared.first_points().expect("prepared compact facts");
    assert_eq!(expected.origin, crate::takm::FirstPointsOrigin::Recorded);
    let mut document = crate::edit::EditDocument::unloaded(path.clone());
    document.install_prepared(document.revision(), prepared).unwrap();
    assert_eq!(document.first_points(), Some(expected), "document facts");
    assert_eq!(document.snapshot().first_points(), Some(expected), "snapshot facts");
    let view = crate::view_data::ViewData::build(take.clone()).with_first_points(document.first_points());
    assert_eq!(view.first_points, Some(expected), "view data facts");
    let rebuilt = view.rebuild_markers(&document.snapshot()).unwrap();
    assert_eq!(rebuilt.first_points, Some(expected), "rebuilt view data keeps facts");
    let ordinary = dir.join("ordinary.takm");
    std::fs::write(&ordinary, crate::takm::v2::compact_pair_hybrid(30)).unwrap();
    let (prepared, take) = crate::edit::PreparedInput::read_from_path(&ordinary).unwrap();
    assert!(prepared.first_points().is_none(), "ordinary prepared has no facts");
    let old_view = crate::view_data::ViewData::build(take).with_first_points(prepared.first_points());
    assert!(old_view.first_points.is_none(), "old view data has no facts");
}

fn compact_same_size_pair(dir: &crate::test_support::TempDir) -> (PathBuf, PathBuf) {
    let base = crate::takm::v2::compact_pair_hybrid(30);
    let (a, b) = (dir.join("first_hybrid.takm"), dir.join("second_hybrid.takm"));
    std::fs::write(&a, &base).unwrap();
    std::fs::write(&b, &base).unwrap();
    let label = format!("pair.takm|{}", crate::takm::fixed_len(&a).unwrap());
    crate::takm::append_events(&a, &[staged_comment_event(1, "note A", &label)]).unwrap();
    crate::takm::append_events(&b, &[staged_comment_event(1, "note B", &label)]).unwrap();
    let ha = std::fs::read(&a).unwrap();
    let hb = std::fs::read(&b).unwrap();
    assert_eq!(ha.len(), hb.len());
    let ca = crate::takm::v2::compact_from_hybrid(&ha, crate::takm::FirstPointsOrigin::Recorded).unwrap();
    let cb = crate::takm::v2::compact_from_hybrid(&hb, crate::takm::FirstPointsOrigin::Recorded).unwrap();
    assert_eq!(ca.len(), cb.len(), "compact tails have the same length");
    assert_ne!(ca, cb);
    let (a, b) = (dir.join("first_compact.takm"), dir.join("second_compact.takm"));
    std::fs::write(&a, ca).unwrap();
    std::fs::write(&b, cb).unwrap();
    let identity = |path: &Path| {
        let file = File::open(path).unwrap();
        Archive::open(&file, file.metadata().unwrap().len()).unwrap().fixed_identity().unwrap()
    };
    assert_eq!(identity(&a), identity(&b), "only the Comment tail differs");
    (a, b)
}

#[test]
fn compact_damaged_front_parts_and_seal_cuts_are_refused() {
    let dir = crate::test_support::TempDir::new("compact_damage");
    let base = crate::takm::v2::compact_pair_archive(30);
    let ranges = compact_slice_ranges(&base);
    let members = v2_member_payloads(&base);
    let catalog = members.iter().find(|m| m.0 == "takm.json").unwrap();
    let bundle = members.iter().find(|m| m.0 == "compact.bin").unwrap();
    for (label, at) in [
        ("catalog", catalog.1 as usize + 20),
        ("bundle header", bundle.1 as usize - 512 + 10),
    ] {
        let mut damaged = base.clone();
        damaged[at] ^= 1;
        let path = dir.join(format!("{label}.takm"));
        std::fs::write(&path, &damaged).unwrap();
        let ordinary = crate::tak::read_take(&path).unwrap_err().to_string();
        let mut stages = Vec::new();
        let staged = read_take_staged(&path, false, |stage| { stages.push(stage.kind); Ok(()) })
            .err()
            .unwrap_or_else(|| panic!("{label}: expected refusal"))
            .to_string();
        assert_eq!(staged, ordinary, "{label}: refusal text");
        assert!(stages.is_empty(), "{label}: no stage before catalog or header error");
    }
    for (key, start, end) in &ranges {
        if end == start { continue; }
        let mut damaged = base.clone();
        damaged[start + (end - start) / 2] ^= 1;
        let path = dir.join(format!("slice_{key}.takm"));
        std::fs::write(&path, &damaged).unwrap();
        match key.as_str() {
            "manifest" | "presence" | "first" | "preview" | "exact" => {
                let ordinary = crate::tak::read_take(&path).unwrap_err().to_string();
                let mut stages = Vec::new();
                let staged = read_take_staged(&path, false, |stage| { stages.push(stage.kind); Ok(()) })
                    .err()
                    .unwrap_or_else(|| panic!("{key}: expected refusal"))
                    .to_string();
                assert_eq!(staged, ordinary, "{key}: refusal text");
                match key.as_str() {
                    "manifest" | "presence" | "first" => assert!(stages.is_empty(), "{key}: no stage"),
                    "preview" => assert_eq!(stages, [LocalStageKind::FirstPose], "{key}: still only"),
                    "exact" => assert_eq!(stages, [LocalStageKind::FirstPose, LocalStageKind::Preview], "{key}: still and preview"),
                    _ => {}
                }
            }
            "plates" | "analog" => {
                let ordinary = crate::tak::read_take(&path).unwrap_err().to_string();
                let read = read_take_staged(&path, false, |_| Ok(()))
                    .unwrap_or_else(|e| panic!("{key}: open should not read devices yet: {e:?}"));
                let error = read.analog.expect("deferred analog job").run().unwrap_err().to_string();
                assert_eq!(error, ordinary, "{key}: analog refusal text");
            }
            "recovery" => {
                assert!(crate::takm::verify_fixed(&path).is_err(), "recovery: verify_fixed refuses");
                assert!(crate::takm::first_points(&path, &std::sync::atomic::AtomicBool::new(false)).is_err(), "recovery: first_points refuses");
            }
            "first_points" => {
                assert!(read_take_staged(&path, false, |_| Ok(())).is_ok(), "first_points: open must not read the member");
                assert!(crate::takm::first_points(&path, &std::sync::atomic::AtomicBool::new(false)).is_err(), "first_points: command refuses");
            }
            _ => panic!("unexpected slice {key}"),
        }
    }
    let seal = members.iter().find(|m| m.0 == "seal.sha256").unwrap();
    for cut in [
        seal.1 as usize - 100,
        seal.1 as usize + 16,
        seal.2 as usize - 1,
        seal.2 as usize + 10,
    ] {
        let path = dir.join(format!("cut_{cut}.takm"));
        std::fs::write(&path, &base[..cut]).unwrap();
        let ordinary = crate::tak::read_take(&path).unwrap_err().to_string();
        let staged = read_take_staged(&path, false, |_| Ok(()))
            .err()
            .unwrap_or_else(|| panic!("cut {cut}: expected refusal"))
            .to_string();
        assert_eq!(staged, ordinary, "seal cut {cut}: refusal text");
    }
}

#[test]
fn compact_changed_between_still_and_exact_is_noticed() {
    let dir = crate::test_support::TempDir::new("compact_change");
    let base = crate::takm::v2::compact_pair_archive(30);
    let path = dir.join("cut.takm");
    std::fs::write(&path, &base).unwrap();
    let file = File::open(&path).unwrap();
    let hook_path = path.clone();
    let cut = (base.len() / 2) as u64;
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        std::fs::OpenOptions::new().write(true).open(&hook_path).unwrap().set_len(cut).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&path, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("cut between still and exact must be noticed");
    assert!(!error.0.is_empty());
    assert_eq!(stages, [LocalStageKind::FirstPose]);
    let (a, b) = compact_same_size_pair(&dir);
    let file = File::open(&a).unwrap();
    let hook_path = a.clone();
    let replacement = b.clone();
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        let tmp = hook_path.with_extension("replacement");
        std::fs::copy(&replacement, &tmp).unwrap();
        std::fs::rename(&tmp, &hook_path).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&a, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("same-size replacement between still and exact must be noticed");
    assert!(error.0.contains("TAKM2 changed during staged read"), "{error:?}");
    assert_eq!(stages, [LocalStageKind::FirstPose]);
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
}

fn staged_with_first(path: &Path) -> (std::result::Result<FastRead, String>, Option<Take>, Vec<LocalStageKind>) {
    let mut stages = Vec::new();
    let mut first = None;
    let result = read_take_staged(path, false, |stage| {
        if stage.kind == LocalStageKind::FirstPose {
            first = Some(stage.take);
        }
        stages.push(stage.kind);
        Ok(())
    })
    .map_err(|error| error.to_string());
    (result, first, stages)
}

fn assert_same_first_picture(got: &Take, want: &Take, context: &str) {
    assert_eq!(got.metadata, want.metadata, "{context}: metadata");
    assert_eq!(got.frame_rate.to_bits(), want.frame_rate.to_bits(), "{context}: frame rate");
    assert_eq!((got.start_frame, got.end_frame), (want.start_frame, want.end_frame), "{context}: frame range");
    assert_eq!(got.trajectories.len(), want.trajectories.len(), "{context}: marker count");
    for (a, b) in got.trajectories.iter().zip(&want.trajectories) {
        assert_eq!(a.uid, b.uid, "{context}: marker uid");
        assert_eq!(a.frames.as_slice(), b.frames.as_slice(), "{context}: marker frames");
        assert_eq!(a.xyz.len(), b.xyz.len(), "{context}: marker row count");
        for (x, y) in a.xyz.iter().zip(&b.xyz) {
            assert!(x.iter().all(|v| v.is_finite()), "{context}: first picture coordinate is not finite");
            assert_eq!(f3_bits(x), f3_bits(y), "{context}: first picture coordinate");
        }
    }
    assert_assets_eq(&got.assets, &want.assets, context);
    assert_label_groups_eq(&got.label_groups, &want.label_groups, context);
    assert_plates_geometry_eq(&got.plates, &want.plates, context);
}

fn compact_first_picture_fixture() -> (crate::test_support::TempDir, Vec<u8>, PathBuf, Take) {
    let dir = crate::test_support::TempDir::new("compact_first_clean");
    let base = crate::takm::v2::compact_pair_archive(30);
    let clean = dir.join("clean.takm");
    std::fs::write(&clean, &base).unwrap();
    let (result, first, _) = staged_with_first(&clean);
    result.expect("clean compact open");
    let first = first.expect("clean first picture");
    (dir, base, clean, first)
}

fn compact_damaged_path(
    dir: &crate::test_support::TempDir,
    base: &[u8],
    key: &str,
) -> Option<(PathBuf, Vec<LocalStageKind>, Option<Take>, std::result::Result<FastRead, String>)> {
    let ranges = compact_slice_ranges(base);
    let (_, start, end) = ranges.iter().find(|(name, _, _)| name == key).expect("compact slice");
    if end == start {
        return None;
    }
    let mut damaged = base.to_vec();
    damaged[start + (end - start) / 2] ^= 1;
    let path = dir.join(format!("damaged_{key}.takm"));
    std::fs::write(&path, &damaged).unwrap();
    let (result, first, stages) = staged_with_first(&path);
    Some((path, stages, first, result))
}

#[test]
fn compact_preview_damage_is_refused_before_exact_with_clean_first_picture() {
    let (dir, base, _clean, clean_first) = compact_first_picture_fixture();
    let Some((_, stages, first, result)) = compact_damaged_path(&dir, &base, "preview") else { return };
    assert_eq!(stages, [LocalStageKind::FirstPose], "preview damage: only first picture published");
    assert!(result.is_err(), "preview damage: must refuse before exact motion");
    assert_same_first_picture(&first.expect("first picture"), &clean_first, "preview damage");
}

#[test]
fn compact_exact_damage_is_refused_before_exact_with_clean_first_picture() {
    let (dir, base, _clean, clean_first) = compact_first_picture_fixture();
    let Some((_, stages, first, result)) = compact_damaged_path(&dir, &base, "exact") else { return };
    assert_eq!(stages, [LocalStageKind::FirstPose, LocalStageKind::Preview], "exact damage: first and preview only");
    assert!(result.is_err(), "exact damage: must refuse before exact motion");
    assert_same_first_picture(&first.expect("first picture"), &clean_first, "exact damage");
}

#[test]
fn compact_device_and_recovery_damage_keep_first_picture_clean() {
    let (dir, base, _clean, clean_first) = compact_first_picture_fixture();
    for key in ["plates", "analog"] {
        let Some((_, _, first, result)) = compact_damaged_path(&dir, &base, key) else { continue };
        let read = result.unwrap_or_else(|error| panic!("{key}: open must defer devices: {error}"));
        assert_same_first_picture(&first.expect("first picture"), &clean_first, key);
        assert!(read.analog.expect("deferred analog job").run().is_err(), "{key}: device read must refuse");
    }
    for key in ["recovery", "first_points"] {
        let Some((path, _, first, result)) = compact_damaged_path(&dir, &base, key) else { continue };
        result.unwrap_or_else(|error| panic!("{key}: open must not read {key}: {error}"));
        assert_same_first_picture(&first.expect("first picture"), &clean_first, key);
        assert!(crate::takm::first_points(&path, &std::sync::atomic::AtomicBool::new(false)).is_err(), "{key}: first_points must refuse");
        if key == "recovery" {
            assert!(crate::takm::verify_fixed(&path).is_err(), "recovery: verify_fixed must refuse");
        }
    }
}

#[test]
fn compact_open_parses_marker_metadata_and_devices_once() {
    let dir = crate::test_support::TempDir::new("compact_parse_once");
    let path = dir.join("compact_parse_once.takm");
    std::fs::write(&path, crate::takm::v2::compact_pair_archive(30)).unwrap();
    super::super::reset_parse_counts();
    let _read = read_take_staged(&path, false, |_| Ok(())).unwrap();
    assert_eq!(super::super::parse_counts(), (1, 1), "compact staged open parses marker metadata and devices once");
    super::super::reset_parse_counts();
    let _local = read_take_staged_local(&path, false, |_| Ok(()), || Ok(())).unwrap();
    assert_eq!(super::super::parse_counts(), (1, 1), "compact local open parses marker metadata and devices once");
}

#[test]
fn compact_local_open_read_budget_and_deferred_first_points() {
    let dir = crate::test_support::TempDir::new("compact_budget");
    let path = dir.join("budget.takm");
    let bytes = crate::takm::v2::compact_pair_archive(4000);
    std::fs::write(&path, &bytes).unwrap();
    let ranges = compact_slice_ranges(&bytes);
    let (_, fp_start, fp_end) = ranges.iter().find(|(key, _, _)| key == "first_points").expect("first_points slice");
    assert!(*fp_start as u64 >= 64 * 1024, "first_points slice starts beyond the front piece");
    let file = File::open(&path).unwrap();
    let trace = read_count::start(&file);
    let read = read_take_staged_local(&path, false, |_| Ok(()), || Ok(())).unwrap();
    let still = trace.reads_before(read_count::Mark::Still).len();
    let exact = trace.reads_before(read_count::Mark::Exact).len();
    let open_reads = trace.reads();
    eprintln!("compact local open reads: still {still}, exact {exact}");
    let fp_range = [(*fp_start as u64, *fp_end as u64)];
    assert_eq!(overlap(&open_reads, &fp_range), 0, "open reads first points: {open_reads:?}");
    assert!(still <= 6, "still reads {still} (limit 6)");
    assert!(exact <= 9, "exact reads {exact} (limit 9)");
    assert!(read.first_points.is_some(), "compact open keeps first-points facts");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let (input, origin) = crate::takm::first_points(&path, &cancel).unwrap().expect("first points command");
    assert_eq!(origin, crate::takm::FirstPointsOrigin::Recorded);
    assert_eq!(input.tracks.len(), read.take.trajectories.len());
    let after = trace.reads();
    read_count::stop(&trace);
    assert!(overlap(&after, &fp_range) > 0, "first points read when the command asks");
    let file = File::open(&path).unwrap();
    let archive = Archive::open(&file, file.metadata().unwrap().len()).unwrap();
    let trace = read_count::start(&file);
    let shared = read_take_staged_local_opened(&path, &file, &archive, false, |_| Ok(()), || Ok(())).unwrap();
    let shared_still = trace.reads_before(read_count::Mark::Still).len();
    let shared_exact = trace.reads_before(read_count::Mark::Exact).len();
    let shared_reads = trace.reads();
    read_count::stop(&trace);
    assert_eq!(overlap(&shared_reads, &fp_range), 0, "shared open reads first points");
    assert!(shared_still <= 6, "shared still reads {shared_still} (limit 6)");
    assert!(shared_exact <= 9, "shared exact reads {shared_exact} (limit 9)");
    assert_eq!(shared.first_points, read.first_points);
}

#[test]
fn compact_first_points_command_matches_present_state_and_refuses_damage() {
    let dir = crate::test_support::TempDir::new("compact_fp_cmd");
    let bytes = crate::takm::v2::compact_pair_archive(30);
    let path = dir.join("fp.takm");
    std::fs::write(&path, &bytes).unwrap();
    let take = crate::tak::read_take(&path).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let (input, origin) = crate::takm::first_points(&path, &cancel).unwrap().expect("first points");
    assert_eq!(origin, crate::takm::FirstPointsOrigin::Recorded);
    assert_eq!(input.first_frame, take.start_frame as u32);
    assert_eq!(input.last_frame, take.end_frame as u32);
    assert_eq!(input.frame_rate.map(f64::to_bits), Some(take.frame_rate.to_bits()));
    assert_eq!(input.tracks.len(), take.trajectories.len());
    for track in &input.tracks {
        let trajectory = take.trajectories.iter().find(|t| Some(t.uid) == track.uid).expect("track uid");
        assert_eq!(track.frames, trajectory.frames);
        assert_eq!(
            track.positions.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>(),
            trajectory.xyz.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>()
        );
    }
    let hybrid = crate::takm::v2::compact_pair_hybrid(30);
    let hpath = dir.join("fp_hybrid.takm");
    std::fs::write(&hpath, &hybrid).unwrap();
    assert!(crate::takm::first_points(&hpath, &cancel).unwrap().is_none(), "hybrid has no compact first points");
    let imported = crate::takm::v2::compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Imported).unwrap();
    let ipath = dir.join("fp_imported.takm");
    std::fs::write(&ipath, &imported).unwrap();
    let (_, imported_origin) = crate::takm::first_points(&ipath, &cancel).unwrap().expect("imported first points");
    assert_eq!(imported_origin, crate::takm::FirstPointsOrigin::Imported);
    for (key, start, end) in compact_slice_ranges(&bytes) {
        if end == start { continue; }
        let mut damaged = bytes.clone();
        damaged[start + (end - start) / 2] ^= 1;
        let dpath = dir.join(format!("fp_damaged_{key}.takm"));
        std::fs::write(&dpath, &damaged).unwrap();
        assert!(crate::takm::first_points(&dpath, &cancel).is_err(), "{key}: damaged first points must be refused");
    }
    let cancelled = std::sync::atomic::AtomicBool::new(true);
    assert!(crate::takm::first_points(&path, &cancelled).is_err(), "cancelled first points must be refused");
}

#[test]
fn compact_deferred_job_after_save_refreshes_emg_devices() {
    let dir = crate::test_support::TempDir::new("compact_save_followup");
    let path = dir.join("sample.takm");
    std::fs::write(&path, crate::takm::v2::compact_pair_archive(30)).unwrap();
    let job = deferred_job_after_save(&path).unwrap().expect("non-plate device job");
    let (devices, warning) = job.run().unwrap();
    assert_eq!(warning, None);
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[1].channels.len(), 2);
    assert_eq!(devices[1].channels[0].values.len(), 30);
}

fn compare_compact_pair(ordinary: &Path, compact: &Path) {
    let (read_old, stages_old) = read_staged(ordinary, true);
    let (read_new, stages_new) = read_staged(compact, true);
    assert_eq!(
        stages_new.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        stages_old.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        "pair stage kinds"
    );
    let old_full = crate::tak::read_take(ordinary).unwrap();
    for (kind, take) in &stages_new {
        assert_stage_matches_ordinary_norm(take, &old_full, *kind, "pair stage");
    }
    assert_take_data_equal(&read_new.take, &read_old.take, "pair exact take");
    let facts = read_new.first_points.expect("compact pair facts");
    assert!(read_old.first_points.is_none(), "ordinary pair has no facts");
    let new_view = crate::view_data::ViewData::build(read_new.take).with_first_points(Some(facts));
    let old_view = crate::view_data::ViewData::build(read_old.take);
    assert_view_data_equal(&new_view, &old_view, "pair view data");
    assert_eq!(new_view.first_points, Some(facts));
    assert!(old_view.first_points.is_none());
    assert_eq!(
        crate::takm::read_comments(compact).unwrap().events,
        crate::takm::read_comments(ordinary).unwrap().events,
        "pair comments"
    );
    assert_eq!(crate::takm::actions::list(compact).unwrap(), crate::takm::actions::list(ordinary).unwrap(), "pair actions");
}

#[test]
fn compact_pair_comparison_helper_matches_our_pair() {
    let dir = crate::test_support::TempDir::new("compact_pair_helper");
    let (ordinary, compact) = compact_pair_with_tail(&dir, "pair");
    compare_compact_pair(&ordinary, &compact);
}

#[test]
#[ignore = "requires TAKM_COMPACT_PAIRS folder with NAME.old.takm and NAME.new.takm"]
fn takm_compact_pairs_match() {
    let folder = std::env::var("TAKM_COMPACT_PAIRS").expect("TAKM_COMPACT_PAIRS folder");
    let mut pairs: Vec<(String, PathBuf)> = std::fs::read_dir(&folder)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?.to_string();
            let base = name.strip_suffix(".new.takm")?.to_string();
            Some((base, path))
        })
        .collect();
    pairs.sort();
    assert!(!pairs.is_empty(), "no NAME.new.takm pairs in {folder}");
    for (index, (base, new)) in pairs.iter().enumerate() {
        let old = Path::new(&folder).join(format!("{base}.old.takm"));
        assert!(old.is_file(), "missing {}", old.display());
        compare_compact_pair(&old, new);
        println!("pair {}: ok", index + 1);
    }
}

// ───────────────────────── Compact open timing ──────────────────────────

const COMPACT_OPEN_TIMING_VERSION: &str = "v2";
const COMPACT_OPEN_TIMING_ROUNDS: usize = 15;
const COMPACT_OPEN_TIMING_SIZES: [u32; 2] = [4_504, 32_000];
const COMPACT_OPEN_TIMING_MARKERS: usize = 47;
const COMPACT_OPEN_TIMING_PLATES: usize = 5;
const COMPACT_OPEN_TIMING_PLATE_CHANNELS: usize = 6;
const COMPACT_OPEN_TIMING_ANALOG_CHANNELS: usize = 4;
const COMPACT_OPEN_TIMING_SAMPLES_PER_FRAME: u32 = 10;
const COMPACT_OPEN_TIMING_DEVICES: usize = COMPACT_OPEN_TIMING_PLATES + 1;
const COMPACT_OPEN_TIMING_DEVICE_CHANNELS: usize =
    COMPACT_OPEN_TIMING_PLATES * COMPACT_OPEN_TIMING_PLATE_CHANNELS + COMPACT_OPEN_TIMING_ANALOG_CHANNELS;

#[derive(Clone, Copy)]
struct CompactOpenSample {
    catalog_manifest_ms: f64,
    first_picture_ms: f64,
    exact_motion_ms: f64,
    devices_ms: f64,
    trajectories: usize,
    devices: usize,
    device_channels: usize,
    start_frame: i64,
    end_frame: i64,
    has_first_points: bool,
    warnings: usize,
}

fn compact_open_median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Stable per-user cache directory for the generated timing fixtures. Bump the version tag
/// above whenever the fixture shape changes.
fn compact_open_fixture_dir() -> PathBuf {
    std::env::temp_dir().join("tak_viewer_compact_open_timing")
}

fn compact_open_fixture_paths(frames: u32) -> (PathBuf, PathBuf) {
    let dir = compact_open_fixture_dir();
    let base = format!("compact_open_timing_{}_{frames}", COMPACT_OPEN_TIMING_VERSION);
    (dir.join(format!("{base}_ordinary.takm")), dir.join(format!("{base}_compact.takm")))
}

/// Write through a same-directory temporary file so another reader never sees a partial
/// fixture. A concurrent generator that wins the rename is kept.
fn compact_open_write_atomic(path: &Path, bytes: &[u8]) {
    let dir = path.parent().expect("fixture path has a parent");
    std::fs::create_dir_all(dir).unwrap();
    let name = path.file_name().unwrap().to_string_lossy();
    let temp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes).unwrap();
    match std::fs::rename(&temp, path) {
        Ok(()) => {}
        Err(_) if path.is_file() => {
            let _ = std::fs::remove_file(&temp);
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            panic!("fixture rename failed for {}: {error}", path.display());
        }
    }
}

fn compact_open_fixtures(frames: u32) -> (PathBuf, PathBuf) {
    let (ordinary, compact) = compact_open_fixture_paths(frames);
    if ordinary.is_file() && compact.is_file() {
        return (ordinary, compact);
    }
    let ordinary_bytes = if ordinary.is_file() {
        std::fs::read(&ordinary).unwrap()
    } else {
        let legacy = compact_open_legacy_takm(frames);
        let mut bytes = Vec::new();
        crate::takm::write_v2_from_v1(&mut bytes, &legacy).unwrap();
        drop(legacy);
        compact_open_write_atomic(&ordinary, &bytes);
        bytes
    };
    if !compact.is_file() {
        let bytes = crate::takm::v2::compact_from_hybrid(&ordinary_bytes, crate::takm::FirstPointsOrigin::Recorded).unwrap();
        compact_open_write_atomic(&compact, &bytes);
    }
    (ordinary, compact)
}

/// Build the layout-1 stream table directly from Nodes.dat, MetaData.dat and Channels.dat
/// instead of wrapping the fixture in a large compound file.
fn compact_open_legacy_takm(frames: u32) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let frame_count = frames as usize;
    let estimated_channels = COMPACT_OPEN_TIMING_MARKERS * (frame_count * 16 + 128)
        + COMPACT_OPEN_TIMING_DEVICE_CHANNELS
            * (frame_count * COMPACT_OPEN_TIMING_SAMPLES_PER_FRAME as usize * 8 + 128);
    let mut body = Vec::with_capacity(
        crate::takm::HEADER_LEN as usize
            + estimated_channels
            + 600_000
            + 4096
            + crate::takm::SEAL_LEN as usize
            + crate::comments::header_line().len(),
    );
    body.resize(crate::takm::HEADER_LEN as usize, 0);
    let nodes_at = body.len() as u64;
    compact_open_push_nodes(&mut body);
    let nodes_len = body.len() as u64 - nodes_at;
    let meta_at = body.len() as u64;
    compact_open_push_meta(&mut body, frames);
    let meta_len = body.len() as u64 - meta_at;
    let channels_at = body.len() as u64;
    compact_open_push_channels(&mut body, frames);
    let channels_len = body.len() as u64 - channels_at;
    let table = serde_json::to_vec(&serde_json::json!({
        "format": "takm",
        "layout": crate::takm::LAYOUT,
        "made_by": format!("tak_viewer {}", env!("CARGO_PKG_VERSION")),
        "made_at": "test",
        "source": {
            "name": "compact_open_timing.tak",
            "size": nodes_len + meta_len + channels_len + 2048,
            "sha256": "0".repeat(64),
        },
        "streams": [
            {"name": "Nodes.dat", "index": 0, "offset": nodes_at, "size": nodes_len},
            {"name": "MetaData.dat", "index": 1, "offset": meta_at, "size": meta_len},
            {"name": "Channels.dat", "index": 2, "offset": channels_at, "size": channels_len},
        ],
        "dropped": [],
    })).unwrap();
    let table_at = body.len() as u64;
    body.extend_from_slice(&table);
    let fixed = body.len() as u64;
    body[..8].copy_from_slice(&crate::takm::MAGIC);
    body[8..12].copy_from_slice(&crate::takm::LAYOUT.to_le_bytes());
    body[16..24].copy_from_slice(&table_at.to_le_bytes());
    body[24..32].copy_from_slice(&(table.len() as u64).to_le_bytes());
    body[32..40].copy_from_slice(&fixed.to_le_bytes());
    let seal = Sha256::digest(&body);
    body.extend_from_slice(&seal);
    body.extend_from_slice(crate::comments::header_line().as_bytes());
    body
}

fn compact_open_marker_uid(marker: usize) -> Uid {
    [marker as u8 + 1; 16]
}

fn compact_open_device_uid(device: usize) -> Uid {
    [0x80 + device as u8; 16]
}

/// About 4,900 bytes of realistic marker properties per node, as in a long Motive node record.
fn compact_open_marker_json(name: &str) -> String {
    let mut props = vec![
        serde_json::json!({"name": "NodeName", "value": name}),
        serde_json::json!({"name": "NodeType", "value": "Marker"}),
        serde_json::json!({"name": "NodeDescription", "value": "Passive retroreflective optical marker tracked by the capture array"}),
        serde_json::json!({"name": "NodeVisible", "value": "true"}),
        serde_json::json!({"name": "NodeSelected", "value": "false"}),
        serde_json::json!({"name": "NodeLocked", "value": "false"}),
        serde_json::json!({"name": "NodeColor", "value": "0.900000, 0.200000, 0.200000, 1.000000"}),
        serde_json::json!({"name": "NodeLabeled", "value": "true"}),
        serde_json::json!({"name": "NodeActive", "value": "true"}),
        serde_json::json!({"name": "MarkerSize", "value": "0.012000"}),
        serde_json::json!({"name": "MarkerSizeUnits", "value": "meters"}),
        serde_json::json!({"name": "MarkerSizeTolerance", "value": "0.000100"}),
        serde_json::json!({"name": "MarkerColorRGB", "value": "229, 51, 51"}),
        serde_json::json!({"name": "MarkerColorSource", "value": "Motive palette"}),
        serde_json::json!({"name": "MarkerLabelMode", "value": "Automatic"}),
        serde_json::json!({"name": "MarkerTrajectoryMode", "value": "Continuous"}),
        serde_json::json!({"name": "MarkerTrajectoryRevision", "value": "1"}),
        serde_json::json!({"name": "MarkerTrajectoryStatus", "value": "Tracked"}),
        serde_json::json!({"name": "MarkerPredictionEnabled", "value": "false"}),
        serde_json::json!({"name": "MarkerSmoothingEnabled", "value": "false"}),
        serde_json::json!({"name": "MarkerFilterEnabled", "value": "false"}),
        serde_json::json!({"name": "MarkerResidual", "value": "0.000000"}),
        serde_json::json!({"name": "MarkerConfidence", "value": "0.999000"}),
        serde_json::json!({"name": "MarkerContributionCount", "value": "6"}),
        serde_json::json!({"name": "MarkerCameraMask", "value": "0000000000000000"}),
        serde_json::json!({"name": "MarkerExposure", "value": "0.002000"}),
        serde_json::json!({"name": "MarkerThreshold", "value": "0.050000"}),
        serde_json::json!({"name": "MarkerGain", "value": "1.000000"}),
        serde_json::json!({"name": "MarkerCalibrationName", "value": "Capture Volume A"}),
        serde_json::json!({"name": "MarkerCalibrationRevision", "value": "4"}),
        serde_json::json!({"name": "MarkerCalibrationUnits", "value": "meters"}),
        serde_json::json!({"name": "MarkerCalibrationCoordinateSystem", "value": "Y-up, right-handed"}),
        serde_json::json!({"name": "MarkerTrackingVolume", "value": "Full volume"}),
        serde_json::json!({"name": "MarkerTrackingRate", "value": "100.000000"}),
        serde_json::json!({"name": "MarkerTrackingTimestamp", "value": "0.000000"}),
        serde_json::json!({"name": "MarkerTrackingFrame", "value": "0"}),
        serde_json::json!({"name": "MarkerTrackingSource", "value": "Optical"}),
        serde_json::json!({"name": "MarkerTrackingQuality", "value": "High"}),
        serde_json::json!({"name": "MarkerTrackingLatency", "value": "0.000000"}),
        serde_json::json!({"name": "MarkerGroupName", "value": "Unlabeled"}),
        serde_json::json!({"name": "MarkerGroupIndex", "value": "0"}),
        serde_json::json!({"name": "MarkerAssetName", "value": "None"}),
        serde_json::json!({"name": "MarkerAssetRevision", "value": "0"}),
        serde_json::json!({"name": "MarkerSkeletonName", "value": "None"}),
        serde_json::json!({"name": "MarkerSkeletonSlot", "value": "0"}),
        serde_json::json!({"name": "MarkerSkeletonParent", "value": "00000000000000000000000000000000"}),
        serde_json::json!({"name": "MarkerSkeletonJoint", "value": "0"}),
        serde_json::json!({"name": "MarkerSkeletonTemplate", "value": "0"}),
        serde_json::json!({"name": "MarkerSkeletonVersion", "value": "0"}),
        serde_json::json!({"name": "MarkerHardwareModel", "value": "Flex 13"}),
        serde_json::json!({"name": "MarkerHardwareSerial", "value": "FL13-000000"}),
        serde_json::json!({"name": "MarkerHardwareFirmware", "value": "3.1.0"}),
        serde_json::json!({"name": "MarkerSoftwareName", "value": "Motive"}),
        serde_json::json!({"name": "MarkerSoftwareVersion", "value": "3.1.0"}),
        serde_json::json!({"name": "MarkerFileVersion", "value": "2"}),
        serde_json::json!({"name": "MarkerFileRevision", "value": "1"}),
        serde_json::json!({"name": "MarkerFileDescription", "value": "Recorded optical marker node descriptor"}),
        serde_json::json!({"name": "MarkerMetadataRevision", "value": "1"}),
        serde_json::json!({"name": "MarkerMetadataStatus", "value": "Complete"}),
        serde_json::json!({"name": "MarkerMetadataChecksum", "value": "00000000000000000000000000000000"}),
    ];
    for index in 0..13 {
        props.push(serde_json::json!({
            "name": format!("MarkerCameraContribution {index:02}"),
            "value": format!("camera={index:02}; rays=6; residual=0.000000; status=tracked"),
        }));
    }
    for index in 0..6 {
        props.push(serde_json::json!({
            "name": format!("MarkerRayIntersection {index}"),
            "value": "x=0.000000; y=0.000000; z=0.000000; error=0.000000",
        }));
    }
    serde_json::to_string(&serde_json::json!({"properties": props})).unwrap()
}

fn compact_open_push_marker_node(out: &mut Vec<u8>, marker: usize) {
    let text = compact_open_marker_json(&format!("Marker {:02}", marker + 1));
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(b"\x06\x00Marker");
    out.extend((units.len() as u16).to_le_bytes());
    for unit in units {
        out.extend(unit.to_le_bytes());
    }
    out.extend_from_slice(&crate::tak::nodes::MARKER_PREFIX);
    out.extend(compact_open_marker_uid(marker));
    out.extend_from_slice(&crate::tak::nodes::MARKER_MIDDLE);
    out.extend([0u8; 16]);
    out.extend(0u32.to_le_bytes());
}

fn compact_open_push_plate_node(out: &mut Vec<u8>, plate: usize) {
    use crate::biomech::cop::COMPONENTS;
    let names = ["AMTI 12361R", "AMTI 10820M", "Bertec 0", "Force Plate 4", "Force Plate 5"];
    let name = names[plate.min(names.len() - 1)];
    let center_x = -0.8 + plate as f32 * 0.4;
    let corners = [(-0.2, 0.3), (-0.2, -0.3), (0.2, -0.3), (0.2, 0.3)];
    let mut props = vec![
        serde_json::json!({"name": "NodeName", "value": name}),
        serde_json::json!({"name": "DeviceNode_DeviceType", "value": "2"}),
        serde_json::json!({"name": "DeviceNode_Order", "value": (plate + 1).to_string()}),
        serde_json::json!({"name": "DeviceNode_ChannelCount", "value": "6"}),
        serde_json::json!({"name": "DeviceNode_Rate", "value": "1000"}),
        serde_json::json!({"name": "DeviceNode_Multiple", "value": "10"}),
        serde_json::json!({"name": "DeviceNode_UseWorldOrigin", "value": "true"}),
        serde_json::json!({"name": "DeviceNode_ElectricalOriginOffset", "value": "0,0,0"}),
        serde_json::json!({"name": "DeviceNode_ForceVectorDisplayScale", "value": "0.001"}),
        serde_json::json!({"name": "DeviceNode_ForceVectorThreshold", "value": "10"}),
    ];
    for (index, (dx, z)) in corners.into_iter().enumerate() {
        props.push(serde_json::json!({
            "name": format!("DeviceNode_Corner {index}"),
            "value": format!("{:.3},0.000,{:.3}", center_x + dx, z),
        }));
    }
    let text = format!("{{\n    \"properties\": {}\n}}", serde_json::to_string(&props).unwrap());
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(b"\x0a\x00ForcePlate");
    out.extend((units.len() as u16).to_le_bytes());
    for unit in units {
        out.extend(unit.to_le_bytes());
    }
    out.extend_from_slice(&crate::tak::nodes::MARKER_PREFIX);
    out.extend(compact_open_device_uid(plate));
    out.push(5);
    out.extend(COMPACT_OPEN_TIMING_SAMPLES_PER_FRAME.to_le_bytes());
    out.extend((COMPACT_OPEN_TIMING_PLATE_CHANNELS as u32).to_le_bytes());
    for (index, (label, unit)) in COMPONENTS.into_iter().enumerate() {
        out.extend((index as u32).to_le_bytes());
        for value in [label, unit] {
            let units: Vec<u16> = value.encode_utf16().collect();
            out.extend((units.len() as u16).to_le_bytes());
            for word in units {
                out.extend(word.to_le_bytes());
            }
        }
        out.extend([0u8; 20]);
    }
}

fn compact_open_push_nodes(out: &mut Vec<u8>) {
    for marker in 0..COMPACT_OPEN_TIMING_MARKERS {
        compact_open_push_marker_node(out, marker);
    }
    for plate in 0..COMPACT_OPEN_TIMING_PLATES {
        compact_open_push_plate_node(out, plate);
    }
    out.extend(device_node_with(
        compact_open_device_uid(COMPACT_OPEN_TIMING_PLATES),
        1,
        "Analog Device 1",
        &[
            ("DeviceNode_ChannelCount", "4"),
            ("DeviceNode_Rate", "1000"),
            ("DeviceNode_Multiple", "10"),
        ],
    ));
}

fn compact_open_push_meta(out: &mut Vec<u8>, frames: u32) {
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>\
         <property><name>FrameRate</name><value>100</value></property>\
         <property><name>Progress</name><value>7</value></property></properties>",
        frames - 1
    );
    out.extend([0u8; 6]);
    for unit in xml.encode_utf16() {
        out.extend(unit.to_le_bytes());
    }
}

fn compact_open_marker_present(marker: usize, frame: u32) -> bool {
    frame == 0 || ((frame as usize + marker * 7) % 997) >= 3
}

fn compact_open_noisy(seed: &mut u64, value: f32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    f32::from_bits(value.to_bits() ^ ((*seed as u32) & 0x7))
}

fn compact_open_push_marker_channel(out: &mut Vec<u8>, marker: usize, frames: u32) {
    let present = |frame: u32| compact_open_marker_present(marker, frame);
    let count = (0..frames).filter(|&frame| present(frame)).count() as u32;
    out.extend_from_slice(crate::tak::channels::TRANSLATION);
    out.extend(compact_open_marker_uid(marker));
    out.extend([0u8; 12]);
    out.extend(count.to_le_bytes());
    let mut seed = ((marker as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1;
    let base = [
        0.10 * (marker as f32 % 10.0) - 0.45,
        0.95 + 0.02 * (marker as f32 % 7.0),
        0.08 * (marker as f32 % 9.0) - 0.32,
    ];
    for frame in 0..frames {
        if !present(frame) {
            continue;
        }
        out.extend(frame.to_le_bytes());
        let t = frame as f32 * 0.01 + marker as f32 * 0.31;
        let xyz = [
            base[0] + 0.04 * t.sin(),
            base[1] + 0.03 * (t * 1.3).cos(),
            base[2] + 0.05 * (t * 0.7).sin(),
        ];
        for value in xyz {
            out.extend(compact_open_noisy(&mut seed, value).to_le_bytes());
        }
    }
}

fn compact_open_push_analog_channel(
    out: &mut Vec<u8>,
    name: &str,
    uid: Uid,
    frames: u32,
    device: usize,
    channel: usize,
) {
    out.extend(14u16.to_le_bytes());
    out.extend_from_slice(b"Float16Channel");
    out.push(4);
    let units: Vec<u16> = name.encode_utf16().collect();
    out.extend((units.len() as u16).to_le_bytes());
    for unit in units {
        out.extend(unit.to_le_bytes());
    }
    out.extend(uid);
    out.extend([0u8; 64]);
    out.extend(frames.to_le_bytes());
    let mut seed = (((device as u64 + 1) * 0x100 + channel as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1;
    let (base, amplitude) = if device < COMPACT_OPEN_TIMING_PLATES {
        let bases = [12.0f32, -8.0, 680.0, 2.0, -1.5, 0.7];
        let amplitudes = [18.0f32, 14.0, 35.0, 3.0, 2.5, 1.2];
        let scale = 1.0 + device as f32 * 0.03;
        (bases[channel] * scale, amplitudes[channel])
    } else {
        (0.5 + channel as f32 * 0.3, 0.2 + channel as f32 * 0.05)
    };
    let rate = 0.0015 + channel as f32 * 0.0002;
    // Motive stores multi-sample devices as 16-slot rows: the first ten slots carry the
    // samples of this frame; the remaining six stay constant.
    for frame in 0..frames {
        out.extend(frame.to_le_bytes());
        for slot in 0..16 {
            if slot < COMPACT_OPEN_TIMING_SAMPLES_PER_FRAME as usize {
                let t = frame as f32 * rate + (device * 6 + channel) as f32 * 0.17 + slot as f32 * 0.05;
                let value = base + amplitude * t.sin();
                out.extend(compact_open_noisy(&mut seed, value).to_le_bytes());
            } else {
                out.extend(0.0f32.to_le_bytes());
            }
        }
    }
}

fn compact_open_push_channels(out: &mut Vec<u8>, frames: u32) {
    out.extend_from_slice(&crate::tak::channels::CHANNELS_HEADER);
    let count = COMPACT_OPEN_TIMING_MARKERS + COMPACT_OPEN_TIMING_DEVICE_CHANNELS;
    out.extend((count as u32).to_le_bytes());
    // Recorded takes hold one marker, then the devices, then the other markers.
    compact_open_push_marker_channel(out, 0, frames);
    for plate in 0..COMPACT_OPEN_TIMING_PLATES {
        let uid = compact_open_device_uid(plate);
        for channel in 0..COMPACT_OPEN_TIMING_PLATE_CHANNELS {
            compact_open_push_analog_channel(
                out,
                &format!("AnalogChannel{channel}"),
                uid,
                frames,
                plate,
                channel,
            );
        }
    }
    let analog_uid = compact_open_device_uid(COMPACT_OPEN_TIMING_PLATES);
    for channel in 0..COMPACT_OPEN_TIMING_ANALOG_CHANNELS {
        compact_open_push_analog_channel(
            out,
            &format!("AnalogChannel{channel}"),
            analog_uid,
            frames,
            COMPACT_OPEN_TIMING_PLATES,
            channel,
        );
    }
    for marker in 1..COMPACT_OPEN_TIMING_MARKERS {
        compact_open_push_marker_channel(out, marker, frames);
    }
}

fn compact_open_time(path: &Path) -> CompactOpenSample {
    let catalog_manifest_ms = {
        let started = std::time::Instant::now();
        let file = File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = Archive::open(&file, len).unwrap();
        let _decoder = archive.decoder().unwrap();
        started.elapsed().as_secs_f64() * 1000.0
    };
    let opening_start = std::time::Instant::now();
    let mut first_picture_ms = None;
    let read = read_take_staged_local(
        path,
        false,
        |stage| {
            if stage.kind == LocalStageKind::FirstPose {
                first_picture_ms = Some(opening_start.elapsed().as_secs_f64() * 1000.0);
            }
            Ok(())
        },
        || Ok(()),
    ).unwrap();
    let exact_motion_ms = opening_start.elapsed().as_secs_f64() * 1000.0;
    let first_picture_ms = first_picture_ms.expect("first pose published");
    let trajectories = read.take.trajectories.len();
    let start_frame = read.take.start_frame;
    let end_frame = read.take.end_frame;
    let has_first_points = read.first_points.is_some();
    let (startup, lazy) = read.analog.expect("deferred analog job").split();
    let (devices, warning) = startup.run().unwrap();
    let lazy = lazy.expect("deferred non-plate analog job");
    let (loaded, lazy_warning) = lazy.run().unwrap();
    let devices_ms = opening_start.elapsed().as_secs_f64() * 1000.0;
    let device_channels = devices
        .iter()
        .chain(loaded.iter())
        .flat_map(|device| &device.channels)
        .filter(|channel| !channel.values.is_empty())
        .count();
    CompactOpenSample {
        catalog_manifest_ms,
        first_picture_ms,
        exact_motion_ms,
        devices_ms,
        trajectories,
        devices: devices.len(),
        device_channels,
        start_frame,
        end_frame,
        has_first_points,
        warnings: usize::from(warning.is_some()) + usize::from(lazy_warning.is_some()),
    }
}

fn compact_open_check(sample: &CompactOpenSample, frames: u32, form: &str) {
    let context = format!("{form} {frames} frames");
    assert_eq!(sample.trajectories, COMPACT_OPEN_TIMING_MARKERS, "{context}: marker count");
    assert_eq!(sample.devices, COMPACT_OPEN_TIMING_DEVICES, "{context}: device count");
    assert_eq!(sample.device_channels, COMPACT_OPEN_TIMING_DEVICE_CHANNELS, "{context}: loaded device channels");
    assert_eq!((sample.start_frame, sample.end_frame), (0, i64::from(frames) - 1), "{context}: frame range");
    assert_eq!(sample.has_first_points, form == "compact", "{context}: first-points facts");
    assert_eq!(sample.warnings, 0, "{context}: unexpected warnings");
}

/// Open one made-up take in both packed forms and print median timings in milliseconds.
/// Fixtures are cached in the system temporary directory and reused across runs.
#[test]
#[ignore = "long timing run; generates cached fixtures and opens each form 15 times"]
fn compact_open_timing() {
    let mut rows = Vec::new();
    for &frames in &COMPACT_OPEN_TIMING_SIZES {
        let (ordinary, compact) = compact_open_fixtures(frames);
        for (form, path) in [("ordinary", ordinary), ("compact", compact)] {
            let warmup = compact_open_time(&path);
            compact_open_check(&warmup, frames, form);
            let mut samples = Vec::with_capacity(COMPACT_OPEN_TIMING_ROUNDS);
            for _ in 0..COMPACT_OPEN_TIMING_ROUNDS {
                samples.push(compact_open_time(&path));
            }
            let medians = [
                compact_open_median(samples.iter().map(|sample| sample.catalog_manifest_ms).collect()),
                compact_open_median(samples.iter().map(|sample| sample.first_picture_ms).collect()),
                compact_open_median(samples.iter().map(|sample| sample.exact_motion_ms).collect()),
                compact_open_median(samples.iter().map(|sample| sample.devices_ms).collect()),
            ];
            rows.push((frames, form, medians));
        }
    }
    eprintln!("compact open timing: median of {} openings (ms)", COMPACT_OPEN_TIMING_ROUNDS);
    eprintln!("ordinary = hybrid layout 2, compact = hybrid-compact-fp-v1");
    eprintln!("{:<8} {:<9} {:>17} {:>14} {:>13} {:>9}", "frames", "form", "catalog+manifest", "first picture", "exact motion", "devices");
    for (frames, form, medians) in rows {
        eprintln!("{:<8} {:<9} {:>17.2} {:>14.2} {:>13.2} {:>9.2}", frames, form, medians[0], medians[1], medians[2], medians[3]);
    }
}

#[test]
fn compact_cut_inside_seal_member_between_stages_is_noticed() {
    let dir = crate::test_support::TempDir::new("compact_cut_seal");
    let base = crate::takm::v2::compact_pair_archive(30);
    let path = dir.join("cut.takm");
    std::fs::write(&path, &base).unwrap();
    let fixed = crate::takm::fixed_len(&path).unwrap();
    let file = File::open(&path).unwrap();
    let hook_path = path.clone();
    read_count::on_mark(&file, read_count::Mark::Still, move || {
        std::fs::OpenOptions::new().write(true).open(&hook_path).unwrap()
            .set_len(fixed + crate::takm::v2::BLOCK as u64 + 32).unwrap();
    });
    let mut stages = Vec::new();
    let error = read_take_staged_local(&path, false, |stage| { stages.push(stage.kind); Ok(()) }, || Ok(()))
        .err()
        .expect("a cut inside the seal member between still and exact must be noticed");
    assert!(error.0.contains("TAKM2 changed during staged read"), "{error:?}");
    assert_eq!(stages, [LocalStageKind::FirstPose]);
}

#[test]
fn verify_checks_compact_first_points_digest() {
    use sha2::{Digest, Sha256};
    let dir = crate::test_support::TempDir::new("compact_verify_fp");
    let source = dir.join("sample.tak");
    std::fs::write(&source, crate::takm::v2::compact_pair_take(30)).unwrap();
    let takm = dir.join("sample.takm");
    let base = crate::takm::v2::compact_pair_archive(30);
    std::fs::write(&takm, &base).unwrap();
    assert_eq!(crate::takm::verify::verify(&takm, None).verdict, crate::takm::verify::Verdict::Identical);
    let fixed = crate::takm::fixed_len(&takm).unwrap() as usize;
    let ranges = compact_slice_ranges(&base);
    let (_, start, end) = ranges.iter().find(|(key, _, _)| key == "first_points").unwrap();
    let mut damaged = base.clone();
    damaged[start + (end - start) / 2] ^= 1;
    let seal = Sha256::digest(&damaged[..fixed]);
    damaged[fixed + 512..fixed + 544].copy_from_slice(&seal);
    std::fs::write(&takm, &damaged).unwrap();
    let auto = crate::takm::verify::verify(&takm, None);
    assert_eq!(auto.verdict, crate::takm::verify::Verdict::Failed,
        "a first_points slice whose catalog digest does not match must fail verification");
}
