use super::*;
use tak_core::test_support::args;

#[test]
fn v2c_12_old_window_command_still_selects_unique_names_only() {
    let tabs = only(&["--only", "--select", "Heel,Toe", "walk.takm"]);
    let mut view = View::default();
    let (_, rx) = std::sync::mpsc::channel();
    view.show(crate::model::views::sample_data("walk.takm", &["Heel", "Heel", "Toe"]), rx, 1, 1., 0.);
    select_markers(&mut view, tabs[0].select.as_deref());
    assert!(view.pick_warning);
    assert_eq!(view.ordered_selection(), [2]);
}

#[test]
fn c3d_primary_and_overlay_accept_view_options_but_not_comment_selection() {
    let Some(Command::Only(tabs)) = parse(&args(&["--only", "--frame", "7", "a.C3D",
        "--overlay", "b.c3d"])).unwrap() else { panic!("only") };
    assert_eq!(tabs[0].frame, Some(7));
    assert_eq!(tabs[0].overlays[0], PathBuf::from("b.c3d"));
    assert!(parse(&args(&["--only", "--pick-comment", "1", "a.c3d"])).err().unwrap().contains("C3D"));
}

#[test]
fn parses_only_options_and_four_files_in_order() {
    let values = [
        "--only",
        "--frame",
        "-7",
        "가 나.tak",
        "--select",
        "A,B",
        "--comments",
        "--pick-comment",
        "42",
        "b.TAKM",
        "c.tak",
        "d.tak",
    ];
    let Some(Command::Only(tabs)) = parse(&args(&values)).unwrap() else {
        panic!("only")
    };
    assert_eq!(
        tabs[0].files,
        ["가 나.tak", "b.TAKM", "c.tak", "d.tak"].map(PathBuf::from)
    );
    assert_eq!(tabs[0].frame, Some(-7));
    assert_eq!(tabs[0].select.as_deref(), Some("A,B"));
    assert_eq!(tabs[0].comments, Some(true));
    assert_eq!(tabs[0].pick_comment, Some(42));
    assert!(matches!(
        parse(&args(&["--list-windows"])),
        Ok(Some(Command::List { envelope: false }))
    ));
    assert!(matches!(
        parse(&args(&["--list-windows", "--envelope"])),
        Ok(Some(Command::List { envelope: true }))
    ));
    assert!(matches!(parse(&args(&["a.tak"])), Ok(None)));
}

#[test]
fn rejects_bad_window_arguments() {
    for values in [
        vec!["--only"],
        vec!["--only", "a.tak", "b.tak", "c.tak", "d.tak", "e.tak"],
        vec!["--only", "folder"],
        vec!["--only", "a.tak", "--headless"],
        vec!["--only", "--frame", "a.tak"],
        vec!["--only", "a.tak", "--frame"],
        vec!["--only", "a.tak", "--select", "--comments"],
        vec!["--only", "a.tak", "--select", "A,,B"],
        vec!["--only", "a.tak", "--pick-comment", "-1"],
        vec!["--list-windows", "a.tak"],
    ] {
        assert!(parse(&args(&values)).is_err(), "{values:?}");
    }
}

fn only(values: &[&str]) -> Vec<TabSpec> {
    let Some(Command::Only(tabs)) = parse(&args(values)).unwrap() else {
        panic!("only")
    };
    tabs
}

#[test]
fn only_parses_overlay_passes_per_tab() {
    let tabs = only(&[
        "--only", "--frame", "10", "a.tak", "b.tak", "--overlay", "c.tak",
        "--overlay", "d.tak", "--overlay", "e.tak", "--tab", "f.tak",
        "--overlay", "g.tak", "--overlay", "h.tak",
    ]);
    let assignments = |tab: &TabSpec| {
        overlay_slots(tab.files.len()).zip(tab.overlays.clone()).collect::<Vec<_>>()
    };
    assert_eq!(assignments(&tabs[0]), vec![
        ((0, 0), "c.tak".into()), ((1, 0), "d.tak".into()), ((0, 1), "e.tak".into()),
    ]);
    assert_eq!(assignments(&tabs[1]), vec![((0, 0), "g.tak".into()), ((0, 1), "h.tak".into())]);
    assert_eq!(tabs[1].frame, Some(10));
    let single = only(&["--only", "a.tak", "--overlay", "b.tak", "--overlay", "c.tak"]);
    assert_eq!(assignments(&single[0]), vec![((0, 0), "b.tak".into()), ((0, 1), "c.tak".into())]);
}

#[test]
fn only_refuses_overlay_counts_and_missing_primaries() {
    for (values, reason) in [
        (vec!["--only", "--overlay", "a.tak"], "기본 파일"),
        (vec!["--only", "--overlay", "a.tak", "--tab", "b.tak"], "기본 파일"),
        (vec!["--only", "a.tak", "--tab", "--overlay", "b.tak"], "기본 파일"),
        (vec!["--only", "a.tak", "--overlay", "b.tak", "--overlay", "c.tak", "--overlay", "d.tak"], "두 개"),
        (vec!["--only", "a.tak", "--overlay", "--comments"], "값"),
    ] {
        assert!(parse(&args(&values)).err().unwrap().contains(reason), "{values:?}");
    }
}

#[test]
fn only_refuses_repeated_overlay_sources_per_view() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_overlay_sources");
    let primary = dir.join("first.takm");
    std::fs::write(&primary, b"").unwrap();
    let overlay = dir.join("missing.takm");
    let resolve = |overlays| resolve_tabs(validate_tabs(vec![TabSpec {
        files: vec![primary.clone()],
        overlays,
        ..Default::default()
    }]).unwrap());
    assert_eq!(resolve(vec![overlay.clone()]).unwrap()[0].overlays[0].path, overlay);
    for overlays in [
        vec![dir.join(".").join("first.takm")],
        vec![overlay.clone(), overlay],
    ] {
        let (code, why) = resolve(overlays).unwrap_err();
        assert_eq!(code, 2);
        assert!(why.contains("같은 파일"));
    }
}

#[test]
fn tabs_inherit_defaults_and_reserve_explicit_names() {
    let tabs = only(&[
        "--only",
        "--frame",
        "21",
        "--select",
        "A,B",
        "--pick-comment",
        "3",
        "first.tak",
        "--tab",
        "--name",
        "tab1",
        "--frame",
        "42",
        "--comments",
        "--select",
        "C",
        "second.tak",
        "third.takm",
        "--tab",
        "--pick-comment",
        "9",
        "fourth.tak",
    ]);
    assert_eq!(
        tabs.iter()
            .map(|t| t.name.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["tab2", "tab1", "tab3"]
    );
    assert_eq!(tabs[0].files, [PathBuf::from("first.tak")]);
    assert_eq!(
        tabs[1].files,
        ["second.tak", "third.takm"].map(PathBuf::from)
    );
    assert_eq!(tabs[2].files, [PathBuf::from("fourth.tak")]);
    assert_eq!(
        tabs.iter().map(|t| t.frame).collect::<Vec<_>>(),
        [Some(21), Some(42), Some(21)]
    );
    assert_eq!(
        tabs.iter().map(|t| t.select.as_deref()).collect::<Vec<_>>(),
        [Some("A,B"), Some("C"), Some("A,B")]
    );
    assert_eq!(
        tabs.iter().map(|t| t.comments).collect::<Vec<_>>(),
        [None, Some(true), None]
    );
    assert_eq!(
        tabs.iter().map(|t| t.pick_comment).collect::<Vec<_>>(),
        [Some(3), Some(3), Some(9)]
    );
    let comments = only(&[
        "--only",
        "--comments",
        "--tab",
        "a.tak",
        "--tab",
        "--no-comments",
        "b.tak",
    ]);
    assert_eq!(comments[0].comments, Some(true));
    assert_eq!(comments[1].comments, Some(false));
}

#[test]
fn reads_manifest_relative_to_its_folder_and_checks_schema() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_manifest");
    let manifest = dir.join("탭 목록.json");
    let first = dir.join("한 글.tak");
    std::fs::write(&first, b"").unwrap();
    std::fs::write(
        &manifest,
        r#"[
            {"name":"비교", "files":["한 글.tak"], "overlays":["another.takm"], "frame":-7,"select":"A,B",
             "comments":true,"pick_comment":3},
            {"files":["./한 글.tak"]}
        ]"#,
    )
    .unwrap();
    let name = manifest.to_str().unwrap();
    let tabs = resolve_tabs(only(&["--only", "--from", name])).unwrap();
    assert_eq!(tabs[0].name, "비교");
    assert_eq!(tabs[0].files[0].path, first);
    assert_eq!(tabs[0].overlays[0].path, dir.join("another.takm"));
    assert!(tabs[1].overlays.is_empty());
    assert_eq!(tabs[0].files[0].identity, tabs[1].files[0].identity);
    assert_eq!(tabs[0].options.frame, Some(-7));
    assert_eq!(tabs[0].options.select.as_deref(), Some("A,B"));
    assert!(tabs[0].options.comments);
    assert_eq!(tabs[0].options.pick_comment, Some(3));
    for invalid in [
        "{}",
        "[]",
        r#"[{"files":[]}]"#,
        r#"[{"file":["a.tak"]}]"#,
        r#"[{"files":["a.tak"],"frames":2}]"#,
        r#"[{"files":["a.tak"],"select":"A,,B"}]"#,
        r#"[{"name":"A","files":["a.tak"]},{"name":"A","files":["b.tak"]}]"#,
    ] {
        std::fs::write(&manifest, invalid).unwrap();
        assert!(
            parse(&args(&["--only", "--from", name])).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn rejects_mixed_groups_and_wait_errors() {
    for bad in [
        vec!["--only", "--from"],
        vec!["--only", "--from", "a.json", "--tab", "a.tak"],
        vec!["--only", "a.tak", "--from", "a.json"],
        vec!["--only", "--tab", "--tab", "b.tak"],
        vec!["--only", "--name", "A", "a.tak"],
        vec!["--only", "--tab", "--name", " ", "a.tak"],
        vec!["--only", "--tab", "a.tak", "--select", "--tab", "b.tak"],
        vec!["--only", "--tab", "--list-windows"],
        vec!["--list-windows", "--wait"],
        vec!["--list-windows", "--wait", "0"],
        vec!["--list-windows", "--wait", "-4"],
        vec!["--list-windows", "--wait", "4", "--timeout", "1.5"],
        vec!["--list-windows", "--timeout", "4"],
        vec!["--list-windows", "--wait", "5", "a.tak"],
    ] {
        assert!(parse(&args(&bad)).is_err(), "{bad:?}");
    }
    for (extra, seconds) in [(vec![], 120), (vec!["--timeout", "0"], 0)] {
        let values = [vec!["--list-windows", "--wait", "31"], extra].concat();
        let Some(Command::Wait { pid, timeout }) = parse(&args(&values)).unwrap() else {
            panic!("wait")
        };
        assert_eq!(pid, 31);
        assert_eq!(timeout, Duration::from_secs(seconds));
    }
}

#[test]
fn resolves_files_and_caps_distinct_sources_across_tab_groups() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_only_args");
    let files: Vec<_> = (0..=MAX_OPEN_FILES)
        .map(|n| {
            let path = dir.join(format!("{n}.takm"));
            std::fs::write(&path, b"").unwrap();
            path
        })
        .collect();
    let groups = |paths: &[PathBuf]| {
        validate_tabs(
            paths
                .chunks(MAX_VIEWS)
                .map(|files| TabSpec {
                    files: files.to_vec(),
                    ..Default::default()
                })
                .collect(),
        )
        .unwrap()
    };
    assert_eq!(resolve_tabs(groups(&files[..MAX_OPEN_FILES])).unwrap().len(), MAX_OPEN_FILES.div_ceil(MAX_VIEWS));
    assert_eq!(resolve_tabs(groups(&files)).unwrap_err().0, 2);
    let mut capped = groups(&files[..MAX_OPEN_FILES]);
    capped[0].overlays.push(files[MAX_OPEN_FILES].clone());
    assert_eq!(resolve_tabs(capped).unwrap_err().0, 2);
    let alias = dir.join(".").join("0.takm");
    let duplicate = [&files[..MAX_OPEN_FILES], &[alias]].concat();
    assert_eq!(resolve_tabs(groups(&duplicate)).unwrap().len(), (MAX_OPEN_FILES + 1).div_ceil(MAX_VIEWS));
    assert_eq!(
        resolve_tabs(groups(&[dir.join("missing.tak")]))
            .unwrap_err()
            .0,
        1
    );
    let folder = dir.join("folder.tak");
    std::fs::create_dir(&folder).unwrap();
    assert_eq!(resolve_tabs(groups(&[folder])).unwrap_err().0, 1);
}
