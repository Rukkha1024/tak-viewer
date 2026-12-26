use super::*;
use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

fn label(index: u8, present: bool) -> LabelRow {
    LabelRow {
        key: Some(LabelKey {
            parent: [7; 16],
            slot: index as i32 + 1,
        }),
        track_uid: Some([index; 16]),
        has_samples: true,
        name: format!("L{index:02}"),
        file_index: usize::from(index),
        moved: false,
        color: theme::ACCENT,
        fill_pct: 90.0,
        present,
        selected: false,
        primary: false,
    }
}

fn state(count: u8) -> LabelingState {
    let mut labels: Vec<_> = (0..count).map(|i| label(i, i != 2)).collect();
    if count > 2 {
        labels[2].selected = true;
        labels[2].primary = true;
    }
    LabelingState {
        assets: vec![AssetChoice {
            uid: [7; 16],
            name: "Asset".into(),
        }],
        groups: vec![LabelGroup {
            id: 1,
            asset_uid: Some([7; 16]),
            order_scope: Some("set:Asset".into()),
            title: "Asset · Markers".into(),
            collapsed: false,
            labels,
        }],
        unlabeled: vec![UnlabeledRow {
            uid: [99; 16],
            name: "Unlabeled 99".into(),
            fill_pct: 99.8,
            present: false,
            selected: false,
            primary: false,
        }],
        armed: (count > 2).then_some(LabelKey {
            parent: [7; 16],
            slot: 3,
        }),
        selected_labeled_count: usize::from(count > 2),
        ..Default::default()
    }
}

fn draw(
    ctx: &egui::Context,
    state: &LabelingState,
    width: f32,
    events: Vec<Event>,
) -> (egui::FullOutput, Option<LabelingAction>) {
    draw_with_reorder(ctx, state, width, events, Reorder::default())
}

fn draw_with_reorder(
    ctx: &egui::Context,
    state: &LabelingState,
    width: f32,
    events: Vec<Event>,
    reorder: Reorder,
) -> (egui::FullOutput, Option<LabelingAction>) {
    let modifiers = events
        .iter()
        .filter_map(|event| match event {
            Event::PointerButton { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .last()
        .unwrap_or_default();
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 900.0))),
        focused: true,
        modifiers,
        events,
        ..Default::default()
    };
    let mut action = None;
    let output = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            action = show(ui, state, reorder);
        });
    });
    (output, action)
}

pub(super) struct Painted {
    pub(super) text: String,
    pub(super) glyphs: String,
    pub(super) size: f32,
    pub(super) rect: Rect,
    pub(super) color: Color32,
    pub(super) clip: Rect,
    pub(super) elided: bool,
}

pub(super) fn texts(output: &egui::FullOutput) -> Vec<Painted> {
    fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Painted>) {
        match shape {
            egui::Shape::Text(t) => out.push(Painted {
                text: t.galley.text().to_owned(),
                glyphs: t.galley.rows.iter().flat_map(|r| r.glyphs.iter().map(|g| g.chr)).collect(),
                size: t.galley.job.sections.first().map_or(0., |s| s.format.font_id.size),
                rect: Rect::from_min_size(t.pos, t.galley.size()),
                clip,
                color: t
                    .galley
                    .job
                    .sections
                    .first()
                    .map_or(t.fallback_color, |s| s.format.color),
                elided: t.galley.elided,
            }),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for shape in &output.shapes {
        walk(&shape.shape, shape.clip_rect, &mut found);
    }
    found
}

fn click(
    ctx: &egui::Context,
    state: &LabelingState,
    name: &str,
    modifiers: Modifiers,
    button: PointerButton,
) -> Option<LabelingAction> {
    let (output, _) = draw(ctx, state, 440.0, vec![]);
    let found = texts(&output);
    let at = found
        .iter()
        .find(|item| item.text == name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .rect
        .center();
    click_at(ctx, state, at, modifiers, button)
}

fn click_at(ctx: &egui::Context, state: &LabelingState, at: egui::Pos2,
    modifiers: Modifiers, button: PointerButton) -> Option<LabelingAction> {
    let event = |pressed| Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers,
    };
    draw(ctx, state, 440.0, vec![Event::PointerMoved(at)]);
    draw(ctx, state, 440.0, vec![event(true)]);
    draw(ctx, state, 440.0, vec![event(false)]).1
}

fn free_rows(n: u8) -> LabelingState {
    let mut st = state(2);
    st.unlabeled = (0..n).map(|i| UnlabeledRow {
        uid: [i; 16], name: format!("Free {i}"), fill_pct: (i ^ 1) as f32,
        ..st.unlabeled[0].clone()
    }).collect();
    st
}

#[test]
fn free_list_columns_read_down_left_first() {
    let painted = texts(&draw(&egui::Context::default(), &free_rows(5), 440., vec![]).0);
    let pos = |name| painted.iter().find(|t| t.text == name).unwrap().rect.center();
    assert_eq!(pos("Free 0").y, pos("Free 3").y);
    assert!(pos("Free 3").x > pos("Free 0").x + 150.);
    assert!(pos("Free 2").y > pos("Free 4").y);
}

#[test]
fn free_list_narrow_cells_keep_numbers() {
    let mut st = free_rows(2);
    st.unlabeled[0].name = "Unlabeled 5060".into();
    st.unlabeled[1].name = "Unlabeled 5090".into();
    let painted = texts(&draw(&egui::Context::default(), &st, 276., vec![]).0);
    for id in ["5060", "5090"] {
        assert!(painted.iter().any(|t| t.text == id && !t.elided));
    }
}

#[test]
fn controls_and_list_boundary_ignore_population() {
    for width in [376., 388., 404.] {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut boundary = None;
        for n in [0, 2, 100] {
            let items = texts(&draw(&ctx, &free_rows(n), width + 16., vec![]).0);
            let at = |name| items.iter().find(|t| t.text == name).unwrap().rect;
            let y = at("QuickLabel  Q").center().y;
            for name in ["Unlabel  Shift+D", "←", "→", "Increment", "Reorder: Off"] {
                assert!((at(name).center().y - y).abs() < 2. && at(name).right() <= width + 8.);
            }
            assert!(!items.iter().any(|t| t.text.contains("Select Mode") || t.text.contains("Red = missing")));
            for name in [RANGE_TITLE, "Max Spike", "Max Gap", "All"] {
                assert!(items.iter().any(|t| t.text == name && !t.elided));
            }
            let top = at("Unlabeled Markers").top();
            assert_eq!(*boundary.get_or_insert(top), top);
        }
    }
    assert_eq!(list_heights(600., DEFAULT_SPLIT), (409., 191.));
    assert_eq!(list_heights(600., -1.), (80., 520.));
    assert_eq!(list_heights(600., 2.), (520., 80.));
}

#[test]
fn splitter_drag_resizes_both_viewports_and_stops_at_four_rows() {
    let ctx = egui::Context::default();
    let st = free_rows(100);
    let frame = |split: &mut f32, events| ctx.run(RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(440., 900.))),
        focused: true, events, ..Default::default()
    }, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            show_with_split(ui, &st, Reorder::default(), split);
        });
    });
    let mut split = DEFAULT_SPLIT;
    let out = frame(&mut split, vec![]);
    let at = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.rect.size() == vec2(36., 3.) => Some(r.rect.center()),
        _ => None,
    }).unwrap();
    let hover = frame(&mut split, vec![Event::PointerMoved(at)]);
    assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::ResizeVertical);
    frame(&mut split, vec![Event::PointerButton {
        pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE,
    }]);
    frame(&mut split, vec![Event::PointerMoved(at + vec2(0., 800.))]);
    assert!(split > 0.8 && split < 0.9, "{split}");
    frame(&mut split, vec![Event::PointerMoved(at - vec2(0., 800.))]);
    assert!(split > 0.1 && split < 0.2, "{split}");
}

#[test]
fn free_list_grows_past_six_rows() {
    let ctx = egui::Context::default();
    let state = free_rows(100);
    let painted = texts(&draw(&ctx, &state, 440., vec![]).0);
    let visible = |t: &Painted| t.clip.contains_rect(t.rect);
    let mut rows: Vec<i32> = painted.iter().filter(|t| t.text.starts_with("Free ") && visible(t)).map(|t| t.rect.top().round() as i32).collect();
    rows.sort_unstable();
    rows.dedup();
    assert!(rows.len() > 6, "{} rows before scrolling", rows.len());
    let first = painted.iter().find(|t| t.text == "Free 0" && visible(t)).unwrap();
    let at = first.clip.center();
    let scroll = |delta| {
        draw(&ctx, &state, 440., vec![Event::PointerMoved(at), Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: vec2(0., delta), modifiers: Modifiers::NONE,
        }]);
        for _ in 0..30 {
            draw(&ctx, &state, 440., vec![]);
        }
        texts(&draw(&ctx, &state, 440., vec![]).0)
    };
    // The deeper named list takes some rows, but the Unlabeled viewport still scrolls.
    let painted = scroll(-80.);
    assert!(painted.iter().any(|t| t.text == "Free 12" && visible(t)));
    let painted = scroll(-1000.);
    assert!(painted.iter().any(|t| t.text == "Free 99" && visible(t)));
    assert!(!painted.iter().any(|t| t.text == "Free 0" && visible(t)));
}

#[test]
fn free_list_percent_cycles_both_columns() {
    let mut st = free_rows(4);
    let ctx = egui::Context::default();
    for (col, order) in [(1, [1,0,3,2]), (0, [2,3,0,1]), (1, [0,1,2,3])] {
        let painted = texts(&draw(&ctx, &st, 440., vec![]).0);
        let at = painted.iter().filter(|t| t.text == "%").nth(2 + col).unwrap().rect.center();
        let action = click_at(&ctx, &st, at, Modifiers::NONE, PointerButton::Primary);
        assert_eq!(action, Some(LabelingAction::SortUnlabeled));
        st.cycle_unlabeled_sort();
        assert_eq!(st.track_order(MarkerList::Unlabeled), order.map(|i| [i; 16]));
    }
}

// live2 §1, shots 12–18.
#[test]
fn live2_right_initial_and_clickable_coverage() {
    let mut st = state(5);
    st.groups[0].labels[1].name = "RBAK".into();
    st.groups[0].labels[3].name = "RFHD".into();
    for (row, pct) in st.groups[0].labels.iter_mut().zip([50., 90., 10., 20., 80.]) {
        row.fill_pct = pct;
    }
    let ctx = egui::Context::default();
    for (header, left) in [("%", [2,0,4]), ("%", [4,0,2]), ("%", [2,0,4]), ("Label", [0,2,4])] {
        let action = click(&ctx, &st, header, Modifiers::NONE, PointerButton::Primary);
        let Some(LabelingAction::SortColumn(column)) = action else { panic!("{action:?}") };
        assert_eq!(column, (header == "%").then_some(0));
        st.sort_column(column);
        let order = [left[0], left[1], left[2], 1, 3];
        assert_eq!(ordered_labels(&st, 2), order.map(|i: usize| st.groups[0].labels[i].key.unwrap()));
        assert_eq!(list_rows(&st, 2), [
            ListRow::Group(0),
            ListRow::Labels([Some((0,left[0])), Some((0,1))]),
            ListRow::Labels([Some((0,left[1])), Some((0,3))]),
            ListRow::Labels([Some((0,left[2])), None]),
        ]);
    }
    st.groups[0].labels[0].name = "RASI".into();
    assert_eq!(list_rows(&st, 2).last(), Some(&ListRow::Labels([None, Some((0,3))])));
}

/// Shift range and the S / A keys read this order, so it must be what is painted.
#[test]
fn displayed_order_is_the_painted_order_with_sort_saved_order_search_and_folds() {
    const NAMES: [&str; 8] = ["LFHD", "RFHD", "LBHD", "RBHD", "LSHO", "RSHO", "LKNE", "RKNE"];
    for case in 0..32 {
        let [narrow, saved, sorted, search, conventional] = [1, 2, 4, 8, 16].map(|bit| case & bit != 0);
        let ctx = egui::Context::default();
        let mut st = state(NAMES.len() as u8);
        for (i, (row, name)) in st.groups[0].labels.iter_mut().zip(NAMES).enumerate() {
            row.name = name.into();
            row.fill_pct = [40., 10., 30., 80., 20., 60., 70., 50.][i];
            row.has_samples = true;
        }
        st.definition_order = false;
        if conventional { st.groups[0].order_scope = Some(crate::model::marker_order::CONVENTIONAL.into()); }
        if saved { st.saved_columns = Some([["LKNE", "RFHD", "LFHD", "LBHD"], ["RKNE", "LSHO", "RBHD", "RSHO"]].map(|c| c.map(String::from).to_vec())); }
        if sorted { st.coverage_sort = [Some(false), Some(true)]; }
        if search { st.filter = "h".into(); }
        let painted = texts(&draw(&ctx, &st, if narrow { 230. } else { 440. }, vec![]).0);
        // The search box holds "h" only, so every full name is a row.
        let mut rows: Vec<_> = painted.iter().filter(|t| NAMES.contains(&t.text.as_str()))
            .map(|t| ((t.rect.left() / 100.) as i32, t.rect.top() as i32, t.text.clone())).collect();
        rows.sort();
        let rows: Vec<_> = rows.into_iter().map(|r| r.2).collect();
        let names = |st: &LabelingState, hidden| st.displayed_order(hidden).into_iter().map(|row| row.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&st, false), rows, "case {case}");
        let all = names(&st, true);
        assert_eq!(all.len(), NAMES.len());
        assert_eq!(all.iter().filter(|n| rows.contains(n)).cloned().collect::<Vec<_>>(), rows, "case {case}: hidden rows only come between");
        st.filter.clear();
        st.groups[0].collapsed = true;
        assert_eq!((names(&st, false).len(), names(&st, true)), (0, all), "case {case}: a fold hides, it does not move");
    }
}

#[test]
fn conventional_pointer_crosses_columns_and_appends() {
    let ctx = egui::Context::default();
    let mut st = state(4);
    st.groups[0].order_scope = Some(crate::model::marker_order::CONVENTIONAL.into());
    for (row, name) in st.groups[0].labels.iter_mut().zip(["LFHD","LBHD","RBHD","RFHD"]) {
        row.name = name.into();
    }
    let reorder = Reorder { enabled: true, file_id: 3, ..Default::default() };
    let draw = |events| draw_with_reorder(&ctx, &st, 340., events, reorder);
    let painted = texts(&draw(vec![]).0);
    let point = |name| painted.iter().find(|item| item.text == name).unwrap().rect.center();
    assert!(point("RBHD").x > point("LFHD").x);
    assert_eq!(st.move_column([7;16], "LFHD", 0, Some("LBHD")).unwrap()[0], ["LBHD","LFHD"]);
    let button = |pos, pressed| Event::PointerButton {
        pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
    };
    for (name, target, side, before) in [
        ("LFHD", point("RFHD"), 1, Some("RFHD")),
        ("RBHD", point("LFHD"), 0, Some("LFHD")),
        ("LBHD", point("RFHD") + vec2(0., ROW_H), 1, None),
    ] {
        let source = point(name);
        draw(vec![Event::PointerMoved(source)]);
        draw(vec![button(source, true)]);
        draw(vec![Event::PointerMoved(target)]);
        assert_eq!(draw(vec![button(target, false)]).1, Some(LabelingAction::MoveColumn {
            parent: [7;16], name: name.into(), side, before: before.map(str::to_owned),
        }));
    }
}

#[test]
fn reorder_drags_between_columns_and_ignores_row_clicks_and_other_groups() {
    let ctx = egui::Context::default();
    let mut st = state(5);
    st.groups[0].labels.swap(0, 1);
    crate::model::marker_order::mark_moved(&mut st.groups[0].labels);
    st.groups.push(LabelGroup {
        id: 2,
        asset_uid: None,
        order_scope: Some("extra".into()),
        title: "Extra Markers".into(),
        collapsed: false,
        labels: vec![LabelRow { file_index: 0, ..label(9, true) }],
    });
    let reorder = Reorder { enabled: true, file_id: 3, ..Default::default() };
    let draw = |events| draw_with_reorder(&ctx, &st, 440.0, events, reorder);
    let (output, _) = draw(vec![]);
    let painted = texts(&output);
    assert_eq!(painted.iter().filter(|item| item.text == "Moved").count(), 1);
    assert!(painted.iter().all(|item| item.text != "Unlabeled 99"));
    let point = |name| painted.iter().find(|item| item.text == name).unwrap().rect.center();
    let source = point("L03");
    let first = point("L01") - vec2(0.0, 4.0);
    assert!(source.x > first.x, "drag starts in the right column");
    let button = |pos, pressed| Event::PointerButton {
        pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
    };
    draw(vec![Event::PointerMoved(source)]);
    assert_eq!(draw(vec![button(source, true)]).1, None);
    assert_eq!(draw(vec![button(source, false)]).1, None);
    for (target, expected) in [
        (point("L09"), None),
        (first, Some(LabelingAction::MoveLabel { group: 1, source: 3, boundary: 0 })),
    ] {
        draw(vec![Event::PointerMoved(source)]);
        assert_eq!(draw(vec![button(source, true)]).1, None);
        draw(vec![Event::PointerMoved(target)]);
        assert_eq!(draw(vec![button(target, false)]).1, expected);
    }
    let done = point("Done");
    draw(vec![Event::PointerMoved(done)]);
    draw(vec![button(done, true)]);
    assert_eq!(draw(vec![button(done, false)]).1, Some(LabelingAction::SetReorder(false)));
}

#[test]
fn order_menu_aligns_to_icon_and_dispatches_both_actions() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.0);
    let st = state(5);
    let reorder = Reorder {
        enabled: true,
        can_reset: true,
        can_add: true,
        ..Default::default()
    };
    let draw = |reorder, events| draw_with_reorder(&ctx, &st, 515.0, events, reorder);
    let click_at = |reorder, pos| {
        let button = |pressed| Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        };
        draw(reorder, vec![Event::PointerMoved(pos)]);
        draw(reorder, vec![button(true)]);
        draw(reorder, vec![button(false)]).1
    };

    let (out, _) = draw(reorder, vec![]);
    let options = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Path(path) if path.points.len() == 3 && path.stroke.width == 1.3
            && path.points[0].x < path.points[1].x && path.points[1].x < path.points[2].x =>
        {
            Some(path.points[1] - vec2(4.0, 5.0))
        }
        _ => None,
    }).expect("painted down arrow");
    let search = texts(&out).into_iter().find(|t| t.text == "Search").unwrap();
    assert!(options.x > 470.0 && options.x > search.rect.right());
    assert!((options.y - search.rect.center().y).abs() < 2.0);
    for (item, expected) in [
        ("Use file order", LabelingAction::UseFileOrder),
        ("Add names from open files", LabelingAction::AddOpenNames),
    ] {
        assert!(!texts(&draw(reorder, vec![]).0).iter().any(|t| t.text == item));
        assert_eq!(click_at(reorder, options), None);
        let (out, _) = draw(reorder, vec![]);
        let picked = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.fill == theme::PICKED_ROW && r.rect.center().distance(options) < 1.0));
        assert!(picked, "open Order options icon is highlighted");
        let popup = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Vec(shapes) => Some(shapes),
            _ => None,
        }).find_map(|shapes| match shapes.as_slice() {
            [_, egui::Shape::Rect(frame)] if frame.rect.top() > options.y
                && (frame.rect.width() - 200.0).abs() < 3.0 => Some(frame.rect),
            _ => None,
        }).expect("floating menu frame with shadow");
        assert!((popup.right() - (options.x + 12.0)).abs() < 2.0, "{popup:?} vs {options:?}");
        let pos = texts(&out).iter().find(|t| t.text == item)
            .unwrap_or_else(|| panic!("missing {item} in Order options")).rect.center();
        assert_eq!(click_at(reorder, pos), Some(expected));
    }
}

#[test]
fn conventional_pairs_with_and_without_extras() {
    let mut st = state(39);
    st.groups[0].order_scope = Some("set:Conventional Full Body (39)".into());
    let left = "LFHD LBHD C7 T10 RBAK LSHO LUPA LELB LFRM LWRB LWRA LFIN LPSI LASI LTHI LKNE LTIB LANK LHEE LTOE";
    let right = "RBHD RFHD CLAV STRN RSHO RUPA RELB RFRM RWRB RWRA RFIN RPSI RASI RTHI RKNE RTIB RANK RHEE RTOE";
    for (row, name) in st.groups[0].labels.iter_mut().rev().zip(left.split_whitespace().chain(right.split_whitespace())) {
        row.name = name.into();
    }
    let columns = |s: &LabelingState, n| {
        let mut sides = [Vec::new(), Vec::new()];
        for row in list_rows(s, n) {
            if let ListRow::Labels(cells) = row {
                for (side, cell) in sides.iter_mut().zip(cells) {
                    if let Some((g, i)) = cell { side.push(s.groups[g].labels[i].name.clone()); }
                }
            }
        }
        sides.map(|v| v.join(" "))
    };
    assert_eq!(columns(&st, 2), [left, right]);
    assert!(columns(&st, 1)[0].starts_with("LFHD RBHD LBHD RFHD C7 CLAV T10 STRN RBAK RSHO "));
    let mut extra = state(8).groups.remove(0);
    extra.order_scope = Some("extra".into());
    for (row, name) in extra.labels.iter_mut().zip("LUArm_3 RUArm_3 LShin_3 LFoot_3 RShin_3 RFoot_3 LFoot_4 RFoot_4".split_whitespace()) {
        row.name = name.into();
    }
    st.groups.insert(0, extra);
    assert_eq!(columns(&st, 2), [format!("{left} LUArm_3 LShin_3 LFoot_3 LFoot_4"), format!("{right} RUArm_3 RShin_3 RFoot_3 RFoot_4")]);
    st.groups[1].labels.retain(|r| r.name != "RBHD");
    assert!(columns(&st, 2)[1].starts_with("RFHD CLAV STRN "));
    st.groups[1].order_scope = Some("set:Other".into());
    assert!(columns(&st, 2)[1].contains("RBAK"));
}

#[test]
fn column_major_order_filter_and_fold_use_existing_layout_rules() {
    let mut st = state(5);
    st.groups[0].labels[3].name = "R3".into();
    st.groups[0].labels[4].name = "R4".into();
    assert_eq!((label_columns(259.9), label_columns(260.0)), (1, 2));
    let layout: Vec<_> = list_rows(&st, 2)
        .iter()
        .filter_map(|row| match *row {
            ListRow::Labels([Some((_, left)), right]) => Some((left, right.map(|(_, i)| i))),
            _ => None,
        })
        .collect();
    assert_eq!(layout, [(0, Some(3)), (1, Some(4)), (2, None)]);
    assert_eq!(list_rows(&st, 1).len(), 6);
    st.groups[0].collapsed = true;
    assert_eq!(list_rows(&st, 2).len(), 1);
    st.asset_filter = Some([8; 16]);
    assert!(list_rows(&st, 2).is_empty());
}

#[test]
fn search_reveals_folded_matches_and_step_increment_order_matches_the_visible_list() {
    let mut st = state(5);
    for (row, name) in st.groups[0].labels.iter_mut().zip(["keep A", "skip", "Keep B", "keep C", "other"]) {
        row.name = name.into();
    }
    st.groups[0].collapsed = true;
    assert!(visible_labels(&st).is_empty());
    st.filter = "  KEEP  ".into();
    assert_eq!(list_rows(&st, 2), list_rows(&st, 1));
    assert_eq!(visible_labels(&st), [0, 2, 3].map(|i| st.groups[0].labels[i].key.unwrap()));
    st.asset_filter = Some([8; 16]);
    assert!(visible_labels(&st).is_empty());
    st.asset_filter = None;
    st.filter = "missing".into();
    assert!(list_rows(&st, 2).is_empty());
}

#[test]
fn search_filters_both_lists_but_totals_include_declarations_and_ignore_filters() {
    let ctx = egui::Context::default();
    let mut st = state(5);
    st.groups[0].labels[4].track_uid = None;
    st.groups[0].labels[4].present = false;
    let out = draw(&egui::Context::default(), &st.clone(), 440.0, vec![]).0;
    let painted = texts(&out);
    for coverage in ["5", "3 / 5 at frame 0"] {
        assert!(painted.iter().any(|t| t.text == coverage), "missing {coverage}");
    }
    assert!(!painted.iter().any(|t| t.text == "3 / 4"));
    st.filter = "unlabeled".into();
    let out = draw(&ctx, &st, 440.0, vec![]).0;
    let painted = texts(&out);
    assert!(painted.iter().any(|t| t.text == "3 / 5 at frame 0"));
    assert!(painted.iter().any(|t| t.text == "Unlabeled 99"));
    assert!(!painted.iter().any(|t| t.text == "L00"));
    st.filter = "L00".into();
    let out = draw(&ctx, &st, 440.0, vec![]).0;
    let painted = texts(&out);
    assert!(painted.iter().any(|t| t.text == "3 / 5 at frame 0"));
    assert!(!painted.iter().any(|t| t.text == "Unlabeled 99"));
}

#[test]
fn search_field_accepts_typing_and_keeps_text_field_undo() {
    let ctx = egui::Context::default();
    let mut st = state(5);
    let draw = |ctx: &egui::Context, st: &LabelingState, width, events| {
        draw_with_reorder(ctx, st, width, events, Reorder { enabled: true, ..Default::default() })
    };
    let out = draw(&ctx, &st, 440.0, vec![]).0;
    let pos = texts(&out).into_iter().find(|t| t.text == "Search").unwrap().rect.center();
    for pressed in [true, false] {
        draw(&ctx, &st, 440.0, vec![Event::PointerMoved(pos), Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        }]);
    }
    assert!(ctx.wants_keyboard_input());
    assert_eq!(draw(&ctx, &st, 440.0, vec![Event::Text("L00".into())]).1,
        Some(LabelingAction::SetFilter("L00".into())));
    st.filter = "L00".into();
    let _ = draw(&ctx, &st, 440.0, vec![]);
    let painted = texts(&draw(&ctx, &st, 440.0, vec![]).0);
    assert!(painted.iter().any(|t| t.text == "L00"));
    assert!(!painted.iter().any(|t| t.text == "L01"));
    let undo = Event::Key {
        key: egui::Key::Z, physical_key: None, pressed: true, repeat: false,
        modifiers: Modifiers { ctrl: true, command: true, ..Default::default() },
    };
    assert_eq!(draw(&ctx, &st, 440.0, vec![undo]).1,
        Some(LabelingAction::SetFilter(String::new())));
}

#[test]
fn scroll_reveals_target_by_key_or_track() {
    for (case, key, free) in [("label key", true, false), ("extra UID", false, false), ("free UID", false, true)] {
        let ctx = egui::Context::default();
        let mut st = state(200);
        if key { theme::apply(&ctx); } else {
            for row in &mut st.groups[0].labels { row.key = None; }
        }
        if free {
            st.unlabeled = st.groups.remove(0).labels.into_iter().map(|row| UnlabeledRow {
                uid: row.track_uid.expect(case), name: row.name, fill_pct: row.fill_pct,
                present: row.present, selected: row.selected, primary: row.primary,
            }).collect();
        }
        let before = draw(&ctx, &st, 440.0, vec![]).0;
        assert!(!texts(&before).iter().any(|t| t.text == "L180"), "{case}");
        if key { st.scroll_to = st.groups[0].labels[180].key; }
        else { st.scroll_to_track = Some([180; 16]); }
        let painted = texts(&draw(&ctx, &st, 440.0, vec![]).0);
        let target = painted.iter().find(|t| t.text == "L180").expect(case);
        assert!(target.clip.contains_rect(target.rect), "{case}");
        if key {
            assert!(painted.iter().filter(|t| t.text.starts_with('L') && t.text.len() == 4).count() < 60, "{case}");
        }
    }
}

#[test]
fn headless_rows_keep_red_absence_separate_from_selection_and_clip_names() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(5);
    st.groups[0].labels[3].name = "R03".into();
    st.groups[0].labels[0].name = "A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz".into();
    let (output, _) = draw(&ctx, &st, 440.0, vec![]);
    let labels = texts(&output);
    let find = |name: &str| {
        labels
            .iter()
            .find(|item| item.text == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    assert_eq!(find("L02").color, theme::LABEL_ABSENT);
    assert_eq!(find("Unlabeled 99").color, theme::LABEL_ABSENT);
    assert_eq!(find("R03").color, theme::LABEL_TRACKED);
    assert!(
        (find("R03").rect.top()
            - find("A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz")
                .rect
                .top())
        .abs()
            < 0.5
    );
    let long = find("A_very_long_marker_name_abcdefghijklmnopqrstuvwxyz");
    assert!(long.elided && long.rect.right() <= long.clip.right() + 0.5);
    assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == theme::SELECT_PRIMARY.gamma_multiply(0.28) && r.rect.contains(find("L02").rect.center()))));
    assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == theme::ACCENT && r.rect.contains(find("L02").rect.center()))));
}

#[test]
fn armed_outline_preserves_primary_secondary_and_unselected_row_backgrounds() {
    let ctx = egui::Context::default();
    let mut st = state(5);
    st.groups[0].labels[0].selected = true;
    for armed in [2, 0, 1] {
        st.armed = st.groups[0].labels[armed].key;
        let out = draw(&ctx, &st, 440.0, vec![]).0;
        let painted = texts(&out);
        for (index, background) in [(0, theme::SELECT_SECONDARY.gamma_multiply(0.22)), (2, theme::SELECT_PRIMARY.gamma_multiply(0.28))] {
            let name = format!("L{index:02}");
            let center = painted.iter().find(|t| t.text == name).unwrap().rect.center();
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == background && r.rect.contains(center))));
        }
        let name = format!("L{armed:02}");
        let center = painted.iter().find(|t| t.text == name).unwrap().rect.center();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == theme::ACCENT && r.rect.contains(center))));
    }
}

#[test]
fn headless_clicks_return_stable_ids() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let st = state(5);
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    assert_eq!(
        click(&ctx, &st, "L03", ctrl, PointerButton::Primary),
        Some(LabelingAction::SelectTracks {
            list: MarkerList::Named, uid: Some([3; 16]), gesture: SelectionGesture::Toggle
        })
    );
    assert_eq!(
        click(
            &ctx,
            &st,
            "Unlabeled 99",
            Modifiers::NONE,
            PointerButton::Primary
        ),
        Some(LabelingAction::SelectUnlabeled {
            uid: [99; 16],
            additive: false
        })
    );
    assert_eq!(
        click(&ctx, &st, "L03", Modifiers::NONE, PointerButton::Secondary),
        None,
        "opening the menu keeps the 3D source selected"
    );

}

#[test]
fn every_modifier_row_click_is_selection_only_in_quicklabel_mode() {
    let ctx = egui::Context::default();
    let mut st = state(5);
    st.mode = LabelingMode::QuickLabel;
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let shift = Modifiers { shift: true, ..Default::default() };
    let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Default::default() };
    let alt = Modifiers { alt: true, ..Default::default() };
    for (modifiers, gesture) in [(ctrl, SelectionGesture::Toggle), (shift, SelectionGesture::Range { additive: false }), (ctrl_shift, SelectionGesture::Range { additive: true }), (alt, SelectionGesture::Plain)] {
        assert_eq!(click(&ctx, &st, "L03", modifiers, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some([3; 16]), gesture }));
        assert_eq!(click(&ctx, &st, "Unlabeled 99", modifiers, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Unlabeled, uid: Some([99; 16]), gesture }));
    }
    st.groups[0].labels[3].track_uid = None;
    st.groups[0].labels[3].has_samples = false;
    assert_eq!(click(&ctx, &st, "L03", shift, PointerButton::Primary), Some(LabelingAction::SelectTracks { list: MarkerList::Named, uid: None, gesture: SelectionGesture::Range { additive: false } }));
}

#[test]
fn duplicate_display_names_select_the_clicked_uid_and_slot() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(4);
    st.groups[0].labels[0].name = "Same name".into();
    st.groups[0].labels[2].name = "Same name".into();
    let (output, _) = draw(&ctx, &st, 440.0, vec![]);
    let painted = texts(&output);
    let mut same: Vec<_> = painted.iter().filter(|t| t.text == "Same name").collect();
    same.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    assert_eq!(same.len(), 2);
    let at = same[1].rect.center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(&ctx, &st, 440.0, vec![Event::PointerMoved(at)]);
    draw(&ctx, &st, 440.0, vec![button(true)]);
    let action = draw(&ctx, &st, 440.0, vec![button(false)]).1;
    assert_eq!(
        action,
        Some(LabelingAction::SelectLabel {
            key: st.groups[0].labels[2].key,
            track_uid: Some([2; 16]),
            additive: false
        })
    );
}

#[test]
fn unknown_membership_is_selected_by_uid_without_inventing_a_label() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(0);
    let mut unknown = label(42, true);
    unknown.key = None;
    unknown.name = "Unknown membership".into();
    st.groups = vec![LabelGroup {
        id: 2,
        asset_uid: None,
        order_scope: None,
        title: "Unknown".into(),
        collapsed: false,
        labels: vec![unknown],
    }];
    assert_eq!(
        click(
            &ctx,
            &st,
            "Unknown membership",
            Modifiers::NONE,
            PointerButton::Primary
        ),
        Some(LabelingAction::SelectLabel {
            key: None,
            track_uid: Some([42; 16]),
            additive: false
        })
    );
    st.asset_filter = Some([7; 16]);
    assert!(list_rows(&st, 2).is_empty());
}

#[test]
fn narrow_and_wide_headless_layouts_paint_the_expected_label_columns() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(5);
    st.groups[0].labels[3].name = "R03".into();
    let narrow = draw(&ctx, &st, 260.0, vec![]).0;
    let items = texts(&narrow);
    assert_eq!(items.iter().filter(|item| item.text == "Label").count(), 1);
    let first = items.iter().find(|item| item.text == "L00").unwrap();
    let last = items.iter().find(|item| item.text == "L04").unwrap();
    assert!((first.rect.left() - last.rect.left()).abs() < 0.5);
    assert!(first.rect.top() < last.rect.top());
    let wide = draw(&ctx, &st, 440.0, vec![]).0;
    let items = texts(&wide);
    assert_eq!(items.iter().filter(|item| item.text == "Label").count(), 2);
    let left = items.iter().find(|item| item.text == "L00").unwrap();
    let right = items.iter().find(|item| item.text == "R03").unwrap();
    assert!((left.rect.top() - right.rect.top()).abs() < 0.5);
    assert!(right.rect.left() > left.rect.right());
}

#[test]
fn quicklabel_button_toggles_both_ways() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(5);
    assert_eq!(
        click(&ctx, &st, "QuickLabel  Q", Modifiers::NONE, PointerButton::Primary),
        Some(LabelingAction::SetMode(LabelingMode::QuickLabel))
    );
    st.mode = LabelingMode::QuickLabel;
    assert_eq!(
        click(&ctx, &st, "QuickLabel  Q", Modifiers::NONE, PointerButton::Primary),
        Some(LabelingAction::SetMode(LabelingMode::Select))
    );
}

#[test]
fn selected_row_menu_actions() {
    for (row, item, want) in [
        ("L02", "Unlabel Marker(s)", Some(LabelingAction::Unlabel)),
        ("L02", "Remove Marker", None),
        ("Unlabeled 99", "Remove Marker", Some(LabelingAction::RemoveMarker)),
    ] {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut st = state(5);
        st.groups[0].labels[0].selected = true;
        if item == "Remove Marker" { st.unlabeled[0].selected = true; }
        else { st.selected_labeled_count = 2; }
        let press = |name: &str, button| {
            let painted = texts(&draw(&ctx, &st, 440.0, vec![]).0);
            let at = painted.iter().find(|t| t.text == name)
                .unwrap_or_else(|| panic!("{row} / {item} missing {name}")).rect.center();
            click_at(&ctx, &st, at, Modifiers::NONE, button)
        };
        assert_eq!(press(row, PointerButton::Secondary), None, "{row} / {item}");
        assert_eq!(press(item, PointerButton::Primary), want, "{row} / {item}");
    }
}

#[test]
fn pane1214_controls_probe07_and_live2_section9() {
    let ctx = egui::Context::default();
    let st = state(5);
    let press = |name| click(&ctx, &st, name, Modifiers::NONE, PointerButton::Primary);
    assert_eq!(press("←"), Some(LabelingAction::SetBackward(false)));
    assert_eq!(press("→"), Some(LabelingAction::SetForward(false)));
    assert_eq!(press("Link to 3D Selection"), Some(LabelingAction::SetLinkTo3d(true)));
    assert_eq!(st.increment, IncrementMode::Next);
    press("Increment");
    let menu = texts(&draw(&ctx, &st, 440.0, vec![]).0);
    for name in ["Do not increment after labeling", "Go to next label", "Go to next unlabeled marker"] {
        assert!(menu.iter().any(|t| t.text == name), "{name}");
    }
    assert_eq!(press("Go to next unlabeled marker"), Some(LabelingAction::SetIncrement(IncrementMode::NextMissing)));
}

#[test]
fn range_four_states_keep_list_and_lock_controls() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(5);
    let mut top = None;
    for (fragment, yellow) in [(true, false), (false, false), (false, true), (true, true)] {
        st.fragment = fragment;
        st.yellow_range = yellow.then_some((300, 900));
        // egui keeps the last interaction position for the PointerGone frame.
        draw(&ctx, &st, 440., vec![Event::PointerGone]);
        let out = draw(&ctx, &st, 440., vec![]).0;
        let pane = texts(&out);
        let at = |name| pane.iter().find(|t| t.text == name).unwrap();
        let y = at("L00").rect.top();
        assert_eq!(*top.get_or_insert(y), y);
        let title = at(if yellow { "Only 300–900" } else { RANGE_TITLE });
        assert_eq!(title.color, if yellow { theme::RANGE } else { theme::TEXT });
        assert_eq!(at("All").color, if yellow { theme::TEXT_DIM } else { theme::TEXT });
        let editable = fragment && !yellow;
        for name in ["Max Spike", "Max Gap"] {
            assert_eq!(at(name).color, if editable { theme::TEXT } else { theme::TEXT_DIM });
        }
        let boxes: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.rect.size() == vec2(26., 20.) &&
                (r.rect.center().y - title.rect.center().y).abs() < 1. => Some(r),
            _ => None,
        }).collect();
        assert_eq!(boxes.len(), 3);
        for (i, r) in boxes.iter().enumerate() {
            let dim = if i == 2 { yellow } else { !editable };
            assert_eq!(r.fill, if dim { DIM_BOX } else { Color32::from_gray(0x36) });
        }
        let check = boxes[2].rect;
        assert_eq!(out.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Path(path) if path.points.len() == 3 &&
                path.points.iter().all(|&p| check.contains(p)))), !fragment);
        if !editable {
            for value in ["45", "10"] {
                assert_eq!(at(value).color, theme::TEXT_DIM);
                assert_eq!(click_at(&ctx, &st, at(value).rect.center(), Modifiers::NONE, PointerButton::Primary), None);
                assert_eq!(draw(&ctx, &st, 440., vec![Event::Text("123".into())]).1, None);
            }
        }
        for p in [at("All").rect.center(), check.center()] {
            assert_eq!(click_at(&ctx, &st, p, Modifiers::NONE, PointerButton::Primary),
                (!yellow).then_some(LabelingAction::SetFragment(!fragment)));
        }
    }
}

#[test]
fn range_all_is_a_named_keyboard_checkbox() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let st = state(5);
    let key = |key, pressed| Event::Key {
        key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE,
    };
    draw(&ctx, &st, 440., vec![]);
    for _ in 0..16 {
        let (out, _) = draw(&ctx, &st, 440., vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)]);
        if out.platform_output.events.iter().any(|event| {
            let info = event.widget_info();
            info.typ == egui::WidgetType::Checkbox && info.label.as_deref() == Some("All")
                && info.enabled && info.selected == Some(false)
        }) {
            assert_eq!(draw(&ctx, &st, 440., vec![key(egui::Key::Space, true)]).1,
                Some(LabelingAction::SetFragment(false)));
            return;
        }
    }
    panic!("Tab never reached All");
}

#[test]
fn range_fields_accept_typing_and_dragging() {
    for (value, spike) in [("45", true), ("10", false)] {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let st = state(5);
        let frame = |events| draw(&ctx, &st, 440., events);
        let at = texts(&frame(vec![]).0).into_iter().find(|t| t.text == value).unwrap().rect.center();
        let pressed = Event::PointerButton {
            pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(at), pressed]);
        let moved = at + vec2(12., 0.);
        let change = frame(vec![Event::PointerMoved(moved)]).1;
        if spike {
            assert!(matches!(change, Some(LabelingAction::SetSpikeLimit(v)) if v > 45));
        } else {
            assert!(matches!(change, Some(LabelingAction::SetGapLimit(v)) if v > 10));
        }
        frame(vec![Event::PointerButton {
            pos: moved, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE,
        }]);
        click_at(&ctx, &st, at, Modifiers::NONE, PointerButton::Primary);
        assert!(ctx.wants_keyboard_input());
        let update = frame(vec![Event::Text("123".into())]).1;
        assert_eq!(update, Some(if spike { LabelingAction::SetSpikeLimit(123) }
            else { LabelingAction::SetGapLimit(123) }));
    }
}

/// The painted boxes of the top button row, left to right.
fn word_buttons(output: &egui::FullOutput) -> Vec<Rect> {
    let mut found: Vec<Rect> = output.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Rect(r) if (r.rect.top() - 8.).abs() < 0.01 && (r.rect.height() - 24.).abs() < 0.01 => Some(r.rect),
        _ => None,
    }).collect();
    found.sort_by(|a, b| a.left().total_cmp(&b.left()));
    found
}

#[test]
fn range_matches_the_365_point_panel() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let out = draw(&ctx, &state(5), 353. + 16., vec![]).0;
    let pane = texts(&out);
    // The test frame starts at (8, 8). In the dock the same content starts at (6, 36).
    let shift = vec2(-2., 28.);
    let at = |name: &str| pane.iter().find(|t| t.text == name).unwrap().rect.translate(shift);
    for (name, x) in [(RANGE_TITLE, 6.), ("Max Spike", 144.), ("Max Gap", 234.), ("All", 316.)] {
        assert_eq!(at(name).left(), x, "{name}");
        assert_eq!(at(name).center().y, 74.);
    }
    let buttons = word_buttons(&out);
    let buttons: Vec<_> = buttons.iter().map(|r| r.translate(shift)).collect();
    assert_eq!((buttons.len(), buttons[0].min), (6, pos2(6., 36.)));
    assert!((355. ..=359.).contains(&buttons[5].right()), "{buttons:?}");
    for pair in buttons.windows(2) {
        assert!((pair[1].left() - pair[0].right() - 4.).abs() < 0.01, "{buttons:?}");
    }
    for (rect, name) in buttons.iter().zip(["QuickLabel  Q", "Unlabel  Shift+D", "←", "→", "Increment", "Reorder: Off"]) {
        let (left, right) = (at(name).left() - rect.left(), rect.right() - at(name).right());
        assert!(left >= 1. && right >= 1. && (left - right).abs() <= 1.01, "{name} {left} {right}");
    }
    for (name, x, w) in [("45", 200., 26.), ("10", 282., 26.), ("All", 333., 26.)] {
        let rect = Rect::from_min_size(pos2(x, 64.), vec2(w, 20.));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.rect.translate(shift) == rect)), "missing {name} box {rect:?}");
        if name != "All" { assert!(rect.contains_rect(at(name)), "{name} {:?}", at(name)); }
    }
}

#[test]
fn range_and_buttons_fit_scaled_panels() {
    let mut faces = vec!["default", "installed"];
    let paths = std::env::var_os("LABEL_RANGE_FONTS").unwrap_or_default();
    let paths: Vec<_> = std::env::split_paths(&paths).collect();
    faces.extend(paths.iter().filter_map(|p| p.to_str()).filter(|s| !s.is_empty()));
    for face in faces {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        match face {
            "default" => (),
            "installed" => theme::install_fonts(&ctx),
            path => {
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert("test".into(), egui::FontData::from_owned(std::fs::read(path).unwrap()));
                fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "test".into());
                ctx.set_fonts(fonts);
            }
        }
        let mut st = state(5);
        st.spike_limit = 999;
        st.gap_limit = 888;
        for panel in [215].into_iter().chain(313..=365).chain([440]) {
            let panel = panel as f32;
            let width = panel - 12.;
            let scale = (width / 353.0_f32).min(1.);
            for (enabled, yellow) in [(false, false), (false, true), (true, false)] {
                st.yellow_range = yellow.then_some((12000, 13500));
                // CentralPanel has 8 pt padding per side, the dock has 6.
                let out = draw_with_reorder(&ctx, &st, width + 16., vec![],
                    Reorder { enabled, ..Default::default() }).0;
                let pane = texts(&out);
                let at = |name: &str| pane.iter().find(|t| t.text == name)
                    .unwrap_or_else(|| panic!("missing {name} at {panel}"));
                let verify = |names: &[&str]| {
                    let mut right = 8.;
                    let y = at(names[0]).rect.center().y;
                    let mut widths = vec![];
                    for &name in names {
                        let t = at(name);
                        assert_eq!(t.glyphs, name, "{panel} {face}");
                        assert!(!t.elided && t.clip.contains_rect(t.rect), "{panel} {name} {:?}", t.rect);
                        assert!((t.rect.center().y - y).abs() < 1., "{panel} {name}");
                        assert!((t.size - 11. * scale).abs() < 0.01, "{panel} {name} {}", t.size);
                        assert!(t.rect.left() >= right && t.rect.right() <= width + 8.,
                            "{panel} {name} {:?} after {right}", t.rect);
                        right = t.rect.right();
                        widths.push(t.rect.width());
                    }
                    if [215., 313., 340., 345., 365., 440.].contains(&panel) {
                        eprintln!("panel {panel} {face} {names:?} widths {widths:?}");
                    }
                };
                verify(&["QuickLabel  Q", "Unlabel  Shift+D", "←", "→", "Increment",
                    if enabled { "Reorder: On" } else { "Reorder: Off" }]);
                if panel >= 345. {
                    // At the usual widths no word touches the edge of its box.
                    let boxes = word_buttons(&out);
                    assert_eq!(boxes.len(), 6, "{panel} {face} {boxes:?}");
                    for (area, name) in [(boxes[0], "QuickLabel  Q"), (boxes[1], "Unlabel  Shift+D"), (boxes[4], "Increment"),
                        (boxes[5], if enabled { "Reorder: On" } else { "Reorder: Off" })] {
                        assert!(area.shrink2(vec2(0.9, 0.)).contains_rect(at(name).rect), "{panel} {face} {name} {area:?} {:?}", at(name).rect);
                    }
                }
                if enabled {
                    assert!(!pane.iter().any(|t| matches!(t.text.as_str(), RANGE_TITLE | "Max Spike" | "Max Gap")));
                    assert_eq!(pane.iter().filter(|t| t.text == "All").count(), 1);
                } else {
                    verify(&[if yellow { "Only 12000–13500" } else { RANGE_TITLE },
                        "Max Spike", "999", "Max Gap", "888", "All"]);
                    let y = at("All").rect.center().y;
                    for (label, name, offset) in [("Max Spike", "999", 159.), ("Max Gap", "888", 77.)] {
                        let area = Rect::from_min_size(pos2(width + 8. - offset * scale, y - 10.), vec2(26. * scale, 20.));
                        assert!(area.contains_rect(at(name).rect), "{panel} {name} {:?}", at(name).rect);
                        assert!(at(label).rect.right() <= area.left(), "{panel} {face} {label}");
                    }
                    assert!(at("All").rect.right() <= width + 8. - 26. * scale, "{panel} {face} All");
                }
            }
        }
    }
}

#[test]
fn headless_snapshot_uses_the_existing_cpu_painter() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let (output, _) = draw(&ctx, &state(20), 440.0, vec![]);
    let labels = texts(&output);
    for name in [
        "QuickLabel  Q",
        "Unlabel  Shift+D",
        "Link to 3D Selection",
        "Unlabeled Markers",
    ] {
        assert!(
            labels.iter().any(|item| item.text == name),
            "missing {name}"
        );
    }
    crate::pictures::shot::save_pane_snapshot(&ctx, output, "labeling.png");
}

#[test]
fn mode_buttons_and_search_fit_the_default_dock_width() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let st = state(5);
    // The central panel's padding is 8 pt on each side.
    let geometry = |enabled| {
        let (out, _) = draw_with_reorder(&ctx, &st, 376.0 + 16.0, vec![],
            Reorder { enabled, ..Default::default() });
        let painted = texts(&out);
        let at = |text| painted.iter().find(|item| item.text == text)
            .unwrap_or_else(|| panic!("missing {text}")).rect;
        let mode = if enabled { "Reorder: On" } else { "Reorder: Off" };
        assert!((at("QuickLabel  Q").center().y - at(mode).center().y).abs() < 1.0);
        let control = if enabled { "Search" } else { "Link to 3D Selection" };
        assert!((at("Selected").center().y - at(control).center().y).abs() < 2.0,
            "{control} {:?} vs {:?}", at(control), at("Selected"));
        let asset = painted.iter().find(|item| item.text == "All" &&
            (item.rect.center().y - at("Selected").center().y).abs() < 2.).unwrap();
        assert!(at(control).left() > asset.rect.right());
        assert!(at(control).top() > at("4 / 5 at frame 0").bottom());
        assert_eq!(painted.iter().any(|item| item.text == "Search"), enabled);
        assert!(at(mode).right() <= 376.0);
        for hidden in ["A Prev", "S Next", "Back", "Fwd",
            "Pattern target", "selected (", "Undo", "Redo"] {
            assert!(!painted.iter().any(|item| item.text.contains(hidden)), "unexpected {hidden}");
        }
        assert_eq!(painted.iter().any(|item| item.text == "Done"), enabled);
        let grip_dots = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Circle(c)
            if c.radius == 0.85 && c.center.y >= at("L00").top() - 4.0)).count();
        assert_eq!(grip_dots, if enabled { 30 } else { 0 });
        at("L00").left()
    };
    let off_name = geometry(false);
    let on_name = geometry(true);
    assert!((on_name - off_name - 16.0).abs() < 1.0);
}

#[test]
fn group_header_separates_the_total_from_the_title_even_with_search() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut st = state(39);
    st.groups[0].title = "Asset · Conventional Full Body (39)".into();
    st.groups[0].labels[2].track_uid = None;
    st.filter = "L01".into();
    for (title, second_asset) in [
        ("Conventional Full Body", false),
        ("Asset · Conventional Full Body", true),
    ] {
        if second_asset {
            st.assets.push(AssetChoice { uid: [8; 16], name: "Second".into() });
            st.asset_filter = Some([7; 16]);
        }
        let (out, _) = draw(&ctx, &st, 511.0 + 16.0, vec![]);
        let painted = texts(&out);
        let at = |text| painted.iter().find(|item| item.text == text)
            .unwrap_or_else(|| panic!("missing {text}")).rect;
        assert!((at(title).center().y - at("39").center().y).abs() < 2.0);
        let header_right = painted.iter().filter(|item| item.text == "%"
            && (item.rect.center().y - at("Label").center().y).abs() < 1.0)
            .map(|item| item.rect.right()).fold(0.0, f32::max);
        assert!((at("39").right() - header_right).abs() < 1.0, "{:?} vs {header_right}", at("39"));
        assert!(at("39").left() > at(title).right());
        assert!(!painted.iter().any(|item| item.text.contains("(39)")));
        assert!(painted.iter().any(|item| item.text == "38 / 39 at frame 0"));
    }
}

#[test]
fn disabled_unlabel_reason_is_visible_only_on_hover() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    ctx.style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let mut st = state(5);
    st.blocked_reason = Some("편집 작업이 끝날 때까지 기다려 주세요.".into());
    let why = st.unlabel_reason().unwrap();
    let (out, _) = draw(&ctx, &st, 440.0, vec![]);
    let painted = texts(&out);
    assert!(!painted.iter().any(|item| item.text == why));
    let pos = painted.iter().find(|item| item.text == "Unlabel  Shift+D").unwrap().rect.center();
    draw(&ctx, &st, 440.0, vec![Event::PointerMoved(pos)]);
    let (out, _) = draw(&ctx, &st, 440.0, vec![]);
    assert!(texts(&out).iter().any(|item| item.text == why));
}
