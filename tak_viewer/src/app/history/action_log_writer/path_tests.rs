use super::*;
use crate::model::action_replay::{Replay, Through};
use tak_core::test_support::TempDir;

#[test]
fn stalled_pointer_cannot_use_action_slots() {
    let temp = TempDir::new("pointer_full");
    let (release, wait) = mpsc::channel();
    let base = temp.join("record");
    let mut w = Writer::spawn(&egui::Context::default(), json!({}), move || {
        wait.recv().unwrap();
        Ok(base)
    }).unwrap();
    let source = ActionSource::program();
    for i in 0..2*POINTER_CAPACITY {
        let p = PathSample { what: "pointer", ..sample(0, 0, i) };
        assert_eq!(w.try_sample(source, p), i < POINTER_CAPACITY);
    }
    for _ in 1..QUEUE_CAPACITY { w.emit(source, "event", "Keep", Value::Null); }
    assert!(!w.needs_full());
    release.send(()).unwrap();
    let saved = rows(&mut w);
    assert_eq!(saved.iter().filter(|r| r["kind"] == "event").count(), QUEUE_CAPACITY-1);
    assert_eq!(check(&saved), 0);
}

fn sample(gesture: u64, view: usize, frame: usize) -> PathSample {
    let mut values = [0.; 16];
    values[0] = frame as f64;
    PathSample { gesture, view, what: "step", fields: &["frame"], values, changed: 1 }
}

fn rows(writer: &mut Writer) -> Vec<Value> {
    let ResultMessage::Saved(path) = writer.finish(Instant::now() + Duration::from_secs(20)) else {
        panic!("log not saved")
    };
    std::fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn check(rows: &[Value]) -> usize {
    assert!(rows.windows(2).all(|p| p[0]["seq"].as_u64() < p[1]["seq"].as_u64()));
    let mut all = Vec::new();
    let mut spans = Vec::new();
    for row in rows {
        let first = row["seq"].as_u64().unwrap();
        if row["kind"] == "path" {
            let samples = row["details"]["samples"].as_array().unwrap();
            assert_eq!(samples[0][0], first);
            assert!(samples.len() <= 15);
            assert!(samples.windows(2).all(|p| p[0][0].as_u64() < p[1][0].as_u64()));
            all.extend(samples.iter().map(|s| s[0].as_u64().unwrap()));
            spans.push((first, *all.last().unwrap()));
        } else {
            all.push(first);
        }
    }
    all.sort_unstable();
    assert!(all.windows(2).all(|p| p[0] < p[1]));
    for (first, last) in spans {
        assert_eq!(all.binary_search(&last).unwrap() - all.binary_search(&first).unwrap(),
            (last - first) as usize, "gap inside group");
    }
    let stop = &rows.last().unwrap()["details"];
    assert_eq!(stop["line_count"], rows.len());
    let missing = *all.last().unwrap() as usize - all.len();
    assert_eq!(stop["dropped"], missing);
    missing
}

#[test]
fn interleaved_paths_compare_at_each_sample() {
    let temp = TempDir::new("interleaved_paths");
    let mut writer = Writer::test_start_with_snapshot(temp.join("record"),
        || json!({"state":{"views":[{"frame":0},{"frame":0}]}}));
    for i in 1..=300 {
        for view in 1..=2 {
            writer.sample(ActionSource::agent(), sample(1, view, i * view));
        }
    }
    let rows = rows(&mut writer);
    assert_eq!(check(&rows), 0);
    assert!(rows.len() < 50, "expected about 42 lines for 600 samples");
    for i in 1..=300 {
        for view in 1..=2 {
            let cut = Through::Sequence(1 + 2 * (i - 1) + view);
            let mut replay = Replay::default();
            for row in &rows {
                replay.push(row, cut);
            }
            assert_eq!(replay.state["views"][0]["frame"], i);
            assert_eq!(replay.state["views"][1]["frame"], 2 * (i - 1 + view - 1));
        }
    }
}

#[test]
fn source_fields_view_gesture_and_kind_each_separate_groups() {
    let temp = TempDir::new("path_identity");
    let mut w = Writer::test_start(temp.join("record"));
    let a = sample(1, 1, 8);
    for s in [a, sample(2, 1, 8), sample(2, 2, 8), PathSample { what: "scrub", ..a },
        PathSample { fields: &["cursor"], ..a }] {
        w.sample(ActionSource::agent(), s);
    }
    w.sample(ActionSource::program(), PathSample { fields: &["cursor"], ..a });
    let rows = rows(&mut w);
    assert_eq!(check(&rows), 0);
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[1]["details"]["samples"][0][2].as_i64(), Some(8));
    assert_eq!(rows[5]["details"]["fields"][2], "cursor");
    assert_eq!(rows[6]["source"]["actor"], "program");
}

#[test]
fn action_log_probe_gap_in_open_group() {
    let temp = TempDir::new("probe_gap");
    let (release, wait) = mpsc::channel();
    let (ready, resumed) = mpsc::channel();
    let mut w = Writer::test_start_with_snapshot(temp.join("record"), move || {
        ready.send(()).unwrap();
        wait.recv().unwrap();
        json!({})
    });
    resumed.recv_timeout(Duration::from_secs(10)).unwrap();
    let (processed, space) = mpsc::channel();
    w.emit_deferred(ActionSource::program(), "event", "Before motion", move || {
        processed.send(()).unwrap();
        json!({})
    });
    for i in 0..QUEUE_CAPACITY + 5 {
        w.sample(ActionSource::agent(), sample(1, 1, i));
    }
    release.send(()).unwrap();
    space.recv_timeout(Duration::from_secs(10)).unwrap();
    w.sample(ActionSource::agent(), sample(1, 1, 9));
    let saved = rows(&mut w);
    assert_eq!(check(&saved), 6);
}

#[test]
fn action_log_probe_fuzz_order() {
    let mut x = 88172645463325252u64;
    let mut next = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    for round in 0..12 {
        let temp = TempDir::new("probe_fuzz");
        let mut w = Writer::test_start(temp.join("record"));
        for i in 0..12000 {
            if i % (40 + 40 * (round % 4)) == 0 {
                thread::sleep(Duration::from_millis(1));
            }
            match next() % 12 {
                0 => { w.emit(ActionSource::program(), "e", "E", json!(1)); }
                1 if round % 2 == 0 => {
                    w.emit_deferred(ActionSource::agent(), "slow", "S", || {
                        thread::sleep(Duration::from_micros(300));
                        json!({})
                    });
                }
                2 => w.state_line(ActionSource::program(), true, || json!({})),
                n => w.sample(if n == 11 { ActionSource::program() } else { ActionSource::agent() },
                    sample(1 + next() % 2, 1 + next() as usize % 2, i)),
            }
        }
        check(&rows(&mut w));
    }
}
