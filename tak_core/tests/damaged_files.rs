//! Read-only conformance checks on locally generated files.
//! Each of TAK, TAKM v1 and v2 contributes 4,296 prefixes of the ten-sample fixture
//! (0..=4095 bytes and 200 longer cuts), five complete tracks (0, 1, 10, 11, 300
//! samples) and one deferred control. Total 12,888 prefixes + 18 controls = 12,906.
//! No bulk field mutation, crash tracing or memory monitoring.
#[cfg(not(feature = "test-support"))]
#[test]
#[ignore = "needs --features test-support"]
fn needs_test_support() {}

#[cfg(feature = "test-support")]
mod files {
    use std::fs::{self, File};
    use std::io::{self, Write};
    use std::path::Path;
    use std::time::{Duration, Instant};
    use tak_core::edit::PreparedInput;
    use tak_core::sample_tak::{
        sample_tak, sample_tak_for_label_assignments, sample_tak_with_devices,
        sample_tak_with_unlabeled_frames,
    };
    use tak_core::summary::read_summary;
    use tak_core::tak::{self, fast_read, Take};
    use tak_core::takm::{self, verify::Verdict};
    use tak_core::test_support::{child_test, ChildGuard, TempDir};
    use tak_core::view_data::ViewData;

    /// Prefixes of one format checked at the same time.
    const LANES: usize = 8;

    #[test]
    fn reader_contract() {
        let scratch = TempDir::new("reader_contract");
        let child = child_test(module_path!(), "reader_child")
            .env("TAK_TEST_SCRATCH_ROOT", &*scratch)
            .env("TAK_READER_CHILD", "1")
            .spawn()
            .unwrap();
        ChildGuard(child).assert_one_passed();
        print!("{}", fs::read_to_string(scratch.join("counts")).unwrap());
    }

    fn step(id: &str, reader: &str) {
        let mut log = io::stdout().lock();
        writeln!(log, "{id} {reader}").unwrap();
        log.flush().unwrap();
    }

    fn sample(mut bytes: Vec<u8>) -> Vec<u8> {
        // Give the synthetic metadata a known Progress without moving any streams.
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let rate = utf16("<name>FrameRate</name><value>100</value>");
        let progress = utf16("<name >Progress</name><value>004</value>");
        let at = bytes.windows(rate.len()).position(|w| w == rate).unwrap();
        bytes[at..at + rate.len()].copy_from_slice(&progress);
        bytes
    }

    fn view(take: Take, count: usize) {
        assert_eq!(take.meta("Progress"), Some("004"));
        assert_eq!((take.start_frame, take.end_frame), (0, 299));
        let track = take.trajectories.iter().find(|t| t.uid == [3; 16]).unwrap();
        assert_eq!(track.frames.len(), count);
        let view = ViewData::build(take);
        assert_eq!(view.markers.len(), 3);
        assert_eq!(view.occlusion.len(), 300);
    }

    fn devices(take: &Take) {
        assert_eq!(take.analog.len(), 2);
        assert_eq!(take.analog[0].channels.len(), 6);
        assert_eq!(take.analog[1].channels.len(), 2);
        for channel in take.analog.iter().flat_map(|d| &d.channels) {
            assert_eq!(channel.frames.len(), 300);
            assert_eq!(channel.values.len(), 300 * channel.dim);
        }
    }

    // The device fixture has geometry but no typed device registry. It exercises the
    // full-read fallback (opaque-v1 on conversion). Use separate deferred controls.
    fn finish(read: fast_read::FastRead, count: usize) {
        assert!(read.analog.is_none());
        devices(&read.take);
        view(read.take, count);
    }

    fn deferred(dir: &Path) {
        let raw = sample(sample_tak());
        let tak = dir.join("deferred.tak");
        fs::write(&tak, &raw).unwrap();
        let mut legacy = Vec::new();
        takm::write(&mut legacy, &raw, "deferred.tak", "2026-12-25T00:00:00Z").unwrap();
        let v1 = dir.join("deferred.takm");
        fs::write(&v1, &legacy).unwrap();
        for (id, path) in [("tak/deferred/0/2", &tak), ("v1/deferred/0/2", &v1)] {
            step(id, "fast");
            let mut read = fast_read::read_take_fast(path, false).unwrap();
            step(id, "deferred");
            let (devices, warning) = read.analog.unwrap().run().unwrap();
            assert_eq!(warning, None);
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].channels.len(), 2);
            assert_eq!(devices[0].channels[1].values[299], 150.5);
            read.take.analog = devices;
            view(read.take, 10);
        }

        let labels = dir.join("labels.tak");
        fs::write(&labels, sample(sample_tak_for_label_assignments())).unwrap();
        let v2 = takm::convert(&labels, None).unwrap().out;
        let id = "v2/preview/0/2";
        step(id, "staged");
        let mut stages = Vec::new();
        let read = fast_read::read_take_staged(&v2, false, |stage| {
            stages.push(stage.kind);
            assert_eq!(stage.take.meta("Progress"), Some("004"));
            Ok(())
        }).unwrap();
        use fast_read::LocalStageKind::{FirstPose, Preview};
        assert_eq!(stages, [FirstPose, Preview]);
        step(id, "deferred");
        let (analog, warning) = read.analog.unwrap().run().unwrap();
        assert!(analog.is_empty() && warning.is_none());
        assert_eq!(ViewData::build(read.take).markers.len(), 2);
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum State {
        IncompleteBody,
        MissingJournal,
        TornTail,
        Complete,
    }

    fn expect<T, E: std::fmt::Debug>(
        id: &str, reader: &str, accepts: bool, read: impl FnOnce() -> Result<T, E>,
    ) -> Option<T> {
        step(id, reader);
        match (accepts, read()) {
            (true, Ok(value)) => Some(value),
            (false, Err(_)) => None,
            (true, Err(error)) => panic!("{id} {reader} refused: {error:?}"),
            (false, Ok(_)) => panic!("{id} {reader} accepted incomplete input"),
        }
    }

    fn check(id: &str, path: &Path, source: &Path, layout: u8, state: State, count: usize) {
        let start = Instant::now();
        let body = state != State::IncompleteBody;
        let journal = body && state != State::MissingJournal;
        let file = File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        if let Some(take) = expect(id, "full", body, || tak::read_take(path)) {
            devices(&take);
            view(take, count);
        }
        if let Some(read) = expect(id, "fast", body, || fast_read::read_take_fast(path, false)) {
            finish(read, count);
        }
        if let Some(read) = expect(id, "staged", body, || {
            fast_read::read_take_staged(path, false, |_| panic!("{id} unexpected preview"))
        }) {
            finish(read, count);
        }
        if let Some((progress, _)) = expect(id, "progress", body, || {
            tak::progress::read(&file, len, || true)
        }) {
            assert_eq!(progress, Some(4));
        }
        if let Some((input, shown)) = expect(id, "edit", journal, || {
            PreparedInput::read_from_path(path)
        }) {
            assert!(input.matches_shown_take(&shown));
            assert!(shown.analog.is_empty());
            view(shown, count);
        }
        if let Some(summary) = expect(id, "summary", journal, || {
            read_summary(path, &Default::default())
        }) {
            assert_eq!(summary.file.progress.value, Some(4));
            assert_eq!(summary.file.frame_count, 300);
            assert_eq!(summary.takm.is_some(), layout != 0);
            if let Some(archive) = summary.takm {
                assert!(archive.seal_ok);
                assert_eq!(archive.comment_count, 0);
                assert_eq!(archive.source_name, "sample.tak");
            }
        }
        if layout != 0 {
            expect(id, "physical_index", body && layout == 1, || takm::read_index_path(path));
            if let Some(index) = expect(id, "logical_index", body, || takm::read_logical_index(path)) {
                assert_eq!(index.source.name, "sample.tak");
                assert_eq!(index.dropped.len(), 1);
                assert_eq!(index.dropped[0].name, "DeviceData/Track 0.trk");
                assert!(index.unique("MetaData.dat").is_some());
            }
            if let Some(fixed) = expect(id, "fixed_len", body, || takm::fixed_len(path)) {
                assert!(fixed > 0 && fixed < len);
            }
            let torn = state == State::TornTail;
            if let Some(tail) = expect(id, "tail", journal, || takm::read_tail(path)) {
                assert_eq!(tail.cut, torn);
                assert_eq!(tail.lines.len(), usize::from(!torn || layout == 2));
            }
            if let Some(comments) = expect(id, "comments", journal, || takm::read_comments(path)) {
                assert_eq!(comments.cut, torn);
                assert!(comments.events.is_empty());
            }
            step(id, "verify");
            let result = takm::verify::verify(path, Some(source));
            let wanted = if body { Verdict::Identical } else { Verdict::Failed };
            assert_eq!(result.verdict, wanted, "{id} {result:#?}");
            if body {
                assert_eq!(result.source_unchanged, Some(true));
            }
        }
        // Check duration only after the readers return. ChildGuard waits for the whole
        // batch, so this cannot interrupt a hang. The separate deferred controls bypass check.
        assert!(start.elapsed() < Duration::from_secs(10), "{id} exceeded 10 s");
    }

    // Independent of the readers. This sample ends in its single FAT page.
    // V1 ends in a CSV header. V2 ends in the padded base member and two zero blocks.
    fn prefix_state(layout: u8, len: usize, cut: usize) -> State {
        match layout {
            1 if cut > len - tak_core::comments::header_line().len() => State::TornTail,
            2 if cut >= len - 1024 => State::TornTail,
            2 if cut >= len - 2048 => State::MissingJournal,
            _ => State::IncompleteBody,
        }
    }

    fn prefixes(name: &str, layout: u8, path: &Path, source: &Path, stats: &mut File) {
        let data = fs::read(path).unwrap();
        let len = data.len();
        let mut cuts: Vec<_> = (0..4096.min(len)).collect();
        if len > 4096 {
            cuts.extend((0..200).map(|i| 4096 + i * (len - 4096) / 200));
            cuts.dedup();
        }
        // On Windows the first open after a change takes 3 to 14 ms, later ones under 0.1 ms
        // (probably the virus scan). That was most of the time there. Each lane shortens its
        // own copy, so the lanes wait side by side.
        let lane = |first: usize| {
            let end = if layout == 0 { "tak" } else { "takm" };
            let copy = path.with_file_name(format!("cut{first}.{end}"));
            fs::write(&copy, &data).unwrap();
            let (mut ran, mut missing, mut torn) = (0, 0, 0);
            for &cut in cuts.iter().rev().skip(first).step_by(LANES) {
                // Close the writer before opening a reader on Windows.
                File::options().write(true).open(&copy).unwrap().set_len(cut as u64).unwrap();
                let state = prefix_state(layout, len, cut);
                missing += usize::from(state == State::MissingJournal);
                torn += usize::from(state == State::TornTail);
                check(&format!("{name}/cut/{cut}/0"), &copy, source, layout, state, 10);
                ran += 1;
            }
            (ran, missing, torn)
        };
        let done: Vec<_> = std::thread::scope(|scope| {
            let lane = &lane;
            let lanes: Vec<_> = (0..LANES).map(|first| scope.spawn(move || lane(first))).collect();
            lanes.into_iter().map(|lane| lane.join()).collect()
        });
        let (mut n, mut missing, mut torn) = (0, 0, 0);
        let mut failed = Vec::new();
        for part in done {
            match part {
                Ok(part) => {
                    n += part.0;
                    missing += part.1;
                    torn += part.2;
                }
                Err(panic) => failed.push(match panic.downcast::<String>() {
                    Ok(text) => *text,
                    Err(_) => "a lane failed, see its message above".into(),
                }),
            }
        }
        // Again at the end: the other lanes wrote after the first message.
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        writeln!(stats, "{name} bytes={len} cuts={n} incomplete={} missing={missing} torn={torn}",
            n - missing - torn).unwrap();
        assert_eq!((n, cuts.len()), (4296, 4296), "{name} distinct prefixes");
        // All TAK and v1 cuts truncate the body. V2 also has 17 missing journals
        // and 16 torn tails, leaving 4,263 incomplete bodies.
        assert_eq!((missing, torn), if layout == 2 { (17, 16) } else { (0, 0) }, "{name}");
    }

    fn fixtures(dir: &Path, count: usize, stats: &mut File) {
        let source = dir.join("sample.tak");
        let raw = sample(if count == 10 {
            sample_tak_with_devices()
        } else {
            sample_tak_with_unlabeled_frames(0..count as u32)
        });
        fs::write(&source, &raw).unwrap();
        let mut legacy = Vec::new();
        takm::write(&mut legacy, &raw, "sample.tak", "2026-12-25T00:00:00Z").unwrap();
        let v1 = dir.join("legacy.takm");
        fs::write(&v1, &legacy).unwrap();
        let v2 = takm::convert(&source, None).unwrap().out;
        for (name, layout, path) in [("tak", 0, &source), ("v1", 1, &v1), ("v2", 2, &v2)] {
            let id = format!("{name}/samples/0/{count}");
            check(&id, path, &source, layout, State::Complete, count);
            if count == 10 {
                prefixes(name, layout, path, &source, stats);
            }
        }
        assert_eq!(fs::read(source).unwrap(), raw);
    }

    #[test]
    fn reader_child() {
        if std::env::var_os("TAK_READER_CHILD").is_none() {
            return;
        }
        let root = std::env::var_os("TAK_TEST_SCRATCH_ROOT").unwrap();
        let mut stats = File::create_new(Path::new(&root).join("counts")).unwrap();
        deferred(&TempDir::new("deferred"));
        // Default, empty, one, default plus one, and every frame of this take.
        for count in [10, 0, 1, 11, 300] {
            let dir = TempDir::new("generated");
            fixtures(&dir, count, &mut stats);
        }
    }
}
