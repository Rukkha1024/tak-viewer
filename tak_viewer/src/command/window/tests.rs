use super::*;
use tak_core::test_support::args;

/// A command line that shows whole takes, so that each test checks its own rule.
fn spanned(values: &[&str]) -> Vec<String> {
    let mut all = args(values);
    if all[0] == "--only" && all.get(1).is_none_or(|next| next != "--from") {
        all.splice(1..1, args(&["--span", "all"]));
    }
    all
}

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
    let Some(Command::Only(tabs)) = parse(&spanned(&["--only", "--frame", "7", "a.C3D",
        "--overlay", "b.c3d"])).unwrap() else { panic!("only") };
    assert_eq!(tabs[0].frame, Some(7));
    assert_eq!(tabs[0].overlays[0], PathBuf::from("b.c3d"));
    assert!(parse(&spanned(&["--only", "--pick-comment", "1", "a.c3d"])).err().unwrap().contains("C3D"));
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
    let Some(Command::Only(tabs)) = parse(&spanned(&values)).unwrap() else {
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
        assert!(parse(&spanned(&values)).is_err(), "{values:?}");
    }
}

fn only(values: &[&str]) -> Vec<TabSpec> {
    let Some(Command::Only(tabs)) = parse(&spanned(values)).unwrap() else {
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
        assert!(parse(&spanned(&values)).err().unwrap().contains(reason), "{values:?}");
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
        span: Some(Span::All),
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
            {"name":"비교", "span":"all", "files":["한 글.tak"], "overlays":["another.takm"], "frame":-7,"select":"A,B",
             "comments":true,"pick_comment":3},
            {"files":["./한 글.tak"], "span":"12-40"}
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
    assert_eq!([tabs[0].options.span, tabs[1].options.span], [Span::All, Span::Frames(12, 40)]);
    assert_eq!(tabs[0].options.select.as_deref(), Some("A,B"));
    assert!(tabs[0].options.comments);
    assert_eq!(tabs[0].options.pick_comment, Some(3));
    for invalid in [
        "{}",
        "[]",
        r#"[{"files":[],"span":"all"}]"#,
        r#"[{"file":["a.tak"],"span":"all"}]"#,
        r#"[{"files":["a.tak"],"span":"all","frames":2}]"#,
        r#"[{"files":["a.tak"],"span":"all","select":"A,,B"}]"#,
        r#"[{"name":"A","files":["a.tak"],"span":"all"},{"name":"A","files":["b.tak"],"span":"all"}]"#,
        r#"[{"files":["a.tak"]}]"#,
        r#"[{"files":["a.tak"],"span":"all"},{"files":["b.tak"]}]"#,
        r#"[{"files":["a.tak"],"span":"40-12"}]"#,
        r#"[{"files":["a.tak"],"span":12}]"#,
        r#"[{"files":["a.tak"],"span":[12,40]}]"#,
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
        assert!(parse(&spanned(&bad)).is_err(), "{bad:?}");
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
                    span: Some(Span::All),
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

#[test]
fn every_tab_needs_a_span() {
    for (values, tab) in [
        (vec!["--only", "a.takm"], "tab1"),
        (vec!["--only", "--frame", "5", "--select", "A", "a.takm", "b.takm"], "tab1"),
        (vec!["--only", "--tab", "--span", "3-9", "a.takm", "--tab", "--name", "Heel", "b.takm"], "Heel"),
        // A span inside a tab belongs to that tab only.
        (vec!["--only", "a.takm", "--tab", "--span", "all", "b.takm"], "tab1"),
    ] {
        let why = parse(&args(&values)).err().unwrap();
        assert!(why.contains("--span A-B") && why.contains("--span all") && why.contains(tab), "{values:?} {why}");
    }
    let Some(Command::Only(tabs)) = parse(&args(&["--only", "--span", "3-9", "a.takm",
        "--tab", "b.takm", "--tab", "--span", "all", "c.takm", "--tab", "--span", "7-7", "d.takm"])).unwrap()
        else { panic!("only") };
    assert_eq!(tabs.iter().map(|tab| tab.span.unwrap()).collect::<Vec<_>>(),
        [Span::Frames(3, 9), Span::Frames(3, 9), Span::All, Span::Frames(7, 7)]);
}

#[test]
fn reversed_and_malformed_spans_are_refused() {
    for span in ["20-10", "10", "10-", "-10", "a-b", "10:20", "10-20-30", "All", "working"] {
        let why = parse(&args(&["--only", "--span", span, "a.takm"])).err().unwrap();
        assert!(why.contains("--span") && why.contains(span), "{span} {why}");
    }
    assert!(parse(&args(&["--only", "a.takm", "--span"])).is_err());
}

/// Markers A and B on frames 0 to 999.
fn long_view() -> View {
    let mut take = crate::model::views::sample_take("walk.takm", &["A", "B"]);
    take.end_frame = 999;
    for (k, track) in take.trajectories.iter_mut().enumerate() {
        track.frames = (0..1000).collect();
        track.xyz = (0..1000).map(|f| [k as f32 * 0.1, 1.0, f as f32 * 0.001]).collect();
    }
    let mut view = View::default();
    let (_, rx) = std::sync::mpsc::channel();
    view.show(tak_core::view_data::ViewData::build(take), rx, 1, 1.5, 0.);
    view
}

#[test]
fn a_span_opens_paused_at_its_middle_with_100_frames_around_it() {
    for ((first, last), middle, around) in [
        ((400, 500), 450, (300, 600)),
        ((401, 500), 450, (301, 600)),
        ((20, 40), 30, (0, 140)),
        ((980, 990), 985, (880, 999)),
        ((0, 999), 499, (0, 999)),
        ((7, 7), 7, (0, 107)),
    ] {
        let mut view = long_view();
        view.pb.play(0.);
        let options = StartupView { span: Span::Frames(first, last), select: Some("B".into()), ..Default::default() };
        assert_eq!(options.apply(&mut view, 0.), Ok(Some(around)));
        assert_eq!(view.range, Some((first, last)), "yellow is the span itself");
        assert_eq!((view.pb.frame, view.pb.playing, view.pb.speed), (middle, false, 0.5));
        assert_eq!(view.selected_names(), ["B"]);
    }
    let mut view = long_view();
    let options = StartupView { span: Span::Frames(400, 500), frame: Some(410), ..Default::default() };
    options.apply(&mut view, 0.).unwrap();
    assert_eq!((view.pb.frame, view.range), (410, Some((400, 500))), "a frame given by name wins");
}

#[test]
fn all_leaves_range_speed_and_camera_alone() {
    let mut view = long_view();
    let before = view.cam;
    let options = StartupView { frame: Some(12), select: Some("A".into()), ..Default::default() };
    assert_eq!(options.apply(&mut view, 0.), Ok(None));
    assert_eq!((view.pb.frame, view.range, view.pb.speed), (12, None, 1.5));
    assert_eq!((view.pb.working_range(), view.cam, view.fit_to), ((0, 999), before, crate::model::views::FitTo::Take));
}

#[test]
fn a_span_outside_the_take_says_so_and_narrows_nothing() {
    for (first, last) in [(990, 1010), (1000, 1100), (5000, 5001)] {
        let mut view = long_view();
        let options = StartupView { span: Span::Frames(first, last), select: Some("B".into()), ..Default::default() };
        let why = options.apply(&mut view, 0.).unwrap_err();
        assert!(why.contains(&format!("{first}-{last}")) && why.contains("0~999"), "{why}");
        assert_eq!((view.range, view.pb.working_range(), view.pb.frame, view.pb.speed), (None, (0, 999), 0, 1.5));
        assert_eq!(view.selected_names(), ["B"]);
    }
}
