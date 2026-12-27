//! Taking recordings out of a file, on purpose at the worst moments.
use super::*;
use super::super::recordings::{remove_with, restore_with};
use crate::takm::actions::{self, remove, EditBlock, Recording, Use};
use crate::test_support::child_test;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

/// Layout 3 stands for the C3D profile of layout 2.
fn take(f: &Fixture, layout: u8) -> PathBuf {
    if layout < 3 { return fixture_file(f, "take.takm", layout); }
    let seed = f.dir.join("seed.bin");
    std::fs::write(&seed, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
    let input = f.dir.join("take.c3d");
    crate::c3d::Source::read(&seed).unwrap().save(&Default::default(), &input, crate::c3d::Taken::Refuse).unwrap();
    takm::convert(&input, None).unwrap().out
}

fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = b"{\"a\":\"".to_vec();
    out.extend((0..n).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; b'a' + (x % 26) as u8 }));
    out.extend_from_slice(b"\"}\n");
    out
}

fn record(p: &Path, seed: u64) -> String {
    let mut r = Recording::open(p).unwrap();
    r.append(0, 5, &noise(900, seed)).unwrap();
    r.finish(1, 9, &noise(300, seed + 1000)).unwrap();
    r.id().to_owned()
}

fn numbers(p: &Path) -> Vec<usize> { actions::list(p).unwrap().iter().map(|r| r.number).collect() }
fn holds(p: &Path, text: &str) -> bool {
    std::fs::read(p).unwrap().windows(text.len()).any(|w| w == text.as_bytes())
}
/// What rows of `id` hold: their packed text and the id itself.
fn secrets(p: &Path, id: &str) -> Vec<String> {
    let mut found: Vec<_> = takm::read_tail_text(p).unwrap().lines().filter(|l| l.contains(id))
        .flat_map(|l| l.split(',').filter(|s| s.len() > 40).map(str::to_owned).collect::<Vec<_>>()).collect();
    found.push(id.to_owned());
    found
}
fn entries(dir: &Path) -> HashSet<std::ffi::OsString> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect()
}
/// All bytes of the take without the Comments: the sealed part, for layout 2 its packed members.
fn body(p: &Path) -> Vec<Vec<u8>> {
    let file = File::open(p).unwrap();
    let len = file.metadata().unwrap().len();
    if !takm::v2::is_archive(&file, len).unwrap() {
        let end = takm::read_index(&file, len).unwrap().tail_start() as usize;
        return vec![std::fs::read(p).unwrap()[..end].to_vec()];
    }
    let archive = takm::v2::Archive::open(&file, len).unwrap();
    archive.verify_append_body().unwrap();
    let mut facts: Value = serde_json::from_slice(archive.catalog_bytes()).unwrap();
    let members = facts["parts"].as_object().unwrap().values().map(|v| archive.member(v[0].as_str().unwrap()).unwrap()).collect::<Vec<_>>();
    for key in ["tar_comment_size", "tar_comment_header"] { facts.as_object_mut().unwrap().remove(key); }
    [vec![serde_json::to_vec(&facts).unwrap()], members].concat()
}

#[test]
fn recording_remove_and_take_back() {
    for (layout, saved) in [(1, false), (2, false), (2, true), (3, false), (3, true)] {
        let f = Fixture::new("remove");
        let p = take(&f, layout);
        takm::append_events(&p, &[event(1, "한글".into())]).unwrap();
        let ids: Vec<_> = (1..4).map(|n| {
            let id = record(&p, n);
            actions::write_edits(&p, &id, 1, &noise(80, n + 50)).unwrap();
            takm::append_events(&p, &[event(n + 1, "x".into())]).unwrap();
            id
        }).collect();
        // Rows of a kind that only a later viewer writes, and the rest of a crash.
        takm::append_lines(&p, &[format!("@AR1,later,{},SECRETSECRETSECRETSECRETSECRETSECRETSECRETSECRET", ids[1]),
            format!("@AR1,action,{},7,1,part,zstd,3,abc", ids[1])]).unwrap();
        // A save moves all rows into the base Comments, whose size is under the seal.
        if saved { save_progress(&p, None, Some(3), None, None).unwrap(); }
        let old = std::fs::read(&p).unwrap();
        let (old_body, old_text, version) = (body(&p), takm::read_tail_text(&p).unwrap(), FileVersion::capture(&p).unwrap());
        let content = |n: usize| (actions::read(&p, &ids[n]).unwrap(), actions::read_edits(&p, &ids[n], 1).unwrap());
        let keep: Vec<_> = (0..3).map(content).collect();
        let gone = secrets(&p, &ids[1]);
        assert!(gone.len() > 5 && gone.iter().all(|s| holds(&p, s)));

        let plan = remove_recordings(&p, &ids[1..2], None, true).unwrap();
        assert!(std::fs::read(&p).unwrap() == old, "a dry run writes nothing");
        assert_eq!(plan.recordings.iter().map(|r| r.number).collect::<Vec<_>>(), [2]);
        let done = remove_recordings(&p, &ids[1..2], None, false).unwrap();
        let size = std::fs::metadata(&p).unwrap().len();
        println!("layout {layout} saved {saved}: {} to {size} bytes", old.len());
        assert_eq!((plan.swap.saved.stamp.0, done.swap.saved.stamp.0, done.swap.before.0), (size, size, old.len() as u64));
        assert_eq!(done.swap.saved.stamp, file_stamp::at(&p).unwrap());
        assert!(size < old.len() as u64);
        for s in &gone { assert!(!holds(&p, s), "left in the file: {s}"); }
        assert_eq!(numbers(&p), [3, 1]);
        assert!(content(0) == keep[0] && content(2) == keep[2]);
        assert!(body(&p) == old_body);
        // The other rows are the same bytes in the same order. One mark is new.
        let text = takm::read_tail_text(&p).unwrap();
        let others: Vec<_> = old_text.lines().filter(|l| !l.contains(&ids[1])).collect();
        let kept: Vec<_> = text.lines().filter(|l| !l.contains(&format!("{:048x}", 2))).collect();
        assert_eq!(others, kept);
        assert_eq!(text.lines().count(), kept.len() + 1);
        let now = FileVersion::capture(&p).unwrap();
        assert_eq!(done.swap.saved.version.as_ref(), Some(&now));
        assert_eq!(now == version, !saved, "only the size of the base Comments is under the seal");
        assert_eq!(done.swap.saved.fixed_len, takm::fixed_len(&p).unwrap());
        assert_eq!(remove_recordings(&p, &ids[1..2], None, false).unwrap_err(), Refused::NoSuchRecording);

        // Goes on in the changed file, then comes back into its old place.
        let four = record(&p, 9);
        takm::append_events(&p, &[event(9, "x".into())]).unwrap();
        if layout < 3 { TakmSave.save(attack_tests::edited(&p, &p, 1.)).unwrap(); }
        let current = body(&p);
        restore_recordings(&p, &done, None).unwrap();
        assert_eq!(numbers(&p), [4, 3, 2, 1]);
        assert_eq!(actions::list(&p).unwrap()[0].id, four);
        assert_eq!((0..3).map(content).collect::<Vec<_>>(), keep);
        assert!(body(&p) == current);
        assert_eq!(takm::read_comments(&p).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 3, 4, 9]);
        assert_eq!(restore_recordings(&p, &done, None).unwrap_err(), Refused::AlreadyThere);

        let all: Vec<_> = ids.iter().cloned().chain([four.clone()]).collect();
        remove_recordings(&p, &all, None, false).unwrap();
        assert!(numbers(&p).is_empty() && all.iter().all(|id| !holds(&p, id)));
        record(&p, 20);
        assert_eq!(numbers(&p), [5]);
    }
}

/// Random work of several windows on one file, compared with a plain list after every step.
#[test]
fn recording_remove_random() {
    let runs = crate::test_support::lanes(8, |lane| {
        let mut steps = [0; 12];
        for seed in (0..96u64).filter(|s| s % 8 == lane as u64) { random(seed, &mut steps); }
        steps
    });
    for n in 0..12 { assert!(runs.iter().map(|r| r[n]).sum::<usize>() > 0, "step {n} never ran"); }
    println!("steps {:?}", (0..12).map(|n| runs.iter().map(|r| r[n]).sum::<usize>()).collect::<Vec<_>>());
}

fn random(seed: u64, steps: &mut [usize; 12]) {
    struct Take { id: String, raw: Vec<u8>, parts: u64, ended: bool, cut: Option<Vec<u8>> }
    let layout = 1 + (seed % 3) as u8;
    let f = Fixture::new("remove_random");
    let p = take(&f, layout);
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut dice = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as usize % n };
    let mut live: BTreeMap<usize, Take> = BTreeMap::new();
    let mut writers: Vec<(usize, Recording)> = Vec::new();
    let mut away: Option<(Removed, BTreeMap<usize, Take>)> = None;
    let mut lost: Vec<String> = Vec::new();
    let (mut next, mut comments, mut progress) = (1, Vec::new(), None);
    for step in 0..36u64 {
        let op = dice(12);
        let raw = noise(20 + dice(400), seed * 100 + step);
        let ended: Vec<usize> = live.iter().filter(|(_, t)| t.ended).map(|(n, _)| *n).collect();
        let mut did = true;
        match op {
            0 | 1 => {
                let mut r = Recording::open(&p).unwrap();
                r.append(0, step, &raw).unwrap();
                live.insert(next, Take { id: r.id().into(), raw, parts: 1, ended: false, cut: None });
                writers.push((next, r));
                next += 1;
            }
            2 | 3 if !writers.is_empty() => {
                let at = dice(writers.len());
                let (n, r) = &mut writers[at];
                let t = live.get_mut(n).unwrap();
                if op == 2 { r.append(t.parts, step, &raw).unwrap(); } else { r.finish(t.parts, step, &raw).unwrap(); }
                t.raw.extend_from_slice(&raw);
                t.parts += 1;
                if op == 3 { t.ended = true; writers.remove(at); }
            }
            4 => { takm::append_events(&p, &[event(step + 1, "x".into())]).unwrap(); comments.push(step + 1); }
            5 if !live.is_empty() => {
                let n = dice(live.len());
                let t = live.values_mut().nth(n).unwrap();
                actions::write_edits(&p, &t.id, 1, &raw).unwrap();
                t.cut = Some(raw);
            }
            6 if layout < 3 => { TakmSave.save(attack_tests::edited(&p, &p, 1.)).unwrap(); }
            7 => {
                let new = Some(step as i64 % 5);
                save_progress(&p, progress, new, None, None).unwrap();
                progress = new;
            }
            8 if !live.is_empty() => {
                // A window of another program dies in the middle of a row.
                use std::io::{Seek, SeekFrom};
                let row = id_row(&live.values().nth(dice(live.len())).unwrap().id);
                let mut file = OpenOptions::new().write(true).open(&p).unwrap();
                file.seek(SeekFrom::End(if layout == 1 { 0 } else { -1024 })).unwrap();
                file.write_all(if layout == 1 { &row[..30 + dice(40)] } else { b"comments/000" }).unwrap();
            }
            9 | 10 if !ended.is_empty() => {
                let some: Vec<usize> = ended.into_iter().filter(|_| dice(2) == 0).collect();
                if some.is_empty() { did = false } else {
                    let ids: Vec<_> = some.iter().map(|n| live[n].id.clone()).collect();
                    let done = remove_recordings(&p, &ids, None, false).unwrap_or_else(|e| panic!("seed {seed} step {step}: {e:?}"));
                    let gone: BTreeMap<_, _> = some.iter().map(|n| (*n, live.remove(n).unwrap())).collect();
                    lost.extend(ids);
                    away = Some((done, gone));
                }
            }
            11 if away.is_some() => {
                let (done, back) = away.take().unwrap();
                restore_recordings(&p, &done, None).unwrap_or_else(|e| panic!("seed {seed} step {step}: {e:?}"));
                lost.retain(|id| !back.values().any(|t| t.id == *id));
                live.extend(back);
            }
            _ => did = false,
        }
        if !did { continue; }
        steps[op] += 1;
        if let Some((n, r)) = writers.first() {
            assert_eq!(remove_recordings(&p, &[r.id().into()], None, false).unwrap_err(), Refused::BeingMade(*n));
        }
        let what = format!("seed {seed} layout {layout} step {step} op {op}");
        let list = actions::list(&p).unwrap();
        assert_eq!(list.iter().map(|r| (r.number, r.id.as_str(), r.complete, r.parts)).collect::<Vec<_>>(),
            live.iter().rev().map(|(n, t)| (*n, t.id.as_str(), t.ended, t.parts)).collect::<Vec<_>>(), "{what}");
        for t in live.values() {
            assert!(actions::read(&p, &t.id).unwrap() == t.raw, "{what}");
            match (actions::read_edits(&p, &t.id, 1).unwrap(), &t.cut) {
                (EditBlock::None, None) => {}
                (EditBlock::Readable { bytes, .. }, Some(cut)) if bytes == *cut => {}
                (found, _) => panic!("{what}: {found:?}"),
            }
        }
        assert_eq!(takm::read_comments(&p).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(), comments, "{what}");
        for id in &lost { assert!(!holds(&p, id), "{what}: a removed recording is still in the file"); }
        let file = File::open(&p).unwrap();
        assert_eq!(crate::tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0, progress, "{what}");
        takm::verify_fixed(&p).unwrap();
    }
}

fn id_row(id: &str) -> Vec<u8> { format!("@AR1,action,{id},900,9,part,zstd,").into_bytes() }

#[test]
fn recording_remove_refuses_and_leaves_the_file() {
    for layout in [1, 2, 3] {
        let f = Fixture::new("remove_refuse");
        let p = take(&f, layout);
        let id = record(&p, 1);
        let ids = [id.clone()];
        let no = |path: &Path, ids: &[String], why: Refused| {
            let bytes = std::fs::read(&p).unwrap();
            let files = entries(&f.dir);
            for dry in [true, false] {
                assert_eq!(remove_recordings(path, ids, None, dry).unwrap_err(), why);
                assert!(std::fs::read(&p).unwrap() == bytes, "{why:?}");
                assert_eq!(entries(&f.dir), files);
            }
            assert!(why.to_string().ends_with(['요', '.', ')']));
        };
        no(Path::new("ssh://host/a.takm"), &ids, Refused::Server);
        no(Path::new("@ssh/host/a.takm"), &ids, Refused::Server);
        no(&f.tak, &ids, Refused::NotTakm);
        no(&f.dir.join("none.takm"), &ids, Refused::Missing);
        no(&p, &[], Refused::NoSuchRecording);
        no(&p, &[id.clone(), "0".repeat(48)], Refused::NoSuchRecording);

        let window = actions::playing(&p, &id).unwrap();
        assert_eq!(actions::used(&p, &id), Some(Use::Playing));
        no(&p, &ids, Refused::BeingPlayed(1));
        // The same recording in a copy is another matter.
        let copy = f.dir.join("copy.takm");
        std::fs::copy(&p, &copy).unwrap();
        remove_recordings(&copy, &ids, None, false).unwrap();
        drop(window);
        assert_eq!(actions::used(&p, &id), None);

        let mut live = Recording::open(&p).unwrap();
        live.append(0, 1, b"{}\n").unwrap();
        let second = [live.id().to_owned()];
        assert_eq!(actions::used(&p, live.id()), Some(Use::Making));
        no(&p, &second, Refused::BeingMade(2));
        // An older viewer gives no sign but its last part. A crash looks the same for 30 seconds.
        drop(live);
        assert_eq!(actions::used(&p, &second[0]), None);
        no(&p, &second, Refused::BeingMade(2));
        let old = format!("{:016x}{:032x}", 1_700_000_000_000u64, 77);
        let row = takm::read_tail_text(&p).unwrap().lines().find(|l| l.contains(&second[0])).unwrap().replace(&second[0], &old);
        takm::append_lines(&p, &[row]).unwrap();
        assert!(!actions::list(&p).unwrap()[0].complete);
        remove_recordings(&p, &[old], None, false).unwrap();

        let alias = f.dir.join("alias.takm");
        std::fs::hard_link(&p, &alias).unwrap();
        no(&p, &ids, Refused::TwoNames);
        std::fs::remove_file(alias).unwrap();
        let rights = std::fs::metadata(&p).unwrap().permissions();
        let mut closed = rights.clone();
        closed.set_readonly(true);
        std::fs::set_permissions(&p, closed).unwrap();
        no(&p, &ids, Refused::ReadOnly);
        std::fs::set_permissions(&p, rights).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let set = |mode| std::fs::set_permissions(&*f.dir, std::fs::Permissions::from_mode(mode)).unwrap();
            set(0o555);
            // The superuser writes everywhere.
            if File::create(f.dir.join("probe")).is_err() {
                assert_eq!(remove_recordings(&p, &ids, None, false).unwrap_err(), Refused::FolderReadOnly);
            }
            set(0o755);
            let _ = std::fs::remove_file(f.dir.join("probe"));
        }
        let good = std::fs::read(&p).unwrap();
        let mut bad = good.clone();
        let at = if layout == 1 { 70 } else { 512 * 4 + 5 };
        bad[at] ^= 1;
        std::fs::write(&p, &bad).unwrap();
        assert!(matches!(remove_recordings(&p, &ids, None, false), Err(Refused::Damaged(_))));
        assert!(std::fs::read(&p).unwrap() == bad);
        std::fs::write(&p, &good).unwrap();

        // A program without our lock writes while the copy is checked.
        let mut late = Vec::new();
        let why = remove_with(&p, &ids, None, false, &mut |step| {
            if step == "checked" {
                std::fs::OpenOptions::new().append(true).open(&p)?.write_all(&[0; 512])?;
                late = std::fs::read(&p)?;
            }
            Ok(())
        });
        assert_eq!(why.unwrap_err(), Refused::Changed);
        assert!(std::fs::read(&p).unwrap() == late);
        std::fs::write(&p, &good).unwrap();

        // Another take got this name. The rows do not belong there.
        let done = remove_recordings(&p, &ids, None, false).unwrap();
        let ours = std::fs::read(&p).unwrap();
        let g = Fixture::from_bytes("remove_other", &crate::sample_tak::sample_tak_for_label_walk());
        std::fs::copy(fixture_file(&g, "other.takm", layout.min(2)), &p).unwrap();
        let theirs = std::fs::read(&p).unwrap();
        assert_eq!(restore_recordings(&p, &done, None).unwrap_err(), Refused::OtherTake);
        assert!(std::fs::read(&p).unwrap() == theirs);
        std::fs::write(&p, ours).unwrap();
        restore_recordings(&p, &done, None).unwrap();
        assert_eq!(numbers(&p), [2, 1]);
    }
}

#[test]
fn recording_remove_keeps_comments_that_look_like_rows() {
    let f = Fixture::new("remove_look");
    let p = fixture_file(&f, "look.takm", 1);
    let id = record(&p, 3);
    let row = takm::read_tail_text(&p).unwrap().lines().last().unwrap().to_owned();
    let mut look = event(5, "x".into());
    look.text = format!("{row} \"한글");
    takm::append_events(&p, &[look]).unwrap();
    // A Comment over several lines, then one that a crash cut inside a letter and inside the quotes.
    let mut file = OpenOptions::new().append(true).open(&p).unwrap();
    file.write_all(format!("t,add,6,,1,2,Note,\"first\r\n{row}\r\nlast\",1,,a|1,\r\n").as_bytes()).unwrap();
    file.write_all(format!("t,add,7,,1,2,Note,\"first\r\n{row}\r\n").as_bytes()).unwrap();
    file.write_all(&"한".as_bytes()[..2]).unwrap();
    drop(file);
    let old = std::fs::read(&p).unwrap();
    let comments = takm::read_comments(&p).unwrap();
    assert_eq!((comments.events.len(), comments.cut), (2, true));
    let done = remove_recordings(&p, &[id], None, false).unwrap();
    let new = std::fs::read(&p).unwrap();
    assert!(numbers(&p).is_empty());
    assert_eq!(takm::read_comments(&p).unwrap(), comments);
    let from = old.windows(8).position(|w| w == b"t,add,6,").unwrap();
    assert!(new.ends_with(&old[from..]), "from the Comments on every byte is the same");
    restore_recordings(&p, &done, None).unwrap();
    assert!(std::fs::read(&p).unwrap() == old, "nothing between: the old file byte for byte");
}

/// The process ends at every step and at every single write. Old or new file, never a mixture.
#[test]
fn recording_remove_crash() {
    const TAKE: &str = "TAK_REMOVE_CRASH_TAKE";
    const STEP: &str = "TAK_REMOVE_CRASH_STEP";
    if let Some(p) = std::env::var_os(TAKE) {
        let wanted = std::env::var(STEP).unwrap();
        let (name, count) = wanted.split_once(':').unwrap();
        let mut left: usize = count.parse().unwrap();
        let p = PathBuf::from(p);
        let ids = [actions::list(&p).unwrap()[1].id.clone()];
        remove_with(&p, &ids, None, false, &mut |step| {
            if step == name { left -= 1; if left == 0 { std::process::abort(); } }
            Ok(())
        }).unwrap();
        return;
    }
    let ran = crate::test_support::lanes(4, |lane| {
        let (layout, saved) = [(1, false), (2, false), (2, true), (3, true)][lane];
        let f = Fixture::new("remove_crash");
        let p = take(&f, layout);
        for n in 1..3 { record(&p, n); takm::append_events(&p, &[event(n, "x".into())]).unwrap(); }
        if saved { save_progress(&p, None, Some(3), None, None).unwrap(); }
        let old = std::fs::read(&p).unwrap();
        let ids = [actions::list(&p).unwrap()[1].id.clone()];
        let gone = secrets(&p, &ids[0]);
        remove_recordings(&p, &ids, None, false).unwrap();
        let new = std::fs::read(&p).unwrap();
        let files = entries(&f.dir);
        let mut seen = [0, 0];
        for (step, many) in [("planned", false), ("created", false), ("write", true), ("written", false), ("checked", false), ("replaced", false)] {
            for n in 1.. {
                std::fs::write(&p, &old).unwrap();
                let out = child_test(module_path!(), "recording_remove_crash").env(TAKE, &p).env(STEP, format!("{step}:{n}")).output().unwrap();
                let now = std::fs::read(&p).unwrap();
                if out.status.success() { assert!(many && n > 3 && now == new); break; }
                assert!(now == if step == "replaced" { &new[..] } else { &old[..] }, "layout {layout} {step} {n}");
                seen[usize::from(step == "replaced")] += 1;
                for name in entries(&f.dir).difference(&files) {
                    let rest = f.dir.join(name);
                    assert!(name.to_string_lossy().starts_with('.'));
                    assert!(gone.iter().all(|s| !holds(&rest, s)), "{step} {n} left the recording in {name:?}");
                    std::fs::remove_file(rest).unwrap();
                }
                if step != "replaced" { remove_recordings(&p, &ids, None, false).unwrap(); }
                assert!(std::fs::read(&p).unwrap() == new, "the next try works");
                if !many { break; }
            }
        }
        seen
    });
    println!("ended with the old file and with the new file: {ran:?}");
}

/// No space at every single write, for removing and for putting back.
#[test]
fn recording_remove_full_disk() {
    for (layout, saved) in [(1, false), (2, false), (2, true), (3, true)] {
        let f = Fixture::new("remove_full");
        let p = take(&f, layout);
        let ids = [record(&p, 1)];
        record(&p, 2);
        if saved { save_progress(&p, None, Some(3), None, None).unwrap(); }
        let files = entries(&f.dir);
        let mut done = None;
        for back in [false, true] {
            let old = std::fs::read(&p).unwrap();
            for step in ["created", "write", "written"] {
                for n in 1.. {
                    let mut left = n;
                    let mut full = |here: &str| {
                        if here == step { left -= 1; if left == 0 { return Err(io::ErrorKind::StorageFull.into()); } }
                        Ok(())
                    };
                    let why = if back { restore_with(&p, done.as_ref().unwrap(), None, &mut full).err() }
                        else { remove_with(&p, &ids, None, false, &mut full).map(|d| done = Some(d)).err() };
                    if why.is_none() { assert!(step == "write" && n > 3); std::fs::write(&p, &old).unwrap(); break; }
                    assert_eq!(why, Some(Refused::DiskFull), "{step} {n}");
                    assert!(std::fs::read(&p).unwrap() == old);
                    assert_eq!(entries(&f.dir), files);
                    if step != "write" { break; }
                }
            }
            if !back { done = Some(remove_recordings(&p, &ids, None, false).unwrap()); }
        }
        restore_recordings(&p, done.as_ref().unwrap(), None).unwrap();
        assert_eq!(numbers(&p), [2, 1]);
    }
}

/// The system itself stops the write in the middle.
#[test]
#[cfg(unix)]
fn recording_remove_real_short_write() {
    const TAKE: &str = "TAK_REMOVE_SHORT_TAKE";
    if let Some(p) = std::env::var_os(TAKE) {
        let p = PathBuf::from(p);
        let ids = [actions::list(&p).unwrap()[0].id.clone()];
        assert_eq!(remove_recordings(&p, &ids, None, false).unwrap_err(), Refused::DiskFull);
        return;
    }
    for layout in [1, 2, 3] {
        let f = Fixture::new("remove_short");
        let p = take(&f, layout);
        for n in 0..12 { takm::append_events(&p, &[event(n + 1, "y".repeat(3000))]).unwrap(); }
        record(&p, 1);
        let old = std::fs::read(&p).unwrap();
        let files = entries(&f.dir);
        let child = child_test(module_path!(), "recording_remove_real_short_write");
        // The unit of ulimit is 512 or 1024 bytes, both far below the size of the file.
        assert!(old.len() > 24 * 1024);
        let out = std::process::Command::new("sh").arg("-c").arg("trap '' XFSZ; ulimit -f 20 || exit 2; exec \"$0\" \"$@\"")
            .arg(child.get_program()).args(child.get_args()).env(TAKE, &p).output().unwrap();
        crate::test_support::assert_one_passed(&out);
        assert!(std::fs::read(&p).unwrap() == old);
        assert_eq!(entries(&f.dir), files);
    }
}

/// Another window records, comments and saves markers while recordings go and come back.
#[test]
fn recording_remove_with_other_windows() {
    crate::test_support::lanes(2, |lane| {
        let layout = 1 + lane as u8;
        let f = Fixture::new("remove_windows");
        let p = fixture_file(&f, "busy.takm", layout);
        let ids = [record(&p, 1)];
        let content = actions::read(&p, &ids[0]).unwrap();
        let mut live = Recording::open(&p).unwrap();
        live.append(0, 0, b"{}\n").unwrap();
        let stop = AtomicBool::new(false);
        let (mut turns, mut refused) = (0, 0);
        let (parts, comments, saves) = std::thread::scope(|s| {
            let (p, stop) = (&p, &stop);
            let recorder = s.spawn(move || {
                let mut n = 1;
                while !stop.load(SeqCst) { live.append(n, n, &noise(500, n)).unwrap(); n += 1; }
                live.finish(n, n, b"").unwrap();
                (n, live.id().to_owned())
            });
            let writer = s.spawn(move || {
                let mut n = 0;
                while !stop.load(SeqCst) { n += 1; takm::append_events(p, &[event(n, "x".into())]).unwrap(); }
                n
            });
            let saver = s.spawn(move || {
                let mut n = 0;
                while !stop.load(SeqCst) {
                    let Ok(expected) = FileVersion::capture(p) else { continue };
                    let Ok((input, _)) = PreparedInput::read_from_path(p) else { continue };
                    let mut doc = EditDocument::unloaded(p.into());
                    doc.install_prepared(doc.revision(), input).unwrap();
                    crate::edit::shift_first_sample(&mut doc, 1.);
                    // A new size under the seal is a conflict for this save, never a loss.
                    match TakmSave.save(SaveRequest { snapshot: doc.snapshot(), source: p.into(), destination: p.into(),
                        expected_source: expected.clone(), expected_destination: expected }) {
                        Ok(_) => n += 1,
                        Err(e) => assert_eq!(e, EditError::FileChangedOnDisk),
                    }
                }
                n
            });
            let end = std::time::Instant::now() + Duration::from_secs(4);
            while std::time::Instant::now() < end {
                let done = remove_recordings(p, &ids, None, false).unwrap();
                assert!(!holds(p, &ids[0]));
                match restore_recordings(&p, &done, None) { Ok(_) => turns += 1, Err(e) => { refused += 1; panic!("{e:?}"); } }
            }
            stop.store(true, SeqCst);
            (recorder.join().unwrap(), writer.join().unwrap(), saver.join().unwrap())
        });
        println!("layout {layout}: {turns} times out and back ({refused} refused), {} parts, {comments} Comments, {saves} marker saves", parts.0);
        assert!(turns > 3 && saves > 0);
        assert_eq!(numbers(&p), [2, 1]);
        assert_eq!(actions::read(&p, &ids[0]).unwrap(), content);
        let mut all = b"{}\n".to_vec();
        for n in 1..parts.0 { all.extend(noise(500, n)); }
        assert!(actions::read(&p, &parts.1).unwrap() == all);
        assert_eq!(takm::read_comments(&p).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(), (1..=comments).collect::<Vec<_>>());
    });
}

/// A window that died leaves its sign behind. Nobody waits for it.
#[test]
fn recording_remove_after_a_crashed_window() {
    const TAKE: &str = "TAK_REMOVE_WINDOW_TAKE";
    if let Some(p) = std::env::var_os(TAKE) {
        let p = PathBuf::from(p);
        let id = actions::list(&p).unwrap()[0].id.clone();
        let _window = actions::playing(&p, &id).unwrap();
        println!("open");
        std::fs::write(p.with_extension("open"), b"").unwrap();
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let f = Fixture::new("remove_dead");
    let p = fixture_file(&f, "dead.takm", 2);
    let ids = [record(&p, 1)];
    let mut child = crate::test_support::ChildGuard(child_test(module_path!(), "recording_remove_after_a_crashed_window").env(TAKE, &p).spawn().unwrap());
    let start = std::time::Instant::now();
    while !p.with_extension("open").exists() { assert!(start.elapsed().as_secs() < 30); std::thread::sleep(Duration::from_millis(5)); }
    assert_eq!(remove_recordings(&p, &ids, None, false).unwrap_err(), Refused::BeingPlayed(1));
    child.kill().unwrap();
    child.wait().unwrap();
    remove_recordings(&p, &ids, None, false).unwrap();
}

/// A window that opened the file earlier writes it from memory. Only what was removed stays away.
#[test]
fn recording_remove_stays_gone_in_a_save_from_memory() {
    use crate::edit::rescue::Rescue;
    for (layout, saved) in [(1, false), (2, false), (2, true)] {
        let f = Fixture::new("remove_memory");
        let p = take(&f, layout);
        takm::append_events(&p, &[event(1, "x".into())]).unwrap();
        let ids: Vec<_> = (1..4).map(|n| record(&p, n)).collect();
        if saved { save_progress(&p, None, Some(3), None, None).unwrap(); }
        let old = std::fs::read(&p).unwrap();
        let (rescue, shown) = Rescue::read_checked(&p, &FileVersion::capture(&p).unwrap()).unwrap();
        if rescue.start_fill() { rescue.fill().unwrap(); }
        let shown = shown.comments();
        let write = |name: &str| {
            let out = f.dir.join(name);
            let request = f.request(&p, &out);
            TakmSave.save_cancellable(request, &Records::Memory(&rescue, shown.list()), &false.into()).unwrap();
            out
        };
        let gone = secrets(&p, &ids[1]);
        let done = remove_recordings(&p, &ids[1..2], None, false).unwrap();
        let copy = write("copy.takm");
        assert_eq!(numbers(&copy), [3, 1], "layout {layout} saved {saved}");
        assert!(gone.iter().all(|s| !holds(&copy, s)));
        // The step of the window follows Save As, so the copy can have it back.
        restore_recordings(&copy, &done, None).unwrap();
        assert_eq!(numbers(&copy), [3, 2, 1]);
        // Put back, or a file of the same name that knows nothing of these recordings: all stay.
        restore_recordings(&p, &done, None).unwrap();
        assert_eq!(numbers(&write("again.takm")), [3, 2, 1]);
        std::fs::write(&p, &old).unwrap();
        remove_recordings(&p, &ids, None, false).unwrap();
        assert!(numbers(&write("none.takm")).is_empty());
        std::fs::remove_file(&p).unwrap();
        assert_eq!(numbers(&write("lost.takm")), [3, 2, 1]);
    }
}

/// The same when the window read rows that damage had glued together, with the file still there and
/// gone. The removed recording never comes back, Comments on the screen always go along.
#[test]
fn recording_remove_stays_gone_in_a_save_from_damaged_memory() {
    use crate::edit::rescue::Rescue;
    for gone in [false, true] {
        let f = Fixture::new("remove_damaged_memory");
        let p = take(&f, 1);
        let ids: Vec<_> = (1..4).map(|n| record(&p, n)).collect();
        takm::append_events(&p, &[event(1, "x".into())]).unwrap();
        let healthy = std::fs::read(&p).unwrap();
        // The line breaks before the first rows of the removed one and of the next.
        let start = |n: usize| healthy.windows(48).position(|w| w == ids[n].as_bytes()).unwrap() - 12;
        let mut tried = 0;
        for at in (start(1) - 4..start(1) + 4).chain(start(2) - 4..start(2) + 4) {
            let mut bytes = healthy.clone();
            bytes[at] = if bytes[at] == b'7' { b'8' } else { b'7' };
            std::fs::write(&p, &bytes).unwrap();
            let tail = takm::read_tail_text(&p).unwrap();
            let list = remove::list_text(tail.as_bytes());
            let wanted: Vec<_> = list.iter().filter(|r| r.id == ids[1]).cloned().collect();
            if wanted.is_empty() || remove::without(tail.as_bytes(), &wanted).is_ok() { continue; }
            tried += 1;
            let (rescue, shown) = Rescue::read_checked(&p, &FileVersion::capture(&p).unwrap()).unwrap();
            if rescue.start_fill() { rescue.fill().unwrap(); }
            let shown = shown.comments();
            // Another window has the file whole and takes it out.
            std::fs::write(&p, &healthy).unwrap();
            remove_recordings(&p, &ids[1..2], None, false).unwrap();
            if gone {
                let before: Vec<_> = list.iter().map(|r| (r.number, r.id.clone())).collect();
                let now: Vec<_> = actions::list(&p).unwrap().into_iter().map(|r| (r.number, r.id)).collect();
                actions::notice_removed(&p, &before, &now).unwrap();
            }
            let request = f.request(&p, &f.dir.join(format!("copy{at}.takm")));
            let out = request.destination.clone();
            if gone { std::fs::remove_file(&p).unwrap(); }
            TakmSave.save_cancellable(request, &Records::Memory(&rescue, shown.list()), &false.into()).unwrap();
            assert!(!holds(&out, &ids[1]), "byte {at} gone {gone}");
            assert_eq!(takm::read_comments(&out).unwrap().comments().list(), shown.list());
            if !gone { assert_eq!(numbers(&out), [3, 1]); }
            takm::verify_fixed(&out).unwrap();
        }
        println!("gone {gone}: {tried} damaged places");
        assert!(tried > 0);
    }
}

/// Only what was seen leaving the file of this very take counts. Back in the file, it is known again.
#[test]
fn recording_remove_seen_before_the_file_was_lost() {
    use crate::edit::rescue::Rescue;
    let f = Fixture::new("remove_seen");
    let p = take(&f, 2);
    let ids: Vec<_> = (1..4).map(|n| record(&p, n)).collect();
    let (rescue, shown) = Rescue::read_checked(&p, &FileVersion::capture(&p).unwrap()).unwrap();
    if rescue.start_fill() { rescue.fill().unwrap(); }
    let shown = shown.comments();
    let state = || actions::list(&p).unwrap().into_iter().map(|r| (r.number, r.id)).collect::<Vec<_>>();
    let write = |name: &str| {
        let kept = std::fs::read(&p).unwrap();
        let out = f.dir.join(name);
        let request = f.request(&p, &out);
        std::fs::remove_file(&p).unwrap();
        TakmSave.save_cancellable(request, &Records::Memory(&rescue, shown.list()), &false.into()).unwrap();
        std::fs::write(&p, kept).unwrap();
        numbers(&out)
    };
    let first = state();
    // Another file has the name for a moment, without a number row.
    let other = fixture_file(&f, "other.takm", 1);
    actions::notice_removed(&other, &first, &[]).unwrap();
    assert_eq!(write("other_copy.takm"), [3, 2, 1]);
    let done = remove_recordings(&p, &ids[1..2], None, false).unwrap();
    let second = state();
    actions::notice_removed(&p, &first, &second).unwrap();
    assert_eq!(write("seen.takm"), [3, 1]);
    restore_recordings(&p, &done, None).unwrap();
    actions::notice_removed(&p, &second, &state()).unwrap();
    assert_eq!(write("back.takm"), [3, 2, 1]);
}

/// One wrong character anywhere in the head of a row. All of it leaves, or the file stays as it was.
#[test]
fn recording_remove_with_a_damaged_row() {
    let f = Fixture::new("remove_damaged_row");
    let p = take(&f, 1);
    let ids: Vec<_> = (1..4).map(|n| record(&p, n)).collect();
    actions::write_edits(&p, &ids[1], 1, &noise(80, 50)).unwrap();
    let mut old = std::fs::read(&p).unwrap();
    // A recording without an end is only left alone while it is new.
    let ids: Vec<_> = ids.into_iter().map(|id| {
        let earlier = format!("{:016x}{}", u64::from_str_radix(&id[..16], 16).unwrap() - 3_600_000, &id[16..]);
        for at in 0..old.len() - 48 { if old[at..].starts_with(id.as_bytes()) { old[at..at + 48].copy_from_slice(earlier.as_bytes()); } }
        earlier
    }).collect();
    std::fs::write(&p, &old).unwrap();
    let gone = secrets(&p, &ids[1]);
    let starts: Vec<_> = (0..old.len()).filter(|&at| old[at..].starts_with(b"@AR1,") && old[at..at + 62].windows(48).any(|w| w == ids[1].as_bytes())).collect();
    assert_eq!(starts.len(), 3);
    let mut refused = 0;
    for start in starts {
        for at in start..start + 62 {
            let mut bytes = old.clone();
            bytes[at] = if bytes[at] == b'7' { b'8' } else { b'7' };
            std::fs::write(&p, &bytes).unwrap();
            let Some(row) = actions::list(&p).unwrap().into_iter().find(|r| r.number == 2) else { refused += 1; continue };
            match remove_recordings(&p, &[row.id], None, false) {
                Ok(_) => {
                    assert_eq!(numbers(&p), [3, 1], "byte {}", at - start);
                    for s in &gone { assert!(!holds(&p, s), "byte {} left {s}", at - start); }
                }
                Err(why) => {
                    refused += 1;
                    println!("byte {}: {why}", at - start);
                    assert!(std::fs::read(&p).unwrap() == bytes, "{why}");
                }
            }
        }
    }
    println!("{refused} of 186 refused");
}

/// Only a window whose file it was takes the new state over.
#[test]
fn recording_remove_knows_the_file_of_the_window() {
    let f = Fixture::new("remove_known");
    let p = take(&f, 2);
    let ids = [record(&p, 1), record(&p, 2)];
    let stamp = file_stamp::at(&p).unwrap();
    actions::observe(&p, stamp);
    assert!(remove_recordings(&p, &ids[..1], Some(stamp), true).unwrap().swap.known);
    let live = record(&p, 3);
    let done = remove_recordings(&p, &ids[..1], Some(stamp), false).unwrap();
    assert!(done.swap.known, "a recording that goes on is no other file");
    let mine = done.swap.saved.stamp;
    takm::append_events(&p, &[event(1, "x".into())]).unwrap();
    let back = restore_recordings(&p, &done, Some(mine)).unwrap();
    assert!(!back.known && back.before != mine, "a Comment of another window");
    assert!(!remove_recordings(&p, &[live], None, false).unwrap().swap.known);
}

/// Another program keeps the file open and lets nobody write.
#[cfg(windows)]
#[test]
fn recording_remove_while_another_program_holds_the_file() {
    use std::os::windows::fs::OpenOptionsExt;
    for layout in [1, 2] {
        let f = Fixture::new("remove_held");
        let p = take(&f, layout);
        let ids = [record(&p, 1), record(&p, 2)];
        let old = std::fs::read(&p).unwrap();
        // Lets others read, or not even that.
        for share in [1, 0] {
            let held = OpenOptions::new().read(true).share_mode(share).open(&p).unwrap();
            let why = remove_recordings(&p, &ids[..1], None, false).unwrap_err();
            drop(held);
            assert_eq!(why, Refused::InUse, "share {share}");
            assert!(!why.to_string().is_ascii());
            assert!(std::fs::read(&p).unwrap() == old);
        }
        let done = remove_recordings(&p, &ids[..1], None, false).unwrap();
        let held = OpenOptions::new().read(true).share_mode(1).open(&p).unwrap();
        assert_eq!(restore_recordings(&p, &done, None).unwrap_err(), Refused::InUse);
        drop(held);
        restore_recordings(&p, &done, None).unwrap();
    }
}

/// Rows count against the 64 MiB of the file only as long as they are there.
#[test]
fn recording_remove_frees_the_journal() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    for layout in [1, 2] {
        let f = Fixture::new("remove_space");
        let p = fixture_file(&f, "space.takm", layout);
        let raw = noise(140_000, 77);
        let packed = zstd::bulk::compress(&raw, 3).unwrap();
        let (payload, digest) = (STANDARD.encode(&packed), format!("{:x}", Sha256::digest(&packed)));
        let id = format!("{:016x}{:032x}", 1_700_000_000_000u64, 5);
        let rows = (60 << 20) / (payload.len() + 200);
        let lines: Vec<_> = (0..rows).map(|n| format!("@AR1,action,{id},{n},{n},part,zstd,{},{digest},{payload},,", raw.len())).collect();
        takm::append_lines(&p, &lines).unwrap();
        let mut r = Recording::open(&p).unwrap();
        let mut n = 0;
        let why = loop { match r.append(n, n, &noise(90_000, n)) { Ok(()) => n += 1, Err(e) => break e.to_string() } };
        assert_eq!(why, actions::FULL);
        let old = std::fs::metadata(&p).unwrap().len();
        let start = std::time::Instant::now();
        let done = remove_recordings(&p, &[id.clone()], None, false).unwrap();
        println!("layout {layout}: {old} to {} bytes in {:?}", done.swap.saved.stamp.0, start.elapsed());
        assert!(done.swap.saved.stamp.0 < old - (56 << 20));
        r.retry().unwrap();
        for k in n + 1..n + 50 { r.append(k, k, &noise(90_000, k)).unwrap(); }
        // Now the space is used up again.
        for k in n + 50.. { if r.append(k, k, &noise(90_000, k)).is_err() || k > n + 80 { break; } }
        let before = std::fs::read(&p).unwrap();
        assert_eq!(restore_recordings(&p, &done, None).unwrap_err(), Refused::FileFull);
        assert!(std::fs::read(&p).unwrap() == before);
    }
}

#[test]
#[ignore = "time with a take of about 100 MB: viewer_run --kind speed"]
fn recording_remove_time() {
    let one = crate::sample_tak::long_takm(150_000);
    for layout in [1, 2] {
        let dir = crate::test_support::TempDir::new("remove_time");
        let p = dir.join("speed.takm");
        if layout == 1 { std::fs::write(&p, &one).unwrap() } else { takm::write_v2_from_v1(&mut File::create(&p).unwrap(), &one).unwrap(); }
        let ids = [record(&p, 1)];
        for saved in [false, true] {
            if saved { save_progress(&p, None, Some(2), None, None).unwrap(); }
            for _ in 0..3 {
                let start = std::time::Instant::now();
                remove_recordings(&p, &ids, None, true).unwrap();
                let dry = start.elapsed();
                let done = remove_recordings(&p, &ids, None, false).unwrap();
                let out = start.elapsed() - dry;
                restore_recordings(&p, &done, None).unwrap();
                println!("layout {layout}, {} bytes, after a save {saved}: dry run {dry:?}, out {out:?}, back {:?}", done.swap.before.0, start.elapsed() - dry - out);
            }
        }
    }
}

/// Files for viewers that exist already.
#[test]
#[ignore = "pass a new directory named samples as an extra test filter"]
fn recording_remove_samples() {
    let out = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with("samples")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    for layout in [1, 2, 3] {
        let f = Fixture::from_bytes("samples", &crate::sample_tak::sample_tak_for_label_walk());
        let p = take(&f, layout);
        let ids: Vec<_> = (1..4).map(|n| {
            takm::append_events(&p, &[event(n, "x".into())]).unwrap();
            let id = record(&p, n);
            actions::write_edits(&p, &id, 1, b"{}").unwrap();
            id
        }).collect();
        let keep = |name: &str| { std::fs::copy(&p, out.join(format!("layout{layout}_{name}.takm"))).unwrap(); };
        keep("1_before");
        remove_recordings(&p, &ids[1..2], None, false).unwrap();
        keep("2_middle_gone");
        remove_recordings(&p, &ids[2..], None, false).unwrap();
        keep("3_newest_gone");
        remove_recordings(&p, &ids[..1], None, false).unwrap();
        keep("4_all_gone");
    }
}
