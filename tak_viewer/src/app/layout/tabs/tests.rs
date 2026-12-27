use super::*;
use eframe::egui::Modifiers;

#[test]
fn default_numbers_reuse_the_smallest_live_hole() {
    let mut model: TabModel<usize> = TabModel::new(10);
    let second = model.add(20);
    model.add(30);
    let closed = model.take_tab(second).unwrap();
    assert!(model.remember_closed(ClosedItem::Tab(closed)).is_none());
    let replacement = model.add(40);
    assert_eq!(model.tab(replacement).unwrap().name, "tab2");
    assert_ne!(
        second, replacement,
        "view history must not target a newly created tab"
    );
    assert_eq!(model.active().unwrap().layout, 40);
}

#[test]
fn name_validation_is_exact_and_preserves_spelling() {
    let mut model: TabModel<()> = TabModel::new(());
    let first = model.active_id().unwrap();
    let second = model.add(());
    for empty in ["", " ", "\t\n", "\u{2003}"] {
        assert_eq!(model.rename(first, empty), Err(RenameError::Empty));
    }
    assert_eq!(model.rename(first, "tab2"), Err(RenameError::Duplicate));
    assert_eq!(model.tab(first).unwrap().name, "tab1");
    assert_eq!(model.rename(first, "tab1"), Ok(false));
    assert_eq!(model.rename(first, " Tab2 "), Ok(true));
    assert_eq!(model.tab(first).unwrap().name, " Tab2 ");
    assert_eq!(model.rename(second, "Tab2"), Ok(true));
    assert_eq!(model.rename(900, "new"), Err(RenameError::MissingTab));
}

/// Ctrl+Tab and Ctrl+Shift+Tab.
fn step(model: &mut TabModel<&'static str>, by: isize) -> Option<TabId> {
    let id = model.neighbour(by)?;
    model.activate(id);
    model.active_id()
}

#[test]
fn cycle_and_reorder_follow_visual_order_without_changing_payloads() {
    let mut model: TabModel<_> = TabModel::new("first");
    let first = model.active_id().unwrap();
    let second = model.add("second");
    let third = model.add("third");
    assert_eq!(step(&mut model, 1), Some(first));
    assert_eq!(step(&mut model, -1), Some(third));
    assert!(model.move_tab(third, 0));
    assert_eq!(model.active_id(), Some(third));
    assert_eq!(step(&mut model, 1), Some(first));
    assert_eq!(step(&mut model, 1), Some(second));
    assert_eq!(step(&mut model, 1), Some(third));
    assert_eq!(model.tab(third).unwrap().layout, "third");
    assert!(!model.move_tab(third, 0));
    assert!(!model.activate(999));
}

#[test]
fn closing_selects_neighbor_and_all_tabs_can_be_closed() {
    let mut model: TabModel<_> = TabModel::new(1);
    let first = model.active_id().unwrap();
    let second = model.add(2);
    let third = model.add(3);
    model.activate(second);
    assert_eq!(model.take_tab(second).unwrap().index, 1);
    assert_eq!(model.active_id(), Some(third));
    model.take_tab(first).unwrap();
    assert_eq!(model.active_id(), Some(third));
    model.take_tab(third).unwrap();
    assert!(model.tabs().is_empty());
    assert_eq!(model.active_id(), None);
    assert_eq!((model.neighbour(1), model.neighbour(-1)), (None, None));
    assert!(model.take_tab(third).is_none());
}

#[test]
fn reopen_keeps_move_only_layout_and_original_position() {
    #[derive(Debug)]
    struct NoClone(Box<[u8; 3]>);
    let mut model: TabModel<_> = TabModel::new(NoClone(Box::new([1, 2, 3])));
    let first = model.active_id().unwrap();
    let second = model.add(NoClone(Box::new([4, 5, 6])));
    let address = model.tab(first).unwrap().layout.0.as_ptr();
    let closed = model.take_tab(first).unwrap();
    assert!(model.remember_closed(ClosedItem::Tab(closed)).is_none());
    let ClosedItem::Tab(closed) = model.pop_closed().unwrap() else {
        panic!("whole tab")
    };
    assert_eq!(model.restore_tab(closed), first);
    assert_eq!(
        model.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(),
        [first, second]
    );
    assert_eq!(model.active_id(), Some(first));
    assert_eq!(model.tab(first).unwrap().layout.0.as_ptr(), address);
}

#[test]
fn reopened_name_conflict_gets_a_free_number_without_losing_data() {
    let mut model: TabModel<_> = TabModel::new(12);
    let first = model.active_id().unwrap();
    let closed = model.take_tab(first).unwrap();
    let replacement = model.add(45);
    model.restore_tab(closed);
    assert_eq!(model.tab(replacement).unwrap().name, "tab1");
    assert_eq!(model.tab(first).unwrap().name, "tab2");
    assert_eq!(model.tab(first).unwrap().layout, 12);
}

#[test]
fn mixed_history_is_bounded_and_reopens_exactly_one_item_newest_first() {
    let mut model: TabModel<(), usize> = TabModel::new(());
    let id = model.active_id().unwrap();
    for index in 0..MAX_CLOSED {
        assert!(model.record_closed_view(id, index, index).is_none());
    }
    let closed = model.take_tab(id).unwrap();
    let Some(ClosedItem::View { view: 0, .. }) = model.remember_closed(ClosedItem::Tab(closed))
    else {
        panic!("oldest view is returned, not dropped")
    };
    assert_eq!(model.closed_len(), MAX_CLOSED);
    assert!(matches!(model.last_closed(), Some(ClosedItem::Tab(_))));
    assert!(matches!(model.pop_closed(), Some(ClosedItem::Tab(_))));
    assert_eq!(model.closed_len(), MAX_CLOSED - 1);
    for expected in (1..MAX_CLOSED).rev() {
        let Some(ClosedItem::View {
            tab_id,
            index,
            view,
        }) = model.pop_closed()
        else {
            panic!("view")
        };
        assert_eq!((tab_id, index, view), (id, expected, expected));
    }
    assert!(model.pop_closed().is_none());
}

#[test]
fn identity_takes_leave_other_close_history_in_order() {
    let mut model: TabModel<usize, &'static str> = TabModel::new(1);
    let first = model.active_id().unwrap();
    let second = model.add(2);
    assert!(model.record_closed_view(first, 0, "old").is_none());
    let closed = model.take_tab(second).unwrap();
    assert!(model.remember_closed(ClosedItem::Tab(closed)).is_none());
    assert!(model.record_closed_view(first, 0, "new").is_none());
    assert!(model.has_closed_tab(second));
    assert_eq!(model.take_closed_tab(second).unwrap().tab.layout, 2);
    assert!(!model.has_closed_tab(second));
    assert_eq!(model.closed_len(), 2);
    assert!(matches!(
        model.take_closed_where(|item| matches!(item, ClosedItem::View { view: "old", .. })),
        Some(ClosedItem::View { view: "old", .. })
    ));
    assert!(matches!(
        model.take_closed_where(|item| matches!(item, ClosedItem::View { tab_id, index: 0, .. } if *tab_id == first)),
        Some(ClosedItem::View { view: "new", .. })
    ));
    assert!(model.closed_items().next().is_none());
}

#[test]
fn overflow_returns_ownership_without_running_payload_destructors() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    #[derive(Debug)]
    struct CountDrop(Arc<AtomicUsize>);
    impl Drop for CountDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let drops = Arc::new(AtomicUsize::new(0));
    let mut model: TabModel<(), CountDrop> = TabModel::new(());
    let id = model.active_id().unwrap();
    for index in 0..MAX_CLOSED {
        assert!(model
            .record_closed_view(id, index, CountDrop(drops.clone()))
            .is_none());
    }
    let overflow = model.record_closed_view(id, MAX_CLOSED, CountDrop(drops.clone()));
    assert!(overflow.is_some());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(overflow);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

fn key(key: Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn draw<L, V>(
    ctx: &egui::Context,
    strip: &mut TabStrip,
    model: &TabModel<L, V>,
    events: Vec<egui::Event>,
) -> (Vec<TabAction>, egui::FullOutput) {
    let mut actions = Vec::new();
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 400.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                actions = strip.show(ui, model, true);
                ui.label("below tabs");
            });
        },
    );
    (actions, out)
}

fn pointer(pos: egui::Pos2, button: PointerButton, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

#[test]
fn f2_selects_the_whole_name_enter_commits_and_escape_cancels() {
    let ctx = egui::Context::default();
    let model: TabModel<()> = TabModel::new(());
    let id = model.active_id().unwrap();
    let mut strip = TabStrip::default();
    draw(&ctx, &mut strip, &model, vec![]);
    draw(&ctx, &mut strip, &model, vec![key(Key::F2)]);
    assert!(strip.is_renaming());
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::Text("walk".into())],
    );
    assert_eq!(
        strip.rename.as_ref().unwrap().text,
        "walk",
        "typing replaces the selected full name"
    );
    let (actions, _) = draw(&ctx, &mut strip, &model, vec![key(Key::Enter)]);
    assert_eq!(
        actions,
        [TabAction::Rename {
            id,
            name: "walk".into()
        }]
    );
    assert!(!strip.is_renaming());
    strip.begin_rename(&model, id);
    draw(&ctx, &mut strip, &model, vec![]);
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::Text("cancelled".into())],
    );
    let (actions, _) = draw(&ctx, &mut strip, &model, vec![key(Key::Escape)]);
    assert!(actions.is_empty());
    assert!(!strip.is_renaming());
    assert_eq!(
        model.active().unwrap().name,
        "tab1",
        "the UI never mutates the model"
    );
}

#[test]
fn invalid_inline_name_stays_editing_and_emits_no_rename() {
    let ctx = egui::Context::default();
    let mut model: TabModel<()> = TabModel::new(());
    let id = model.add(());
    let mut strip = TabStrip::default();
    strip.begin_rename(&model, id);
    draw(&ctx, &mut strip, &model, vec![]);
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::Text("tab1".into())],
    );
    let (actions, _) = draw(&ctx, &mut strip, &model, vec![key(Key::Enter)]);
    assert!(actions.is_empty());
    assert!(strip.is_renaming());
    assert_eq!(
        strip.rename.as_ref().unwrap().error,
        Some(RenameError::Duplicate)
    );
    strip.rename.as_mut().unwrap().text = " ".into();
    let (actions, out) = draw(&ctx, &mut strip, &model, vec![key(Key::Enter)]);
    assert!(actions.is_empty());
    assert_eq!(
        strip.rename.as_ref().unwrap().error,
        Some(RenameError::Empty)
    );
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == RenameError::Empty.message())));
}

#[test]
fn invalid_blur_refocuses_the_textbox_and_blocks_tab_actions() {
    let ctx = egui::Context::default();
    let mut model: TabModel<()> = TabModel::new(());
    let id = model.add(());
    let mut strip = TabStrip::default();
    strip.begin_rename(&model, id);
    draw(&ctx, &mut strip, &model, vec![]);
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::Text("tab1".into())],
    );
    let first_tab = egui::pos2(30.0, 22.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(first_tab, PointerButton::Primary, true),
    );
    let (actions, _) = draw(
        &ctx,
        &mut strip,
        &model,
        pointer(first_tab, PointerButton::Primary, false),
    );
    assert!(actions.is_empty());
    assert!(strip.is_renaming());
    let rename = strip.rename.as_ref().unwrap();
    assert_eq!(rename.error, Some(RenameError::Duplicate));
    assert_eq!(ctx.memory(|memory| memory.focused()), rename.input_id);
    let outside = egui::pos2(500.0, 200.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(outside, PointerButton::Primary, true),
    );
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(outside, PointerButton::Primary, false),
    );
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        strip.rename.as_ref().unwrap().input_id
    );
}

#[test]
fn layout_name_uses_the_bold_pane_face() {
    let ctx = egui::Context::default();
    crate::ui::theme::install_fonts(&ctx);
    let model: TabModel<()> = TabModel::new(());
    let (_, out) = draw(&ctx, &mut TabStrip::default(), &model, vec![]);
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
        if t.galley.text() == "tab1" && t.galley.job.sections[0].format.font_id.family
            == egui::FontFamily::Name("Pane Bold".into()))));
}

#[test]
fn strip_emits_new_close_and_drag_move_without_mutating_layouts() {
    let ctx = egui::Context::default();
    let mut strip = TabStrip::default();
    let empty: TabModel<()> = TabModel::default();
    draw(&ctx, &mut strip, &empty, vec![]);
    let plus = egui::pos2(25.0, 22.0);
    draw(
        &ctx,
        &mut strip,
        &empty,
        pointer(plus, PointerButton::Primary, true),
    );
    assert_eq!(
        draw(
            &ctx,
            &mut strip,
            &empty,
            pointer(plus, PointerButton::Primary, false)
        )
        .0,
        [TabAction::New]
    );
    let mut model: TabModel<()> = TabModel::new(());
    let first = model.active_id().unwrap();
    model.add(());
    model.add(());
    draw(&ctx, &mut strip, &model, vec![]);
    let close = egui::pos2(104.0, 22.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(close, PointerButton::Primary, true),
    );
    assert_eq!(
        draw(
            &ctx,
            &mut strip,
            &model,
            pointer(close, PointerButton::Primary, false)
        )
        .0,
        [TabAction::Close(first)]
    );
    let start = egui::pos2(30.0, 22.0);
    let end = egui::pos2(330.0, 22.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(start, PointerButton::Primary, true),
    );
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::PointerMoved(end)],
    );
    assert_eq!(
        draw(
            &ctx,
            &mut strip,
            &model,
            pointer(end, PointerButton::Primary, false)
        )
        .0,
        [TabAction::Move {
            id: first,
            to_index: 2
        }]
    );
    assert_eq!(model.tabs().len(), 3);
    assert_eq!(model.tabs()[0].id, first);
}

#[test]
fn middle_click_any_chip_region_emits_only_close_for_active_or_inactive_tab() {
    for active in [true, false] {
        for pos in [egui::pos2(30.0, 22.0), egui::pos2(104.0, 22.0), egui::pos2(118.0, 9.0)] {
            let ctx = egui::Context::default();
            let mut strip = TabStrip::default();
            let mut model: TabModel<()> = TabModel::new(());
            let first = model.active_id().unwrap();
            model.add(());
            if active { model.activate(first); }
            for _ in 0..3 { draw(&ctx, &mut strip, &model, vec![]); }
            draw(&ctx, &mut strip, &model, pointer(pos, PointerButton::Middle, true));
            let actions = draw(&ctx, &mut strip, &model, pointer(pos, PointerButton::Middle, false)).0;
            assert_eq!(actions, [TabAction::Close(first)], "active={active}, pos={pos:?}");
            assert_eq!(model.tabs().len(), 2, "the caller owns the existing close path");
        }
    }
}

#[test]
fn right_click_rename_activates_target_and_opens_inline_editor() {
    let ctx = egui::Context::default();
    let mut strip = TabStrip::default();
    let mut model: TabModel<()> = TabModel::new(());
    let first = model.active_id().unwrap();
    model.add(());
    draw(&ctx, &mut strip, &model, vec![]);
    let pos = egui::pos2(30.0, 22.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(pos, PointerButton::Secondary, true),
    );
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(pos, PointerButton::Secondary, false),
    );
    let (_, out) = draw(&ctx, &mut strip, &model, vec![]);
    let rename = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Rename" => {
                Some(Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        })
        .expect("Rename context menu item is visible");
    let pos = rename.center();
    draw(
        &ctx,
        &mut strip,
        &model,
        pointer(pos, PointerButton::Primary, true),
    );
    let (actions, _) = draw(
        &ctx,
        &mut strip,
        &model,
        pointer(pos, PointerButton::Primary, false),
    );
    assert_eq!(actions, [TabAction::Activate(first)]);
    assert_eq!(strip.rename.as_ref().unwrap().id, first);
}

#[test]
fn rename_error_line_reserves_space_before_the_following_layout() {
    let ctx = egui::Context::default();
    let mut model: TabModel<()> = TabModel::new(());
    let first = model.active_id().unwrap();
    model.add(());
    let mut strip = TabStrip::default();
    strip.begin_rename(&model, first);
    draw(&ctx, &mut strip, &model, vec![]);
    for events in [vec![egui::Event::Text("tab2".into())], vec![]] {
        let (_, out) = draw(&ctx, &mut strip, &model, events);
        let text_rect = |name| {
            out.shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .expect("text is drawn")
        };
        let error = text_rect(RenameError::Duplicate.message());
        let following = text_rect("below tabs");
        assert!(
            following.top() >= error.bottom(),
            "error {error:?} is above following layout {following:?}"
        );
        // Editing the first tab must not shift the second tab into its close button.
        assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "tab2" && text.pos.x >= 120.0)));
    }
}

#[test]
fn f2_requires_exact_modifiers_and_escape_releases_text_focus() {
    let ctx = egui::Context::default();
    let model: TabModel<()> = TabModel::new(());
    let mut strip = TabStrip::default();
    for modifiers in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL] {
        draw(
            &ctx,
            &mut strip,
            &model,
            vec![egui::Event::Key {
                key: Key::F2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
        );
        assert!(!strip.is_renaming());
    }
    draw(&ctx, &mut strip, &model, vec![key(Key::F2)]);
    assert!(strip.is_renaming());
    draw(&ctx, &mut strip, &model, vec![key(Key::Escape)]);
    assert!(!strip.is_renaming());
    assert!(!ctx.wants_keyboard_input());
}

#[test]
fn click_elsewhere_confirms_valid_rename_and_double_click_does_not_start_it() {
    let ctx = egui::Context::default();
    let model: TabModel<()> = TabModel::new(());
    let id = model.active_id().unwrap();
    let mut strip = TabStrip::default();
    strip.begin_rename(&model, id);
    draw(&ctx, &mut strip, &model, vec![]);
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::Text("renamed".into())],
    );
    let outside = egui::pos2(400.0, 200.0);
    draw(
        &ctx,
        &mut strip,
        &model,
        vec![
            egui::Event::PointerMoved(outside),
            egui::Event::PointerButton {
                pos: outside,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let (actions, _) = draw(
        &ctx,
        &mut strip,
        &model,
        vec![egui::Event::PointerButton {
            pos: outside,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(
        actions,
        [TabAction::Rename {
            id,
            name: "renamed".into()
        }]
    );
    for _ in 0..2 {
        let pos = egui::pos2(30.0, 22.0);
        draw(
            &ctx,
            &mut strip,
            &model,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        draw(
            &ctx,
            &mut strip,
            &model,
            vec![egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
    }
    assert!(!strip.is_renaming());
}

#[test]
fn a_tab_draws_its_divider_underline_and_close_mark() {
    use crate::ui::theme;
    let ctx = egui::Context::default();
    let (mut strip, model) = (TabStrip::default(), TabModel::<()>::new(()));
    let mut out = draw(&ctx, &mut strip, &model, vec![]).1;
    for _ in 0..3 { out = draw(&ctx, &mut strip, &model, vec![]).1; }
    let shapes: Vec<_> = out.shapes.into_iter().map(|clipped| clipped.shape).collect();
    let tab = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Rect(rect) if rect.fill == theme::TAB_UNDERLINE => Some(rect.rect),
        _ => None,
    }).expect("underline of the active tab");
    assert_eq!(tab.height(), 3.0);
    let middle = tab.bottom() - TAB_STRIP_HEIGHT / 2.0;
    let x = tab.right() - 16.0;
    let grey = Stroke::new(1.0_f32, theme::TAB_LINE);
    let mark = Stroke::new(1.0_f32, theme::TEXT);
    let at = |x, y| egui::pos2(x, y);
    for wanted in [
        egui::Shape::vline(tab.right() - 0.5, (middle - 8.0)..=(middle + 8.0), grey),
        egui::Shape::line_segment([at(x - 3.0, middle - 3.0), at(x + 3.0, middle + 3.0)], mark),
        egui::Shape::line_segment([at(x - 3.0, middle + 3.0), at(x + 3.0, middle - 3.0)], mark),
    ] {
        assert_eq!(shapes.iter().filter(|shape| **shape == wanted).count(), 1, "{wanted:?}");
    }
    assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::LineSegment { points: [a, b], stroke }
        if *stroke == egui::epaint::PathStroke::from(grey) && a.y == tab.bottom() - 0.5 && b.x - a.x > 700.0)), "line under the whole bar");
}
