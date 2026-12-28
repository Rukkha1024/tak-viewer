use super::*;

fn ev(kind: Kind, id: u64, markers: &[&str], start: i64, end: i64) -> Event {
    Event {
        time: "2026-11-13T14:05:09+09:00".into(),
        kind,
        id,
        markers: markers.iter().map(|m| m.to_string()).collect(),
        start,
        end,
        comment_type: String::new(),
        text: String::new(),
        shown_a: "1".into(),
        shown_b: String::new(),
        file_a: "a.tak|1234".into(),
        file_b: String::new(), shown_c: String::new(), file_c: String::new(),
        operation: None,
        expected: None,
    }
}

/// A fresh folder under the system temp folder (outside the repository).
fn temp_dir(name: &str) -> crate::test_support::TempDir {
    crate::test_support::TempDir::new(&format!("tak_comments_{name}"))
}

#[test]
fn a_line_round_trips_with_commas_quotes_line_breaks_and_semicolons_in_names() {
    let mut e = ev(Kind::Add, 7, &["LKNE", "a;b", "c\\d", "e,f", "g\"h"], 120, 340);
    e.text = "jitter, then \"swap\"\nsecond line\r\nthird".into();
    e.comment_type = "Marker swap".into();
    e.file_a = "x, y.tak|99".into();
    let line = encode(&e);
    assert!(line.ends_with("\r\n"));
    let p = parse(&(header_line() + &line));
    assert_eq!((p.events.len(), p.skipped, p.cut), (1, 0, false));
    assert_eq!(p.events[0], e);
    // Names round-trip through the markers field on their own too.
    let names: Vec<String> = ["", ";", "\\", "a;;b", "x\\;y"].iter().map(|s| s.to_string()).collect();
    assert_eq!(split_markers(&join_markers(&names)), names);
    assert!(split_markers("").is_empty(), "an empty field = no markers");
    // Plain fields are not quoted; the header is the column list.
    assert_eq!(encode(&ev(Kind::Delete, 3, &["M"], 5, 5)), "2026-11-13T14:05:09+09:00,delete,3,M,5,5,,,1,,a.tak|1234,\r\n");
    assert_eq!(header_line(), "time,kind,comment_id,markers,frame_start,frame_end,comment_type,comment_text,shown_a,shown_b,file_a,file_b\r\n");
}

#[test]
fn third_file_fields_follow_the_operation_and_old_rows_keep_their_values() {
    let old = "t,add,1,M,1,2,,,0,1,a.takm|1,b.tak|2\r\n";
    let mut event = ev(Kind::Add, 2, &["M"], 1, 2);
    event.operation = Some("overlay-test".into());
    event.shown_b = "1".into();
    event.file_b = "b.tak|2".into();
    event.shown_c = "0".into();
    event.file_c = "c, third.takm|3".into();
    let new = encode(&event);
    assert!(new.contains(",operation=overlay-test,shown_c=0,\"file_c=c, third.takm|3\""));
    let tail = parse(&(header_line() + old + &new));
    assert_eq!(tail.events.len(), 2);
    let row = &tail.events[0];
    assert_eq!((&*row.shown_a, &*row.shown_b, &*row.file_b), ("0", "1", "b.tak|2"));
    assert!(row.shown_c.is_empty() && row.file_c.is_empty());
    assert_eq!(tail.events[1], event);
}

#[test]
fn old_keyed_and_unkeyed_lines_still_replay_and_new_tokens_are_unique() {
    let old = "t,add,1,M,1,2,,,1,,a.takm|1,,operation=old-token\r\nt,add,2,N,3,4,,,1,,a.takm|1,\r\n";
    let parsed = parse(&(header_line() + old));
    assert_eq!(parsed.events.len(), 2);
    assert_eq!(parsed.events[0].operation.as_deref(), Some("old-token"));
    assert!(parsed.events[1].operation.is_none());
    assert_eq!(parsed.comments().len(), 2);
    let base = parsed.comments().get(1).unwrap().clone();
    let a = Event::of(Kind::Edit, &base, "t".into(), "a".into());
    let b = Event::of(Kind::Edit, &base, "t".into(), "a".into());
    assert_ne!(a.operation, b.operation);
    assert_eq!(parse(&encode(&a)).events, vec![a]);
}

#[test]
fn note_text_round_trips_through_edit_lines_and_line_breaks_become_spaces() {
    // v0.17.0: the Comments tab writes the note (`comment_text`) with `edit` lines.
    assert_eq!(clean_text("a\r\nb\nc\rd\te"), "a b c d e");
    let notes = ["  leading spaces", "=SUM(A1)", "comma, and \"quotes\"", "한글 메모, 마커 바뀜", "trailing ", "\"", "=", ""];
    let base = Comment { id: 1, markers: vec!["LKNE".into()], start: 3, end: 9, comment_type: String::new(), type_meaning: None, text: String::new() };
    let mut text = header_line() + &encode(&Event::of(Kind::Add, &base, "t".into(), "a.tak|1".into()));
    let mut want = Comments::from_events(&parse(&text).events);
    for n in notes {
        let c = Comment { text: clean_text(n), ..base.clone() };
        assert_eq!(c.text, n, "kept as typed");
        let e = Event::of(Kind::Edit, &c, "t".into(), "a.tak|1".into());
        want.apply(&e);
        text += &encode(&e);
        let p = parse(&text);
        assert_eq!((p.skipped, p.cut), (0, false), "{n:?}");
        assert_eq!(p.comments().list(), want.list(), "{n:?}");
        assert_eq!(p.comments().get(1).unwrap().text, n);
    }
    // A pasted multi-line note is one line in the file.
    let c = Comment { text: clean_text("first\r\nsecond"), ..base.clone() };
    let line = encode(&Event::of(Kind::Edit, &c, "t".into(), "a.tak|1".into()));
    assert_eq!(line.matches("\r\n").count(), 1);
    assert_eq!(parse(&(header_line() + &line)).events[0].text, "first second");
    // Old files (no edit lines) read the same; a cut-off last edit line is ignored.
    let add = encode(&Event::of(Kind::Add, &base, "t".into(), "a.tak|1".into()));
    let edit = encode(&Event::of(Kind::Edit, &Comment { text: "x, y".into(), ..base.clone() }, "t".into(), "a.tak|1".into()));
    let p = parse(&(header_line() + &add + &edit[..edit.len() - 6]));
    assert_eq!((p.comments().list(), p.cut), (&[base.clone()][..], true));
}

#[test]
fn a_comment_without_markers_round_trips_as_no_markers_and_old_lines_read_the_same() {
    // A Comment may be about frames alone.
    let c = Comment { id: 4, markers: vec![], start: 2, end: 9, comment_type: String::new(), type_meaning: None, text: String::new() };
    let mut add = Event::of(Kind::Add, &c, "2026-11-13T14:05:09+09:00".into(), "a.tak|1234".into());
    add.operation = None; // This assertion checks the legacy 12-column format.
    let line = encode(&add);
    assert_eq!(line, "2026-11-13T14:05:09+09:00,add,4,,2,9,,,1,,a.tak|1234,\r\n", "an empty markers cell");
    let del = Event::of(Kind::Delete, &c, "t".into(), "a.tak|1234".into());
    let p = parse(&(header_line() + &line + &encode(&del) + &line));
    assert_eq!((p.events.len(), p.skipped), (3, 0));
    assert!(p.events.iter().all(|e| e.markers.is_empty()), "no markers, not one empty name");
    assert_eq!(p.events[0], add);
    let live = Comments::from_events(&p.events);
    assert_eq!(live.list(), &[c.clone()], "added, deleted, brought back");
    assert_eq!(Comment::from_event(&p.events[2]), c);
    // Lines written before v0.15.2 (always with markers) read as before.
    let old = "2026-11-13T16:01:10+09:00,add,1,LKNE,300,1400,,,1,,a.tak|32663605,\r\n2026-11-13T16:04:40+09:00,add,4,LASI;RASI,3200,3700,,,1,,a.tak|32663605,\r\n";
    let p = parse(&(header_line() + old));
    let names: Vec<Vec<String>> = p.events.iter().map(|e| e.markers.clone()).collect();
    assert_eq!(names, vec![vec!["LKNE".to_owned()], vec!["LASI".to_owned(), "RASI".to_owned()]]);
    assert_eq!(p.events.iter().map(encode).collect::<String>(), old, "and write back the same");
}

#[test]
fn events_fold_into_the_live_comments() {
    let mut edit = ev(Kind::Edit, 1, &["RKNE"], 10, 20);
    edit.text = "fixed".into();
    let events = [ev(Kind::Add, 1, &["LKNE"], 1, 5), ev(Kind::Add, 2, &["M"], 7, 7), edit, ev(Kind::Delete, 2, &[], 0, 0), ev(Kind::Edit, 9, &["X"], 1, 1)];
    let c = Comments::from_events(&events);
    assert_eq!(c.len(), 1);
    assert_eq!(c.list()[0], Comment { id: 1, markers: vec!["RKNE".into()], start: 10, end: 20, comment_type: String::new(), type_meaning: None, text: "fixed".into() });
    assert_eq!(c.next_id(), 10, "largest id seen + 1, the edit of a missing id counts too");
    // Ids are never used twice: after deleting the newest one the next id is still higher.
    let mut c = Comments::from_events(&[ev(Kind::Add, 1, &["A"], 0, 0), ev(Kind::Add, 2, &["B"], 0, 0)]);
    c.apply(&ev(Kind::Delete, 2, &["B"], 0, 0));
    assert_eq!((c.len(), c.next_id()), (1, 3));
    c.apply(&ev(Kind::Delete, 1, &["A"], 0, 0));
    assert_eq!((c.len(), c.next_id()), (0, 3));
    // A deleted comment stays deleted (a later edit of it changes nothing).
    c.apply(&ev(Kind::Edit, 1, &["A"], 4, 4));
    assert!(c.is_empty());
    // A new operation targets only one entry, even in a legacy collision.
    let mut c = Comments::from_events(&[ev(Kind::Add, 4, &["A"], 0, 0), ev(Kind::Add, 4, &["B"], 1, 1)]);
    assert_eq!(c.len(), 2);
    let r = c.revision();
    let mut delete = ev(Kind::Delete, 4, &[], 0, 0);
    delete.operation = Some("new-operation".into());
    c.apply(&delete);
    assert_eq!(c.len(), 1);
    assert_eq!(c.list()[0].markers, vec!["B"]);
    assert!(c.revision() > r, "every change moves the revision");
    let legacy = Comments::from_events(&[ev(Kind::Add, 4, &["A"], 0, 0), ev(Kind::Add, 4, &["B"], 1, 1), ev(Kind::Delete, 4, &[], 0, 0)]);
    assert!(legacy.is_empty(), "old histories retain their original replay behavior");
    // Frames written in the wrong order are put in order.
    let p = parse(&encode(&ev(Kind::Add, 1, &["A"], 9, 3)));
    assert_eq!((p.events[0].start, p.events[0].end), (3, 9));
}

#[test]
fn a_deleted_comment_restored_with_its_id_comes_back_in_its_place_and_ids_are_not_reused() {
    // add 1, add 2, add 3, then undo / redo of 2: delete → add (same id) → delete → add.
    let two = ev(Kind::Add, 2, &["B"], 4, 9);
    let mut events = vec![ev(Kind::Add, 1, &["A"], 0, 1), two.clone(), ev(Kind::Add, 3, &["C"], 5, 5)];
    let ids = |c: &Comments| c.list().iter().map(|c| c.id).collect::<Vec<_>>();
    let mut c = Comments::from_events(&events);
    for (kind, want) in [(Kind::Delete, vec![1, 3]), (Kind::Add, vec![1, 2, 3]), (Kind::Delete, vec![1, 3]), (Kind::Add, vec![1, 2, 3])] {
        let e = Event { kind, ..two.clone() };
        c.apply(&e);
        events.push(e);
        assert_eq!(ids(&c), want, "after {kind:?}");
        assert_eq!(c.next_id(), 4, "a restored id is the same comment, not a reuse: next is still largest + 1");
        assert_eq!(Comments::from_events(&events).list(), c.list(), "folding the whole log gives the same list");
    }
    assert_eq!(c.get(2), Some(&Comment { id: 2, markers: vec!["B".into()], start: 4, end: 9, comment_type: String::new(), type_meaning: None, text: String::new() }), "same fields");
    // Undo of the newest add then redo: back on top.
    c.apply(&ev(Kind::Delete, 3, &["C"], 5, 5));
    c.apply(&ev(Kind::Add, 3, &["C"], 5, 5));
    assert_eq!((ids(&c), c.next_id()), (vec![1, 2, 3], 4));
    // `Event::of` writes a comment's fields as they are.
    let e = Event::of(Kind::Delete, c.get(2).unwrap(), "t".into(), "a.tak|7".into());
    assert!(e.operation.is_some());
    assert_eq!(parse(&encode(&e)).events, vec![e]);
    // A file whose ids are out of order (hand edit) folds into id order.
    let c = Comments::from_events(&[ev(Kind::Add, 5, &["A"], 0, 0), ev(Kind::Add, 3, &["B"], 0, 0), ev(Kind::Add, 3, &["C"], 1, 1)]);
    assert_eq!(c.list().iter().map(|c| (c.id, c.markers[0].as_str())).collect::<Vec<_>>(), vec![(3, "B"), (3, "C"), (5, "A")]);
}

#[test]
fn a_cut_off_last_line_and_bad_middle_lines_are_skipped_extra_columns_are_ignored() {
    let good = |id| encode(&ev(Kind::Add, id, &["M"], 1, 2));
    // Cut in the middle of the last line: no line break at the end.
    let full = header_line() + &good(1) + &good(2);
    let cut = &full[..full.len() - 10];
    let p = parse(cut);
    assert_eq!((p.events.len(), p.skipped, p.cut), (1, 0, true));
    // Cut inside a quoted field of the last line.
    let mut q = ev(Kind::Add, 3, &["M"], 1, 2);
    q.text = "a, b".into();
    let line = encode(&q);
    let p = parse(&(header_line() + &good(1) + &line[..line.find("a, b").unwrap() + 2]));
    assert_eq!((p.events.len(), p.cut), (1, true));
    // Bad lines in the middle: too few columns, unknown kind, bad id, bad frames, blank line.
    let text = header_line()
        + &good(1)
        + "2026-11-13T14:05:09+09:00,add,2,M,1\r\n"
        + "2026-11-13T14:05:09+09:00,remove,3,M,1,2,,,1,,a.tak|1,\r\n"
        + "2026-11-13T14:05:09+09:00,add,x,M,1,2,,,1,,a.tak|1,\r\n"
        + "2026-11-13T14:05:09+09:00,add,4,M,one,2,,,1,,a.tak|1,\r\n"
        + "\r\n"
        + &good(5);
    let p = parse(&text);
    assert_eq!(p.events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 5]);
    assert_eq!((p.skipped, p.cut), (4, false));
    // A delete needs only its id.
    let p = parse("t,delete,5,,,,,,,,,\n");
    assert_eq!((p.events.len(), p.events[0].kind, p.events[0].id), (1, Kind::Delete, 5));
    // Extra columns after the known ones (a later version) are ignored; bare \n works.
    let p = parse(&format!("{},extra_1,extra_2\n2026-11-13T14:05:09+09:00,add,6,M,3,4,,,1,,a.tak|1,,more,\"x,y\"\n", COLUMNS.join(",")));
    assert_eq!((p.events.len(), p.events[0].id, p.events[0].end, p.skipped), (1, 6, 4, 0));
    // The BOM of a new file is not part of the first column name.
    let p = parse(&format!("\u{feff}{}{}", header_line(), good(8)));
    assert_eq!((p.events.len(), p.skipped), (1, 0));
}

#[test]
fn the_comment_file_sits_next_to_the_take_and_is_never_a_take() {
    let p = |s: &str| path_for(Path::new(s));
    assert_eq!(p("a.tak"), PathBuf::from("a.comments.csv"));
    assert_eq!(p(r"C:\data\x\A.TAK"), PathBuf::from(r"C:\data\x\A.comments.csv"), "upper-case .TAK");
    assert_eq!(p("/d/000000_S01 perturb 20_001.tak"), PathBuf::from("/d/000000_S01 perturb 20_001.comments.csv"));
    assert_eq!(p("/d/a.b.tak"), PathBuf::from("/d/a.b.comments.csv"), "only the last extension goes");
    assert_eq!(p("/d/a.tak.tak"), PathBuf::from("/d/a.tak.comments.csv"));
    assert_eq!(p("/d/noext"), PathBuf::from("/d/noext.comments.csv"));
    assert_eq!(p("/d/한글.tak"), PathBuf::from("/d/한글.comments.csv"));
    for s in ["a.tak", "A.TAK", ".tak", "x.tak.tak"] {
        assert!(!crate::tak::is_take_path(&p(s)), "{s}");
    }
    // A .tak target is refused, also by `append`, which then creates nothing.
    let _dir_guard = temp_dir("refuse");
    let dir = _dir_guard.to_path_buf();
    let tak = dir.join("x.TAK");
    assert!(check_target(&tak).is_err());
    assert!(append(&tak, &[ev(Kind::Add, 1, &["M"], 0, 0)]).is_err());
    assert!(!tak.exists());
    assert!(check_target(&dir.join("x.comments.csv")).is_ok(), "outside any repository");
    let native_take = if cfg!(windows) { Path::new(r"C:\d\a.tak") } else { Path::new("/d/a.tak") };
    assert_eq!(file_label(native_take, 33_121_234), "a.tak|33121234");
}

#[test]
fn nothing_is_written_inside_the_repository_input_folder() {
    // A fake repository: AGENTS.md at its root and in its `apps` folder.
    let _root_guard = temp_dir("repo");
    let root = _root_guard.to_path_buf();
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::create_dir_all(root.join("input").join("raw")).unwrap();
    std::fs::create_dir_all(root.join("experiments").join("x")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    let inside = path_for(&root.join("input").join("raw").join("a.tak"));
    let err = check_target(&inside).unwrap_err();
    assert!(err.contains("input/"), "{err}");
    assert!(append(&inside, &[ev(Kind::Add, 1, &["M"], 0, 0)]).is_err());
    assert!(!inside.exists(), "no file was made");
    // Other folders of the repository are fine; so is a folder that only looks like input.
    assert!(check_target(&path_for(&root.join("experiments").join("x").join("a.tak"))).is_ok());
    assert!(!crate::tak::in_repo_input(&root.join("inputs").join("a.csv"), &root));
    assert!(crate::tak::in_repo_input(&root.join("INPUT"), &root), "any case (Windows)");
}

#[test]
fn appending_keeps_earlier_bytes_and_reading_back_gives_the_same_comments() {
    let _dir_guard = temp_dir("append");
    let dir = _dir_guard.to_path_buf();
    let csv = path_for(&dir.join("a.tak"));
    assert!(read(&csv).unwrap().is_none(), "no file yet");
    let events = [ev(Kind::Add, 1, &["LKNE", "RKNE"], 10, 20), ev(Kind::Add, 2, &["M"], 5, 5), ev(Kind::Delete, 1, &["LKNE", "RKNE"], 10, 20)];
    append(&csv, &events[..1]).unwrap();
    let first = std::fs::read(&csv).unwrap();
    assert!(first.starts_with("\u{feff}time,kind,".as_bytes()), "a new file starts with the BOM and the header");
    for e in &events[1..] {
        append(&csv, std::slice::from_ref(e)).unwrap();
    }
    let all = std::fs::read(&csv).unwrap();
    assert_eq!(&all[..first.len()], &first[..], "earlier bytes are never rewritten");
    let p = read(&csv).unwrap().unwrap();
    assert_eq!(p.events, events.to_vec());
    assert_eq!(p.comments(), Comments::from_events(&events));
    assert_eq!(p.comments().list().iter().map(|c| c.id).collect::<Vec<_>>(), vec![2]);
    // After a crash cut the last line (here inside a quote), the next line stands alone.
    let mut q = ev(Kind::Add, 3, &["M"], 1, 2);
    q.text = "a, b".into();
    let line = encode(&q);
    let mut f = OpenOptions::new().append(true).open(&csv).unwrap();
    f.write_all(line[..line.find("a, b").unwrap() + 2].as_bytes()).unwrap();
    drop(f);
    let before = std::fs::read(&csv).unwrap();
    append(&csv, &[ev(Kind::Add, 4, &["N"], 7, 8)]).unwrap();
    let after = std::fs::read(&csv).unwrap();
    assert_eq!(&after[..before.len()], &before[..]);
    let p = read(&csv).unwrap().unwrap();
    assert_eq!(p.events.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2, 1, 4], "the cut line is skipped, the new one is read");
    assert_eq!((p.skipped, p.cut), (1, false));
}

#[test]
fn the_writer_thread_appends_in_order_and_reports_failures() {
    let _dir_guard = temp_dir("writer");
    let dir = _dir_guard.to_path_buf();
    let csv = path_for(&dir.join("a.tak"));
    let w = Writer::spawn(Box::new(|| {}));
    for id in 1..=5 {
        assert!(w.send(7, csv.clone(), ev(Kind::Add, id, &["M"], id as i64, id as i64)));
    }
    // A folder that does not exist: that write fails, the others still go.
    let bad = dir.join("missing").join("b.comments.csv");
    assert!(w.send(8, bad.clone(), ev(Kind::Add, 1, &["M"], 0, 0)));
    let mut done = Vec::new();
    let until = Instant::now() + Duration::from_secs(10);
    while done.len() < 6 && Instant::now() < until {
        done.extend(w.poll());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(done.len(), 6);
    assert!(done[..5].iter().all(|d| d.tag == 7 && d.result.is_ok() && d.path == csv));
    assert!(done[5].tag == 8 && done[5].result.is_err() && done[5].path == bad);
    let ids: Vec<u64> = read(&csv).unwrap().unwrap().events.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5], "in the order sent");
    drop(w);
}

#[test]
fn writer_batch_add_delete_and_retry_keep_tokens_and_complete_each_event() {
    let _dir_guard = temp_dir("batch_retry");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = wakes.clone();
    let writer = Writer::spawn(Box::new(move || { count.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }));
    let adds: Vec<_> = (1..=3).map(|id| ev(Kind::Add, id, &["M"], id as i64, id as i64)).collect();
    assert!(writer.send_batch(7, path.clone(), adds));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 3);
    assert!(done.iter().all(|d| d.tag == 7 && d.path == path && d.result.is_ok() && d.conflict.is_none() && !d.cancelled));
    let adds: Vec<_> = done.into_iter().map(|d| d.event).collect();
    assert_eq!(adds.iter().map(|e| e.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(adds.iter().all(|e| e.operation.is_some()));
    let tokens: std::collections::HashSet<_> = adds.iter().map(|e| e.operation.clone().unwrap()).collect();
    assert_eq!(tokens.len(), 3);
    assert_eq!(crate::takm::read_comments(&path).unwrap().events, adds);
    let before_retry = std::fs::read(&path).unwrap();
    assert!(writer.send_batch(7, path.clone(), adds.clone()));
    writer.drain().unwrap();
    assert_eq!(writer.poll().into_iter().map(|d| { assert!(d.result.is_ok()); d.event }).collect::<Vec<_>>(), adds);
    assert_eq!(std::fs::read(&path).unwrap(), before_retry, "retry of completed tokens is a byte-exact no-op");

    let live = crate::takm::read_comments(&path).unwrap().comments();
    let deletes: Vec<_> = live.list().iter().map(|c| {
        let mut event = Event::of(Kind::Delete, c, "t".into(), "a.takm".into());
        event.expected = Some(c.clone());
        event
    }).collect();
    assert!(writer.send_batch(7, path.clone(), deletes.clone()));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), deletes.len());
    assert!(done.iter().all(|d| d.result.is_ok()));
    assert_eq!(done.into_iter().map(|d| d.event).collect::<Vec<_>>(), deletes);
    assert!(crate::takm::read_comments(&path).unwrap().comments().is_empty());
    let before_retry = std::fs::read(&path).unwrap();
    assert!(writer.send_batch(7, path.clone(), deletes));
    writer.drain().unwrap();
    assert_eq!(writer.poll().len(), 3);
    assert_eq!(std::fs::read(&path).unwrap(), before_retry, "completed deletes skip even though their expected rows no longer exist");
    assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 4, "one repaint per logical batch");
    drop(writer);
}

#[test]
fn writer_batch_preflights_late_conflicts_without_writing_a_prefix() {
    let _dir_guard = temp_dir("batch_conflict");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    crate::takm::append_events(&path, &[ev(Kind::Add, 1, &["A"], 0, 1), ev(Kind::Add, 2, &["B"], 2, 3)]).unwrap();
    let base = crate::takm::read_comments(&path).unwrap().comments();
    let mut latest = base.get(2).unwrap().clone();
    latest.text = "changed elsewhere".into();
    crate::takm::append_events(&path, &[Event::of(Kind::Edit, &latest, "t".into(), "a".into())]).unwrap();
    let deletes: Vec<_> = base.list().iter().map(|c| {
        let mut event = Event::of(Kind::Delete, c, "t".into(), "a".into());
        event.expected = Some(c.clone());
        event
    }).collect();
    let before = std::fs::read(&path).unwrap();
    let writer = Writer::spawn(Box::new(|| {}));
    assert!(writer.send_batch(9, path.clone(), deletes.clone()));
    writer.drain().unwrap(); // A conflict does not poison the save barrier.
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    for (d, event) in done.iter().zip(&deletes) {
        assert_eq!(d.event, *event);
        assert_eq!((d.tag, &d.path, d.cancelled), (9, &path, false));
        assert!(d.result.is_err());
        let conflict = d.conflict.as_ref().unwrap();
        assert_eq!(conflict.id, 2, "all completions identify the actual conflicting row");
        assert_eq!(conflict.latest.as_ref(), Some(&latest));
        let snapshot = d.batch_latest.as_ref().unwrap();
        assert_eq!(snapshot.get(1), base.get(1));
        assert_eq!(snapshot.get(2), Some(&latest));
    }
    assert!(std::sync::Arc::ptr_eq(done[0].batch_latest.as_ref().unwrap(), done[1].batch_latest.as_ref().unwrap()), "one shared snapshot per batch");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the valid first delete must not reach disk");
    let live = crate::takm::read_comments(&path).unwrap().comments();
    assert_eq!(live.get(1), base.get(1));
    assert_eq!(live.get(2), Some(&latest));
    assert!(writer.send(9, path.clone(), ev(Kind::Add, 3, &["C"], 4, 5)));
    writer.drain().unwrap();
    assert!(writer.poll().iter().all(|d| d.result.is_ok()), "conflict leaves the path available");
    drop(writer);
}

#[test]
fn writer_batch_conflict_returns_persisted_state_instead_of_an_unwritten_prefix() {
    let _dir_guard = temp_dir("batch_staged_conflict");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    crate::takm::append_events(&path, &[ev(Kind::Add, 1, &["A"], 0, 1)]).unwrap();
    let base = crate::takm::read_comments(&path).unwrap().comments().get(1).unwrap().clone();
    let mut changed = base.clone();
    changed.text = "not persisted".into();
    let mut first = Event::of(Kind::Edit, &changed, "t".into(), "a".into());
    first.expected = Some(base.clone());
    let mut stale = Event::of(Kind::Delete, &base, "t".into(), "a".into());
    stale.expected = Some(base.clone());
    let before = std::fs::read(&path).unwrap();
    let writer = Writer::spawn(Box::new(|| {}));
    assert!(writer.send_batch(2, path.clone(), vec![first, stale]));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.result.is_err() && d.conflict.as_ref().is_some_and(|c| c.id == 1 && c.latest.as_ref() == Some(&base))));
    assert!(done.iter().all(|d| d.batch_latest.as_ref().unwrap().get(1) == Some(&base)));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(writer);
}

#[test]
fn writer_batch_replays_a_completed_prefix_and_repairs_a_partial_last_line() {
    let _dir_guard = temp_dir("batch_partial");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let events: Vec<_> = (1..=3).map(|id| {
        let mut event = ev(Kind::Add, id, &["M"], 1, 2);
        event.operation = Some(format!("batch-operation-{id}"));
        event.text = "a, b".into();
        event
    }).collect();
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(encode(&events[0]).as_bytes()).unwrap();
    let partial = encode(&events[1]);
    file.write_all(&partial.as_bytes()[..partial.find("a, b").unwrap() + 2]).unwrap();
    drop(file);
    let writer = Writer::spawn(Box::new(|| {}));
    assert!(writer.send_batch(5, path.clone(), events.clone()));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 3);
    assert!(done.iter().all(|d| d.result.is_ok()));
    let parsed = crate::takm::read_comments(&path).unwrap();
    assert_eq!(parsed.events, events);
    assert_eq!((parsed.skipped, parsed.cut), (0, false));
    assert_eq!(parsed.comments().len(), 3);
    drop(writer);
}

#[test]
fn writer_batch_retry_conflict_snapshot_includes_an_already_persisted_delete() {
    let _dir_guard = temp_dir("batch_partial_conflict");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    crate::takm::append_events(&path, &[ev(Kind::Add, 1, &["A"], 0, 1), ev(Kind::Add, 2, &["B"], 2, 3)]).unwrap();
    let base = crate::takm::read_comments(&path).unwrap().comments();
    let deletes: Vec<_> = base.list().iter().map(|c| {
        let mut event = Event::of(Kind::Delete, c, "t".into(), "a".into());
        event.expected = Some(c.clone());
        event
    }).collect();
    // A previous I/O failure completed the first line; another window then edited row 2.
    crate::takm::append_events(&path, &deletes[..1]).unwrap();
    let mut latest = base.get(2).unwrap().clone();
    latest.text = "edited before retry".into();
    crate::takm::append_events(&path, &[Event::of(Kind::Edit, &latest, "t".into(), "a".into())]).unwrap();
    let before = std::fs::read(&path).unwrap();
    let writer = Writer::spawn(Box::new(|| {}));
    assert!(writer.send_batch(3, path.clone(), deletes.clone()));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    for (d, event) in done.iter().zip(&deletes) {
        assert_eq!(d.event, *event);
        assert!(d.result.is_err());
        let conflict = d.conflict.as_ref().unwrap();
        assert_eq!((conflict.id, conflict.latest.as_ref()), (2, Some(&latest)));
        let snapshot = d.batch_latest.as_ref().unwrap();
        assert!(snapshot.get(1).is_none(), "the first delete was persisted before this retry");
        assert_eq!(snapshot.get(2), Some(&latest));
    }
    assert_eq!(std::fs::read(&path).unwrap(), before, "retry conflict writes no additional bytes");
    drop(writer);
}

#[test]
fn writer_batch_failure_completes_all_events_and_holds_the_barrier_until_retry() {
    let _dir_guard = temp_dir("batch_failed");
    let dir = _dir_guard.to_path_buf();
    let folder = dir.join("missing");
    let path = folder.join("a.takm");
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let contents = std::fs::read(crate::takm::convert(&source, None).unwrap().out).unwrap();
    let writer = Writer::spawn(Box::new(|| {}));
    let events = vec![ev(Kind::Add, 1, &["A"], 0, 1), ev(Kind::Add, 2, &["B"], 2, 3)];
    assert!(writer.send_batch(4, path.clone(), events));
    assert!(writer.drain().is_err());
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.tag == 4 && d.path == path && d.result.is_err() && d.conflict.is_none() && !d.cancelled));
    assert_eq!(done[0].result, done[1].result);
    let events: Vec<_> = done.into_iter().map(|d| d.event).collect();
    assert!(events.iter().all(|event| event.operation.is_some()), "failed events retain their retry tokens");
    assert!(!path.exists());
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&path, contents).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(writer.send_batch(4, path.clone(), events.clone()));
    assert!(writer.drain().is_err(), "a repaired target alone cannot clear the failed path");
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.result.is_err()));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(writer.retry(path.clone()));
    assert!(writer.send_batch(4, path.clone(), events.clone()));
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.result.is_ok()));
    assert_eq!(crate::takm::read_comments(&path).unwrap().events, events);
    drop(writer);
}

/// A Comment that cannot be written holds back the save of its own file and of no other.
#[test]
fn a_failed_comment_holds_only_the_save_of_its_own_file() {
    let dir = temp_dir("barrier_files");
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let good = crate::takm::convert(&source, None).unwrap().out;
    // The folder of the first file is a file for now: the disk cannot even say where it is.
    let folder = dir.join("folder");
    std::fs::write(&folder, b"").unwrap();
    let bad = folder.join("a.takm");
    let writer = Writer::spawn(Box::new(|| {}));
    let ask = |paths: &[&Path]| writer.barrier_for(paths.iter().map(|path| path.to_path_buf()).collect()).unwrap().recv().unwrap();
    let event = ev(Kind::Add, 1, &["A"], 0, 1);
    assert!(writer.send(1, bad.clone(), event.clone()));
    assert!(writer.send(2, good.clone(), event.clone()));
    assert_eq!(ask(&[&good]), Ok(()));
    assert_eq!(ask(&[]), Ok(()));
    let reason = ask(&[&bad]).unwrap_err();
    assert!(reason.contains("a.takm"), "{reason}");
    assert_eq!(ask(&[&good, &bad]), Err(reason.clone()));
    assert_eq!(writer.barrier().unwrap().recv().unwrap(), Err(reason.clone()), "without files every failure counts");
    // The disk answers again. The Comment is still missing, also under another spelling.
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(&good, &bad).unwrap();
    assert_eq!(ask(&[&bad]), Err(reason));
    assert!(writer.retry(bad.clone()));
    assert_eq!(ask(&[&bad]), Ok(()));
    assert_eq!(writer.barrier().unwrap().recv().unwrap(), Ok(()));
    assert_eq!(writer.poll().iter().map(|done| (done.tag, done.result.is_ok())).collect::<Vec<_>>(), [(1, false), (2, true)]);
}

#[test]
fn writer_batch_cancelled_behind_lock_reports_each_event_and_writes_nothing() {
    let _dir_guard = temp_dir("batch_cancelled");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("a.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let before = std::fs::read(&path).unwrap();
    let writer = Writer::spawn(Box::new(|| {}));
    writer.drain().unwrap();
    let lock = crate::takm::lock_path(&path).unwrap();
    assert!(writer.send_batch(7, path.clone(), vec![ev(Kind::Add, 1, &["A"], 0, 1), ev(Kind::Add, 2, &["B"], 2, 3)]));
    writer.cancel_tag(7);
    drop(lock);
    writer.drain().unwrap();
    let done = writer.poll();
    assert_eq!(done.len(), 2);
    assert!(done.iter().all(|d| d.cancelled && d.result.is_err() && d.conflict.is_none()));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(writer);
}

#[test]
fn hard_link_comment_reservations_are_refused_at_command_write() {
    let dir = temp_dir("comment_links");
    let path = dir.join("one.takm");
    crate::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &crate::sample_tak::sample_tak(), "synthetic.tak", "").unwrap();
    let alias = dir.join("two.takm");
    std::fs::hard_link(&path, &alias).unwrap();
    let before = std::fs::read(&path).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let attempts = std::thread::scope(|scope| {
        let tasks = [&path, &alias].map(|file| {
            let start = &barrier;
            scope.spawn(move || {
                start.wait();
                let id = *reserve_takm_ids(file, 1).unwrap().start();
                let result = crate::comment_command::add(file,
                    br#"[{"markers":[],"start":0,"end":1,"text":"note"}]"#,
                    Default::default(), || unreachable!());
                (id, result.err().expect("a second name must prevent writing"))
            })
        });
        tasks.map(|task| task.join().unwrap())
    });
    println!("reserved IDs {} and {}, both writes refused", attempts[0].0, attempts[1].0);
    for (id, reason) in &attempts {
        assert!(*id > 0 && reason.contains("이름이 여러 개"), "{id}: {reason}");
    }
    assert_eq!(std::fs::read(&alias).unwrap(), before);
}

#[test]
fn two_writers_reserve_distinct_ids_and_edit_delete_one_comment() {
    let _dir_guard = temp_dir("unique_writers");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("input.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2).map(|n| {
        let path = path.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            let id = *reserve_takm_ids(&path, 8).unwrap().start();
            let writer = Writer::spawn(Box::new(|| {}));
            let mut add = ev(Kind::Add, id, &[if n == 0 { "A" } else { "B" }], 0, 2);
            assert!(writer.send(n, path.clone(), add.clone()));
            writer.drain().unwrap();
            if n == 0 {
                add.kind = Kind::Edit;
                add.text = "edited".into();
                assert!(writer.send(n, path, add));
                writer.drain().unwrap();
            }
            id
        })
    }).collect();
    let ids: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_ne!(ids[0], ids[1]);
    let before = crate::takm::read_comments(&path).unwrap().comments();
    assert_eq!(before.len(), 2);
    assert_eq!(before.get(ids[0]).unwrap().text, "edited");
    crate::takm::append_events(&path, &[ev(Kind::Delete, ids[0], &[], 0, 0)]).unwrap();
    let after = crate::takm::read_comments(&path).unwrap().comments();
    assert!(after.get(ids[0]).is_none());
    assert_eq!(after.get(ids[1]).unwrap().markers, vec!["B"]);
}

#[test]
fn comment_id_reservations_are_shared_between_processes() {
    if let Some(path) = std::env::var_os("TAK_4B_CHILD_COMMENT_PATH") {
        let path = PathBuf::from(path);
        let result = PathBuf::from(std::env::var_os("TAK_4B_CHILD_COMMENT_RESULT").unwrap());
        let id = *reserve_takm_ids(&path, 1).unwrap().start();
        let writer = Writer::spawn(Box::new(|| {}));
        assert!(writer.send(1, path, ev(Kind::Add, id, &["child"], 0, 0)));
        writer.drain().unwrap();
        std::fs::write(result, id.to_string()).unwrap();
        return;
    }
    let _dir_guard = temp_dir("unique_processes");
    let dir = _dir_guard.to_path_buf();
    let source = dir.join("input.tak");
    std::fs::write(&source, crate::sample_tak::sample_tak()).unwrap();
    let path = crate::takm::convert(&source, None).unwrap().out;
    let result = dir.join("child_id");
    let mut child = crate::test_support::ChildGuard(crate::test_support::child_test(
        module_path!(), "comment_id_reservations_are_shared_between_processes")
        .env("TAK_4B_CHILD_COMMENT_PATH", &path).env("TAK_4B_CHILD_COMMENT_RESULT", &result)
        .spawn().unwrap());
    let id = *reserve_takm_ids(&path, 1).unwrap().start();
    let writer = Writer::spawn(Box::new(|| {}));
    assert!(writer.send(0, path.clone(), ev(Kind::Add, id, &["parent"], 0, 0)));
    writer.drain().unwrap();
    child.assert_one_passed();
    let other: u64 = std::fs::read_to_string(result).unwrap().parse().unwrap();
    assert_ne!(id, other);
    let live = crate::takm::read_comments(&path).unwrap().comments();
    assert_eq!(live.len(), 2);
    assert_eq!(live.get(id).unwrap().markers, vec!["parent"]);
    assert_eq!(live.get(other).unwrap().markers, vec!["child"]);
}

#[test]
fn local_time_is_written_as_iso_8601_with_its_offset() {
    assert_eq!(iso_time([2026, 11, 13, 14, 5, 9], 540), "2026-11-13T14:05:09+09:00");
    assert_eq!(iso_time([2026, 1, 2, 3, 4, 5], -330), "2026-01-02T03:04:05-05:30");
    assert_eq!(iso_time([2026, 1, 2, 3, 4, 5], 0), "2026-01-02T03:04:05+00:00");
    for secs in [0, 951_782_400, 1_794_571_509, -86_400] {
        assert_eq!(unix_from_civil(civil_from_unix(secs)), secs);
    }
    assert_eq!(unix_from_civil([1970, 1, 1, 0, 0, 0]), 0);
    assert_eq!(unix_from_civil([2000, 3, 1, 0, 0, 0]), 951_868_800, "a known date");
    assert_eq!(civil_from_unix(unix_from_civil([2026, 11, 13, 5, 5, 9]) + 9 * 3600), [2026, 11, 13, 14, 5, 9]);
    assert_eq!(civil_from_unix(unix_from_civil([2026, 12, 31, 20, 0, 0]) + 9 * 3600), [2027, 1, 1, 5, 0, 0], "over the new year");
}

#[test]
fn each_type_none_and_an_unknown_value_round_trip_and_survive_edits_of_other_fields() {
    // Comment plan step 5: the type is the readable name in the existing `comment_type`
    // column; empty = none; a value the app does not know is kept as it is.
    let base = Comment { id: 3, markers: vec!["LKNE".into()], start: 10, end: 20, comment_type: String::new(), type_meaning: None, text: "n".into() };
    for t in TYPES.iter().copied().chain([
        "", "Jitter", "Jump", "Visual check", "Agree", "No problem", "Keep this only",
        "Needs visual check", "Marker swap", "Ghost, \"later\" type",
    ]) {
        let c = Comment { comment_type: t.into(), ..base.clone() };
        let add = Event::of(Kind::Add, &c, "t".into(), "a.tak|1".into());
        // Another field edited later: the type stays (an edit line is the whole comment).
        let moved = Comment { start: 12, text: "other".into(), ..c.clone() };
        let edit = Event::of(Kind::Edit, &moved, "t".into(), "a.tak|1".into());
        let text = header_line() + &encode(&add) + &encode(&edit);
        let p = parse(&text);
        assert_eq!((p.skipped, p.cut), (0, false), "{t:?}");
        assert_eq!(p.events[0], add, "{t:?}");
        let live = p.comments();
        assert_eq!(live.get(3).unwrap().comment_type, t, "kept through an edit of another field");
        assert_eq!(live.get(3), Some(&moved));
        assert_eq!(p.events.iter().map(encode).collect::<String>(), text[header_line().len()..], "written back the same");
    }
    // The known names as written (one plain cell each; the unknown one above is quoted).
    let c = Comment { comment_type: "Needs visual check".into(), ..base.clone() };
    let mut legacy_edit = Event::of(Kind::Edit, &c, "t".into(), "a.tak|1".into());
    legacy_edit.operation = None;
    assert_eq!(encode(&legacy_edit), "t,edit,3,LKNE,10,20,Needs visual check,n,1,,a.tak|1,\r\n");
    // Files from before step 5 (always an empty type) read as no type.
    let old = "2026-11-13T16:01:10+09:00,add,1,LKNE,300,1400,,,1,,a.tak|32663605,\r\n";
    let p = parse(&(header_line() + old));
    assert_eq!(p.comments().get(1).unwrap().comment_type, "");
}

#[test]
fn meaning_snapshot_preserves_the_old_csv_shape_and_utf8_text() {
    let mut c = Comment { id: 4, markers: vec![], start: 2, end: 9,
        comment_type: "Custom".into(), type_meaning: Some("좋아요, \"정상\" ~type_meaning=한 줄".into()), text: "Note".into() };
    for meaning in [c.type_meaning.clone(), Some(String::new()), None] {
        c.type_meaning = meaning;
        let e = Event::of(Kind::Add, &c, "t".into(), "a.takm|1".into());
        assert_eq!(records(&encode(&e))[0].0.len(), 13);
        let parsed = parse(&(header_line() + &encode(&e)));
        assert_eq!(parsed.comments().get(c.id), Some(&c));
    }
}
