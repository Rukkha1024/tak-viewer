//! Save and recovery regressions shared with the synthetic crash tests.
use super::*;
mod action_store;
mod compact;
mod recording_edits;
mod recording_numbers;
mod recording_remove;
mod final_store;
mod reconstruct;
use crate::edit::{AffectedFrames, EditDocument, EditPatch, EditResult, EditSelection, TrackChange};
use std::sync::{Arc, mpsc};
use std::time::Duration;

#[cfg(all(test, feature = "private-tests"))]
mod private_tests;

thread_local! {
    static AFTER_HASH: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_SOURCE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

// Simulate a process outside the viewer's path lock, at a fixed point in Data::read.
// A full, separately encoded journal or property update is ready before the test starts.
pub(super) fn after_source_read() {
    if let Some(change) = AFTER_SOURCE.take() { change(); }
}

fn fixture_file(f: &Fixture, name: &str, layout: u8) -> PathBuf {
    let out = f.dir.join(name);
    attack_tests::recording(f, &out, layout);
    out
}

fn external(path: &Path, progress: bool) -> Vec<u8> {
    let other = path.with_file_name("external.takm");
    std::fs::copy(path, &other).unwrap();
    if progress {
        save_progress(&other, None, Some(4), None, None).unwrap();
        let f = File::open(&other).unwrap();
        assert_eq!(tak::progress::read(&f, f.metadata().unwrap().len(), || true).unwrap().0, Some(4));
    } else {
        takm::append_events(&other, &[event(92, "other window".into())]).unwrap();
        assert_eq!(takm::read_comments(&other).unwrap().events.last().unwrap().id, 92);
        assert_eq!(FileVersion::capture(&other).unwrap().digest, FileVersion::capture(path).unwrap().digest);
    }
    std::fs::read(other).unwrap()
}

fn change_during_source_read(layout: u8, save_as: bool, progress: bool) {
    let mut f = Fixture::new("between");
    let src = fixture_file(&f, "source.takm", layout);
    let dst = if save_as { fixture_file(&f, "target.takm", layout) } else { src.clone() };
    let other = external(&dst, progress);
    f.edit(2.0);
    let request = f.request(&src, &dst);
    let (path, bytes) = (dst.clone(), other.clone());
    AFTER_SOURCE.set(Some(Box::new(move || std::fs::write(path, bytes).unwrap())));
    let result = TakmSave.save(request);
    assert!(AFTER_SOURCE.take().is_none(), "did not reach Data::read");
    if result.is_err() {
        assert_eq!(std::fs::read(&dst).unwrap(), other);
    } else {
        // Layout 1 may read and preserve this in-place append in Data::read.
        assert!(!save_as && !progress);
        assert!(takm::read_comments(&dst).unwrap().events.iter().any(|e| e.id == 92));
    }
}

#[test]
fn save_as_detects_append_through_target_hard_link() {
    let mut f = Fixture::new("alias");
    let src = fixture_file(&f, "source.takm", 2);
    let dst = fixture_file(&f, "target.takm", 2);
    let alias = f.dir.join("alias.takm");
    std::fs::hard_link(&dst, &alias).unwrap();
    assert!(same_file::is_same_file(&alias, &dst).unwrap());
    f.edit(1.0);
    let other_name = alias.clone();
    AFTER_SOURCE.set(Some(Box::new(move || {
        takm::append_events(&other_name, &[event(92, "other window".into())]).unwrap();
    })));
    let result = TakmSave.save(f.request(&src, &dst));
    let ids = |p: &Path| takm::read_comments(p).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>();
    assert!(AFTER_SOURCE.take().is_none());
    assert_eq!(ids(&alias), [92]);
    assert_eq!(ids(&dst), [92], "target lost the alias append, saved={}", result.is_ok());
}

#[test]
fn protect_comments_and_progress_during_source_read() {
    for layout in [1, 2] {
        change_during_source_read(layout, true, false);
        change_during_source_read(layout, false, false);
        change_during_source_read(layout, false, true);
        change_during_source_read(layout, true, true);
    }
}

#[test]
fn protect_comments_and_progress_at_each_save_stage() {
    for layout in [1, 2] {
        for save_as in [false, true] {
            for progress in [false, true] {
                for stage in ["before_write", "after_validate", "before_replace"] {
                    let mut f = Fixture::new("late");
                    let src = fixture_file(&f, "source.takm", layout);
                    let dst = if save_as { fixture_file(&f, "target.takm", layout) } else { src.clone() };
                    let external = external(&dst, progress);
                    f.edit(2.0);
                    let result = save_inner(f.request(&src, &dst), &Records::File(&[]), |at| {
                        if at == stage { std::fs::write(&dst, &external).unwrap(); }
                        Ok(())
                    });
                    assert!(result.is_err(), "{stage} layout={layout} as={save_as} progress={progress}");
                    assert_eq!(std::fs::read(dst).unwrap(), external);
                }
            }
        }
    }
}

fn damage(layout: u8, stage: &str) {
    let mut f = Fixture::new("damage");
    let dest = fixture_file(&f, "only.takm", layout);
    takm::append_events(&dest, &[event(1, "keep this".into())]).unwrap();
    let before = std::fs::read(&dest).unwrap();
    f.edit(2.0);
    let mut injected = false;
    let result = save_inner(f.request(&dest, &dest), &Records::File(&[]), |at| {
        if at == stage {
            let tmp = std::fs::read_dir(&*f.dir).unwrap().map(|e| e.unwrap().path())
                .find(|p| p.to_string_lossy().ends_with(".tmp.takm")).unwrap();
            if layout == 1 {
                OpenOptions::new().write(true).open(&tmp).unwrap().set_len(7).unwrap();
            } else {
                let mut raw = std::fs::read(&tmp).unwrap();
                let end = takm::verify_fixed_seal(&tmp).unwrap().0 as usize;
                raw[end - 512] ^= 1; // first byte of the last packed block
                std::fs::write(&tmp, raw).unwrap();
            }
            assert!(takm::verify_fixed(&tmp).is_err());
            injected = true;
        }
        Ok(())
    });
    let readable = takm::verify_fixed(&dest).is_ok();
    assert!(injected);
    assert!(result.is_err() && readable && std::fs::read(&dest).unwrap() == before,
            "damaged temporary file replaced the intact recording");
}

#[test]
fn reject_damage_before_and_after_validation() {
    for layout in [1, 2] {
        for stage in ["after_write", "after_validate"] { damage(layout, stage); }
    }
}

pub(crate) fn after_outer_hash() {
    if let Some(change) = AFTER_HASH.take() { change(); }
}

#[test]
fn reject_progress_replacement_during_final_body_check() {
    for save_as in [false, true] { progress_during_first_final_check(save_as); }
}

fn progress_during_first_final_check(save_as: bool) {
    let mut f = Fixture::new("progress");
    let dst = fixture_file(&f, "source.takm", 2);
    let src = if save_as { fixture_file(&f, "from.takm", 1) } else { dst.clone() };
    let other = f.dir.join("external.takm");
    save_progress(&dst, None, Some(1), None, None).unwrap();
    std::fs::copy(&dst, &other).unwrap();
    save_progress(&other, Some(1), Some(4), None, None).unwrap();
    let fixed = takm::verify_fixed_seal(&dst).unwrap().0;
    assert_eq!(fixed, takm::verify_fixed_seal(&other).unwrap().0);
    let journal = takm::v2_write::comment_header(fixed) as usize;
    assert_eq!(&std::fs::read(&dst).unwrap()[journal..], &std::fs::read(&other).unwrap()[journal..]);
    f.edit(2.0);
    let result = save_inner(f.request(&src, &dst), &Records::File(&[]), |stage| {
        if stage == "before_replace" {
            let backup = std::fs::read_dir(&*f.dir).unwrap().map(|e| e.unwrap().path())
                .find(|p| p.to_string_lossy().ends_with(".backup")).unwrap();
            assert!(same_file::is_same_file(backup, &dst).unwrap());
            let (from, to) = (other.clone(), dst.clone());
            AFTER_HASH.set(Some(Box::new(move || std::fs::rename(from, to).unwrap())));
        }
        Ok(())
    });
    assert!(!other.exists() && AFTER_HASH.take().is_none());
    let file = File::open(&dst).unwrap();
    let progress = tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0;
    assert!(result.is_err());
    assert_eq!(progress, Some(4), "the new Progress was overwritten");
}

#[test]
fn reject_packed_member_change_hidden_by_validation_cache() {
    let mut f = Fixture::new("cache");
    let dst = fixture_file(&f, "saved.takm", 2);
    let before = std::fs::read(&dst).unwrap();
    f.edit(1.0);
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result = save_inner(f.request(&dst, &dst), &Records::File(&[]), |stage| {
        if stage == "after_write" {
            let tmp = std::fs::read_dir(&*f.dir).unwrap().map(|e| e.unwrap().path())
                .find(|p| p.to_string_lossy().ends_with(".tmp.takm")).unwrap();
            let offset = takm::verify_fixed_seal(&tmp).unwrap().0 - 512;
            let done = changed.clone();
            AFTER_HASH.set(Some(Box::new(move || {
                let mut file = OpenOptions::new().read(true).write(true).open(&tmp).unwrap();
                let time = file.metadata().unwrap().modified().unwrap();
                file.seek(SeekFrom::Start(offset)).unwrap();
                let mut byte = [0];
                file.read_exact(&mut byte).unwrap();
                file.seek(SeekFrom::Start(offset)).unwrap();
                file.write_all(&[byte[0] ^ 1]).unwrap();
                file.set_modified(time).unwrap();
                done.store(true, Ordering::Release);
            })));
        }
        Ok(())
    });
    assert!(changed.load(Ordering::Acquire));
    let valid = takm::verify_fixed(&dst).is_ok();
    assert!(result.is_err() && valid && std::fs::read(dst).unwrap() == before,
            "cached bytes concealed a bad packed block, saved={} valid={valid}", result.is_ok());
}

mod cache_limits {
    use super::*;
    const CACHE_LIMIT: usize = 128 << 20;

    #[test]
    fn registration_wakes_before_writer_retires() {
        use std::{sync::mpsc, time::Duration};
        let timeout = Duration::from_secs(5);
        let (wake, woke) = mpsc::channel();
        let (resume, pause) = mpsc::channel();
        let writer = comments::Writer::spawn(Box::new(move || {
            wake.send(()).unwrap();
            pause.recv_timeout(timeout).unwrap();
        }));
        let registered = writer.registration_barrier().unwrap();
        woke.recv_timeout(timeout).unwrap();
        registered.try_recv().unwrap().unwrap();
        let queued = writer.barrier().unwrap();
        resume.send(()).unwrap();
        drop(writer);
        queued.recv_timeout(timeout).unwrap().unwrap();
        assert!(woke.try_recv().is_err());
    }

    fn prepare(path: &Path) -> EditDocument {
        let (input, _) = PreparedInput::read_from_path(path).unwrap();
        let mut doc = EditDocument::unloaded(path.to_path_buf());
        doc.install_prepared(doc.revision(), input).unwrap();
        doc
    }

    fn request(doc: &EditDocument, path: &Path, dst: &Path) -> SaveRequest {
        SaveRequest {
            snapshot: doc.snapshot(), source: path.into(), destination: dst.into(),
            expected_source: FileVersion::capture(path).unwrap(),
            expected_destination: FileVersion::capture(dst).unwrap(),
        }
    }

    fn payload(n: usize) -> Vec<u8> {
        let mut x = 37_u64;
        let mut bytes = vec![0; n];
        for chunk in bytes.chunks_mut(8) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            chunk.copy_from_slice(&x.to_le_bytes()[..chunk.len()]);
        }
        bytes
    }

    // Layout 1 branches on total length. Layout 2 branches on the block-aligned
    // prefix, excluding the seal member and journal. Calibrate using actual output.
    fn sized_archive(path: &Path, tak: &Path, layout: u8, target: usize) -> [u8;32] {
        let mut input = source_data(tak).unwrap();
        input.streams.push(SourceStream { name:"Extra.dat".into(), index:100,
            bytes: if layout == 1 { vec![0x56; CACHE_LIMIT - 65536] } else { payload(CACHE_LIMIT) } });
        let logical = path.with_file_name("logical.takm");
        for _ in 0..6 {
            write_takm(&mut File::create(&logical).unwrap(), &mut input, &mut |_| Ok(())).unwrap();
            if layout == 1 {
                let doc = prepare(&logical);
                TakmSave.save(request(&doc, &logical, &logical)).unwrap();
                let len = std::fs::metadata(&logical).unwrap().len() as usize;
                let mut event = event(7, "fixture".into());
                event.text.clear();
                event.text = "x".repeat(target - len - comments::encode(&event).len());
                OpenOptions::new().append(true).open(&logical).unwrap()
                    .write_all(comments::encode(&event).as_bytes()).unwrap();
                std::fs::rename(&logical, path).unwrap();
                assert_eq!(std::fs::metadata(path).unwrap().len() as usize, target);
            } else {
                let mut fixed = std::fs::read(&logical).unwrap();
                fixed.truncate(fixed.len() - input.tail.len());
                let packed = takm::v2_write::archive(&mut File::create(path).unwrap(), &fixed, &input.tail).unwrap();
                let actual = packed.fixed_identity as usize;
                if actual != target {
                    let pad = &mut input.streams.last_mut().unwrap().bytes;
                    let n = pad.len() + target - actual;
                    if n > pad.len() { pad.extend(payload(n - pad.len())); } else { pad.truncate(n); }
                    continue;
                }
                assert_eq!(takm::verify_fixed_seal(path).unwrap().0 as usize, target);
            }
            return Sha256::digest(&input.streams.last().unwrap().bytes).into();
        }
        panic!("could not size the synthetic archive");
    }

    #[test]
    #[ignore = "large synthetic fixtures"]
    fn save_and_rescue_across_both_128_mib_cache_boundaries() {
        for (layout, step) in [(1,1), (2,512)] {
            for target in [CACHE_LIMIT-step, CACHE_LIMIT, CACHE_LIMIT+step] {
                let dir = crate::test_support::TempDir::new("cache_boundary");
                let tak = dir.join("fixture.tak");
                let path = dir.join("source.takm");
                let out = dir.join("rescue.takm");
                std::fs::write(&tak, crate::sample_tak::sample_tak_with_devices()).unwrap();
                let hash = sized_archive(&path, &tak, layout, target);
                let mut doc = prepare(&path);
                let shown = takm::read_comments(&path).unwrap().comments();
                let mut expected = source_data(&path).unwrap();
                let ci = unique_stream(&expected.streams, "Channels.dat").unwrap();
                let old = std::mem::take(&mut expected.streams[ci].bytes);
                drop(expected);
                let ranges = tak::channels::iter_channel_inventory(&old).unwrap();
                let analog = |data: &[u8]| ranges.iter().filter(|r| r.name.starts_with("AnalogChannel"))
                    .map(|r| data[r.start..r.end].to_vec()).collect::<Vec<_>>();
                assert_eq!(analog(&old).len(), 8);
                crate::edit::shift_first_sample(&mut doc, 1.25);
                let (saved, recovery) = TakmSave.save_with_recovery(request(&doc,&path,&path),
                    &Records::File(&[]), &false.into()).unwrap();
                assert_eq!(saved.version, FileVersion::capture(&path).unwrap());
                assert_eq!(recovery.version(), &saved.version);
                let verify = |name: &Path| {
                    takm::verify_fixed(name).unwrap();
                    assert_eq!(takm::read_comments(name).unwrap().comments().list(), shown.list());
                    let disk = source_data(name).unwrap();
                    assert_eq!(<[u8;32]>::from(Sha256::digest(&disk.streams.last().unwrap().bytes)), hash);
                    assert_eq!(analog(&disk.streams[ci].bytes), analog(&old));
                    let actual = prepare(name).snapshot();
                    for t in doc.snapshot().tracks() {
                        assert_eq!(actual.track(&t.uid).unwrap().samples, t.samples);
                    }
                };
                verify(&path);
                if recovery.start_fill() { recovery.fill().unwrap(); }
                assert!(recovery.missing().is_none());
                let req = request(&doc, &path, &out);
                std::fs::remove_file(&path).unwrap();
                TakmSave.save_cancellable(req, &Records::Memory(&recovery, shown.list()), &false.into()).unwrap();
                verify(&out);
            }
        }
    }
}

struct Fixture { tak: PathBuf, doc: EditDocument, dir: crate::test_support::TempDir }
impl Fixture {
    fn new(name: &str) -> Self {
        Self::from_bytes(name, &crate::sample_tak::sample_tak())
    }
    fn from_bytes(name: &str, bytes: &[u8]) -> Self {
        let dir = crate::test_support::TempDir::new(&format!("tak_2c_{name}"));
        let tak = dir.join("test.tak");
        std::fs::write(&tak, bytes).unwrap();
        let (input, _) = PreparedInput::read_from_path(&tak).unwrap();
        let mut doc = EditDocument::unloaded(tak.clone());
        doc.install_prepared(doc.revision(), input).unwrap();
        Self { dir, tak, doc }
    }
    fn request(&self, source: &Path, dest: &Path) -> SaveRequest {
        SaveRequest { snapshot: self.doc.snapshot(), source: source.into(), destination: dest.into(),
            expected_source: FileVersion::capture(source).unwrap(), expected_destination: FileVersion::capture(dest).unwrap() }
    }
    fn edit(&mut self, add: f32) -> EditPatch {
        crate::edit::shift_first_sample(&mut self.doc, add)
    }
}
fn event(id: u64, file: String) -> comments::Event {
    comments::Event { time: "2026-01-01T00:00:00+00:00".into(), kind: comments::Kind::Add, id,
        markers: vec!["M".into()], start: 1, end: 2, comment_type: String::new(), text: format!("event {id}"),
        shown_a: "1".into(), shown_b: String::new(), file_a: file, file_b: String::new(), shown_c: String::new(), file_c: String::new(), operation: None, expected: None }
}
#[test]
fn d7_save_as_rejects_late_arrival_at_publication() {
    let f = Fixture::new("late_arrival");
    let output = f.dir.join("new.takm");
    let mut request = f.request(&f.tak, &output);
    request.expected_destination = FileVersion::vacant(&output).unwrap();
    let result = save_inner(request, &Records::File(&[]), |stage| {
        if stage == "before_replace" { std::fs::write(&output, b"occupied").unwrap(); }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(&output).unwrap(), b"occupied");
}

#[test]
fn queued_save_as_protects_comments_added_after_target_selection() {
    for layout in [1, 2] {
        let mut f = Fixture::new("queued_target");
        let src = fixture_file(&f, "source.takm", layout);
        let dst = fixture_file(&f, "target.takm", layout);
        let check = DestinationCheck::capture(&dst).unwrap();
        let source = std::fs::read(&src).unwrap();
        takm::append_events(&dst, &[event(78, "other writer".into())]).unwrap();
        let external = std::fs::read(&dst).unwrap();
        f.edit(1.0);
        let request = f.request(&src, &dst);
        assert_eq!(&request.expected_destination, check.version());
        let result = TakmSave.save_with_target_check(request, &Records::File(&[]), &false.into(), &check);
        assert_eq!(result.unwrap_err(), conflict());
        assert_eq!(std::fs::read(&src).unwrap(), source);
        assert_eq!(std::fs::read(&dst).unwrap(), external);
        assert!(f.doc.is_dirty());
        let check = DestinationCheck::capture(&dst).unwrap();
        TakmSave.save_with_target_check(f.request(&src, &dst), &Records::File(&[]), &false.into(), &check).unwrap();
        assert_reopened_tracks(&dst, &f.doc.snapshot());
    }
}
fn saved(f: &mut Fixture) -> (PathBuf, SaveOutcome) {
    f.edit(1.0);
    let out = f.dir.join("saved.takm");
    let outcome = TakmSave.save(f.request(&f.tak, &out)).unwrap();
    (out, outcome)
}

// CLI review fixture. A source append at before_replace used to publish an
// obsolete output. Only a pre-existing unrelated temporary file may succeed.
#[test]
fn review_save_faults() {
    for layout in [1, 2] {
        for point in ["during_write", "after_validate", "before_replace", "leftover"] {
            let mut f = Fixture::new("review_save");
            let src = fixture_file(&f, "source.takm", layout);
            let out = f.dir.join("result.takm");
            let mut expected = std::fs::read(&src).unwrap();
            f.edit(1.0);
            let mut hit = false;
            let mut stale = None;
            let result = save_inner(f.request(&src, &out), &Records::File(&[]), |stage| {
                if point == "leftover" && stage == "before_write" {
                    let id = TEMP_SEQUENCE.load(Ordering::Relaxed);
                    let path = f.dir.join(format!(".result.takm.{}.{id}.tmp.takm", std::process::id()));
                    std::fs::write(&path, b"incomplete").unwrap();
                    stale = Some(path);
                    hit = true;
                } else if stage == point {
                    hit = true;
                    if point == "during_write" { return Err(error(std::io::Error::from_raw_os_error(28))); }
                    OpenOptions::new().append(true).open(&src).unwrap().write_all(b"external").unwrap();
                    expected.extend_from_slice(b"external");
                }
                Ok(())
            });
            assert!(hit, "missed {point}, layout {layout}");
            assert_eq!(std::fs::read(&src).unwrap(), expected);
            if let Some(stale) = stale {
                result.unwrap();
                assert_eq!(std::fs::read(stale).unwrap(), b"incomplete");
                takm::verify_fixed(&out).unwrap();
                assert_reopened_tracks(&out, &f.doc.snapshot());
            } else {
                assert!(result.is_err() && !out.exists(), "{point}, layout {layout}");
                assert!(f.doc.is_dirty());
                if point != "during_write" { assert_eq!(result.unwrap_err(), conflict()); }
                assert!(!std::fs::read_dir(&*f.dir).unwrap().flatten()
                    .any(|e| e.file_name().to_string_lossy().ends_with(".tmp.takm")));
            }
        }
    }
}

#[test]
fn save_as_rechecks_source_after_final_temporary_hash() {
    let mut f = Fixture::new("late_source");
    // Only the new layout 2 output runs AFTER_HASH, so the hook cannot
    // accidentally fire inside the layout 1 source check.
    let src = fixture_file(&f, "original.takm", 1);
    let out = f.dir.join("result.takm");
    let mut expected = std::fs::read(&src).unwrap();
    expected.extend_from_slice(b"late");
    f.edit(1.0);
    let result = save_inner(f.request(&src, &out), &Records::File(&[]), |stage| {
        if stage == "before_replace" {
            let path = src.clone();
            AFTER_HASH.set(Some(Box::new(move || {
                OpenOptions::new().append(true).open(path).unwrap().write_all(b"late").unwrap();
            })));
        }
        Ok(())
    });
    assert!(AFTER_HASH.take().is_none());
    assert_eq!(std::fs::read(&src).unwrap(), expected);
    assert_eq!(result.unwrap_err(), conflict());
    assert!(!out.exists());
}

#[test]
fn clean_save_and_post_publish_read_keep_the_exact_late_comment() {
    use crate::edit::rescue::Rescue;
    for layout in [1, 2] {
        let mut f = Fixture::from_bytes("refresh", &crate::sample_tak::sample_tak_with_devices());
        let path = fixture_file(&f, "original.takm", layout);
        f.edit(1.0);
        let (outcome, mut recovery) = TakmSave.save_with_recovery(
            f.request(&path, &path), &Records::File(&[]), &false.into()).unwrap();
        takm::append_events(&path, &[event(96, "other window".into())]).unwrap();
        let before = std::fs::read(&path).unwrap();
        let parsed = recovery.refresh_after_save().unwrap();
        assert_eq!(parsed, takm::read_comments(&path).unwrap());
        assert_eq!(parsed.events[0].id, 96);
        let (clean, from_disk) = Rescue::read_checked(&path, &outcome.version).unwrap();
        assert_eq!(from_disk, parsed);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let exact = source_data(&path).unwrap().tail;
        for rescue in [&recovery, &clean] {
            assert_eq!(rescue.fixed_len(), outcome.fixed_len);
            assert_eq!(rescue.tail, exact);
            assert_eq!(rescue.missing(), None);
        }
        save_progress(&path, None, Some(4), None, None).unwrap();
        assert_eq!(recovery.refresh_after_save().unwrap_err(), conflict());
        assert_eq!(recovery.tail, exact);
        assert_eq!(Rescue::read_checked(&path, &outcome.version).unwrap_err(), conflict());
        let analog = raw_analog_records(&source_data(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        let shown = parsed.comments();
        for (name, rescue) in [("edited.takm", recovery), ("clean.takm", clean)] {
            let out = f.dir.join(name);
            let records = Records::Memory(&rescue, shown.list());
            TakmSave.save_cancellable(f.request(&path, &out), &records, &false.into()).unwrap();
            assert_eq!(raw_analog_records(&source_data(&out).unwrap()), analog);
            assert_eq!(takm::read_comments(&out).unwrap(), parsed);
        }
    }
}

#[test]
fn clean_save_checks_opaque_samples_even_if_the_time_is_restored() {
    use crate::edit::rescue::Rescue;
    let f = Fixture::from_bytes("clean_opaque", &crate::sample_tak::sample_tak_with_devices());
    let path = fixture_file(&f, "source.takm", 1);
    let version = FileVersion::capture(&path).unwrap();
    let (mut rescue, _) = Rescue::read_checked(&path, &version).unwrap();
    let channels = rescue.source.unique("Channels.dat").unwrap();
    let start = channels.deferred[0].0;
    let offset = channels.map.pieces(start, start + 1)[0].0;
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[offset as usize] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    OpenOptions::new().write(true).open(&path).unwrap().set_modified(time).unwrap();
    assert_eq!(FileVersion::capture(&path).unwrap(), version);
    assert_eq!(Rescue::read_checked(&path, &version).unwrap_err(), conflict());
    assert_eq!(rescue.refresh_after_save().unwrap_err(), conflict());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn post_publish_reader_rejects_a_rename_during_its_hash() {
    use crate::edit::rescue::Rescue;
    let mut f = Fixture::new("refresh_race");
    let (path, outcome) = saved(&mut f);
    let (mut rescue, _) = Rescue::read_checked(&path, &outcome.version).unwrap();
    let other = fixture_file(&f, "replacement.takm", 1);
    takm::append_events(&other, &[event(96, "foreign".into())]).unwrap();
    let to = path.clone();
    AFTER_HASH.set(Some(Box::new(move || std::fs::rename(other, to).unwrap())));
    assert_eq!(rescue.refresh_after_save().unwrap_err(), conflict());
    assert!(AFTER_HASH.take().is_none());
    assert_eq!(takm::read_comments(&path).unwrap().events[0].id, 96);
    assert!(comments::parse(&String::from_utf8_lossy(&rescue.tail)).events.is_empty());
}

fn raw_analog_records(data: &SourceData) -> Vec<Vec<u8>> {
    let channels = &data.streams[unique_stream(&data.streams, "Channels.dat").unwrap()].bytes;
    tak::channels::iter_channel_inventory(channels).unwrap().into_iter()
        .filter(|r| r.name.starts_with("AnalogChannel"))
        .map(|r| channels[r.start..r.end].to_vec()).collect()
}

fn assert_reopened_tracks(path: &Path, expected: &DocumentSnapshot) {
    let (input, take) = PreparedInput::read_from_path(path).unwrap();
    assert!(take.analog.is_empty(), "save validation or reopening decoded analog samples");
    let mut doc = EditDocument::unloaded(path.to_path_buf());
    doc.install_prepared(doc.revision(), input).unwrap();
    let reopened = doc.snapshot();
    assert_eq!(reopened.track_order(), expected.track_order());
    for track in expected.tracks() {
        let actual = reopened.track(&track.uid).unwrap();
        assert_eq!(actual.samples, track.samples);
        assert_eq!(actual.label, track.label);
    }
}

/// Count actual positional reads, including conflict/creation checks and temp validation.
/// Only the bounded source-to-output copy is permitted to touch deferred payload bytes.
#[test]
fn unopened_emg_lifecycle_reads_zero_until_copy_then_exactly_once() {
    assert_counted_lifecycle(Fixture::from_bytes("counted_emg",&crate::sample_tak::sample_tak_with_devices()),false);
}


fn assert_counted_lifecycle(mut f:Fixture,check_open:bool) {
    use crate::tak::fast_read::read_trace;
    let source=super::super::source::Source::read(&f.tak).unwrap();
    let channels=source.unique("Channels.dat").unwrap();
    let ranges:Vec<_>=channels.deferred.iter().flat_map(|&(a,b)|channels.map.pieces(a,b)).map(|(o,n)|(o,o+n as u64)).collect();
    let expected:u64=ranges.iter().map(|(a,b)|b-a).sum();assert!(expected>0);
    let overlap=|reads:&[(u64,u64)]|->u64{reads.iter().map(|&(a,b)|ranges.iter().map(|&(c,d)|b.min(d).saturating_sub(a.max(c))).sum::<u64>()).sum()};
    let file=File::open(&f.tak).unwrap();let trace=read_trace::start(&file);
    if check_open {
        let fast=tak::fast_read::read_take_fast(&f.tak,false).unwrap();
        let (plate,_lazy)=fast.analog.expect("selective open, no full fallback").split();
        assert!(plate.fallback_reason().is_none());plate.run().unwrap();
        assert_eq!(overlap(&trace.lock().unwrap()),0,"normal open read EMG samples");
    }
    let version=FileVersion::capture(&f.tak).unwrap();
    let (prepared,_) = PreparedInput::read_from_path(&f.tak).unwrap();
    let _creation=crate::edit::label::CreationStreams::read_from_path(&f.tak).unwrap();
    let _=read_creation_streams(&f.tak,&version).unwrap();drop(prepared);
    f.edit(0.125);
    assert_eq!(overlap(&trace.lock().unwrap()),0,"edit/creation/version read deferred samples");
    let out=f.dir.join("counted.takm");TakmSave.save(f.request(&f.tak,&out)).unwrap();
    assert_eq!(overlap(&trace.lock().unwrap()),expected,"deferred samples must be read exactly once, only while copying");
    read_trace::stop(&trace);
    let saved=File::open(&out).unwrap();let trace=read_trace::start(&saved);
    let _=FileVersion::capture(&out).unwrap();let _=PreparedInput::read_from_path(&out).unwrap();
    let lazy=if check_open {
        let fast=tak::fast_read::read_take_fast(&out,false).unwrap();
        let (plate,lazy)=fast.analog.expect("selective reopen").split();plate.run().unwrap();lazy
    }else{None};
    let current=super::super::source::Source::read(&out).unwrap();let c=current.unique("Channels.dat").unwrap();
    let saved_ranges:Vec<_>=c.deferred.iter().flat_map(|&(a,b)|c.map.pieces(a,b)).map(|(o,n)|(o,o+n as u64)).collect();
    let loaded:u64=trace.lock().unwrap().iter().map(|&(a,b)|saved_ranges.iter().map(|&(c,d)|b.min(d).saturating_sub(a.max(c))).sum::<u64>()).sum();
    assert_eq!(loaded,0,"reopen or save validation read deferred samples");
    if let Some(lazy)=lazy {lazy.run().unwrap();let reads=trace.lock().unwrap();
        assert!(reads.iter().any(|&(a,b)|saved_ranges.iter().any(|&(c,d)|a<d && c<b)),"explicit EMG access must read its samples");}
    read_trace::stop(&trace);
    takm::verify_fixed(&out).unwrap(); // separate full-integrity audit, after the counter
    assert_eq!(raw_analog_records(&source_data(&f.tak).unwrap()),raw_analog_records(&source_data(&out).unwrap()));
    eprintln!("EMG sample reads: preparation=0, copy={expected}, reopen=0 bytes");
}

#[test]
fn deferred_corruption_is_rejected_by_stream_hash_and_original_seal_during_copy() {
    let f=Fixture::from_bytes("deferred_corrupt",&crate::sample_tak::sample_tak_with_devices());
    let out=f.dir.join("sealed.takm");
    takm::write(&mut File::create(&out).unwrap(), &std::fs::read(&f.tak).unwrap(), "sample.tak", "test").unwrap();
    TakmSave.save(f.request(&out,&out)).unwrap();
    let source=super::super::source::Source::read(&out).unwrap();let c=source.unique("Channels.dat").unwrap();
    let offset=c.map.pieces(c.deferred[0].0,c.deferred[0].0+1)[0].0;
    let req=f.request(&out,&out);let mut bytes=std::fs::read(&out).unwrap();bytes[offset as usize]^=1;
    std::fs::write(&out,&bytes).unwrap();
    assert_eq!(TakmSave.save(req).unwrap_err(),EditError::FileChangedOnDisk);
    assert_eq!(std::fs::read(&out).unwrap(),bytes);
}

#[test]
fn unopened_plate_and_emg_bytes_survive_marker_edits_save_and_save_as() {
    let mut f = Fixture::from_bytes("opaque_analog", &crate::sample_tak::sample_tak_with_devices());
    let original = std::fs::read(&f.tak).unwrap();
    let analog = raw_analog_records(&source_data(&f.tak).unwrap());
    assert_eq!(analog.len(), 8); // Six force channels and two EMG channels.
    let (_, take) = PreparedInput::read_from_path(&f.tak).unwrap();
    assert!(take.analog.is_empty());
    assert_eq!(tak::read_take(&f.tak).unwrap().analog.len(), 2);
    let output = f.dir.join("edited.takm");
    f.edit(1.25);
    TakmSave.save(f.request(&f.tak, &output)).unwrap();
    assert_reopened_tracks(&output, &f.doc.snapshot());
    assert_eq!(raw_analog_records(&source_data(&output).unwrap()), analog);
    f.doc.mark_saved(&f.doc.snapshot(), output.clone()).unwrap();
    f.edit(-0.5);
    TakmSave.save(f.request(&output, &output)).unwrap();
    assert_reopened_tracks(&output, &f.doc.snapshot());
    assert_eq!(raw_analog_records(&source_data(&output).unwrap()), analog);
    let save_as = f.dir.join("edited_as.takm");
    TakmSave.save(f.request(&output, &save_as)).unwrap();
    assert_reopened_tracks(&save_as, &f.doc.snapshot());
    assert_eq!(raw_analog_records(&source_data(&save_as).unwrap()), analog);
    assert_eq!(std::fs::read(&f.tak).unwrap(), original);
}

#[test]
fn interleaved_undecodable_emg_stays_opaque_during_edit_and_save() {
    let mut f = Fixture::from_bytes("interleaved_analog", &crate::sample_tak::sample_tak_with_devices());
    let mut source = source_data(&f.tak).unwrap();
    let ci = unique_stream(&source.streams, "Channels.dat").unwrap();
    let channels = &source.streams[ci].bytes;
    let inventory = tak::channels::iter_channel_inventory(channels).unwrap();
    assert_eq!(inventory.len(), 11);
    let mut records: Vec<_> = inventory.iter().map(|r| channels[r.start..r.end].to_vec()).collect();
    let emg = &inventory[6];
    let data_start = emg.data_start - emg.start;
    // Invalid EMG frame order is accepted as opaque bytes by marker editing. An analog
    // decode would reject it and add a warning. Odd float payloads must also stay exact.
    records[6][data_start + 8..data_start + 12].copy_from_slice(&0u32.to_le_bytes());
    for (sample, bits) in [(0, 0x7fc1_2345u32), (1, 0x8000_0000), (2, 0x7f80_0000)] {
        let at = data_start + sample * 8 + 4;
        records[6][at..at + 4].copy_from_slice(&bits.to_le_bytes());
    }
    let mut mixed = channels[..10].to_vec();
    for i in [0, 1, 8, 2, 3, 9, 4, 5, 6, 7, 10] { mixed.extend_from_slice(&records[i]); }
    let (decoded, warning) = tak::decode_analog(&mixed);
    assert!(decoded.is_empty());
    assert!(warning.unwrap().contains("Non-increasing channel frames"));
    source.streams[ci].bytes = mixed;
    let analog = raw_analog_records(&source);
    let path = f.dir.join("interleaved.takm");
    let mut file = File::create(&path).unwrap();
    write_takm(&mut file, &mut source, &mut |_| Ok(())).unwrap();
    drop(file);
    let original = std::fs::read(&path).unwrap();
    let (input, take) = PreparedInput::read_from_path(&path).unwrap();
    assert!(take.analog.is_empty());
    assert!(!take.warnings.iter().any(|w| w.contains("analog channels not loaded")));
    f.doc = EditDocument::unloaded(path.clone());
    f.doc.install_prepared(f.doc.revision(), input).unwrap();
    f.edit(0.75);
    let output = f.dir.join("interleaved_edited.takm");
    TakmSave.save(f.request(&path, &output)).unwrap();
    assert_reopened_tracks(&output, &f.doc.snapshot());
    assert_eq!(raw_analog_records(&source_data(&output).unwrap()), analog);
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn file_version_ignores_comment_appends_but_rejects_damaged_fixed_data() {
    let f = Fixture::new("file_version");
    let out = takm::convert(&f.tak, None).unwrap().out;
    let original = FileVersion::capture(&out).unwrap();
    takm::append_events(&out, &[event(1, "fixture".into())]).unwrap();
    assert_eq!(FileVersion::capture(&out).unwrap(), original);
    let mut bytes = std::fs::read(&out).unwrap();
    bytes[takm::HEADER_LEN as usize] ^= 1;
    std::fs::write(&out, bytes).unwrap();
    assert_eq!(check_version(&out, &original).unwrap_err(), EditError::FileChangedOnDisk);
}

#[test]
fn save_reopens_exact_samples_preserves_other_streams_and_savepoint() {
    let mut f = Fixture::new("reopen");
    let original = std::fs::read(&f.tak).unwrap();
    let patch = f.edit(1.0);
    let out = f.dir.join("saved.takm");
    let written = f.doc.snapshot();
    let outcome = TakmSave.save(f.request(&f.tak, &out)).unwrap();
    assert_eq!(outcome.written_revision, written.revision());
    assert_eq!(std::fs::read(&f.tak).unwrap(), original);
    let verified = takm::verify::verify(&out, Some(&f.tak));
    assert_eq!(verified.verdict, takm::verify::Verdict::Edited);
    assert_eq!(verified.source_unchanged, Some(true));
    assert_eq!(verified.checks.retained_streams.pass, Some(true));
    let changes: Vec<_> = verified.changed_streams.iter().map(|s| (s.index, s.name.as_str())).collect();
    assert_eq!(changes, [(3, "Channels.dat")]);
    let before = source_data(&f.tak).unwrap();
    let after = source_data(&out).unwrap();
    assert_eq!(before.streams.len(), after.streams.len());
    for (a, b) in before.streams.iter().zip(&after.streams) {
        assert_eq!((&a.name, a.index), (&b.name, b.index));
        if a.name != "Channels.dat" { assert_eq!(a.bytes, b.bytes, "{}", a.name); }
    }
    assert_eq!(before.tail, after.tail);
    f.edit(2.0);
    f.doc.mark_saved(&written, out).unwrap();
    assert!(f.doc.is_dirty());
    f.doc.discard_unsaved();
    assert!(!f.doc.is_dirty());
    f.doc.apply(&patch, false).unwrap();
    assert!(f.doc.is_dirty());
    f.doc.apply(&patch, true).unwrap();
    assert!(!f.doc.is_dirty());
}

#[test]
fn added_nodes_and_channels_survive_then_undo_removes_them() {
    let mut f = Fixture::new("new_node");
    let snap = f.doc.snapshot();
    let template = snap.track(&snap.track_order()[0]).unwrap();
    let mut new = (**template).clone();
    new.uid = [0x42; 16];
    let mut node = new.records.node.to_vec(); let len = node.len();
    node[len-49..len-33].copy_from_slice(&new.uid);
    let mut header = new.records.translation_header.to_vec(); let len = header.len();
    header[len-32..len-16].copy_from_slice(&new.uid);
    new.records.node = node.into(); new.records.translation_header = header.into();
    new.samples = vec![template.samples[0]].into();
    let patch = EditPatch::prepare(&snap, vec![TrackChange { uid: new.uid, before: None, after: Some(Arc::new(new)) }],
        EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 299 }, EditResult::default()).unwrap();
    f.doc.apply(&patch, true).unwrap();
    let out = f.dir.join("added.takm");
    let first = TakmSave.save(f.request(&f.tak, &out)).unwrap();
    assert_eq!(takm::read_take(&out).unwrap().trajectories.len(), 4);
    let verified = takm::verify::verify(&out, Some(&f.tak));
    assert_eq!(verified.verdict, takm::verify::Verdict::Edited);
    let changes: Vec<_> = verified.changed_streams.iter().map(|s| (s.index, s.name.as_str())).collect();
    assert_eq!(changes, [(0, "Nodes.dat"), (3, "Channels.dat")]);
    f.doc.mark_saved(&f.doc.snapshot(), out.clone()).unwrap();
    f.doc.apply(&patch, false).unwrap();
    assert!(f.doc.is_dirty());
    let req = SaveRequest { snapshot: f.doc.snapshot(), source: out.clone(), destination: out.clone(),
        expected_source: first.version.clone(), expected_destination: first.version };
    TakmSave.save(req).unwrap();
    assert_eq!(takm::read_take(&out).unwrap().trajectories.len(), 3);
    assert_eq!(takm::verify::verify(&out, Some(&f.tak)).verdict, takm::verify::Verdict::Identical);
}

#[test]
fn failures_restore_destination_and_remove_only_our_temporary_files() {
    let mut f = Fixture::new("failure");
    let (out, _) = saved(&mut f);
    let prior = std::fs::read(&out).unwrap();
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = f.dir.join("alias.takm");
    std::fs::hard_link(&out, &link).unwrap();
    f.edit(1.0);
    let entries = || std::fs::read_dir(&f.dir).unwrap().map(|x| x.unwrap().file_name()).collect::<HashSet<_>>();
    let before = entries();
    for stage in ["after_drain", "after_locks", "before_write", "after_create", "during_write",
                  "before_sync", "after_write", "after_validate", "before_replace", "after_replace"] {
        let vacant = f.dir.join("new.takm");
        for req in [f.request(&out, &out), f.request(&f.tak, &vacant)] {
            let result = save_inner(req, &Records::File(&[]), |here| if here == stage { Err(error("injected")) } else { Ok(()) });
            assert_eq!(result.unwrap_err(), error("injected"), "{stage}");
            assert!(!vacant.exists(), "{stage}");
            assert_eq!(entries(), before);
        }
        assert_eq!(std::fs::read(&out).unwrap(), prior, "{stage}");
        assert_eq!(std::fs::read(&link).unwrap(), prior, "{stage}");
        #[cfg(unix)]
        assert_eq!(std::fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
    }
    TakmSave.save(f.request(&out, &out)).unwrap();
    assert_ne!(std::fs::read(&out).unwrap(), prior);
    assert_eq!(std::fs::read(link).unwrap(), prior);
    assert_eq!(entries(), before);
    #[cfg(unix)]
    assert_eq!(std::fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
}

/// True when this process still has `path` open. A Windows WSL drive (Z:) refuses to
/// replace such a file with "액세스가 거부되었습니다. (os error 5)" (v0.80.3 Ctrl+S bug).
fn open_in_this_process(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Share mode 0 fails with a sharing violation while any other handle is open.
        OpenOptions::new().read(true).share_mode(0).open(path).is_err()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = std::fs::canonicalize(path).unwrap();
        std::fs::read_dir("/proc/self/fd").unwrap().flatten()
            .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|p| p == target))
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/sbin/lsof")
            .args(["-a", "-p"])
            .arg(std::process::id().to_string())
            .args(["-F", "f", "--"])
            .arg(path)
            .output()
            .expect("run the macOS open-file probe");
        assert!(output.stderr.is_empty(), "lsof: {}", String::from_utf8_lossy(&output.stderr));
        match output.status.code() {
            Some(0) => output.stdout.split(|&byte| byte == b'\n').any(|line| line.starts_with(b"f")),
            Some(1) if output.stdout.is_empty() => false,
            _ => panic!("unexpected lsof result: {output:?}"),
        }
    }
}

#[test]
fn in_place_save_closes_the_destination_before_replacing_it() {
    let mut f = Fixture::new("closed_before_replace");
    let (out, first) = saved(&mut f);
    #[cfg(target_os = "macos")]
    {
        let held_open = File::open(&out).unwrap();
        assert!(open_in_this_process(&out), "the probe must find a known open handle");
        drop(held_open);
    }
    f.edit(2.0);
    let req = SaveRequest { snapshot: f.doc.snapshot(), source: out.clone(), destination: out.clone(),
        expected_source: first.version.clone(), expected_destination: first.version };
    let mut open_at_replace = None;
    save_inner(req, &Records::File(&[]), |stage| {
        if stage == "before_replace" { open_at_replace = Some(open_in_this_process(&out)); }
        Ok(())
    }).unwrap();
    assert_eq!(open_at_replace, Some(false), "the old file must be closed before it is replaced");
}

#[test]
fn late_comment_change_blocks_in_place_replace() {
    let mut f = Fixture::new("late_comment");
    let (out, first) = saved(&mut f);
    let mut expected = std::fs::read(&out).unwrap();
    f.edit(2.0);
    let req = SaveRequest { snapshot: f.doc.snapshot(), source: out.clone(), destination: out.clone(),
        expected_source: first.version.clone(), expected_destination: first.version };
    let result = save_inner(req, &Records::File(&[]), |stage| {
        if stage == "before_replace" {
            expected.push(1);
            OpenOptions::new().append(true).open(&out).unwrap().write_all(&[1]).unwrap();
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(std::fs::read(&out).unwrap(), expected);
}

#[test]
fn denied_replace_explains_in_plain_korean() {
    let EditError::Other(text) = replace_error(std::io::Error::from(std::io::ErrorKind::PermissionDenied)) else { panic!() };
    assert!(text.starts_with("새 내용으로 파일을 바꾸지 못했어요. 다른 프로그램이"), "{text}");
}

#[test]
fn changed_source_prevents_creating_a_destination() {
    let mut f = Fixture::new("source_conflict");
    f.edit(1.0);
    let out = f.dir.join("new.takm");
    let req = f.request(&f.tak, &out);
    OpenOptions::new().append(true).open(&f.tak).unwrap().write_all(b"external").unwrap();
    assert!(TakmSave.save(req).is_err());
    assert!(!out.exists());
    assert!(f.doc.is_dirty());
}

#[test]
fn external_change_is_not_overwritten() {
    let mut f = Fixture::new("conflict");
    let (out, _) = saved(&mut f);
    let req = f.request(&out, &out);
    let mut expected = std::fs::read(&out).unwrap();
    expected.extend_from_slice(b"external cut fragment");
    let result = save_inner(req, &Records::File(&[]), |stage| {
        if stage == "after_validate" { OpenOptions::new().append(true).open(&out).unwrap().write_all(b"external cut fragment").unwrap(); }
        Ok(())
    });
    assert_eq!(result.unwrap_err(), EditError::FileChangedOnDisk);
    assert!(f.doc.is_dirty());
    assert_eq!(std::fs::read(&out).unwrap(), expected);
}

#[test]
fn invalidated_destination_reports_conflict_and_keeps_edits() {
    let mut f = Fixture::new("invalidated_destination");
    let (out, _) = saved(&mut f);
    let req = f.request(&out, &out);
    let mut changed = std::fs::read(&out).unwrap();
    changed[0] ^= 1;
    std::fs::write(&out, &changed).unwrap();
    assert_eq!(TakmSave.save(req).unwrap_err(), EditError::FileChangedOnDisk);
    assert!(f.doc.is_dirty());
    assert_eq!(std::fs::read(&out).unwrap(), changed);
}

#[test]
fn comment_append_waits_for_save_and_old_and_new_events_replay() {
    let mut f = Fixture::new("comments");
    let (out, first) = saved(&mut f);
    takm::append_events(&out, &[event(1, "old.tak|123".into())]).unwrap();
    let req = f.request(&out, &out);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let save = std::thread::spawn(move || save_inner(req, &Records::File(&[]), |stage| {
        if stage == "after_write" { started_tx.send(()).unwrap(); release_rx.recv().unwrap(); }
        Ok(())
    }));
    started_rx.recv().unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let append_path = out.clone();
    let label = comments::file_label(&out, first.fixed_len);
    let append = std::thread::spawn(move || {
        takm::append_events(&append_path, &[event(2, label)]).unwrap();
        done_tx.send(()).unwrap();
    });
    assert!(done_rx.recv_timeout(Duration::from_millis(60)).is_err());
    release_tx.send(()).unwrap();
    save.join().unwrap().unwrap(); append.join().unwrap();
    assert_eq!(takm::read_comments(&out).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2]);
}

#[test]
fn cancelled_marker_save_waiting_for_lock_never_replaces_file() {
    let mut f = Fixture::new("cancel_locked_save");
    let (out, _) = saved(&mut f);
    f.edit(2.0);
    let before = std::fs::read(&out).unwrap();
    let request = f.request(&out, &out);
    let lock = takm::lock_path(&out).unwrap();
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(TakmSave.save_cancellable(request, &Records::File(&[]), &worker_cancelled));
    });
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    cancelled.store(true, Ordering::Release);
    drop(lock);
    assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap().is_err());
    worker.join().unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), before);
}

#[test]
fn historical_comment_labels_and_undo_events_survive_fixed_length_changes() {
    let mut f = Fixture::new("history_labels");
    let (out, first) = saved(&mut f);
    let saved = f.doc.snapshot();
    f.doc.mark_saved(&saved, out.clone()).unwrap();
    let old_label = comments::file_label(&out, first.fixed_len);
    takm::append_events(&out, &[event(1, old_label.clone())]).unwrap();
    let before = saved.track(&saved.track_order()[0]).unwrap().clone();
    let mut after = (*before).clone();
    after.samples = after.samples[1..].to_vec().into();
    let patch = EditPatch::prepare(&saved, vec![TrackChange { uid: before.uid, before: Some(before), after: Some(Arc::new(after)) }],
        EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 299 }, EditResult::default()).unwrap();
    f.doc.apply(&patch, true).unwrap();
    let second = TakmSave.save(SaveRequest { snapshot: f.doc.snapshot(), source: out.clone(), destination: out.clone(),
        expected_source: first.version.clone(), expected_destination: first.version }).unwrap();
    assert_eq!(takm::fixed_len(&out).unwrap(), second.fixed_len);
    let next_label = comments::file_label(&out, second.fixed_len);
    takm::append_events(&out, &[event(2, next_label.clone())]).unwrap();
    f.doc.apply(&patch, false).unwrap();
    let third = TakmSave.save(SaveRequest { snapshot: f.doc.snapshot(), source: out.clone(), destination: out.clone(),
        expected_source: second.version.clone(), expected_destination: second.version }).unwrap();
    takm::append_events(&out, &[event(3, comments::file_label(&out, third.fixed_len))]).unwrap();
    let parsed = takm::read_comments(&out).unwrap();
    assert_eq!(parsed.events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(parsed.events[0].file_a, old_label);
    assert_eq!(parsed.events[1].file_a, next_label);
    assert_eq!(parsed.events[2].file_a, comments::file_label(&out, third.fixed_len));
    assert_eq!(third.fixed_len, first.fixed_len);
}

#[test]
fn writer_barrier_drains_previously_queued_comments() {
    let mut f = Fixture::new("barrier");
    let (out, _) = saved(&mut f);
    let writer = comments::Writer::spawn(Box::new(|| {}));
    for id in 1..=8 { assert!(writer.send(id as usize, out.clone(), event(id, "before".into()))); }
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 8);
    assert!(done.iter().all(|d| d.result.is_ok()));
    TakmSave.save(f.request(&out, &out)).unwrap();
    assert_eq!(takm::read_comments(&out).unwrap().events.len(), 8);
    assert!(writer.send(9, f.tak.clone(), event(9, "rejected".into())));
    let barrier = writer.barrier().unwrap();
    assert!(barrier.recv().unwrap().is_err());
    assert!(writer.poll().iter().any(|d| d.tag == 9 && d.result.is_err()));
    assert!(writer.barrier().unwrap().recv().unwrap().is_err());
    assert!(writer.retry(f.tak.clone()));
    assert!(writer.barrier().unwrap().recv().unwrap().is_ok());
}

#[test]
fn lock_covers_another_process() {
    if let Some(p) = std::env::var_os("TAK_2C_CHILD_APPEND") {
        takm::append_events(Path::new(&p), &[event(22, "child".into())]).unwrap();
        return;
    }
    let mut f = Fixture::new("process_lock");
    let (out, _) = saved(&mut f);
    let guard = takm::lock_path(&out).unwrap();
    let mut child = crate::test_support::ChildGuard(crate::test_support::child_test(
        module_path!(), "lock_covers_another_process")
        .env("TAK_2C_CHILD_APPEND", &out)
        .spawn().unwrap());
    std::thread::sleep(Duration::from_millis(150));
    assert!(child.try_wait().unwrap().is_none(), "child did not wait for the lock");
    drop(guard);
    child.assert_one_passed();
    assert_eq!(takm::read_comments(&out).unwrap().events[0].id, 22);
}

#[test]
fn first_conversion_imports_complete_sibling_csv_events_without_modifying_csv() {
    let mut f = Fixture::new("csv_import");
    f.edit(1.0);
    let csv = comments::path_for(&f.tak);
    let prior = event(44, "old.tak|42".into());
    comments::append(&csv, std::slice::from_ref(&prior)).unwrap();
    OpenOptions::new().append(true).open(&csv).unwrap().write_all(b"partial").unwrap();
    let csv_before = std::fs::read(&csv).unwrap();
    let output = f.dir.join("first.takm");
    TakmSave.save(f.request(&f.tak, &output)).unwrap();
    assert_eq!(std::fs::read(csv).unwrap(), csv_before);
    assert_eq!(takm::read_comments(&output).unwrap().events, vec![prior]);
    assert!(!takm::read_comments(&output).unwrap().cut);

    // The snapshot advances between saves, never between rows in one save.
    let mut next = event(45, "first.takm|42".into());
    next.operation = Some("retry-45".into());
    let batch = [next.clone(), next];
    let expected = takm::read_tail_text(&output).unwrap() + &comments::encode(&batch[0]).repeat(2);
    for _ in 0..2 {
        save_inner(f.request(&output, &output), &Records::File(&batch), |_| Ok(())).unwrap();
        assert_eq!(takm::read_tail_text(&output).unwrap(), expected);
    }
}

#[test]
fn first_conversion_rejects_a_failed_sibling_csv_event() {
    let mut f = Fixture::new("csv_failure");
    f.edit(1.0);
    let csv = comments::path_for(&f.tak);
    std::fs::create_dir(&csv).unwrap();
    let writer = comments::Writer::spawn(Box::new(|| {}));
    writer.barrier().unwrap().recv().unwrap().unwrap();
    assert!(writer.send(52, csv.clone(), event(52, "csv".into())));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let done = writer.poll();
        if !done.is_empty() { assert!(done[0].result.is_err()); break; }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_dir(&csv).unwrap();
    let output = f.dir.join("first.takm");
    assert!(TakmSave.save(f.request(&f.tak, &output)).is_err());
    assert!(!output.exists());
    assert!(writer.barrier().unwrap().recv().unwrap().is_err());
    assert!(writer.retry(csv.clone()));
    assert!(writer.send(52, csv.clone(), event(52, "csv".into())));
    writer.drain().unwrap();
    assert!(TakmSave.save(f.request(&f.tak, &output)).is_ok());
    assert_eq!(takm::read_comments(&output).unwrap().events.len(), 1);
}

#[test]
fn shared_barrier_rejects_a_failed_earlier_comment_write() {
    let mut f = Fixture::new("shared_failure");
    let (source, _) = saved(&mut f);
    let original = std::fs::read(&source).unwrap();
    let writer = comments::Writer::spawn(Box::new(|| {}));
    writer.barrier().unwrap().recv().unwrap().unwrap();
    std::fs::remove_file(&source).unwrap();
    assert!(writer.send(51, source.clone(), event(51, "failed".into())));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let done = writer.poll();
        if !done.is_empty() { assert!(done[0].result.is_err()); break; }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::write(&source, &original).unwrap();
    let output = f.dir.join("failed_as.takm");
    assert!(TakmSave.save(f.request(&source, &output)).is_err());
    assert!(!output.exists());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert!(writer.barrier().unwrap().recv().unwrap().is_err());
    assert!(writer.retry(source.clone()));
    assert!(writer.send(51, source.clone(), event(51, "failed".into())));
    writer.drain().unwrap();
    assert!(TakmSave.save(f.request(&source, &output)).is_ok());
    assert_eq!(takm::read_comments(&output).unwrap().events.len(), 1);
}

#[test]
fn save_as_drains_another_process_comment_queued_before_its_file_lock() {
    if let Some(path) = std::env::var_os("TAK_2C_CHILD_QUEUED") {
        let signal = PathBuf::from(std::env::var_os("TAK_2C_CHILD_SIGNAL").unwrap());
        let writer = comments::Writer::spawn(Box::new(|| {}));
        writer.barrier().unwrap().recv().unwrap().unwrap(); // registration ready
        assert!(writer.send(1, PathBuf::from(path), event(71, "child-old".into())));
        std::fs::write(signal, b"queued").unwrap();
        writer.drain().unwrap();
        assert!(writer.poll().iter().all(|d| d.result.is_ok()));
        return;
    }
    let mut f = Fixture::new("shared_barrier");
    let (source, _) = saved(&mut f);
    let output = f.dir.join("save_as.takm");
    let signal = f.dir.join("queued");
    let lock = takm::lock_path(&source).unwrap();
    let mut child = crate::test_support::ChildGuard(crate::test_support::child_test(
        module_path!(), "save_as_drains_another_process_comment_queued_before_its_file_lock")
        .env("TAK_2C_CHILD_QUEUED", &source).env("TAK_2C_CHILD_SIGNAL", &signal)
        .spawn().unwrap());
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while !signal.exists() { assert!(std::time::Instant::now() < deadline); std::thread::sleep(Duration::from_millis(10)); }
    let req = f.request(&source, &output);
    let save = std::thread::spawn(move || TakmSave.save(req));
    while !comments::test_shared_request_for_process(child.id()) {
        assert!(std::time::Instant::now() < deadline, "shared barrier did not reach the child");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(lock);
    child.assert_one_passed();
    save.join().unwrap().unwrap();
    assert_eq!(takm::read_comments(&output).unwrap().events[0].id, 71);
}

#[test]
fn shared_barrier_drains_events_queued_during_an_idle_poll() {
    if let Some(path) = std::env::var_os("TAK_2C_IDLE_CHILD") {
        let paused = PathBuf::from(std::env::var_os("TAK_2C_TIMEOUT_PAUSED").unwrap());
        let queued = PathBuf::from(std::env::var_os("TAK_2C_CHILD_SIGNAL").unwrap());
        let writer = comments::Writer::spawn(Box::new(|| {}));
        writer.barrier().unwrap().recv().unwrap().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while !paused.exists() { assert!(std::time::Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5)); }
        assert!(writer.send(1, PathBuf::from(path), event(72, "idle".into())));
        std::fs::write(queued, b"queued").unwrap();
        writer.drain().unwrap();
        return;
    }
    let mut f = Fixture::new("idle_barrier");
    let (source, _) = saved(&mut f);
    let output = f.dir.join("save_as.takm");
    let paused = f.dir.join("paused"); let release = f.dir.join("release"); let queued = f.dir.join("queued");
    let lock = takm::lock_path(&source).unwrap();
    let mut child = crate::test_support::ChildGuard(crate::test_support::child_test(
        module_path!(), "shared_barrier_drains_events_queued_during_an_idle_poll")
        .env("TAK_2C_IDLE_CHILD", &source).env("TAK_2C_TIMEOUT_PAUSED", &paused)
        .env("TAK_2C_TIMEOUT_RELEASE", &release).env("TAK_2C_CHILD_SIGNAL", &queued)
        .spawn().unwrap());
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while !queued.exists() { assert!(std::time::Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5)); }
    let req = f.request(&source, &output);
    let save = std::thread::spawn(move || TakmSave.save(req));
    while !comments::test_shared_request_for_process(child.id()) {
        assert!(std::time::Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(&release, b"go").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(comments::test_shared_request_for_process(child.id()), "barrier acknowledged a queued event");
    drop(lock);
    child.assert_one_passed();
    save.join().unwrap().unwrap();
    assert_eq!(takm::read_comments(&output).unwrap().events[0].id, 72);
}

#[test]
#[ignore = "kills its child process on purpose, run it alone"]
fn shared_barrier_aborts_if_a_writer_exits_before_flushing() {
    let mut f = Fixture::new("shared_exit");
    let (source, _) = saved(&mut f);
    let original = std::fs::read(&source).unwrap();
    let output = f.dir.join("save_as.takm");
    let signal = f.dir.join("queued");
    let lock = takm::lock_path(&source).unwrap();
    let mut child = crate::test_support::ChildGuard(crate::test_support::child_test(
        module_path!(), "save_as_drains_another_process_comment_queued_before_its_file_lock")
        .env("TAK_2C_CHILD_QUEUED", &source).env("TAK_2C_CHILD_SIGNAL", &signal)
        .stdout(std::process::Stdio::null()).spawn().unwrap());
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while !signal.exists() { assert!(std::time::Instant::now() < deadline); std::thread::sleep(Duration::from_millis(10)); }
    let req = f.request(&source, &output);
    let (done_tx, done_rx) = mpsc::channel();
    let save = std::thread::spawn(move || { done_tx.send(TakmSave.save(req)).unwrap(); });
    while !comments::test_shared_request_for_process(child.id()) {
        assert!(std::time::Instant::now() < deadline, "shared barrier did not reach the child");
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap(); child.wait().unwrap();
    assert!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap().is_err());
    drop(lock);
    save.join().unwrap();
    assert!(!output.exists());
    assert_eq!(std::fs::read(source).unwrap(), original);
}

#[test]
fn incomplete_v1_tail_is_kept_byte_exact_across_in_place_save_and_v2_save_as() {
    let mut f = Fixture::new("tail");
    let out = f.dir.join("legacy.takm");
    takm::write(&mut File::create(&out).unwrap(), &std::fs::read(&f.tak).unwrap(), "sample.tak", "test").unwrap();
    takm::append_events(&out, &[event(1, "old.tak|123".into())]).unwrap();
    OpenOptions::new().append(true).open(&out).unwrap().write_all(b"\xfftruncated").unwrap();
    let tail = source_data(&out).unwrap().tail;
    f.edit(1.0);
    TakmSave.save(f.request(&out, &out)).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(&takm::MAGIC));
    assert_eq!(source_data(&out).unwrap().tail, tail);
    let as_path = f.dir.join("as.takm");
    let next = TakmSave.save(f.request(&out, &as_path)).unwrap();
    assert!(std::fs::read(&as_path).unwrap().starts_with(b"takm.json"));
    assert_eq!(source_data(&as_path).unwrap().tail, tail);
    takm::append_events(&as_path, &[event(2, comments::file_label(&as_path, next.fixed_len))]).unwrap();
    let events = takm::read_comments(&as_path).unwrap().events;
    assert_eq!(events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(events[0].file_a, "old.tak|123");
}

#[test]
fn stale_second_document_cannot_replace_first_document_save() {
    let mut f = Fixture::new("two_docs");
    let (out, _) = saved(&mut f);
    let stale = f.request(&out, &out);
    f.edit(2.0);
    TakmSave.save(f.request(&out, &out)).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert!(TakmSave.save(stale).is_err());
    assert_eq!(std::fs::read(out).unwrap(), bytes);
}

#[test]
fn duplicate_opaque_stream_names_keep_both_values_and_order() {
    let f = Fixture::new("duplicate_opaque");
    let mut data = source_data(&f.tak).unwrap();
    data.streams.push(SourceStream { name: "Other.dat".into(), index: 101, bytes: b"first".to_vec() });
    data.streams.push(SourceStream { name: "Other.dat".into(), index: 102, bytes: b"second".to_vec() });
    let source = f.dir.join("duplicate.takm");
    data.tail.extend_from_slice(b"t,add,1,M,1,2,,,1,,old,\r\npartial");
    write_takm(&mut File::create(&source).unwrap(), &mut data, &mut |_| Ok(())).unwrap();
    let legacy = std::fs::read(&source).unwrap();
    let packed = f.dir.join("wrapped.takm");
    takm::write_v2_from_v1(&mut File::create(&packed).unwrap(), &legacy).unwrap();
    let (body, tail, _) = takm::restore_for_write(&File::open(&packed).unwrap(), packed.metadata().unwrap().len()).unwrap();
    assert_eq!([body, tail].concat(), legacy);
    assert_eq!(takm::read_logical_index(&packed).unwrap(), takm::read_index_path(&source).unwrap());
    let save = |path: &Path| {
        let output = path.with_extension("out.takm");
        let req = attack_tests::edited(path, &output, 0.25);
        let snapshot = req.snapshot.clone();
        TakmSave.save(req).unwrap();
        assert_reopened_tracks(&output, &snapshot);
        let saved = source_data(&output).unwrap();
        assert_eq!(saved.tail, data.tail);
        let duplicates: Vec<_> = saved.streams.iter().filter(|s| s.name == "Other.dat").map(|s| (s.index, s.bytes.as_slice())).collect();
        assert_eq!(duplicates, [(101, &b"first"[..]), (102, &b"second"[..])]);
        std::fs::read(output).unwrap()
    };
    assert_eq!(save(&source), save(&packed));
}

#[test]
fn destination_choice_and_duplicate_stream_refusals() {
    let f = Fixture::new("name");
    assert_eq!(default_destination(&f.tak, &[]).unwrap(), f.tak.with_extension("takm"));
    let sibling = f.tak.with_extension("takm");
    std::fs::write(&sibling, b"unrelated").unwrap();
    assert_eq!(default_destination(&f.tak, &[]).unwrap(), f.dir.join("test_edited.takm"));
    assert_eq!(default_destination(&f.tak, &[f.dir.join("test_edited.takm")]).unwrap(), f.dir.join("test_edited_1.takm"));
    let streams = vec![SourceStream { name: "Nodes.dat".into(), index: 0, bytes: vec![] }, SourceStream { name: "Nodes.dat".into(), index: 3, bytes: vec![] }];
    assert!(unique_stream(&streams, "Nodes.dat").is_err());
}

#[cfg(unix)]
#[test]
fn input_alias_cannot_be_used_for_a_save_or_comment_lock() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new("input_alias");
    let repo = f.dir.join("repo");
    std::fs::create_dir_all(repo.join("apps")).unwrap();
    std::fs::create_dir_all(repo.join("input")).unwrap();
    std::fs::write(repo.join("AGENTS.md"), "").unwrap();
    std::fs::write(repo.join("apps/AGENTS.md"), "").unwrap();
    let alias = f.dir.join("alias"); symlink(repo.join("input"), &alias).unwrap();
    let target = alias.join("save.takm");
    assert!(takm::in_input(&target));
    assert!(takm::lock_path(&target).is_err());
    assert!(TakmSave.save(f.request(&f.tak, &target)).is_err());
    let csv_alias = f.dir.join("alias.comments.csv");
    symlink(&f.tak, &csv_alias).unwrap();
    let original = std::fs::read(&f.tak).unwrap();
    assert!(comments::append(&csv_alias, &[event(1, "unsafe".into())]).is_err());
    assert_eq!(std::fs::read(&f.tak).unwrap(), original);
    let nested = alias.join("missing").join("deeper").join("save.takm");
    assert!(takm::in_input(&nested));
    assert!(takm::convert(&f.tak, Some(nested.parent().unwrap())).is_err());
    assert!(!alias.join("missing").exists());
    assert_eq!(std::fs::read_dir(repo.join("input")).unwrap().count(), 0);
}



pub(crate) mod attack_tests;

#[test]
fn excessive_comment_journal_keeps_its_save_reason() {
    let max = takm::v2_write::comment_header(512) + takm::v2_write::MAX_JOURNAL as u64;
    assert!(journal_start(max, 512).is_ok());
    assert_eq!(source_error(journal_start(max + 1, 512).unwrap_err()).to_string(), "Comment가 너무 많아 저장할 수 없어요.");
}

fn compact_with_recording(dir: &crate::test_support::TempDir) -> Vec<u8> {
    let hpath = dir.join("hybrid_recording.takm");
    std::fs::write(&hpath, crate::takm::v2::compact_pair_hybrid(30)).unwrap();
    let action = "@AR1,action,0000019abc1234560123456789abcdef0123456789abcdef,0,5000,end,zstd,3,45ced8db35428120508657ee4f080dbf14bba0f42d0ea27505e56f2bdab22534,KLUv/SADGQAAe30K,,";
    takm::append_lines(&hpath, &[action.to_string()]).unwrap();
    let hybrid = std::fs::read(&hpath).unwrap();
    crate::takm::v2::compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Recorded).unwrap()
}

#[test]
fn compact_files_accept_comment_progress_and_recording_writes() {
    let dir = crate::test_support::TempDir::new("compact_writes");
    let bytes = compact_with_recording(&dir);
    let path = dir.join("compact.takm");
    std::fs::write(&path, &bytes).unwrap();
    let prefix = || {
        let fixed = takm::fixed_len(&path).unwrap() as usize;
        std::fs::read(&path).unwrap()[..fixed].to_vec()
    };
    let before = prefix();
    takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,1,M,0,1,,x,1,,a,".into()]).unwrap();
    assert_eq!(prefix(), before, "comment line changes only the end");
    takm::append_events(&path, &[event(5, "x".into())]).unwrap();
    assert_eq!(prefix(), before, "comment event changes only the end");
    save_progress(&path, Some(7), Some(4), None, None).unwrap();
    let fixed = takm::fixed_len(&path).unwrap();
    let before = prefix();
    let actions = takm::actions::list(&path).unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(takm::actions::write_edits(&path, &actions[0].id, 1, b"x").unwrap(), 1);
    assert_eq!(prefix(), before, "recording edit changes only the end");
    let mut rec = takm::actions::Recording::open(&path).unwrap();
    rec.append(0, 100, b"{}\n").unwrap();
    rec.finish(1, 200, b"{\"stop\":true}\n").unwrap();
    assert_eq!(prefix(), before, "recorded actions change only the end");
    let actions = takm::actions::list(&path).unwrap();
    assert_eq!(actions.len(), 2);
    let done = remove_recordings(&path, &[actions[0].id.clone()], None, false).unwrap();
    assert_eq!(done.recordings.len(), 1);
    assert_eq!(takm::read_comments(&path).unwrap().events.iter().filter(|e| e.id == 5).count(), 1);
    assert_eq!(takm::actions::list(&path).unwrap().len(), 1);
    assert_eq!(takm::fixed_len(&path).unwrap(), fixed);
}
