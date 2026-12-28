use super::*;
use crate::takm::actions::{self, EditBlock, Recording, read_edits, write_edits};
use crate::test_support::{ChildGuard, child_test};
use std::fs;
use std::process::Stdio;

#[test]
fn recording_token_survives_marker_save() {
    for layout in [1, 2] {
        let f = Fixture::new("marker_guard");
        let p = fixture_file(&f, "marker.takm", layout);
        let mut rec = Recording::open(&p).unwrap();
        rec.finish(0, 3000, b"{}\n").unwrap();
        let id = rec.id();
        write_edits(&p, id, 1, b"old").unwrap();
        let mut token = String::new();
        let (revision, _) = actions::read_edits_checked(&p, id, 1, Some(&mut token)).unwrap();
        let mut doc = open_doc(&p, false);
        let before = FileVersion::capture(&p).unwrap();
        let old = first(&doc);
        crate::edit::shift_first_sample(&mut doc, 0.125);
        assert_ne!(old, first(&doc));
        TakmSave.save(SaveRequest {
            snapshot: doc.snapshot(), source: p.clone(), destination: p.clone(),
            expected_source: before.clone(), expected_destination: before,
        }).unwrap();
        assert_eq!(actions::write_edits_checked(&p, id, 1, b"next", Some(revision), Some(&mut token)).unwrap(), 2);
        assert_eq!(first(&open_doc(&p, false)), first(&doc));
    }
}

#[test]
fn recording_edit_states() {
    for layout in [1, 2] {
        let f = Fixture::new("edit_states");
        let p = fixture_file(&f, "states.takm", layout);
        let mut r = Recording::open(&p).unwrap();
        assert!(write_edits(&p, r.id(), 1, b"missing").is_err());
        r.finish(0, 60000, b"{}\n").unwrap();
        let id = r.id();
        assert_eq!(read_edits(&p, id, 1).unwrap(), EditBlock::None);
        let mut other = Recording::open(&p).unwrap();
        other.finish(0, 5, b"{}\n").unwrap();
        let before = FileVersion::capture(&p).unwrap();
        let raw = b"\0\xff40 seconds\r\n";
        assert_eq!(write_edits(&p, id, 2, raw).unwrap(), 1);
        assert_eq!(read_edits(&p, other.id(), 2).unwrap(), EditBlock::None);
        assert_eq!(read_edits(&p, id, 1).unwrap(), EditBlock::Newer { version: 2 });
        assert!(write_edits(&p, id, 1, b"stale editor").is_err());
        let expected = EditBlock::Readable { revision: 1, version: 2, bytes: raw.to_vec() };
        assert_eq!(read_edits(&p, id, 2).unwrap(), expected);
        let size = fs::metadata(&p).unwrap().len();
        assert_eq!(write_edits(&p, id, 2, b"next").unwrap(), 2);
        let file = fs::OpenOptions::new().write(true).open(&p).unwrap();
        file.set_len(if layout == 1 { size + 75 } else { size - 1024 + 530 }).unwrap();
        drop(file);
        assert_eq!(read_edits(&p, id, 2).unwrap(), expected);
        assert_eq!(write_edits(&p, id, 2, b"retry").unwrap(), 2);
        let text = takm::read_tail_text(&p).unwrap();
        let line = text.lines().last().unwrap().replace(",2,2,block,", ",3,2,block,");
        let damaged = line.replace(",zstd,5,", ",zstd,4,");
        takm::append_lines(&p, &[damaged]).unwrap();
        assert_eq!(read_edits(&p, id, 2).unwrap(), EditBlock::Damaged);
        assert_eq!(write_edits(&p, id, 2, b"").unwrap(), 4);
        assert_eq!(read_edits(&p, id, 2).unwrap(), EditBlock::Readable {
            revision: 4, version: 2, bytes: Vec::new(),
        });
        assert_eq!(FileVersion::capture(&p).unwrap(), before);
        assert_eq!(actions::read(&p, id).unwrap(), b"{}\n");
        assert_eq!(actions::list(&p).unwrap().len(), 2);
        assert!(write_edits(&p, id, 1, &vec![0; (1 << 20) + 1]).is_err());
        assert!(write_edits(&p.with_file_name("gone.takm"), id, 1, b"x").is_err());
        let future = format!("@AR1,edit,{id},5,3,block,future,5,unknown,data,,");
        takm::append_lines(&p, &[future]).unwrap();
        assert_eq!(read_edits(&p,id,2).unwrap(), EditBlock::Newer { version:3 });
        assert!(write_edits(&p,id,2,b"older viewer").is_err());
        assert_eq!(read_edits(&p,id,3).unwrap(), EditBlock::Damaged);
        assert_eq!(write_edits(&p,id,3,b"repaired").unwrap(),6);
    }
}

fn open_doc(path: &Path, motion: bool) -> EditDocument {
    let input = if motion {
        crate::c3d::open(path).unwrap().prepare().unwrap().0
    } else {
        PreparedInput::read_from_path(path).unwrap().0
    };
    let mut doc = EditDocument::unloaded(path.to_owned());
    doc.install_prepared(doc.revision(), input).unwrap();
    doc
}

fn first(doc: &EditDocument) -> [f32; 3] {
    let snap = doc.snapshot();
    snap.track(&snap.track_order()[0]).unwrap().samples[0].xyz()
}

fn check(path: &Path, motion: bool, point: [f32; 3], count: u64, parts: usize, id: &str, revision: u64) {
    let disk = first(&open_doc(path, motion));
    assert!(disk.iter().zip(point).all(|(a, b)| (a - b).abs() < 0.00001), "{disk:?} vs {point:?}");
    let parsed = takm::read_comments(path).unwrap();
    assert_eq!(parsed.skipped, 0);
    assert_eq!(parsed.events.iter().map(|e| e.id).collect::<Vec<_>>(), (1..=count).collect::<Vec<_>>());
    assert_eq!(actions::read(path, id).unwrap(), b"{}\n".repeat(parts));
    let expected = if revision == 0 { EditBlock::None } else { EditBlock::Readable {
        revision, version: 1, bytes: revision.to_le_bytes().to_vec(),
    }};
    assert_eq!(read_edits(path, id, 1).unwrap(), expected);
}

#[test]
fn recording_edits_two_processes() {
    const PATH: &str = "TAK_EDIT_JOURNAL_TEST";
    if let Some(path) = std::env::var_os(PATH) {
        let p = PathBuf::from(path);
        let id = std::env::var("TAK_EDIT_RECORDING_ID").unwrap();
        let mut input = std::io::stdin().lock();
        for revision in 1..=12u64 {
            input.read_exact(&mut [0]).unwrap();
            assert_eq!(write_edits(&p, &id, 1, &revision.to_le_bytes()).unwrap(), revision);
            fs::write(p.with_extension(revision.to_string()), []).unwrap();
        }
        return;
    }
    for (layout, seed) in [(1, 1701u64), (2, 1702), (3, 1703)] {
        let f = Fixture::new("editor_process");
        let motion = layout == 3;
        let p = if motion {
            let seed_path = f.dir.join("seed.bin");
            fs::write(&seed_path, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
            let input = f.dir.join("walk.c3d");
            crate::c3d::Source::read(&seed_path).unwrap()
                .save(&Default::default(), &input, crate::c3d::Taken::Refuse).unwrap();
            takm::convert(&input, None).unwrap().out
        } else { fixture_file(&f, "walk.takm", layout) };
        let mut rec = Recording::open(&p).unwrap();
        rec.append(0, 0, b"{}\n").unwrap();
        let mut child = ChildGuard(child_test(module_path!(), "recording_edits_two_processes")
            .env(PATH, &p).env("TAK_EDIT_RECORDING_ID", rec.id())
            .stdin(Stdio::piped()).spawn().unwrap());
        let mut state = seed;
        let mut phases = [0usize; 4];
        for n in 1..=12u64 {
            let mut doc = open_doc(&p, motion);
            let old = first(&doc);
            let mut opened = motion.then(|| crate::c3d::open(&p).unwrap());
            let mut target = opened.as_ref().map(|c| c.window_target(None).unwrap());
            let before = FileVersion::capture(&p).unwrap();
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let updated = first(&doc);
            assert_ne!(old, updated);
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let phase = ((state >> 32) % 4) as usize;
            phases[phase] += 1;
            let mut count = n - 1;
            let mut parts = n as usize;
            let mut point = old;
            let mut revision = n - 1;
            for step in 0..4 {
                if phase == step { child.stdin.as_mut().unwrap().write_all(&[1]).unwrap(); }
                match step {
                    0 => {} // Worker appends while the viewer holds a dirty snapshot.
                    1 => {
                        takm::append_events(&p, &[event(n, "walk".into())]).unwrap();
                        count += 1;
                    }
                    2 => {
                        rec.append(n, n * 5000, b"{}\n").unwrap();
                        parts += 1;
                    }
                    _ => {
                        if let Some(c) = opened.as_mut() {
                            c.save_window(Some(&doc.snapshot()), target.take().unwrap(), &false.into()).unwrap();
                        } else {
                            TakmSave.save(SaveRequest {
                                snapshot: doc.snapshot(), source: p.clone(), destination: p.clone(),
                                expected_source: before.clone(), expected_destination: before.clone(),
                            }).unwrap();
                        }
                        point = updated;
                    }
                }
                if phase == step {
                    let start = std::time::Instant::now();
                    while !p.with_extension(n.to_string()).exists() {
                        if child.try_wait().unwrap().is_some() { child.assert_one_passed(); panic!("missing edit"); }
                        assert!(start.elapsed() < Duration::from_secs(30));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    revision = n;
                }
                if step != 3 { assert_eq!(FileVersion::capture(&p).unwrap(), before); }
                check(&p, motion, point, count, parts, rec.id(), revision);
            }
        }
        child.assert_one_passed();
        rec.finish(13, 60000, b"").unwrap();
        check(&p, motion, first(&open_doc(&p, motion)), 12, 13, rec.id(), 12);
        assert!(actions::list(&p).unwrap()[0].complete);
        println!("layout={layout} seed={seed} dirty/comment/part/save={phases:?}");
    }
}
