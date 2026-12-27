use super::*;

fn request(dir: &Path, kind: Kind, preview: bool) -> (Value, bool) {
    let expected = json!({"markers":["LKNE","RKNE"],"start":0,"end":299,"type":"Range bad","text":"check"});
    let mut row = json!({"id":1,"expected":expected});
    if kind == Kind::Edit {
        row["replacement"] = expected;
        row["replacement"]["text"] = json!("replacement");
    }
    let rows = json!({"a.takm":[row]});
    let (items, failed) = change::run(
        read_input(&serde_json::to_vec(&rows).unwrap(), "batch").unwrap(),
        |path| dir.join(path), kind, preview, || TIME.into(), &TypeList::default(),
    );
    (serde_json::to_value(items).unwrap(), failed)
}

fn assert_blocked(dir: &Path, a: &Path) {
    let original = fs::read(a).unwrap();
    for kind in [Kind::Delete, Kind::Edit] {
        for preview in [false, true] {
            let (items, failed) = request(dir, kind, preview);
            assert!(failed, "{items}");
            assert_eq!(items[0]["status"], "not_written");
            assert!(items[0]["error"].as_str().is_some_and(|s| !s.is_empty()));
            assert!(fs::read(a).unwrap() == original);
        }
    }
}

#[test]
fn action_store_allows_comment_changes() {
    for (layout, kind) in [(1, Kind::Delete), (2, Kind::Delete), (1, Kind::Edit), (2, Kind::Edit)] {
        let (dir, a) = fixture("action_comments");
        if layout == 2 {
            let raw = fs::read(&a).unwrap();
            takm::write_v2_from_v1(&mut fs::File::create(&a).unwrap(), &raw).unwrap();
        }
        let mut writer = takm::actions::Recording::open(&a).unwrap();
        writer.finish(0, 5, b"{}\n").unwrap();
        let before = takm::read_tail_text(&a).unwrap();
        add_default(&a, ROW).unwrap();
        assert_eq!(list(&a).unwrap().skipped_lines, 0);
        assert!(!request(&dir, kind, false).1);
        assert!(takm::read_tail_text(&a).unwrap().starts_with(&before));
    }
}

#[test]
fn d5_damaged_complete_member_never_reverts_to_old_content() {
    let (dir, a) = fixture("d5_damaged");
    add_default(&a, ROW).unwrap();
    let raw = fs::read(&a).unwrap();
    takm::write_v2_from_v1(&mut fs::File::create(&a).unwrap(), &raw).unwrap();
    assert!(!request(&dir, Kind::Edit, false).1);
    let mut damaged = fs::read(&a).unwrap();
    let pos = damaged.windows(11).rposition(|s| s == b"replacement").unwrap();
    damaged[pos] ^= 1;
    fs::write(&a, &damaged).unwrap();
    assert!(list(&a).unwrap().cut_tail);
    assert_blocked(&dir, &a);
}

#[test]
fn d5_skipped_or_cut_csv_blocks_changes() {
    let (dir, a) = fixture("d5_skipped");
    add_default(&a, ROW).unwrap();
    let original = fs::read(&a).unwrap();
    for suffix in [b"bad,row\r\n".as_slice(), b"incomplete"] {
        fs::write(&a, [original.as_slice(), suffix].concat()).unwrap();
        assert!(list(&a).unwrap().skipped_lines > 0);
        assert_blocked(&dir, &a);
    }
}

#[test]
fn d5_hardlink_outside_input_cannot_modify_original() {
    let (dir, a) = fixture("d5_alias");
    add_default(&a, ROW).unwrap();
    fs::create_dir(dir.join("apps")).unwrap();
    fs::create_dir(dir.join("input")).unwrap();
    fs::write(dir.join("AGENTS.md"), "").unwrap();
    fs::write(dir.join("apps/AGENTS.md"), "").unwrap();
    let alias = dir.join("input/original.takm");
    fs::hard_link(&a, &alias).unwrap();
    assert!(takm::check_tail(&alias).is_err());
    assert_blocked(&dir, &a);
    assert_eq!(list(&alias).unwrap().comments.len(), 1);
}
