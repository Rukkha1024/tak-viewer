use super::*;
fn show(ui: &mut Ui, groups: &[Group], full: bool, collapsed: &mut bool) -> Option<EditorAction> {
    super::show(ui, groups, full, collapsed, &EditorSelection::default(), &mut None).map(|(source, action)| {
        assert_eq!(serde_json::json!(source)["by"], "mouse");
        action
    })
}

#[test]
fn v2a_02_editors_dropping_007_keeps_009_as_shift_start() {
    let rows: Vec<_> = (3..=10).map(|slot| EditorRowId {
        tab_id: 1, slot, file_slot: 0, path: format!("{slot:03}.takm").into(),
    }).collect();
    let mut picks = EditorSelection::default();
    for i in [0, 4, 6, 4] { picks.click(&rows, rows[i].clone(), i != 0, false); }
    picks.click(&rows, rows[7].clone(), false, true);
    assert_eq!(picks.selected, rows[6..].iter().cloned().collect());
}

#[test]
fn v2a_02_editors_use_occurrence_order_and_restart_after_anchor_closes() {
    let mut rows = displayed_rows(&sample());
    rows[2].path = rows[0].path.clone();
    let mut picks = EditorSelection::default();
    for i in [0, 2, 1, 1] { picks.click(&rows, rows[i].clone(), true, false); }
    picks.click(&rows, rows[1].clone(), true, true);
    picks.click(&rows, rows[2].clone(), true, true);
    assert_eq!(picks.selected, BTreeSet::from([rows[0].clone(), rows[2].clone()]));
    rows.pop();
    picks.retain(&rows);
    picks.click(&rows, rows[1].clone(), false, true);
    assert_eq!(picks.selected, BTreeSet::from([rows[1].clone()]));
}

#[test]
fn v2a_03_editor_conversions_count_each_ready_source_once() {
    use crate::storage::ssh::RemoteLocation;
    let local = entry("walk.TAK", None, false);
    let remote = RemoteLocation { host: "lab".into(), path: "/trials/walk.tak".into() };
    let mut server = entry("opaque", None, false);
    server.remote = Some(remote.clone());
    let mut offline = server.clone();
    offline.remote.as_mut().unwrap().host = "offline".into();
    offline.connected = false;
    let mut loading = entry("loading.tak", None, false);
    loading.loading = true;
    let rows = [local.clone(), server.clone(), offline, loading, local, server,
        entry("input/blocked.tak", None, false), entry("already.takm", None, false), entry("walk.c3d", None, false)];
    let batch = menu::Conversions::editors(rows.iter());
    assert_eq!(batch.len(), 2);
    assert_eq!(batch.local, [PathBuf::from("walk.TAK")]);
    assert_eq!(batch.remote, [remote]);
}

#[test]
fn displayed_range_shrinks_and_ctrl_shift_preserves_only_the_initial_basis() {
    let groups = sample();
    let rows = displayed_rows(&groups);
    let mut selected = EditorSelection::default();
    selected.click(&rows, rows[0].clone(), false, false);
    selected.click(&rows, rows[2].clone(), false, true);
    assert_eq!(selected.selected.len(), 3);
    selected.click(&rows, rows[1].clone(), false, true);
    assert_eq!(selected.selected, rows[..2].iter().cloned().collect());
    selected.click(&rows, rows[2].clone(), true, false);
    selected.click(&rows, rows[0].clone(), true, true);
    assert_eq!(selected.selected.len(), 3);
    selected.click(&rows, rows[2].clone(), true, true);
    assert_eq!(selected.selected.len(), 3, "the prior manually selected rows remain");
    selected.clear();
    selected.click(&rows, rows[0].clone(), false, true);
    assert_eq!(selected.selected.len(), 1, "Shift without an anchor is a plain selection");
}

#[test]
fn occurrence_identity_stale_rows_and_saved_path_rebinding_do_not_select_another_file() {
    let mut rows = displayed_rows(&sample());
    rows[2].path = rows[0].path.clone();
    let mut selected = EditorSelection::default();
    selected.click(&rows, rows[0].clone(), true, false);
    selected.click(&rows, rows[2].clone(), true, false);
    assert_eq!(selected.selected.len(), 2, "same path in different slots remains separate");
    let mut hidden_tab = rows[0].clone(); hidden_tab.tab_id = 8;
    rows.push(hidden_tab.clone());
    selected.click(&rows, hidden_tab, true, false);
    assert_eq!(selected.selected.len(), 3);
    let old = rows[0].path.clone();
    selected.rebind(&old, Path::new("saved.takm"));
    assert!(selected.selected.iter().all(|id| id.path == Path::new("saved.takm")));
    selected.retain(&rows);
    assert!(selected.selected.is_empty(), "a reused slot or stale path cannot stay selected");
}

#[test]
fn selection_count_is_visible_even_while_folded() {
    let ctx = egui::Context::default();
    let groups = sample();
    let mut selection = EditorSelection::default();
    selection.all(&displayed_rows(&groups));
    let mut collapsed = true;
    let out = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| { super::show(ui, &groups, false, &mut collapsed, &selection, &mut None); });
    });
    fn all_text(shape: &egui::Shape, text: &mut String) {
        match shape { egui::Shape::Text(s) => text.push_str(s.galley.text()), egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| all_text(s, text)), _ => {} }
    }
    let mut text = String::new();
    out.shapes.iter().for_each(|shape| all_text(&shape.shape, &mut text));
    assert!(text.contains("3 selected"));
}

fn entry(path: &str, mark: Option<usize>, outside: bool) -> Entry {
    let path = PathBuf::from(path);
    let add_folder = outside.then(|| path.parent().unwrap().to_path_buf());
    Entry { path, host: None, mark, hidden: false, loading: false, progress: None, remote: None, remote_windows: false, connected: true, dirty: false, add_folder, reconstruct: false }
}

/// Two views: view 0 (active) with b laid over it, view 2 with c from outside WORKSPACE.
fn sample() -> Vec<Group> {
    vec![
        Group { tab_id: 17, tab_name: "tab1".into(), view_index: 0, slot: 0, active: true, entries: vec![entry("/w/copy/a.takm", Some(0), false), entry("/w/raw/a.tak", Some(1), false)] },
        Group { tab_id: 17, tab_name: "tab1".into(), view_index: 1, slot: 2, active: false, entries: vec![entry("/x/S02/c.tak", None, true)] },
    ]
}

/// One frame of the section alone (300 × 400 points), pointer at `at`; `press` = a click.
fn run(ctx: &egui::Context, groups: &[Group], ws_full: bool, collapsed: &mut bool, at: Option<egui::Pos2>, press: bool) -> (egui::FullOutput, Option<EditorAction>) {
    let mut events = vec![];
    if let Some(p) = at {
        events.push(egui::Event::PointerMoved(p));
        if press {
            for pressed in [true, false] {
                events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            }
        }
    }
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 400.0));
    let mut action = None;
    let out = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| action = show(ui, groups, ws_full, collapsed));
    });
    (out, action)
}

/// Texts painted: (rect, text, first color), top to bottom, left to right.
fn texts(out: &egui::FullOutput) -> Vec<(Rect, String, Color32)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(Rect, String, Color32)>) {
        match shape {
            egui::Shape::Text(t) => {
                let color = t.galley.job.sections.first().map_or(t.fallback_color, |s| s.format.color);
                found.push((Rect::from_min_size(t.pos, t.galley.size()), t.galley.text().to_owned(), color));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found.retain(|(_, text, _)| !text.ends_with(" selected"));
    found.sort_by(|a, b| (a.0.center().y.round(), a.0.left()).partial_cmp(&(b.0.center().y.round(), b.0.left())).unwrap());
    found
}

/// Line segments in the × color (two per ×).
fn crosses(out: &egui::FullOutput) -> usize {
    fn walk(shape: &egui::Shape, n: &mut usize) {
        match shape {
            egui::Shape::LineSegment { stroke, .. } if stroke.color == egui::epaint::ColorMode::Solid(CLOSE_FG) => *n += 1,
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, n)),
            _ => {}
        }
    }
    let mut n = 0;
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut n));
    n / 2
}

fn at_text(out: &egui::FullOutput, text: &str) -> Rect {
    texts(out).into_iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("{text} not painted")).0
}

#[test]
fn groups_rows_marks_and_buttons_are_all_drawn_without_the_mouse() {
    let ctx = egui::Context::default();
    let groups = sample();
    let mut folded = false;
    run(&ctx, &groups, false, &mut folded, None, false);
    let (out, _) = run(&ctx, &groups, false, &mut folded, None, false);
    let shown: Vec<String> = texts(&out).into_iter().map(|t| t.1).collect();
    assert_eq!(shown, vec!["OPEN EDITORS (3)", "tab1 · View 1", CHOSEN_VIEW, "a.takmcopy", "a.takraw", "tab1 · View 2", "c.takS02", ADD_FOLDER]);
    let t = texts(&out);
    assert_eq!(t[1].2, CHOSEN, "the active view's header is blue");
    assert_eq!(t[5].2, FG, "the other one is not");
    assert_eq!(crosses(&out), 3, "a × on every row, no mouse needed");
    // The same with the mouse over the rows: nothing appears only then.
    let (out2, _) = run(&ctx, &groups, false, &mut folded, Some(at_text(&out, "a.takraw").center()), false);
    assert_eq!(texts(&out2).into_iter().map(|t| t.1).collect::<Vec<_>>(), shown);
    assert_eq!(crosses(&out2), 3);
    assert!(out2.platform_output.cursor_icon == egui::CursorIcon::Default);
}

#[test]
fn one_group_keeps_its_tab_header_and_no_file_says_so() {
    let ctx = egui::Context::default();
    let one = vec![Group { tab_id: 17, tab_name: "tab1".into(), view_index: 0, slot: 1, active: true, entries: vec![entry("/w/a.tak", None, false)] }];
    let mut folded = false;
    run(&ctx, &one, false, &mut folded, None, false);
    let (out, _) = run(&ctx, &one, false, &mut folded, None, false);
    let shown: Vec<String> = texts(&out).into_iter().map(|t| t.1).collect();
    assert_eq!(shown, vec!["OPEN EDITORS (1)", "tab1 · View 1", CHOSEN_VIEW, "a.takw"]);
    let (out, _) = run(&ctx, &[], false, &mut folded, None, false);
    let t = texts(&out);
    assert_eq!(t.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), vec!["OPEN EDITORS (0)", EMPTY]);
    assert_eq!(t[1].2, FG_DIM);
}

#[test]
fn same_view_slots_in_different_tabs_keep_distinct_click_targets() {
    let ctx = egui::Context::default();
    let mut groups = vec![
        Group { tab_id: 41, tab_name: "walk".into(), view_index: 0, slot: 0, active: false,
            entries: vec![entry("/w/a.tak", None, false)] },
        Group { tab_id: 73, tab_name: "tab2".into(), view_index: 0, slot: 0, active: true,
            entries: vec![entry("/w/b.tak", Some(0), false), entry("/w/c.tak", Some(1), false)] },
    ];
    let mut folded = false;
    for reordered in [false, true] {
        if reordered { groups.swap(0, 1); }
        run(&ctx, &groups, false, &mut folded, None, false);
        let (out, _) = run(&ctx, &groups, false, &mut folded, None, false);
        assert!(texts(&out).iter().any(|t| t.1 == "walk · View 1"));
        assert!(texts(&out).iter().any(|t| t.1 == "tab2 · View 1"));
        for (name, expected) in [
            ("a.takw", EditorAction::Activate(41, 0)),
            ("b.takw", EditorAction::ToggleShown(73, 0, 0)),
            ("c.takw", EditorAction::ToggleShown(73, 0, 1)),
        ] {
            let at = at_text(&out, name).center();
            run(&ctx, &groups, false, &mut folded, Some(at), false);
            assert_eq!(run(&ctx, &groups, false, &mut folded, Some(at), true).1, Some(expected));
        }
        for (name, expected) in [
            ("a.takw", EditorAction::Close(41, 0)),
            ("b.takw", EditorAction::Close(73, 0)),
            ("c.takw", EditorAction::OverlayOff(73, 0, 0)),
        ] {
            let at = pos2(CLOSE_X, at_text(&out, name).center().y);
            run(&ctx, &groups, false, &mut folded, Some(at), false);
            assert_eq!(run(&ctx, &groups, false, &mut folded, Some(at), true).1, Some(expected));
        }
    }
}

#[test]
fn clicks_activate_hide_close_take_off_add_and_fold() {
    let ctx = egui::Context::default();
    let groups = sample();
    let mut folded = false;
    let (out, _) = run(&ctx, &groups, false, &mut folded, None, false);
    let click = |at: egui::Pos2, full: bool, folded: &mut bool| {
        run(&ctx, &groups, full, folded, Some(at), false);
        run(&ctx, &groups, full, folded, Some(at), true).1
    };
    let raw = at_text(&out, "a.takraw");
    let c = at_text(&out, "c.takS02");
    // A view with a file laid over it: a row = that file's name tag (0 = own, 1 = laid over),
    // also on the name itself and on the mark; without one: only choose the view.
    let copy = at_text(&out, "a.takmcopy");
    assert_eq!(click(copy.center(), false, &mut folded), Some(EditorAction::ToggleShown(17, 0, 0)));
    assert_eq!(click(pos2(copy.left() + 2.0, copy.center().y), false, &mut folded), Some(EditorAction::ToggleShown(17, 0, 0)));
    assert_eq!(click(raw.center(), false, &mut folded), Some(EditorAction::ToggleShown(17, 0, 1)));
    assert_eq!(click(pos2(MARK_X, raw.center().y), false, &mut folded), Some(EditorAction::ToggleShown(17, 0, 1)));
    assert_eq!(click(c.center(), false, &mut folded), Some(EditorAction::Activate(17, 2)));
    assert_eq!(click(pos2(MARK_X, c.center().y), false, &mut folded), Some(EditorAction::Activate(17, 2)));
    // Hidden or still being read: the same (the app does what the name tag does then).
    let mut odd = sample();
    odd[0].entries[1].hidden = true;
    odd[0].entries[0].loading = true;
    run(&ctx, &odd, false, &mut folded, None, false);
    let (o, _) = run(&ctx, &odd, false, &mut folded, None, false);
    for (text, which) in [("a.takm …copy", 0), ("a.tak · Hiddenraw", 1)] {
        let at = at_text(&o, text).center();
        run(&ctx, &odd, false, &mut folded, Some(at), false);
        assert_eq!(run(&ctx, &odd, false, &mut folded, Some(at), true).1, Some(EditorAction::ToggleShown(17, 0, which)), "{text}");
    }
    let x_of = |r: Rect| pos2(CLOSE_X, r.center().y);
    assert_eq!(click(x_of(at_text(&out, "a.takmcopy")), false, &mut folded), Some(EditorAction::Close(17, 0)));
    assert_eq!(click(x_of(raw), false, &mut folded), Some(EditorAction::OverlayOff(17, 0, 0)));
    assert_eq!(click(x_of(c), false, &mut folded), Some(EditorAction::Close(17, 2)));
    let add = at_text(&out, ADD_FOLDER).center();
    assert_eq!(click(add, false, &mut folded), Some(EditorAction::AddFolder(PathBuf::from("/x/S02"))));
    // WORKSPACE full: the button is dim and says why instead.
    let (full, _) = run(&ctx, &groups, true, &mut folded, None, false);
    assert_eq!(texts(&full).into_iter().find(|t| t.1 == ADD_FOLDER).unwrap().2, FG_DIM);
    assert_eq!(click(add, true, &mut folded), Some(EditorAction::Full));
    // The header folds the section and opens it again.
    let header = at_text(&out, "OPEN EDITORS (3)").center();
    assert_eq!(click(header, false, &mut folded), None);
    assert!(folded);
    let (out, _) = run(&ctx, &groups, false, &mut folded, None, false);
    assert_eq!(texts(&out).into_iter().map(|t| t.1).collect::<Vec<_>>(), vec!["OPEN EDITORS (3)"]);
    click(header, false, &mut folded);
    assert!(!folded);
}

#[test]
fn hidden_and_loading_files_say_so_and_a_narrow_panel_cuts_the_name_not_the_buttons() {
    let mut e = entry("/w/raw/a.tak", Some(1), true);
    e.hidden = true;
    assert_eq!(row_text(&e), ("a.tak · Hidden".to_owned(), "raw".to_owned()));
    e.hidden = false;
    e.loading = true;
    assert_eq!(row_text(&e).0, "a.tak …");
    // Narrow: 150 points wide.
    let ctx = egui::Context::default();
    let groups = vec![Group { tab_id: 17, tab_name: "tab1".into(), view_index: 0, slot: 0, active: true, entries: vec![entry("/x/S02/S01_perturb_20_001_very_long_name.takm", None, true)] }];
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(150.0, 300.0));
    let mut folded = false;
    let out = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| show(ui, &groups, false, &mut folded));
    });
    let add = at_text(&out, ADD_FOLDER);
    assert!(add.right() <= 150.0 && add.left() > NAME_X, "{add:?}");
    let name = texts(&out).into_iter().find(|t| t.1.ends_with(".takm")).unwrap();
    assert!(name.1.contains('…'), "(a few first letters,) …, the whole ending: {}", name.1);
    assert_eq!(crosses(&out), 1);
}

#[test]
fn middle_cut_keeps_the_start_and_the_whole_ending() {
    let n = "000000_S01_perturb_20_001.takm";
    assert_eq!(middle_cut(n, 99), n);
    assert_eq!(middle_cut(n, 18), "000000_S01_p…20_001.takm");
    assert_eq!(middle_cut(n, 2), "00….takm");
    assert_eq!(middle_cut(n, 0), "….takm");
    assert_eq!(middle_cut("a.b.tak", 0), "….tak", "only the last ending");
    assert_eq!(middle_cut("noending", 3), "no…g");
    // `fit` with a fake ruler: 1 point per character.
    let w = |s: &str| s.chars().count() as f32;
    assert_eq!(fit(n, "", 7.0, 40.0, w), (n.to_owned(), true));
    assert_eq!(fit(n, "", 7.0, 32.0, w), (n.to_owned(), false), "the folder goes first");
    assert_eq!(fit(n, " · Hidden", 7.0, 20.0, w), (format!("{}…1.takm · Hidden", &n[..4]), false));
    assert_eq!(fit(n, "", 0.0, 1.0, w), ("….takm".to_owned(), false), "never less than the ending");
}

/// A frame of a single view's rows (outside WORKSPACE, so with the button) at `width` points.
fn at_width(ctx: &egui::Context, entries: Vec<Entry>, width: f32) -> egui::FullOutput {
    let groups = vec![Group { tab_id: 17, tab_name: "tab1".into(), view_index: 0, slot: 0, active: false, entries }];
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 300.0));
    let mut folded = false;
    let mut out = None;
    for _ in 0..2 {
        out = Some(ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| show(ui, &groups, false, &mut folded));
        }));
    }
    out.unwrap()
}

/// The ends of the × lines.
fn cross_points(out: &egui::FullOutput) -> Vec<egui::Pos2> {
    fn walk(shape: &egui::Shape, found: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == egui::epaint::ColorMode::Solid(CLOSE_FG) => found.extend(points),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found
}

#[test]
fn a_long_name_gives_up_the_folder_then_its_middle_and_keeps_its_ending_and_the_buttons() {
    let ctx = egui::Context::default();
    let takm = "/x/review/000000_S01_perturb_20_001.takm";
    let tak = "/x/raw/000000_S01_perturb_20_001.tak";
    let rows = |hidden: bool| {
        let mut a = entry(takm, Some(0), true);
        a.hidden = hidden;
        vec![a, entry(tak, Some(1), true)]
    };
    // The two names as painted (name, then the folder when shown), top to bottom.
    let names = |out: &egui::FullOutput| -> Vec<(Rect, String)> { texts(out).into_iter().filter(|t| t.1.contains(".tak")).map(|t| (t.0, t.1)).collect() };
    let shown = |out: &egui::FullOutput| -> Vec<String> { names(out).into_iter().map(|n| n.1).collect() };
    // Wide: the whole name and the folder.
    let out = at_width(&ctx, rows(false), 600.0);
    assert_eq!(shown(&out), vec!["000000_S01_perturb_20_001.takmreview", "000000_S01_perturb_20_001.takraw"]);
    // Medium: the whole name, no folder.
    let out = at_width(&ctx, rows(false), 350.0);
    assert_eq!(shown(&out), vec!["000000_S01_perturb_20_001.takm", "000000_S01_perturb_20_001.tak"]);
    // Narrow: cut in the middle, start and whole ending kept; " · 숨김" too.
    let out = at_width(&ctx, rows(true), 260.0);
    let s = shown(&out);
    let name = takm.rsplit('/').next().unwrap();
    assert!(s[0].starts_with(&name[..2]) && s[0].contains('…') && s[0].ends_with(".takm · Hidden"), "{}", s[0]);
    assert!(s[1].starts_with("0000") && s[1].contains('…') && s[1].ends_with("_001.tak"), "{}", s[1]);
    let mut last = usize::MAX;
    for width in [600.0, 420.0, 320.0, 260.0, 220.0, 200.0, 180.0, 160.0, 150.0, 130.0] {
        let out = at_width(&ctx, rows(true), width);
        let buttons: Vec<Rect> = texts(&out).into_iter().filter(|x| x.1 == ADD_FOLDER).map(|x| x.0).collect();
        let n = names(&out);
        assert_eq!((buttons.len(), n.len()), (2, 2), "both rows with their buttons at {width}");
        for ((r, s), b) in n.iter().zip(&buttons) {
            assert!(b.left() > NAME_X && b.right() <= width, "button inside the row at {width}: {b:?}");
            assert!(s.contains(".tak"), "ending kept at {width}: {s}");
            // Only "…" + ending (the least) may be wider than the room; it is clipped there.
            if !s.starts_with('…') {
                assert!(r.right() <= b.left() - 6.0 + 0.5, "the name ends before the button at {width}: {s}");
            }
        }
        assert!(n[0].1.contains(".takm · Hidden"), "suffix kept at {width}: {}", n[0].1);
        assert!(!n[1].1.contains(".takm"), "{}", n[1].1);
        let pts = cross_points(&out);
        assert_eq!(pts.len(), 8, "two × at {width}");
        assert!(pts.iter().all(|p| p.x > 0.0 && p.x < NAME_X), "× inside the row at {width}");
        let len = n[0].1.chars().count();
        assert!(len <= last, "never longer when narrower: {width} {}", n[0].1);
        last = len;
    }
}
