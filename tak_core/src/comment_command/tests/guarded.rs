use super::*;

fn previous() -> Value {
    json!({"markers":["LKNE","RKNE"],"start":0,"end":299,"type":"Range bad","text":"check"})
}

fn next() -> Value {
    json!({"markers":["RKNE"],"start":3,"end":7,"type":"Range OK","text":"정상"})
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
