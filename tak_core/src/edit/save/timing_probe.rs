//! Opt-in release measurement on private copies only.
use super::*;
use crate::edit::{label::*, *};
use std::{fs, sync::Arc, time::Instant};

fn edit(doc: &mut EditDocument, case: &str, path: &Path) -> usize {
    let snap = doc.snapshot();
    let input = snap.input().unwrap();
    let mut tracks: Vec<_> = snap
        .track_order()
        .iter()
        .map(|id| snap.track(id).unwrap().clone())
        .filter(|t| !t.samples.is_empty())
        .collect();
    tracks.sort_by_key(|t| std::cmp::Reverse(t.samples.len()));
    let mut payload = 0;
    let patch = if case == "rename" {
        let a = tracks.iter().find(|t| t.label.is_some()).unwrap();
        let b = tracks
            .iter()
            .find(|t| t.label.is_some() && t.label != a.label)
            .unwrap();
        payload = 16 + 16 + 4 + 8;
        let streams = CreationStreams::read_from_path(path).unwrap();
        LabelEditor::with_creation_streams(&streams)
            .label(
                &snap,
                &LabelRequest {
                    source: a.uid,
                    target: b.label.unwrap(),
                    current_frame: a.samples[0].frame(),
                    scope: LabelScope::default(),
                    backward: true,
                    forward: true,
                    increment: false,
                    visible_labels: vec![],
                    selection: EditSelection::default(),
                },
            )
            .unwrap()
            .unwrap()
    } else {
        let mut changes = vec![];
        for before in tracks {
            let mut v = before.samples.to_vec();
            if case == "gap" {
                let Some(i) = v
                    .windows(2)
                    .position(|w| (2..=31).contains(&(w[1].frame() - w[0].frame())))
                else {
                    continue;
                };
                let (a, b) = (v[i], v[i + 1]);
                let n = b.frame() - a.frame();
                v.splice(
                    i + 1..i + 1,
                    (1..n).map(|j| {
                        RawSample::new(
                            a.frame() + j,
                            std::array::from_fn(|k| {
                                a.xyz()[k] + (b.xyz()[k] - a.xyz()[k]) * j as f32 / n as f32
                            }),
                        )
                    }),
                );
                payload = 16 + 16 * (n as usize - 1);
            } else {
                for s in &mut v {
                    let mut xyz = s.xyz();
                    xyz[0] += 0.001;
                    *s = RawSample::new(s.frame(), xyz);
                }
                payload += 16 + 16 * v.len();
            }
            let mut after = (*before).clone();
            after.samples = v.into();
            changes.push(TrackChange {
                uid: before.uid,
                before: Some(before),
                after: Some(Arc::new(after)),
            });
            if case == "gap" || changes.len() == 10 {
                break;
            }
        }
        assert_eq!(changes.len(), if case == "gap" { 1 } else { 10 });
        EditPatch::prepare(
            &snap,
            changes,
            EditSelection::default(),
            EditSelection::default(),
            AffectedFrames {
                first: input.first_frame,
                last: input.last_frame,
            },
            EditResult::default(),
        )
        .unwrap()
    };
    doc.apply(&patch, true).unwrap();
    payload
}

#[test]
#[ignore]
fn save_timings() {
    let root = PathBuf::from(std::env::var_os("S1_DIR").unwrap());
    let dir = root.join(format!("probe-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let (a, b) = (dir.join("a"), dir.join("b"));
    fs::write(&a, [0; 1000]).unwrap();
    fs::write(&b, [1; 1000]).unwrap();
    let start = Instant::now();
    fs::rename(a, b).unwrap();
    println!("REPLACE,{}", start.elapsed().as_secs_f64() * 1e3);
    let mut files = vec![];
    for entry in fs::read_dir(&root).unwrap() {
        let orig = entry.unwrap().path();
        if takm::is_takm_path(&orig) {
            let f = File::open(&orig).unwrap();
            let n = f.metadata().unwrap().len();
            if takm::v2::is_archive(&f, n).unwrap() {
                let (logical, tail, _) = takm::restore_for_write(&f, n).unwrap();
                let legacy = dir.join(format!(
                    "legacy-{}",
                    orig.file_name().unwrap().to_str().unwrap()
                ));
                let mut out = File::create(&legacy).unwrap();
                out.write_all(&logical).unwrap();
                out.write_all(&tail).unwrap();
                files.push(legacy);
                let mut test = File::create(dir.join("scratch")).unwrap();
                let t = Instant::now();
                test.write_all(&logical).unwrap();
                let copy = t.elapsed();
                let t = Instant::now();
                std::hint::black_box(Sha256::digest(&logical));
                let hash = t.elapsed();
                test.rewind().unwrap();
                let t = Instant::now();
                let written = takm::v2_write::archive(&mut test, &logical, &tail).unwrap();
                test.set_len(written.size).unwrap();
                let encode = t.elapsed();
                let t = Instant::now();
                test.sync_all().unwrap();
                println!(
                    "CONTROL,{},{},copy={},hash={},archive={},sync={}",
                    orig.file_name().unwrap().to_str().unwrap(),
                    logical.len(),
                    copy.as_secs_f64() * 1e3,
                    hash.as_secs_f64() * 1e3,
                    encode.as_secs_f64() * 1e3,
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        files.push(orig);
    }
    files.sort();
    for orig in files {
        if !takm::is_takm_path(&orig) && !tak::is_take_path(&orig) {
            continue;
        }
        let name = orig.file_name().unwrap().to_str().unwrap();
        let src = dir.join(format!("work-{name}"));
        let dst = src.with_extension("takm");
        for case in ["rename", "gap", "ten"] {
            let result = std::panic::catch_unwind(|| {
                fs::copy(&orig, &src).unwrap();
                let (input, take) = PreparedInput::read_from_path(&src).unwrap();
                let view = crate::view_data::ViewData::build(take);
                let mut doc = EditDocument::unloaded(src.clone());
                doc.install_prepared(doc.revision(), input).unwrap();
                let bytes = edit(&mut doc, case, &src);
                for run in 1..=2 {
                    let source = if run == 1 { &src } else { &dst };
                    let size = source.metadata().unwrap().len();
                    let expected_source = FileVersion::capture(source).unwrap();
                    let expected_destination = FileVersion::capture(&dst).unwrap();
                    let mut last = Instant::now();
                    let begin = last;
                    let mut phases = Vec::with_capacity(12);
                    let mut tick = |phase: &str| {
                        let now = Instant::now();
                        phases.push(format!("{}={:.6}", phase, (now - last).as_secs_f64() * 1e3));
                        last = now;
                        Ok(())
                    };
                    let snapshot = doc.snapshot();
                    tick("snapshot").unwrap();
                    let _updated = view.rebuild_markers(&snapshot).unwrap();
                    tick("view").unwrap();
                    let request = SaveRequest {
                        snapshot,
                        source: source.clone(),
                        destination: dst.clone(),
                        expected_source,
                        expected_destination,
                    };
                    let outcome = save_inner(request, &Records::File(&[]), &mut tick).unwrap();
                    tick("finish").unwrap();
                    let _comments = takm::read_comments(&dst).unwrap();
                    tick("comments").unwrap();
                    let _rescue =
                        crate::edit::rescue::Rescue::read(&dst, &outcome.version).unwrap();
                    tick("rescue").unwrap();
                    let ms = begin.elapsed().as_secs_f64() * 1e3;
                    let reload = Instant::now();
                    let _ = PreparedInput::read_from_path(&dst).unwrap();
                    println!(
                        "SAVE,{name},{case},{run},{},{},{},{ms:.6},reload={:.6},{}",
                        size,
                        dst.metadata().unwrap().len(),
                        if run == 1 { bytes } else { 0 },
                        reload.elapsed().as_secs_f64() * 1e3,
                        phases.join(",")
                    );
                }
            });
            if result.is_err() {
                println!("FAILED,{name},{case}");
            }
            if dst.exists() {
                fs::remove_file(&dst).unwrap();
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
}
