use super::*;
use crate::takm::actions::{self, Recording};
use std::io::Write;

#[test]
fn action_store_orders() {
    for seed in 1..=32u64 {
        let f = Fixture::new("action_order");
        let layout = 1 + (seed % 2) as u8;
        let path = fixture_file(&f, "record.takm", layout);
        let mut writers = [Recording::open(&path).unwrap(), Recording::open(&path).unwrap()];
        let mut expected = [Vec::new(), Vec::new()];
        let mut count = [0, 0];
        let mut state = seed;
        let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
        for n in (1..order.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            order.swap(n, (state >> 32) as usize % (n + 1));
        }
        for (i, op) in order.into_iter().enumerate() {
            let w = i % 2;
            let part = count[w];
            let raw = format!("{{\"step\":{i}}}\n");
            let elapsed = i as u64 * 5000;
            match op {
                0 => takm::append_events(&path, &[event(7, "test".into())]).unwrap(),
                1 => { save_progress(&path, None, Some(4), None, None).unwrap(); }
                2 => { TakmSave.save(attack_tests::edited(&path, &path, 1.0)).unwrap(); }
                3 => {
                    let dst = f.dir.join("copy.takm");
                    TakmSave.save(attack_tests::edited(&path, &dst, 2.0)).unwrap();
                    assert_eq!(takm::read_tail_text(&dst).unwrap(), takm::read_tail_text(&path).unwrap());
                }
                4 => {
                    actions::DISK_FULL.set(true);
                    assert!(writers[w].append(part, elapsed, raw.as_bytes()).is_err());
                    assert!(writers[w].failure().is_some());
                    writers[w].retry().unwrap();
                }
                5 => {
                    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
                    use std::io::{Seek, SeekFrom};
                    file.seek(SeekFrom::End(if layout == 1 { 0 } else { -1024 })).unwrap();
                    file.write_all(if layout == 1 { b"@AR1,action,cut" } else { b"comments/000" }).unwrap();
                }
                _ => {}
            }
            writers[w].append(part, elapsed, raw.as_bytes()).unwrap();
            writers[w].append(part, elapsed, raw.as_bytes()).unwrap();
            count[w] += 1;
            expected[w].extend_from_slice(raw.as_bytes());
        }
        for (w, writer) in writers.iter_mut().enumerate() {
            writer.finish(count[w], 40000, b"").unwrap();
            writer.finish(count[w], 40000, b"").unwrap();
            assert_eq!(actions::read(&path, writer.id()).unwrap(), expected[w], "seed {seed}");
        }
        let list = actions::list(&path).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|r| r.complete && r.parts == 5));
        assert_eq!(takm::read_comments_with_health(&path).unwrap().2, 10);
    }
}

#[test]
fn action_store_steady_appends_and_interruption() {
    for layout in [1, 2] {
        let f = Fixture::new("steady_action");
        let path = fixture_file(&f, "live.takm", layout);
        let mut writer = Recording::open(&path).unwrap();
        for n in 0..12 {
            if n == 6 { takm::append_events(&path, &[event(42, "test".into())]).unwrap(); }
            writer.append(n, n * 5000, b"{}\n").unwrap();
        }
        writer.finish(12, 60000, b"").unwrap();
        assert_eq!(actions::read(&path, writer.id()).unwrap(), b"{}\n".repeat(12));
        assert_eq!(takm::read_comments(&path).unwrap().events.len(), 1);
    }
}

#[test]
fn action_store_rechecks_changed_body_and_retries() {
    for layout in [1, 2] {
        let f = Fixture::new("changed_action");
        let path = fixture_file(&f, "body.takm", layout);
        let mut writer = Recording::open(&path).unwrap();
        writer.append(0, 100, b"{}\n").unwrap();
        let good = std::fs::read(&path).unwrap();
        let mut bad = good.clone();
        bad[70] ^= 1;
        bad.push(0);
        std::fs::write(&path, &bad).unwrap();
        assert!(writer.finish(1, 200, b"").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bad);
        std::fs::write(&path, good).unwrap();
        writer.retry().unwrap();
        assert!(actions::list(&path).unwrap()[0].complete);
    }
}

#[test]
fn action_store_readback() {
    let f = Fixture::new("action_read");
    let path = fixture_file(&f, "record.takm", 1);
    let mut writer = Recording::open(&path).unwrap();
    writer.append(0, 2, b"{}\n").unwrap();
    assert!(!actions::list(&path).unwrap()[0].complete);
    let tail = takm::read_tail_text(&path).unwrap();
    let line = tail.lines().last().unwrap();
    assert_eq!(comments::parse_counted(&format!("\"quoted\n{line}\n\"\n")).1, 0);
    let dst = f.dir.join("migrated.takm");
    takm::write_v2_from_v1(&mut File::create(&dst).unwrap(), &std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(takm::read_tail_text(&dst).unwrap(), tail);
    assert_eq!(actions::read(&dst, writer.id()).unwrap(), b"{}\n");
    let mut bytes = std::fs::read(&path).unwrap();
    let n = bytes.len();
    bytes[n - 6] = b'!';
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(actions::list(&path).unwrap().len(), 1);
    assert!(actions::read(&path, writer.id()).is_err());
}

#[test]
#[ignore = "viewer_run --kind speed with two .takm copies"]
fn action_store_open_time() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    use std::io::{Seek, SeekFrom};
    use std::time::Instant;
    let dir = crate::test_support::TempDir::new("action_speed");
    let paths = std::env::args().filter(|p| p.ends_with(".takm")).collect::<Vec<_>>();
    assert_eq!(paths.len(), 2);
    let mut raw = String::new();
    for n in 0..1000 {
        raw.push_str(&format!("{{\"event\":\"pointer\",\"ms\":{},\"x\":{},\"y\":{},\"frame\":{},\"view\":1,\"active\":true}}\n", n*5, n*37%1920, n*19%1080, n));
    }
    let compressed = zstd::bulk::compress(raw.as_bytes(), 3).unwrap();
    let packed = STANDARD.encode(&compressed);
    for (i, src) in paths.iter().enumerate() {
        let p = dir.join("speed.takm");
        std::fs::copy(src, &p).unwrap();
        let mut written = 0;
        for minutes in [0,10,60] {
            let mut file = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
            let mut ordinal = if i == 1 {
                let a = takm::v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
                let j = a.journal().unwrap();
                file.seek(SeekFrom::Start(j.append_offset)).unwrap();
                j.next_ordinal
            } else { file.seek(SeekFrom::End(0)).unwrap(); 0 };
            for n in written..minutes*12 {
                let line = format!("@AR1,action,{:048x},{n},{},part,zstd,{},{:x},{packed},,\r\n", 9, n*5000, raw.len(), Sha256::digest(&compressed));
                if i == 1 {
                    takm::v2_write::append_member(&mut file, ordinal, line.as_bytes()).unwrap();
                    ordinal += 1;
                    file.seek(SeekFrom::Current(-1024)).unwrap();
                } else { file.write_all(line.as_bytes()).unwrap(); }
            }
            written = minutes*12;
            drop(file);
            let mut pose = Vec::new();
            let mut comments = Vec::new();
            for _ in 0..7 {
                let t = Instant::now();
                let mut first = None;
                let _take = crate::tak::fast_read::read_take_staged(&p, false, |_| {
                    first.get_or_insert_with(|| t.elapsed().as_micros());
                    Ok(())
                }).unwrap();
                pose.push(first.unwrap_or_else(|| t.elapsed().as_micros()));
                let t = Instant::now();
                let parsed = takm::read_comments_with_health(&p).unwrap();
                comments.push(t.elapsed().as_micros());
                assert_eq!(parsed.2, written);
            }
            pose.sort();
            comments.sort();
            println!("layout={} minutes={minutes} raw={} bytes={} pose_us={} comment_us={}", i+1, written*raw.len(), std::fs::metadata(&p).unwrap().len(), pose[3], comments[3]);
        }
    }
}
