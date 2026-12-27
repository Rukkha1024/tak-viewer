//! Final store review. Crash prefixes, full journal, real short writes and five writers at once.
use super::*;
use crate::takm::actions::{self, EditBlock, Recording};
use crate::test_support::lanes;
#[cfg(unix)]
use crate::test_support::child_test;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

#[test]
fn fs_growth_requires_unchanged_prefix() {
    for layout in [1, 2, 3] {
        for change in ["none", "comment", "marker", "swap", "bytes", "damaged row"] {
            let mut f = Fixture::new("fs_prefix");
            let p = if layout == 3 {
                let seed = f.dir.join("seed.bin");
                std::fs::write(&seed, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
                let input = f.dir.join("sample.c3d");
                crate::c3d::Source::read(&seed).unwrap().save(&Default::default(), &input, crate::c3d::Taken::Refuse).unwrap();
                takm::convert(&input, None).unwrap().out
            } else { fixture_file(&f, "prefix.takm", layout) };
            let p = std::fs::canonicalize(p).unwrap();
            let (source, _) = ProgressSource::open(&p).unwrap();
            let before = file_stamp::at(&p).unwrap();
            match change {
                "swap" => {
                    let old = p.with_extension("old");
                    std::fs::rename(&p, &old).unwrap();
                    std::fs::copy(old, &p).unwrap();
                }
                "comment" => takm::append_events(&p, &[event(42, "other".into())]).unwrap(),
                "marker" if layout == 3 => {
                    let mut opened = crate::c3d::open(&p).unwrap();
                    let mut doc = EditDocument::unloaded(p.clone());
                    doc.install_prepared(doc.revision(), opened.prepare().unwrap().0).unwrap();
                    crate::edit::shift_first_sample(&mut doc, 1.0);
                    opened.save(Some(&doc.snapshot())).unwrap();
                }
                "marker" => {
                    f.edit(2.0);
                    TakmSave.save(f.request(&p, &p)).unwrap();
                }
                _ => (),
            }
            let mut r = Recording::open(&p).unwrap();
            r.finish(0, 1, b"{}\n").unwrap();
            actions::write_edits(&p, r.id(), 1, b"cut").unwrap();
            if matches!(change, "bytes" | "damaged row") {
                let mut bytes = std::fs::read(&p).unwrap();
                let i = if change == "bytes" { 8 } else {
                    bytes.windows(10).rposition(|s| s == b"@AR1,edit,").unwrap() + 75
                };
                bytes[i] ^= 1;
                std::fs::write(&p, bytes).unwrap();
            }
            let ok = change == "none";
            assert_eq!(actions::recording_growth(&p, before), ok, "{layout} {change}");
            let saved = save_bound_progress(&source, &p, None, Some(4), file_stamp::TimedStamp::known(before), Some(before), None);
            assert_eq!(saved.is_ok(), ok, "{layout} {change} {saved:?}");
        }
    }
}

#[test]
#[ignore = "threaded repeat of the store suite"]
fn fs_shuffled() {
    crate::test_support::shuffled_threads(&mut [
        ("prefix", fs_growth_requires_unchanged_prefix), ("crash", fs_crash_at_every_byte),
        #[cfg(unix)] ("disk", fs_short_write_on_a_full_disk),
        ("writers", fs_all_writers_at_once), ("journal", fs_full_journal),
        ("swap", fs_file_swapped_while_recording), ("rows", fs_only_rows_added),
        ("read", fs_read_for_an_edit_while_recording),
    ]);
}

fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    let hex: String = (0..n / 16).map(|_| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; format!("{s:016x}") }).collect();
    format!("{{\"n\":\"{hex}\"}}\n").into_bytes()
}

/// Copies of one recording checked at the same time.
const LANES: usize = 8;

/// Every torn state of one append: the first n bytes reached the disk, then either nothing or zeros.
#[test]
fn fs_crash_at_every_byte() {
    let started = Instant::now();
    let mut total = [0, 0]; // The rest missing, the rest zero.
    for layout in [1u8, 2] {
        for edit in [false, true] {
            let f = Fixture::new("fs_crash");
            let p = fixture_file(&f, "crash.takm", layout);
            takm::append_events(&p, &[event(7, "test".into())]).unwrap();
            let mut r = Recording::open(&p).unwrap();
            r.append(0, 10, b"{\"a\":1}\n").unwrap();
            actions::write_edits(&p, r.id(), 1, b"first").unwrap();
            let before = std::fs::read(&p).unwrap();
            if edit { actions::write_edits(&p, r.id(), 1, b"second").unwrap(); }
            else { r.append(1, 20, b"{\"a\":2}\n").unwrap(); }
            let after = std::fs::read(&p).unwrap();
            let at = before.iter().zip(&after).position(|(a, b)| a != b).unwrap_or(before.len());
            let id = r.id().to_owned();
            let states: Vec<_> = (at..=after.len()).flat_map(|n| [(n, false), (n, true)]).collect();
            // On Windows the first open after a change takes about 2 ms, and some states open a changed
            // file seven times. Each lane tears its own copy, so the lanes wait side by side.
            let ran = lanes(LANES, |lane| {
                let p = f.dir.join(format!("crash{lane}.takm"));
                std::fs::write(&p, &before).unwrap();
                let version = FileVersion::capture(&p).unwrap();
                let mut ran = [0, 0];
                for &(n, zeros) in states.iter().skip(lane).step_by(LANES) {
                    let mut raw = after[..n].to_vec();
                    if zeros { raw.resize(after.len(), 0); }
                    else if raw.len() < before.len() { raw.extend_from_slice(&before[n..]); }
                    std::fs::write(&p, &raw).unwrap();
                    let what = format!("layout {layout} edit {edit} byte {n} of {} zeros {zeros}", after.len());
                    let check = |stage: &str, comments: usize| {
                        let list = actions::list(&p).unwrap_or_else(|e| panic!("{what} {stage}: {e}"));
                        assert!(list.iter().any(|i| i.id == id && i.parts >= 1), "{what} {stage}");
                        let raw = actions::read(&p, &id).unwrap_or_else(|e| panic!("{what} {stage}: {e}"));
                        assert!(raw.starts_with(b"{\"a\":1}\n"), "{what} {stage}");
                        match actions::read_edits(&p, &id, 1).unwrap() {
                            EditBlock::Readable { bytes, .. } => assert!(bytes == b"first" || bytes == b"second" || bytes == b"third", "{what} {stage}"),
                            other => panic!("{what} {stage}: {other:?}"),
                        }
                        let c = takm::read_comments(&p).unwrap();
                        assert_eq!(c.events.len(), comments, "{what} {stage}");
                        assert!(c.events.iter().any(|e| e.id == 7));
                        assert_eq!(FileVersion::capture(&p).unwrap(), version, "{what} {stage}");
                    };
                    check("after the crash", 1);
                    if (n - at) % 7 == 0 || n + 3 > after.len() {
                        takm::append_events(&p, &[event(8, "test".into())]).unwrap_or_else(|e| panic!("{what}: {e}"));
                        check("then a Comment", 2);
                        std::fs::write(&p, &raw).unwrap();
                        actions::write_edits(&p, &id, 1, b"third").unwrap_or_else(|e| panic!("{what}: {e}"));
                        check("then a cut", 1);
                        std::fs::write(&p, &raw).unwrap();
                        let mut next = Recording::open(&p).unwrap();
                        next.finish(0, 5, b"{}\n").unwrap_or_else(|e| panic!("{what}: {e}"));
                        check("then a recording", 1);
                        assert_eq!(actions::list(&p).unwrap().len(), 2);
                    }
                    ran[usize::from(zeros)] += 1;
                }
                ran
            });
            println!("layout {layout} edit {edit}: {ran:?} torn states");
            for lane in ran { total[0] += lane[0]; total[1] += lane[1]; }
        }
    }
    // 8,872 states. Layout 1: 344 + 332. Layout 2: 4,098 twice.
    assert_eq!(total, [4436, 4436], "torn states of all lanes");
    println!("{:?}", started.elapsed());
}

/// The system really refuses bytes in the middle of a write (a file size limit stands for a full disk).
#[cfg(unix)]
#[test]
fn fs_short_write_on_a_full_disk() {
    const PATH: &str = "TAK_FS_FULL";
    if let Some(p) = std::env::var_os(PATH) {
        let p = PathBuf::from(p);
        let mut r = Recording::open(&p).unwrap();
        let e = r.append(0, 10, &noise(100_000, 3)).unwrap_err();
        println!("record: {e}");
        for _ in 0..5 { assert!(r.retry().is_err()); }
        let id = actions::list(&p).unwrap().into_iter().find(|i| i.complete).unwrap().id;
        println!("cut: {}", actions::write_edits(&p, &id, 1, &noise(100_000, 5)).unwrap_err());
        println!("comment: {:?}", takm::append_events(&p, &(20..400).map(|i| event(i, "x".repeat(400))).collect::<Vec<_>>()).err().map(|e| e.to_string()));
        return;
    }
    for layout in [1u8, 2] {
        let f = Fixture::new("fs_full");
        let p = fixture_file(&f, "full.takm", layout);
        takm::append_events(&p, &[event(7, "test".into())]).unwrap();
        let mut r = Recording::open(&p).unwrap();
        r.finish(0, 10, b"{\"a\":1}\n").unwrap();
        actions::write_edits(&p, r.id(), 1, b"first").unwrap();
        let version = FileVersion::capture(&p).unwrap();
        let size = std::fs::metadata(&p).unwrap().len();
        let child = child_test(module_path!(), "fs_short_write_on_a_full_disk");
        let mut sh = std::process::Command::new("sh");
        // sh implementations count either 512- or 1024-byte blocks. Probe in a subshell
        // so the actual child gets 20 KiB of headroom on both.
        sh.arg("-c").arg(r#"
            trap '' XFSZ
            probe="$TAK_FS_FULL.probe"
            (ulimit -f 1 && dd if=/dev/zero of="$probe" bs=512 count=4) 2>/dev/null
            unit=$(wc -c < "$probe")
            [ "$unit" -eq 512 ] || [ "$unit" -eq 1024 ] || exit 2
            ulimit -f $((TAK_FS_BYTES / unit)) || exit 2
            exec "$0" "$@"
        "#).env("TAK_FS_BYTES", (size + 20 * 1024).to_string())
            .arg(child.get_program()).args(child.get_args()).arg("--nocapture").env(PATH, &p)
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let out = sh.output().unwrap();
        println!("layout {layout}: {}", String::from_utf8_lossy(&out.stdout));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        println!("grew {} bytes", std::fs::metadata(&p).unwrap().len() - size);
        assert_eq!(FileVersion::capture(&p).unwrap(), version);
        assert_eq!(actions::read(&p, r.id()).unwrap(), b"{\"a\":1}\n");
        assert!(matches!(actions::read_edits(&p, r.id(), 1).unwrap(), EditBlock::Readable { bytes, .. } if bytes == b"first"));
        assert!(takm::read_comments(&p).unwrap().events.iter().any(|e| e.id == 7));
        takm::append_events(&p, &[event(900, "test".into())]).unwrap();
        actions::write_edits(&p, r.id(), 1, b"later").unwrap();
        let mut next = Recording::open(&p).unwrap();
        next.finish(0, 5, b"{}\n").unwrap();
        assert!(takm::read_comments(&p).unwrap().events.iter().any(|e| e.id == 900));
        assert_eq!(actions::list(&p).unwrap().len(), 2);
    }
}

/// Two recorders, the replay window, Comments, marker saves and Progress on one file, freely interleaved.
#[test]
fn fs_all_writers_at_once() {
    for layout in [1u8, 2] {
        let f = Fixture::new("fs_all");
        let p = fixture_file(&f, "busy.takm", layout);
        let end = Instant::now() + Duration::from_secs(8);
        let mut first = Recording::open(&p).unwrap();
        first.append(0, 1, b"{\"p\":0}\n").unwrap();
        let id = first.id().to_owned();
        let failures = std::sync::Mutex::new(std::collections::BTreeMap::<String, usize>::new());
        let fail = |who: &str, e: String| *failures.lock().unwrap().entry(format!("{who}: {e}")).or_default() += 1;
        let (edits, comments, saves) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        let stop = AtomicBool::new(false);
        let mut done = Vec::new();
        std::thread::scope(|s| {
            let mut jobs = Vec::new();
            for (w, mut r) in [first, Recording::open(&p).unwrap()].into_iter().enumerate() {
                let (stop, fail) = (&stop, &fail);
                jobs.push(s.spawn(move || {
                    let mut n = 1 - w as u64;
                    let mut raw = if w == 0 { b"{\"p\":0}\n".to_vec() } else { Vec::new() };
                    while !stop.load(SeqCst) {
                        let mut line = format!("{{\"p\":{n}}}\n").into_bytes();
                        line.extend(noise(200 + (n as usize * 97) % 3000, n + 9));
                        let mut result = r.append(n, n * 10, &line);
                        while let Err(e) = result { fail("record", e.to_string()); std::thread::sleep(Duration::from_millis(5)); result = r.retry(); }
                        raw.extend(line);
                        n += 1;
                        std::thread::sleep(Duration::from_millis(3 + w as u64 * 4));
                    }
                    r.finish(n, n * 10, b"").unwrap();
                    (r.id().to_owned(), raw)
                }));
            }
            s.spawn(|| for n in 1u64.. {
                if stop.load(SeqCst) { break; }
                match actions::write_edits(&p, &id, 1, &n.to_le_bytes()) {
                    Ok(_) => edits.store(n, SeqCst), Err(e) => fail("cut", e.to_string()),
                }
                std::thread::sleep(Duration::from_millis(7));
            });
            s.spawn(|| for n in 1u64.. {
                if stop.load(SeqCst) { break; }
                loop { match takm::append_events(&p, &[event(n, "busy".into())]) {
                    Ok(()) => { comments.store(n, SeqCst); break; } Err(e) => { fail("comment", e.to_string()); }
                } }
                std::thread::sleep(Duration::from_millis(5));
            });
            s.spawn(|| for n in 1u64.. {
                if stop.load(SeqCst) { break; }
                if n % 5 == 0 {
                    if let Err(e) = save_progress(&p, None, Some(1 + (n % 4) as i64), None, None) { fail("progress", format!("{e:?}")); }
                } else {
                    let read = || -> Result<SaveRequest, EditError> {
                        let expected = FileVersion::capture(&p)?;
                        let mut doc = EditDocument::unloaded(p.clone());
                        doc.install_prepared(doc.revision(), PreparedInput::read_from_path(&p)?.0)?;
                        crate::edit::shift_first_sample(&mut doc, 1.0);
                        Ok(SaveRequest { snapshot: doc.snapshot(), source: p.clone(), destination: p.clone(),
                            expected_source: expected.clone(), expected_destination: expected })
                    };
                    match read() {
                        Err(e) => fail("open for an edit", format!("{e:?}")),
                        Ok(request) => match TakmSave.save(request) {
                            Ok(_) => { saves.fetch_add(1, SeqCst); } Err(e) => fail("save", format!("{e:?}")),
                        },
                    }
                }
                std::thread::sleep(Duration::from_millis(11));
            });
            while Instant::now() < end { std::thread::sleep(Duration::from_millis(50)); }
            stop.store(true, SeqCst);
            for j in jobs { done.push(j.join().unwrap()); }
        });
        println!("layout {layout}: cuts {} comments {} marker saves {} rows {} failures {:?}", edits.load(SeqCst), comments.load(SeqCst),
            saves.load(SeqCst), done.iter().map(|d| d.1.len()).sum::<usize>(), failures.lock().unwrap());
        for (id, raw) in &done { assert!(actions::read(&p, id).unwrap() == *raw, "recording changed"); }
        assert!(actions::list(&p).unwrap().iter().all(|r| r.complete));
        assert_eq!(takm::read_comments(&p).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(), (1..=comments.load(SeqCst)).collect::<Vec<_>>());
        assert!(matches!(actions::read_edits(&p, &id, 1).unwrap(), EditBlock::Readable { bytes, .. } if bytes == edits.load(SeqCst).to_le_bytes()));
        takm::verify_fixed(&p).unwrap();
        assert!(saves.load(SeqCst) > 0);
    }
}

fn long_comment(n: usize) -> comments::Event { event(2 + n as u64, "y".repeat(20_000)) }

/// The bytes that appending long Comments `from..to` one by one gives, without reading the journal each time.
fn add_long_comments(p: &Path, layout: u8, from: usize, to: usize) {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(p).unwrap();
    let mut next = 0;
    if layout == 2 {
        let journal = takm::v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap().journal().unwrap();
        file.seek(SeekFrom::Start(journal.append_offset)).unwrap();
        next = journal.next_ordinal;
    } else { file.seek(SeekFrom::End(0)).unwrap(); }
    for n in from..to {
        let line = comments::encode(&long_comment(n));
        if layout == 1 { file.write_all(line.as_bytes()).unwrap(); continue; }
        takm::v2_write::append_member(&mut file, next, line.as_bytes()).unwrap();
        next += 1;
        if n + 1 < to { file.seek(SeekFrom::Current(-1024)).unwrap(); } // The next one replaces the two zero blocks.
    }
}

/// A journal full of recordings: what still works, and how long it takes.
#[test]
fn fs_full_journal() {
    // Long Comments that fit after everything else, and refusals. Layout 1 stops at 401 without a refusal.
    for (layout, expected) in [(1u8, (401, 0)), (2, (200, 1))] {
        let started = Instant::now();
        let f = Fixture::new("fs_journal");
        let p = fixture_file(&f, "journal.takm", layout);
        let mut r = Recording::open(&p).unwrap();
        r.append(0, 1, b"{\"a\":1}\n").unwrap();
        let raw = noise(150_000, 77);
        let packed = zstd::bulk::compress(&raw, 3).unwrap();
        let payload = { use base64::Engine; base64::engine::general_purpose::STANDARD.encode(&packed) };
        let digest = { use sha2::Digest; format!("{:x}", sha2::Sha256::digest(&packed)) };
        let lines: Vec<String> = (0..).map(|n| format!("@AR1,action,{:016x}{:032x},{n},{},part,zstd,{},{digest},{payload},,", 99, 5, n * 5000, raw.len()))
            .take((60 << 20) / (payload.len() + 200) - 1).collect();
        takm::append_lines(&p, &lines).unwrap();
        println!("layout {layout}: {} bytes, {} rows of {}", std::fs::metadata(&p).unwrap().len(), lines.len(), payload.len());
        let mut part = 1;
        let full = loop {
            match r.append(part, part, &noise(90_000, part)) { Ok(()) => part += 1, Err(e) => break e.to_string() }
        };
        println!("after {part} more parts: {full}");
        let time = |name: &str, run: &mut dyn FnMut()| { let t = Instant::now(); run(); println!("  {name} {:?}", t.elapsed()); };
        time("read Comments", &mut || { takm::read_comments(&p).unwrap(); });
        time("list", &mut || { assert_eq!(actions::list(&p).unwrap().len(), 2); });
        time("Comment", &mut || takm::append_events(&p, &[event(1, "x".into())]).unwrap());
        time("cut", &mut || { println!("  cut: {:?}", actions::write_edits(&p, r.id(), 1, &noise(60_000, 4)).map_err(|e| e.to_string())); });
        time("Progress", &mut || { save_progress(&p, None, Some(4), None, None).unwrap(); });
        time("marker save", &mut || { TakmSave.save(attack_tests::edited(&p, &p, 1.0)).unwrap(); });
        time("Save As", &mut || { TakmSave.save(attack_tests::edited(&p, &f.dir.join("copy.takm"), 1.0)).unwrap(); });
        assert_eq!(takm::read_comments(&p).unwrap().events.len(), 1);
        assert_eq!(actions::list(&f.dir.join("copy.takm")).unwrap().len(), 2);
        // Each Comment reads the whole journal again. The lanes share the row of Comments: a lane starts
        // from the file with all Comments before its own.
        let first = |lane: usize| expected.0 * lane / LANES;
        let file = |lane: usize| if lane == 0 { p.clone() } else { f.dir.join(format!("lane{lane}.takm")) };
        for lane in 1..LANES {
            std::fs::copy(file(lane - 1), file(lane)).unwrap();
            add_long_comments(&file(lane), layout, first(lane - 1), first(lane));
        }
        let ran = lanes(LANES, |lane| {
            let p = file(lane);
            let digest = || { use sha2::Digest; sha2::Sha256::digest(std::fs::read(&p).unwrap()) };
            let (start, mut left, mut refused) = (digest(), first(lane), 0);
            while lane + 1 == LANES || left < first(lane + 1) {
                if takm::append_events(&p, &[long_comment(left)]).is_err() { refused += 1; break; }
                left += 1;
                if left > 400 { break; }
            }
            (left - first(lane), refused, start, digest())
        });
        println!("  long Comments after that: {:?}", ran.iter().map(|r| r.0).collect::<Vec<_>>());
        assert_eq!((ran.iter().map(|r| r.0).sum::<usize>(), ran.iter().map(|r| r.1).sum::<usize>()), expected,
            "layout {layout} long Comments and refusals of all lanes");
        // One unbroken row: every lane ended with the exact file the next one started from.
        for (lane, pair) in ran.windows(2).enumerate() {
            assert!(pair[0].3 == pair[1].2, "layout {layout} lane {lane} did not end with the file of the next one");
        }
        let p = file(LANES - 1);
        time("marker save with no room left", &mut || { println!("  {:?}", TakmSave.save(attack_tests::edited(&p, &p, 1.0)).err()); });
        println!("layout {layout}: {:?} in all", started.elapsed());
    }
}

/// Another program put a different take, an older copy or nothing at the path.
#[test]
fn fs_file_swapped_while_recording() {
    for layout in [1u8, 2] {
        let f = Fixture::new("fs_swap");
        let p = fixture_file(&f, "swap.takm", layout);
        let old = std::fs::read(&p).unwrap();
        let mut r = Recording::open(&p).unwrap();
        r.append(0, 1, b"{\"a\":1}\n").unwrap();
        let good = std::fs::read(&p).unwrap();
        std::fs::write(&p, &old).unwrap();
        println!("layout {layout} older copy: {}", r.append(1, 2, b"{}\n").unwrap_err());
        assert!(std::fs::read(&p).unwrap() == old);
        std::fs::remove_file(&p).unwrap();
        println!("missing: {}", r.retry().unwrap_err());
        assert!(!p.exists());
        std::fs::write(&p, &good).unwrap();
        r.retry().unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o444)).unwrap();
            println!("read only: {}", r.append(2, 3, b"{}\n").unwrap_err());
            println!("read only cut: {}", actions::write_edits(&p, r.id(), 1, b"x").unwrap_err());
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            r.retry().unwrap();
        }
        r.finish(if cfg!(unix) { 3 } else { 2 }, 9, b"").unwrap();
        assert!(actions::list(&p).unwrap()[0].complete);
    }
}

/// Only rows of recordings and cuts count as harmless growth.
#[test]
fn fs_only_rows_added() {
    for layout in [1u8, 2] {
        let f = Fixture::new("fs_rows");
        let p = fixture_file(&f, "rows.takm", layout);
        takm::append_events(&p, &[event(1, "x".into())]).unwrap();
        let size = || std::fs::metadata(&p).unwrap().len();
        let old = size();
        let same = |at: u64| actions::only_rows_added(&p, at).unwrap();
        assert!(!same(old));
        let mut r = Recording::open(&p).unwrap();
        r.append(0, 1, b"{\"a\":1}\n").unwrap();
        assert!(same(old));
        let middle = size();
        r.finish(1, 2, b"").unwrap();
        actions::write_edits(&p, r.id(), 1, b"cut").unwrap();
        assert!(same(old) && same(middle));
        assert!(!same(old - 1) && !same(old + 1) && !same(10));
        let raw = std::fs::read(&p).unwrap();
        let mut torn = raw.clone();
        torn.truncate(raw.len() - if layout == 1 { 40 } else { 1024 + 600 });
        std::fs::write(&p, &torn).unwrap();
        assert!(!same(old));
        std::fs::write(&p, &raw).unwrap();
        assert!(same(old));
        takm::append_events(&p, &[event(2, "x".into())]).unwrap();
        assert!(!same(old), "a Comment of another window is a change");
    }
}

/// How often does a first marker edit meet a recording? One part every five seconds, as in the viewer.
#[test]
fn fs_read_for_an_edit_while_recording() {
    for layout in [1, 2] {
        let f = Fixture::new("fs_reads");
        let p = fixture_file(&f, "reads.takm", layout);
        let mut r = Recording::open(&p).unwrap();
        r.append(0, 1, b"{}\n").unwrap();
        let stop = AtomicBool::new(false);
        let (mut runs, mut refused, mut spent) = (0, 0, Duration::ZERO);
        std::thread::scope(|s| {
            s.spawn(|| { let mut n = 1; while !stop.load(SeqCst) { std::thread::sleep(Duration::from_millis(10)); r.append(n, n, &noise(20_000, n)).unwrap(); n += 1; } });
            let end = Instant::now() + Duration::from_secs(1);
            while Instant::now() < end {
                let t = Instant::now();
                let lock = takm::lock_path(&p).unwrap();
                let read = PreparedInput::read_local_edit_with_check(&p, p.clone(), false);
                drop(lock);
                spent += t.elapsed();
                runs += 1;
                if read.is_err() { refused += 1; }
            }
            stop.store(true, SeqCst);
        });
        assert!(runs > 0 && refused == 0, "{layout} {runs} reads {spent:?} refused {refused}");
    }
}
