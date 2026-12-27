use super::*;

fn previous() -> Value {
    json!({"markers":["LKNE","RKNE"],"start":0,"end":299,"type":"Range bad","text":"check"})
}

fn next() -> Value {
    json!({"markers":["RKNE"],"start":3,"end":7,"type":"Range OK","text":"정상"})
}

#[test]
fn remote_rows_use_local_guards_and_replay_full_events_without_local_take_paths() {
    let (_dir, path) = fixture("remote_comment_rows");
    let take = read_take_fast(&path, false).unwrap().take;
    let run = |flag: &str, tail: &str, rows: Value, save: bool| {
        let args = if flag == "--list-comments" {
            vec![flag.to_owned(), "--by".into(), "agent".into()]
        } else {
            vec![flag.to_owned(), "--from".into(), "rows.json".into()]
        };
        let source = remote::Snapshot {
            path: "X:\\server\\sample.takm", take: &take, tail: tail.as_bytes(),
            label: "sample.takm|500".into(), next_id: 18,
        };
        remote::plan(&args, source, save, &TypeList::default(), |from| {
            assert_eq!(from, "rows.json");
            Ok(serde_json::to_vec(&rows).unwrap())
        }, || TIME.into())
    };
    let rows = json!([previous(),previous()]);
    let (preview, events) = run("--add-comments", "", rows.clone(), false).unwrap();
    assert!(events.is_empty());
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["added"][0]["id"], Value::Null);
    assert_eq!(preview["skipped_existing"][0]["row"], 2);
    let (receipt, events) = run("--add-comments", "", rows.clone(), true).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(receipt["added"][0]["id"], 18);
    let mut tail = comments::encode(&events[0]);
    let edit = json!([{"id":18,"expected":previous(),"replacement":next()}]);
    assert!(run("--edit-comments", &tail, edit.clone(), false).unwrap().1.is_empty());
    let (_, events) = run("--edit-comments", &tail, edit.clone(), true).unwrap();
    tail.push_str(&comments::encode(&events[0]));
    assert!(run("--edit-comments", &tail, edit, true).is_err());
    let (list, _) = run("--list-comments", &tail, Value::Null, false).unwrap();
    let comment = &list["comments"][0];
    assert_eq!(comment["by"], "agent");
    assert_eq!(comment["time"], TIME);
    assert_eq!(comment["type_meaning"], "this frame range is normal");
    for key in ["markers", "start", "end", "text", "type"] {
        assert_eq!(comment[key], next()[key]);
    }
    let delete = json!([{"id":18,"expected":next()}]);
    assert!(run("--delete-comments", &format!("{tail}cut"), delete.clone(), true).is_err());
    let (deleted, events) = run("--delete-comments", &tail, delete, true).unwrap();
    assert_eq!(deleted["live_total"], 0);
    tail.push_str(&comments::encode(&events[0]));
    assert_eq!(run("--add-comments", &tail, rows, true).unwrap().1[0].id, 19);
}

#[test]
fn remote_tak_add_checks_live_import_before_assigning_ids() {
    let (_dir, path) = fixture("remote_tak_import");
    let take = read_take_fast(&path, false).unwrap().take;
    // The helper sends the exact completed CSV records it will import at conversion.
    // Only ID 4 remains live. ID 9 still reserves its number after deletion.
    let imported = comments::header_line() + concat!(
        "t,add,4,RKNE,3,7,Range OK,old,1,,walk.tak,,\r\n",
        "t,edit,4,RKNE;LKNE,0,299,Range bad,check,1,,walk.tak,,\r\n",
        "t,add,9,RKNE,3,7,Range OK,정상,1,,walk.tak,,\r\n",
        "t,delete,9,RKNE,3,7,Range OK,정상,1,,walk.tak,,\r\n",
    );
    let run = |rows: Value, save: bool, allow: bool| {
        let mut args = ["--add-comments", "--from", "rows.json"].map(str::to_owned).to_vec();
        if allow { args.push("--allow-duplicates".into()); }
        let source = remote::Snapshot {
            path: "/server/walk.tak", take: &take, tail: imported.as_bytes(),
            label: "walk.tak|500".into(), next_id: 10,
        };
        remote::plan(&args, source, save, &TypeList::default(),
            |_| Ok(serde_json::to_vec(&rows).unwrap()), || TIME.into()).unwrap()
    };
    for save in [false, true] {
        let (result, events) = run(json!([previous()]), save, false);
        assert!(events.is_empty());
        assert_eq!(result["added"], json!([]));
        assert_eq!(result["live_total"], 1);
        assert_eq!(result["skipped_existing"][0]["id"], 4);
        assert_eq!(result["skipped_existing"][0]["number"], 1);
        assert_eq!(result["dry_run"], !save);
    }
    let (mixed, events) = run(json!([previous(), next()]), true, false);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, 10);
    assert_eq!(mixed["added"][0]["number"], 2);
    assert_eq!(mixed["live_total"], 2);
    let combined = comments::parse(&(imported.clone() + &comments::encode(&events[0]))).comments();
    assert_eq!(combined.len(), 2);
    assert_eq!(combined.get(10).unwrap().text, "정상");
    let (allowed, events) = run(json!([previous()]), true, true);
    assert_eq!(events.len(), 1);
    assert_eq!(allowed["skipped_existing"], json!([]));
}

#[test]
fn remote_comments_reject_batch_and_local_targets_before_connecting() {
    for words in [
        "--list-comments extra.takm", "--list-comments --json local.json",
        "--list-comments --dir local", "--edit-comments --from rows.json --allow-duplicates",
        "--add-comments local.takm --from rows.json", "--delete-comments --from rows.json --envelope",
    ] {
        let args: Vec<_> = words.split_whitespace().map(str::to_owned).collect();
        assert!(remote::validate(&args).is_err(), "{words}");
    }
}

fn change_rows(dir: &Path, rows: Value, kind: Kind, dry_run: bool) -> (Value, bool) {
    let (items, failed) = change::run(
        read_input(&serde_json::to_vec(&rows).unwrap(), "파일별 객체").unwrap(),
        |path| dir.join(path),
        kind,
        dry_run,
        || {
            assert!(!dry_run);
            TIME.into()
        },
        &TypeList::default(),
    );
    (serde_json::to_value(items).unwrap(), failed)
}

#[test]
fn edit_delete_preserve_journal_prefix_id_reservations_and_receipt() {
    let (dir, a) = fixture("guarded_comments");
    add_default(&a, ROW).unwrap();
    let (_, ledger) = coordination_files(&a);
    let reserved = comments::reserve_takm_ids(&a, 1024).unwrap();
    let ids = fs::read(&ledger).unwrap();
    let original = fs::read(&a).unwrap();
    let edit = json!({"a.takm":[{"id":1,"expected":previous(),"replacement":next()}]});
    let (preview, failed) = change_rows(&dir, edit.clone(), Kind::Edit, true);
    assert!(!failed);
    assert_eq!(preview[0]["dry_run"], true);
    assert_eq!(fs::read(&a).unwrap(), original);
    let (edited, failed) = change_rows(&dir, edit, Kind::Edit, false);
    assert!(!failed);
    assert_eq!(edited[0]["changes"], json!([{"id":1,"old":previous(),"new":next()}]));
    assert_eq!(edited[0]["schema"], 1);
    let stored = fs::read(&a).unwrap();
    assert!(stored.starts_with(&original));
    let live = list(&a).unwrap();
    assert_eq!(live.comments[0].by, "agent");
    assert_eq!(live.comments[0].id, 1);
    assert_eq!(live.comments[0].type_meaning.as_deref(), Some("this frame range is normal"));
    let delete = json!({"a.takm":[{"id":1,"expected":next()}]});
    let (deleted, failed) = change_rows(&dir, delete, Kind::Delete, false);
    assert!(!failed);
    assert_eq!(deleted[0]["changes"], json!([{"id":1,"old":next(),"new":null}]));
    assert_eq!(deleted[0]["live_total"], 0);
    assert!(fs::read(&a).unwrap().starts_with(&stored));
    assert!(list(&a).unwrap().comments.is_empty());
    let events = takm::read_comments(&a).unwrap().events;
    assert_eq!(events[1].kind, Kind::Edit);
    assert_eq!(events[2].kind, Kind::Delete);
    assert!(events.iter().all(|event| comments::writer_of(event) == "agent"));
    assert_eq!(fs::read(ledger).unwrap(), ids);
    assert!(add_default(&a, ROW).unwrap().added[0].id.unwrap() > *reserved.end());
}

#[test]
fn stale_or_invalid_last_row_abandons_every_file_before_append() {
    let (dir, a) = fixture("guarded_batch");
    add_default(&a, ROW).unwrap();
    add_default(&a, &serde_json::to_vec(&[next()]).unwrap()).unwrap();
    let b = dir.join("b.takm");
    fs::copy(&a, &b).unwrap();
    let original = fs::read(&a).unwrap();
    let first = json!({"id":1,"expected":previous()});
    let second = json!({"id":2,"expected":next()});
    for key in ["markers", "start", "end", "type", "text"] {
        let mut stale = second.clone();
        stale["expected"][key] = previous()[key].clone();
        let rows = json!({"a.takm":[first,second],"b.takm":[first,stale]});
        let (items, failed) = change_rows(&dir, rows, Kind::Delete, false);
        assert!(failed);
        assert_eq!(items[0]["status"], "not_written");
        assert!(items[1]["error"].as_str().unwrap().contains("2번째 행"));
    }
    for bad in [
        first.clone(),
        json!({"id":3,"expected":next()}),
        json!({"id":2,"expected":{"text":"정상"}}),
        json!({"id":2,"expected":next(),"replacement":previous()}),
    ] {
        let rows = json!({"a.takm":[first],"b.takm":[first,bad]});
        assert!(change_rows(&dir, rows, Kind::Delete, false).1);
    }
    for (key, value) in [("markers", json!(["BAD"])), ("end", json!(300)), ("type", json!("bad type"))] {
        let mut invalid = next();
        invalid[key] = value;
        let rows = json!({"a.takm":[{"id":1,"expected":previous(),"replacement":invalid}]});
        assert!(change_rows(&dir, rows, Kind::Edit, false).1);
    }
    assert_eq!(fs::read(&a).unwrap(), original);
    assert_eq!(fs::read(&b).unwrap(), original);
    let valid = json!({"a.takm":[first,second],"b.takm":[first,second]});
    assert!(!change_rows(&dir, valid, Kind::Delete, false).1);
    for path in [a, b] {
        assert!(list(&path).unwrap().comments.is_empty());
    }
}

#[test]
fn unavailable_second_file_restores_earlier_delete_through_the_journal() {
    let (dir, a) = fixture("guarded_rollback");
    add_default(&a, ROW).unwrap();
    let b = dir.join("b.takm");
    fs::copy(&a, &b).unwrap();
    let original = fs::read(&a).unwrap();
    let row = json!({"id":1,"expected":previous()});
    let rows = json!({"a.takm":[row],"b.takm":[row]});
    let (items, failed) = change::run(
        read_input(&serde_json::to_vec(&rows).unwrap(), "파일별 객체").unwrap(),
        |path| dir.join(path),
        Kind::Delete,
        false,
        || {
            fs::rename(&b, dir.join("offline.takm")).unwrap();
            TIME.into()
        },
        &TypeList::default(),
    );
    assert!(failed);
    let report = serde_json::to_value(items).unwrap();
    assert_eq!(report[0]["status"], "restored");
    assert_eq!(report[0]["changes"][0]["old"], previous());
    assert!(fs::read(&a).unwrap().starts_with(&original));
    assert_eq!(takm::read_comments(&a).unwrap().events.len(), 3);
    assert_eq!(serde_json::to_value(&list(&a).unwrap().comments[0].content).unwrap(), previous());
}

#[test]
fn cli_refuses_ambiguous_id_and_add_only_flags() {
    let (dir, a) = fixture("guarded_ambiguous");
    add_default(&a, ROW).unwrap();
    let c = takm::read_comments(&a).unwrap().comments().get(1).cloned().unwrap();
    takm::append_events(&a, &[Event::of(Kind::Add, &c, TIME.into(), "a.takm".into())]).unwrap();
    let original = fs::read(&a).unwrap();
    let rows = json!([{"id":1,"expected":previous()}]);
    fs::write(dir.join("rows.json"), serde_json::to_vec(&rows).unwrap()).unwrap();
    let mut args = ["--delete-comments","a.takm","--from","rows.json"].map(String::from).to_vec();
    assert_eq!(run(&args, |p| dir.join(p), || unreachable!()), 1);
    args.push("--allow-duplicates".into());
    assert_eq!(run(&args, |p| dir.join(p), || unreachable!()), 2);
    assert_eq!(fs::read(&a).unwrap(), original);
}

#[test]
fn d5_capacity_includes_recovery_before_first_write() {
    let (dir, a) = fixture("review_d5_limit");
    let raw = fs::read(&a).unwrap();
    let mut rows = json!({});
    for (name, mib) in [("a.takm",22),("b.takm",33)] {
        let p = dir.join(name);
        takm::write_v2_from_v1(&mut fs::File::create(&p).unwrap(), &raw).unwrap();
        let mut r = previous();
        r["text"] = Value::String("x".repeat(mib << 20));
        add_default(&p, &serde_json::to_vec(&[&r]).unwrap()).unwrap();
        rows[name] = json!([{"id":1,"expected":r}]);
    }
    let original = fs::metadata(&a).unwrap().len();
    let (items, failed) = change_rows(&dir, rows, Kind::Delete, false);
    assert!(failed);
    assert_eq!(items[0]["status"], "not_written");
    assert_eq!(fs::metadata(&a).unwrap().len(), original);
    assert_eq!(list(&dir.join("b.takm")).unwrap().comments.len(), 1);
}

#[test]
fn d5_restores_author_and_time() {
    let (dir, a) = fixture("review_d5_link");
    let c: Row = serde_json::from_value(previous()).unwrap();
    let event = Event::of(Kind::Add, &c.into_comment(1, &TypeList::default()), TIME.into(), "a.takm".into());
    takm::append_events(&a, &[event]).unwrap();
    assert_eq!(list(&a).unwrap().comments[0].by, "viewer");
    let b = dir.join("b.takm");
    fs::copy(&a, &b).unwrap();
    let row = json!({"id":1,"expected":previous()});
    let rows = json!({"a.takm":[row],"b.takm":[row]});
    let (items, failed) = change::run(
        read_input(&serde_json::to_vec(&rows).unwrap(), "batch").unwrap(),
        |p| dir.join(p), Kind::Delete, false,
        || {fs::rename(&b,dir.join("offline.takm")).unwrap(); "2026-12-25T00:00:00+09:00".into()},
        &TypeList::default());
    assert!(failed);
    assert_eq!(serde_json::to_value(items).unwrap()[0]["status"], "restored");
    let l = list(&a).unwrap();
    assert_eq!(l.comments[0].by, "viewer");
    assert_eq!(l.comments[0].time, TIME);
}
