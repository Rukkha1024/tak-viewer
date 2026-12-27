//! A retained archive saves decoding work only. Disk still owns the body
//! version and every Comment, and the edit snapshot still owns the markers.
use super::*;
use crate::edit::{rescue::Rescue, EditDocument};
use crate::test_support::TempDir;

struct Fixture {
    dir: TempDir,
    path: PathBuf,
    doc: EditDocument,
    original: Rescue,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new("reuse_save");
        let path = dir.join("original.takm");
        let mut logical = Vec::new();
        takm::write(&mut logical, &crate::sample_tak::sample_tak_with_devices(), "one.tak", "test").unwrap();
        takm::write_v2_from_v1(&mut File::create(&path).unwrap(), &logical).unwrap();
        let (input, _, original, _) = PreparedInput::read_local_edit_with_check(
            &path, takm::canonical_target(&path).unwrap(), false,
        ).unwrap();
        let mut doc = EditDocument::unloaded(path.clone());
        doc.install_prepared(doc.revision(), input).unwrap();
        crate::edit::shift_first_sample(&mut doc, 0.5);
        Self { dir, path, doc, original }
    }

    fn request(&self, to: &Path) -> SaveRequest {
        SaveRequest {
            source: self.path.clone(),
            destination: to.to_owned(),
            snapshot: self.doc.snapshot(),
            expected_source: FileVersion::capture(&self.path).unwrap(),
            expected_destination: FileVersion::capture(to).unwrap(),
        }
    }
}

fn note(id: u64) -> comments::Event {
    let comment = comments::Comment {
        id, markers: vec!["M".into()], start: 1, end: 2, comment_type: String::new(),
        type_meaning: None, text: format!("note {id}"),
    };
    comments::Event::of(comments::Kind::Add, &comment, "2026-01-01T00:00:00+00:00".into(), "original".into())
}

#[test]
fn save_reuses_archive_with_fresh_comments_and_current_edits() {
    let mut f = Fixture::new();
    let expected = f.dir.join("reference.takm");
    let mut prepared = f.original;
    for id in [1, 3] {
        takm::append_events(&f.path, &[note(id)]).unwrap();
        let pending = [note(id + 1)];
        let request = |to: &Path| SaveRequest {
            source: f.path.clone(), destination: to.to_owned(), snapshot: f.doc.snapshot(),
            expected_source: prepared.version().clone(),
            expected_destination: FileVersion::capture(to).unwrap(),
        };
        save_inner(request(&expected), &Records::File(&pending), |_| Ok(())).unwrap();
        let mut hit = false;
        let (_, next) = save_verified(request(&f.path), &Records::Prepared(&prepared, &pending), None, |stage| {
            if stage == "after_reuse" { hit = true; }
            Ok(())
        }).unwrap();
        assert!(hit);
        assert_eq!(std::fs::read(&f.path).unwrap(), std::fs::read(&expected).unwrap());
        assert_eq!(takm::read_comments(&f.path).unwrap().events.iter().map(|e| e.id).collect::<Vec<_>>(),
            (1..=id + 1).collect::<Vec<_>>());
        prepared = next;
        crate::edit::shift_first_sample(&mut f.doc, 1.25);
    }
}

#[test]
fn save_mismatched_retained_version_uses_new_progress_from_disk() {
    let f = Fixture::new();
    save_progress(&f.path, None, Some(4), None, None).unwrap();
    let out = f.dir.join("updated.takm");
    let request = f.request(&out);
    assert_ne!(&request.expected_source, f.original.version());
    save_inner(request, &Records::Prepared(&f.original, &[]), |stage| {
        assert_ne!(stage, "after_reuse");
        Ok(())
    }).unwrap();
    let file = File::open(&out).unwrap();
    assert_eq!(tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0, Some(4));
}

#[test]
fn save_reused_archive_conflicts_with_a_late_note() {
    let f = Fixture::new();
    let mut external = None;
    let result = save_inner(f.request(&f.path), &Records::Prepared(&f.original, &[]), |stage| {
        if stage == "after_reuse" {
            assert!(takm::append_events_locked(&f.path, &[note(7)], None).unwrap().0.is_none());
            external = Some(std::fs::read(&f.path).unwrap());
        }
        Ok(())
    });
    assert_eq!(result.unwrap_err(), conflict());
    assert_eq!(std::fs::read(&f.path).unwrap(), external.unwrap());
    assert_eq!(takm::read_comments(&f.path).unwrap().events[0].id, 7);
}

#[test]
fn save_reused_archive_still_hashes_the_disk_body() {
    let f = Fixture::new();
    let request = f.request(&f.path);
    let time = std::fs::metadata(&f.path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&f.path).unwrap();
    bytes[f.original.fixed_len() as usize - 512] ^= 1;
    std::fs::write(&f.path, &bytes).unwrap();
    OpenOptions::new().write(true).open(&f.path).unwrap().set_modified(time).unwrap();
    let result = save_inner(request, &Records::Prepared(&f.original, &[]), |stage| {
        assert_ne!(stage, "after_reuse", "corrupt source was accepted");
        Ok(())
    });
    assert_eq!(result.unwrap_err(), conflict());
    assert_eq!(std::fs::read(&f.path).unwrap(), bytes);
}
