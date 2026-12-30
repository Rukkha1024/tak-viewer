//! Product-facing TAKM checks. Generate the independent wire corpus with
//! checks/takm_wire_fixture.py and point TAKM_WIRE_FIXTURES at it for the ignored tests.

#![cfg(feature = "test-support")]

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use tak_core::comments::{self, Event};
use tak_core::sample_tak::{reversed_plate_take, sample_tak_for_label_assignments, sample_tak_with_devices};
use tak_core::tak::{self, Take};
use tak_core::takm::{self, verify::Verdict};
use tak_core::test_support::TempDir;

fn fixture(name: &str) -> PathBuf {
    let root =
        std::env::var_os("TAKM_WIRE_FIXTURES").expect("generate the Python wire corpus first");
    PathBuf::from(root).join(format!("{name}.takm"))
}

fn progress(path: &Path) -> Option<i64> {
    let file = File::open(path).unwrap();
    tak::progress::read(&file, file.metadata().unwrap().len(), || true)
        .unwrap()
        .0
}

fn event_ids(path: &Path) -> Vec<u64> {
    takm::read_comments(path)
        .unwrap()
        .events
        .iter()
        .map(|event| event.id)
        .collect()
}

fn wire_sample_sha() -> String {
    let samples: [[u32; 4]; 4] = [
        [1, 0x8000_0000, 1, 0x7fc0_00ab],
        [2, 0x3f80_0000, 0x4000_0000, 0x4040_0000],
        [8, 0x7f80_0000, 0xff80_0000, 0x7f7f_ffff],
        [9, 0xffc0_00bb, 0, 0x4080_0000],
    ];
    let raw: Vec<u8> = samples
        .into_iter()
        .flatten()
        .flat_map(u32::to_le_bytes)
        .collect();
    format!("{:x}", Sha256::digest(raw))
}

fn assert_wire_sample(take: &Take) {
    assert_eq!(take.meta("Progress"), Some("4"));
    assert_eq!((take.start_frame, take.end_frame), (0, 9));
    assert_eq!(take.trajectories.len(), 1);
    let marker = &take.trajectories[0];
    assert_eq!(marker.name, "Test");
    assert_eq!(&marker.frames[..], &[1, 2, 8, 9]);
    assert_eq!(marker.raw16_sha256, wire_sample_sha());
}

fn f3_bits(v: &[f32; 3]) -> [u32; 3] {
    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]
}

fn assert_staged_matches_ordinary(name: &str, tak: &[u8]) {
    let scratch = TempDir::new("takm_wire_staged");
    let source = scratch.join(format!("{name}.tak"));
    fs::write(&source, tak).unwrap();
    let path = takm::convert(&source, None).unwrap().out;
    let ordinary = tak::read_take(&path).unwrap();
    let mut stages = Vec::new();
    let mut read = tak::fast_read::read_take_staged(&path, true, |stage| {
        stages.push((stage.kind, stage.take));
        Ok(())
    }).unwrap();
    use tak::fast_read::LocalStageKind::{FirstPose, Preview};
    assert_eq!(stages.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [FirstPose, Preview], "{name}: stages");
    let plate_map = read.analog.as_ref().and_then(|job| job.plate_devices().map(<[usize]>::to_vec));
    if let Some(job) = read.analog {
        let (analog, warning) = job.run().unwrap();
        read.take.analog = analog;
        if let Some(warning) = warning { read.take.warnings.push(warning); }
    }
    let staged = read.take;
    assert_eq!(staged.metadata, ordinary.metadata, "{name}: metadata");
    assert_eq!(staged.frame_rate.to_bits(), ordinary.frame_rate.to_bits(), "{name}: rate");
    assert_eq!((staged.start_frame, staged.end_frame), (ordinary.start_frame, ordinary.end_frame), "{name}: frames");
    assert_eq!(staged.warnings, ordinary.warnings, "{name}: warnings");
    assert_eq!(staged.device_names, ordinary.device_names, "{name}: device_names");
    assert_eq!(staged.device_sampling, ordinary.device_sampling, "{name}: device_sampling");
    assert_eq!(staged.trajectories.len(), ordinary.trajectories.len(), "{name}: trajectories");
    for (a, b) in staged.trajectories.iter().zip(&ordinary.trajectories) {
        assert_eq!(
            (a.uid, &a.name, a.parent_uid, a.slot_raw, a.slot, a.kind, a.asset_uid, a.lenient_membership),
            (b.uid, &b.name, b.parent_uid, b.slot_raw, b.slot, b.kind, b.asset_uid, b.lenient_membership),
            "{name}: trajectory"
        );
        assert_eq!(a.frames.as_slice(), b.frames.as_slice(), "{name}: trajectory frames");
        assert_eq!(
            a.xyz.iter().map(|v| f3_bits(v)).collect::<Vec<_>>(),
            b.xyz.iter().map(|v| f3_bits(v)).collect::<Vec<_>>(),
            "{name}: trajectory xyz"
        );
        assert_eq!(a.raw16_sha256, b.raw16_sha256, "{name}: trajectory sha");
    }
    assert_eq!(staged.label_groups.len(), ordinary.label_groups.len(), "{name}: label_groups");
    assert_eq!(staged.label_groups_unread, ordinary.label_groups_unread, "{name}: label_groups_unread");
    assert_eq!(staged.plates.len(), ordinary.plates.len(), "{name}: plates");
    for (a, b) in staged.plates.iter().zip(&ordinary.plates) {
        assert_eq!(
            (&a.name, a.corners.map(|c| f3_bits(&c)), a.device, a.can_draw_arrow),
            (&b.name, b.corners.map(|c| f3_bits(&c)), b.device, b.can_draw_arrow),
            "{name}: plate"
        );
    }
    if let Some(map) = plate_map {
        let want: Vec<usize> = ordinary.plates.iter().map(|p| p.device.unwrap_or(usize::MAX)).collect();
        assert_eq!(map, want, "{name}: plate_devices");
    }
    assert_eq!(staged.analog.len(), ordinary.analog.len(), "{name}: analog");
    for (a, b) in staged.analog.iter().zip(&ordinary.analog) {
        assert_eq!(a.channels.len(), b.channels.len(), "{name}: analog channels");
        for (a, b) in a.channels.iter().zip(&b.channels) {
            assert_eq!((&a.name, &a.kind, a.dim, a.frames.as_slice()), (&b.name, &b.kind, b.dim, b.frames.as_slice()), "{name}: analog channel");
            assert_eq!(
                a.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                b.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                "{name}: analog values"
            );
        }
    }
    for (_kind, stage) in &stages {
        assert_eq!(stage.metadata, ordinary.metadata, "{name}: stage metadata");
        assert_eq!(stage.warnings, ordinary.warnings, "{name}: stage warnings");
        assert_eq!((stage.start_frame, stage.end_frame), (ordinary.start_frame, ordinary.end_frame), "{name}: stage frames");
        assert_eq!(stage.trajectories.len(), ordinary.trajectories.len(), "{name}: stage trajectories");
        for (a, b) in stage.trajectories.iter().zip(&ordinary.trajectories) {
            assert_eq!(
                (a.uid, &a.name, a.parent_uid, a.slot_raw, a.slot, a.kind, a.asset_uid, a.lenient_membership),
                (b.uid, &b.name, b.parent_uid, b.slot_raw, b.slot, b.kind, b.asset_uid, b.lenient_membership),
                "{name}: stage trajectory"
            );
            assert!(a.raw16_sha256.is_empty(), "{name}: stage sha");
        }
        assert!(stage.analog.is_empty() && stage.device_names.is_empty() && stage.device_sampling.is_empty(), "{name}: stage device fields");
    }
}

fn assert_duplicate_ordinals(path: &Path) {
    let index = takm::read_logical_index(path).unwrap();
    let retained: Vec<_> = index
        .streams
        .iter()
        .map(|row| (row.index, row.name.as_str()))
        .collect();
    assert_eq!(
        retained,
        [
            (0, "Nodes.dat"),
            (2, "Calibration.dat"),
            (3, "MetaData.dat"),
            (4, "Channels.dat"),
            (5, "Calibration.dat")
        ]
    );
    assert_eq!(index.dropped.len(), 1);
    assert_eq!(index.dropped[0].index, 1);
    assert_eq!(index.dropped[0].name, "DeviceData/Track 0.trk");
}

fn retry_event() -> Event {
    let operation = "agent-wire-retry";
    let hex: String = operation
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let row = format!(
        "@event:{hex}:2026-11-23T00:00:00+09:00,add,3,Test,9,9,,\"다시, 확인\",1,,legacy|123,,operation={operation}\r\n"
    );
    comments::parse(&row).events.pop().unwrap()
}

#[test]
#[ignore = "requires the independent Python wire corpus"]
fn legacy_v1_read_and_guarded_append_are_compatible() {
    let scratch = TempDir::new("takm_wire_v1");
    let target = scratch.join("legacy.takm");
    fs::copy(fixture("legacy"), &target).unwrap();
    assert_wire_sample(&tak::read_take(&target).unwrap());
    assert_duplicate_ordinals(&target);
    assert_eq!(progress(&target), Some(4));
    assert_eq!(event_ids(&target), [1]);
    assert!(takm::read_comments(&target).unwrap().cut);
    takm::verify_fixed(&target).unwrap();

    let before = fs::read(&target).unwrap();
    takm::append_events(&target, &[retry_event()]).unwrap();
    let after = fs::read(&target).unwrap();
    assert!(after.starts_with(&before));
    takm::append_events(&target, &[retry_event()]).unwrap();
    assert_eq!(fs::read(&target).unwrap(), after);
    assert_eq!(event_ids(&target), [1, 3]);
    takm::verify_fixed(&target).unwrap();
}

#[test]
fn v2_default_writer_recovers_source_by_ordinal_and_keeps_progress() {
    let scratch = TempDir::new("takm_wire_default");
    let source = scratch.join("synthetic.tak");
    let mut bytes = sample_tak_with_devices();
    // Same-length XML substitution keeps every CFB offset and stream size unchanged.
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let rate = utf16("<name>FrameRate</name><value>100</value>");
    let recorded = utf16("<name >Progress</name><value>004</value>");
    assert_eq!(rate.len(), recorded.len());
    let offset = bytes
        .windows(rate.len())
        .position(|part| part == rate)
        .unwrap();
    bytes[offset..offset + rate.len()].copy_from_slice(&recorded);
    fs::write(&source, &bytes).unwrap();

    let original = tak::read_take(&source).unwrap();
    assert_eq!(original.meta("Progress"), Some("004"));
    assert_eq!(progress(&source), Some(4));
    let original_stamp = fs::metadata(&source).unwrap().modified().unwrap();
    let converted = takm::convert(&source, None).unwrap();
    let output = fs::read(&converted.out).unwrap();
    assert!(
        output.starts_with(b"takm.json\0"),
        "new destinations must use layout 2"
    );
    let receipt = takm::verify::verify(&converted.out, Some(&source));
    assert_eq!(receipt.verdict, Verdict::Identical, "{receipt:#?}");
    assert_eq!(receipt.checks.retained_streams.pass, Some(true));
    assert_eq!(receipt.checks.dropped_streams.pass, Some(true));
    assert_eq!(receipt.checks.source_sha256.pass, Some(true));
    assert_eq!(receipt.source_unchanged, Some(true));
    assert_eq!(
        tak::read_take(&converted.out).unwrap().meta("Progress"),
        Some("004")
    );
    assert_eq!(progress(&converted.out), Some(4));
    let summary = scratch.join("summary.json");
    let args = [
        converted.out.to_str().unwrap(),
        "--json",
        summary.to_str().unwrap(),
    ].map(str::to_owned);
    assert_eq!(tak_core::summary_command::run(&args, |arg| PathBuf::from(arg)), 0);
    let [report]: [serde_json::Value; 1] = serde_json::from_slice(&fs::read(summary).unwrap()).unwrap();
    assert_eq!(report["takm"]["source_name"], "synthetic.tak");
    assert_eq!(report["takm"]["seal_ok"], true);
    assert_eq!(report["takm"]["comment_count"], 0);
    assert_eq!(report["file"]["progress"]["value"], 4);
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&source).unwrap().modified().unwrap(),
        original_stamp
    );

    if let Some(python) = std::env::var_os("TAKM_WIRE_PYTHON") {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../checks/takm_wire_fixture.py");
        let result = Command::new(python)
            .args(["-B"])
            .arg(script)
            .arg("inspect")
            .arg(&converted.out)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        eprintln!(
            "Rust archive in Python tarfile: {}",
            String::from_utf8_lossy(&result.stdout)
        );
    }

    assert!(takm::convert(&source, None).is_err());
    assert_eq!(fs::read(&converted.out).unwrap(), output);
}

#[test]
fn v2_append_checks_packed_sha_before_writing_and_keeps_healthy_prefix() {
    let scratch = TempDir::new("takm_wire_packed_sha");
    let source = scratch.join("synthetic.tak");
    fs::write(&source, sample_tak_for_label_assignments()).unwrap();
    let target = takm::convert(&source, None).unwrap().out;
    let healthy = fs::read(&target).unwrap();
    let mut tar = tar::Archive::new(healthy.as_slice());
    let mut catalog = None;
    let mut compact = None;
    let mut seal = None;
    for entry in tar.entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path_bytes().into_owned();
        match path.as_slice() {
            b"takm.json" => {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                catalog = Some(bytes);
            }
            b"compact.bin" => compact = Some(entry.raw_file_position() as usize),
            b"seal.sha256" => {
                seal = Some((
                    entry.raw_header_position() as usize,
                    entry.raw_file_position() as usize,
                ))
            }
            _ => {}
        }
    }
    let catalog: serde_json::Value = serde_json::from_slice(&catalog.unwrap()).unwrap();
    let packed = |key: &str| catalog["parts"][key][1].as_u64().unwrap() as usize;
    let preview = compact.unwrap() + packed("manifest") + packed("presence") + packed("first");
    assert!(packed("preview") > 5, "compact preview slice is too short");
    let (seal_header, seal_payload) = seal.unwrap();
    let mut damaged = healthy.clone();
    damaged[preview + 5] ^= 0x40;
    let digest = Sha256::digest(&damaged[..seal_header]);
    damaged[seal_payload..seal_payload + 32].copy_from_slice(&digest);
    fs::write(&target, &damaged).unwrap();

    let receipt = takm::verify::verify(&target, None);
    assert_eq!(receipt.checks.fixed_seal.pass, Some(true));
    assert_eq!(receipt.verdict, Verdict::Failed);
    assert!(event_ids(&target).is_empty());
    let before = fs::metadata(&target).unwrap().modified().unwrap();
    let event = retry_event();
    let error = takm::append_events(&target, std::slice::from_ref(&event)).unwrap_err();
    assert!(
        error.to_string().contains("packed SHA-256 mismatch (preview)"),
        "{error}"
    );
    assert_eq!(fs::read(&target).unwrap(), damaged);
    assert_eq!(fs::metadata(&target).unwrap().modified().unwrap(), before);

    fs::write(&target, &healthy).unwrap();
    let file = File::open(&target).unwrap();
    let archive = takm::v2::Archive::open(&file, healthy.len() as u64).unwrap();
    let append_at = archive.journal().unwrap().append_offset as usize;
    drop(file);
    takm::append_events(&target, std::slice::from_ref(&event)).unwrap();
    let appended = fs::read(&target).unwrap();
    assert!(appended.starts_with(&healthy[..append_at]));
    assert!(appended.ends_with(&[0; 1024]));
    assert_eq!(event_ids(&target), [3]);
    takm::append_events(&target, &[event]).unwrap();
    assert_eq!(fs::read(&target).unwrap(), appended);
}

#[test]
#[ignore = "requires the independent Python wire corpus"]
fn v2_python_hybrid_and_opaque_read_with_exact_samples_and_comments() {
    let opaque = fixture("opaque");
    assert_wire_sample(&tak::read_take(&opaque).unwrap());
    assert_duplicate_ordinals(&opaque);
    assert_eq!(progress(&opaque), Some(4));
    assert_eq!(
        takm::read_tail_text(&opaque).unwrap(),
        takm::read_tail_text(&fixture("legacy")).unwrap()
    );
    assert_eq!(event_ids(&opaque), [1]);
    takm::verify_fixed(&opaque).unwrap();

    let hybrid = fixture("hybrid");
    assert_wire_sample(&tak::read_take(&hybrid).unwrap());
    assert_wire_sample(&tak::fast_read::read_take_fast(&hybrid, true).unwrap().take);
    assert_duplicate_ordinals(&hybrid);
    assert_eq!(progress(&hybrid), Some(4));
    assert_eq!(event_ids(&hybrid), [1, 2, 3]);
    let receipt = takm::verify::verify(&hybrid, None);
    assert_eq!(receipt.verdict, Verdict::NoSource, "{receipt:#?}");
    takm::verify_fixed(&hybrid).unwrap();
}

#[test]
#[ignore = "requires the independent Python wire corpus"]
fn v2_rejects_corruption_and_invalid_counts_before_editing() {
    takm::verify_fixed(&fixture("hybrid")).expect("valid layout 2 control");
    let scratch = TempDir::new("takm_wire_invalid");
    for name in [
        "fixed_truncated",
        "fixed_bad_seal",
        "fixed_bad_packed",
        "journal_earlier_corrupt",
    ] {
        let target = scratch.join(format!("{name}.takm"));
        let before = fs::read(fixture(name)).unwrap();
        fs::write(&target, &before).unwrap();
        if name.starts_with("fixed_") {
            assert_eq!(
                takm::verify::verify(&target, None).verdict,
                Verdict::Failed,
                "{name}"
            );
        }
        assert!(
            takm::append_events(&target, &[retry_event()]).is_err(),
            "{name}"
        );
        assert_eq!(fs::read(&target).unwrap(), before, "{name}");
    }

    for name in [
        "limit_expanded_u64",
        "limit_zstd_content",
        "limit_blob_u64",
        "limit_pco_short",
        "limit_pco_count",
        "limit_run_wrap",
        "limit_run_overlap",
        "limit_record_product",
    ] {
        assert_eq!(
            takm::verify::verify(&fixture(name), None).verdict,
            Verdict::Failed,
            "{name}"
        );
    }
}

#[test]
#[ignore = "requires the independent Python wire corpus"]
fn v2_recovers_torn_comment_member_and_retries_once() {
    let scratch = TempDir::new("takm_wire_retry");
    let event = retry_event();
    for name in ["journal_torn_header", "journal_torn_payload"] {
        let target = scratch.join(format!("{name}.takm"));
        fs::copy(fixture(name), &target).unwrap();
        assert_eq!(event_ids(&target), [1, 2], "{name}");
        let old_text = takm::read_tail_text(&target).unwrap();
        let torn = fs::read(&target).unwrap();
        let old_boundary = torn.len() / 512 * 512;
        let old_boundary = if name == "journal_torn_payload" {
            old_boundary - 512
        } else {
            old_boundary
        };

        takm::append_events(&target, std::slice::from_ref(&event)).unwrap();
        let repaired = fs::read(&target).unwrap();
        assert_eq!(&repaired[..old_boundary], &torn[..old_boundary]);
        assert!(repaired.ends_with(&[0; 1024]));
        assert_eq!(
            takm::read_tail_text(&target).unwrap(),
            old_text + &comments::encode(&event)
        );
        assert_eq!(event_ids(&target), [1, 2, 3]);
        takm::append_events(&target, std::slice::from_ref(&event)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), repaired);
        takm::verify_fixed(&target).unwrap();
    }
}

#[test]
fn staged_v2_matches_ordinary_reader_for_hybrid_fixture() {
    assert_staged_matches_ordinary("reversed", &reversed_plate_take(false));
    assert_staged_matches_ordinary("labels", &sample_tak_for_label_assignments());
}

#[test]
fn staged_v2_framerate_warning_matches_ordinary_reader() {
    let utf16 = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    for (name, old, new, expected) in [
        ("missing", "<name>FrameRate</name>", "<name>FrameRatX</name>", "FrameRate missing; frame_rate set to 0"),
        (
            "bad",
            "<name>FrameRate</name><value>100</value>",
            "<name>FrameRate</name><value>abc</value>",
            "FrameRate unreadable (could not convert string to float: \"abc\"); frame_rate set to 0",
        ),
    ] {
        let mut bytes = sample_tak_for_label_assignments();
        let old = utf16(old);
        let new = utf16(new);
        assert_eq!(old.len(), new.len());
        let at = bytes.windows(old.len()).position(|w| w == old).unwrap();
        bytes[at..at + old.len()].copy_from_slice(&new);
        let scratch = TempDir::new("takm_wire_staged_rate");
        let source = scratch.join(format!("{name}.tak"));
        fs::write(&source, &bytes).unwrap();
        let path = takm::convert(&source, None).unwrap().out;
        let ordinary = tak::read_take(&path).unwrap();
        assert_eq!(ordinary.frame_rate.to_bits(), 0.0f64.to_bits(), "{name}");
        assert_eq!(ordinary.warnings, vec![expected.to_string()], "{name}");
        let mut stages = Vec::new();
        let mut read = tak::fast_read::read_take_staged(&path, true, |stage| {
            stages.push(stage.take);
            Ok(())
        }).unwrap();
        if let Some(job) = read.analog {
            let (analog, warning) = job.run().unwrap();
            read.take.analog = analog;
            if let Some(warning) = warning { read.take.warnings.push(warning); }
        }
        assert_eq!(read.take.warnings, ordinary.warnings, "{name}");
        assert_eq!(read.take.frame_rate.to_bits(), 0.0f64.to_bits(), "{name}");
        assert_eq!(stages.len(), 2, "{name}");
        for stage in &stages { assert_eq!(stage.warnings, ordinary.warnings, "{name}: stage"); }
    }
}
