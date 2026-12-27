//! The oldest recording is 1 for good.
use super::*;
use crate::takm::actions::{self, Recording};

fn numbers(path: &Path) -> Vec<(usize, String)> {
    actions::list(path).unwrap().into_iter().map(|r| (r.number, r.id)).collect()
}

/// The row a later viewer leaves in place of recording `number`.
fn mark(number: usize) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let packed = zstd::bulk::compress(b"", 3).unwrap();
    format!("@AR1,edit,{number:048x},1,0,block,zstd,0,{:x},{},,", Sha256::digest(&packed), STANDARD.encode(&packed))
}

#[test]
fn recording_numbers_stay() {
    for layout in [1, 2] {
        let f = Fixture::new("recording_numbers");
        let p = fixture_file(&f, "numbers.takm", layout);
        assert!(actions::list(&p).unwrap().is_empty());
        // Opened first, but the other window writes first.
        let mut late = Recording::open(&p).unwrap();
        let mut early = Recording::open(&p).unwrap();
        early.append(0, 100, b"{}\n").unwrap();
        late.append(0, 100, b"{}\n").unwrap();
        early.finish(1, 200, b"").unwrap();
        let mut want = vec![(2, late.id().to_owned()), (1, early.id().to_owned())];
        assert_eq!(numbers(&p), want);
        // A recording of a computer whose clock is years behind.
        let line = takm::read_tail_text(&p).unwrap().lines().find(|l| l.contains(early.id())).unwrap().to_owned();
        let old = format!("{:048x}", (1u128 << 100) + 7);
        takm::append_lines(&p, &[line.replace(early.id(), &old)]).unwrap();
        want.insert(0, (3, old));
        assert_eq!(numbers(&p), want);
        late.finish(1, 200, b"").unwrap();
        actions::write_edits(&p, early.id(), 1, b"cut").unwrap();
        takm::append_events(&p, &[event(5, "test".into())]).unwrap();
        save_progress(&p, None, Some(3), None, None).unwrap();
        TakmSave.save(attack_tests::edited(&p, &p, 1.)).unwrap();
        assert_eq!(numbers(&p), want);
        let copy = f.dir.join("copy.takm");
        TakmSave.save(attack_tests::edited(&p, &copy, 2.)).unwrap();
        assert_eq!(numbers(&copy), want);
        if layout == 1 {
            let two = f.dir.join("two.takm");
            takm::write_v2_from_v1(&mut File::create(&two).unwrap(), &std::fs::read(&p).unwrap()).unwrap();
            assert_eq!(numbers(&two), want);
        }
        let mut next = Recording::open(&p).unwrap();
        next.finish(0, 9, b"{}\n").unwrap();
        want.insert(0, (4, next.id().to_owned()));
        assert_eq!(numbers(&p), want);
    }
}

#[test]
fn recording_numbers_are_not_given_again() {
    for layout in [1, 2] {
        let f = Fixture::new("recording_marks");
        let p = fixture_file(&f, "marks.takm", layout);
        let record = || {
            let mut r = Recording::open(&p).unwrap();
            r.finish(0, 9, b"{}\n").unwrap();
            r.id().to_owned()
        };
        takm::append_lines(&p, &[mark(1)]).unwrap();
        assert!(actions::list(&p).unwrap().is_empty());
        let two = record();
        takm::append_lines(&p, &[mark(3), mark(4)]).unwrap();
        let five = record();
        let want = vec![(5, five), (2, two)];
        assert_eq!(numbers(&p), want);
        // No Comment and nothing unreadable to older viewers either.
        let parsed = takm::read_comments(&p).unwrap();
        assert_eq!((parsed.events.len(), parsed.skipped, parsed.cut), (0, 0, false));
        // The edits of a recording that a clock before 1970 made are no mark.
        let lookalike = format!("@AR1,edit,{:048x},", u128::MAX);
        takm::append_lines(&p, &[mark(9).replace(&format!("@AR1,edit,{:048x},", 9), &lookalike)]).unwrap();
        assert_eq!(numbers(&p), want);
    }
}

#[test]
fn recording_numbers_stay_after_damage() {
    for long in [false, true] {
        let f = Fixture::new("recording_damage");
        let p = fixture_file(&f, "damage.takm", 1);
        let mut a = Recording::open(&p).unwrap();
        a.append(0, 10, b"{}\n").unwrap();
        let mut b = Recording::open(&p).unwrap();
        b.finish(0, 20, b"{}\n").unwrap();
        if long { a.finish(1, 30, b"{}\n").unwrap(); }
        let mut want = numbers(&p);
        if !long { want.pop(); }
        let mut bytes = std::fs::read(&p).unwrap();
        let at = bytes.windows(12).position(|w| w == b"@AR1,action,").unwrap();
        let codec = at + bytes[at..].windows(4).position(|w| w == b"zstd").unwrap();
        bytes[codec] = b'x';
        std::fs::write(&p, bytes).unwrap();
        assert_eq!(numbers(&p), want);
    }
}
