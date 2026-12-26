use super::*;
use std::io::Write;
use tak_core::sample_tak::sample_tak_for_label_assignments;
use tak_core::test_support::TempDir;

fn late_change(change: impl FnOnce(&Path, &Path), check: impl FnOnce(&Path)) {
    let temp = TempDir::new("edit_late_change");
    let source = temp.join("source.takm");
    let from = temp.join("rows.json");
    let out = temp.join("result.takm");
    takm::write(&mut fs::File::create(&source).unwrap(),
        &sample_tak_for_label_assignments(), "sample.tak", "test").unwrap();
    fs::write(&from, br#"[{"op":"delete","tracks":["A"],"range":[1,2]}]"#).unwrap();
    let opts = Options { source: source.clone(), from, out: out.clone(), dry_run: false };
    let mut saved = false;
    let result = execute_with(opts, || {
        saved = true;
        assert!(out.is_file());
        change(&source, &out);
    });
    assert!(saved);
    assert!(result.is_err(), "{result:?}");
    check(&out);
}

fn append(path: &Path) {
    fs::OpenOptions::new().append(true).open(path).unwrap().write_all(b"external").unwrap();
}

#[test]
fn late_source_append_removes_only_our_output() {
    late_change(|src, _| append(src), |out| assert!(!out.exists()));
}

#[test]
fn late_source_change_with_same_length_and_time_is_detected() {
    late_change(|src, _| {
        let modified = fs::metadata(src).unwrap().modified().unwrap();
        let mut file = fs::OpenOptions::new().write(true).open(src).unwrap();
        file.write_all(b"changed!").unwrap();
        file.set_modified(modified).unwrap();
    }, |out| assert!(!out.exists()));
}

#[test]
fn late_source_change_preserves_a_replacement_even_with_identical_bytes() {
    late_change(|src, out| {
        let moved = out.with_extension("moved");
        fs::rename(out, &moved).unwrap();
        fs::copy(moved, out).unwrap();
        append(src);
    }, |out| assert_eq!(fs::read(out).unwrap(), fs::read(out.with_extension("moved")).unwrap()));
}

#[test]
fn late_source_change_preserves_new_comment_bytes() {
    late_change(|src, out| {
        append(out);
        append(src);
    }, |out| assert!(fs::read(out).unwrap().ends_with(b"external")));
}
