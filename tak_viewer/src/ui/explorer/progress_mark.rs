//! Progress mark of a file row in EXPLORER, OPEN EDITORS and SSH, and its menu. Values, stamps and the
//! reading of files are in `storage/take_progress.rs`.
use super::{ActionSource, Via, widget_source};
use crate::storage::take_progress::{Pick, Stamp, State, Target, WORDS};
use eframe::egui;
use std::borrow::Cow;

pub const SLOT: f32 = 16.0;

impl State {
    fn mark(self) -> (Cow<'static, str>, egui::Color32) {
        const MARKS: [(&str, [u8; 3]); 6] = [
            ("·", [0x8c, 0x8c, 0x8c]),
            ("R", [0x84, 0x99, 0xac]),
            ("V", [0xb6, 0x9b, 0x69]),
            ("C", [0x72, 0xaa, 0xa4]),
            ("L", [0x91, 0xaa, 0x75]),
            ("E", [0xa8, 0x92, 0xb7]),
        ];
        let (mark, [r, g, b]) = self.choice().map_or_else(
            || (self.0.unwrap().to_string().into(), MARKS[0].1),
            |i| (MARKS[i].0.into(), MARKS[i].1),
        );
        (mark, egui::Color32::from_rgb(r, g, b))
    }
}

static DEMO_MENU: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn take_demo(args: &mut Vec<String>, headless: bool) -> Result<(), &'static str> {
    let Some(i) = args.iter().position(|arg| arg == "--progress-menu") else {
        return Ok(());
    };
    let name = args.get(i + 1).filter(|a| !a.starts_with("--"));
    let Some(name) = name.filter(|_| headless && args.iter().any(|arg| arg == "--screenshot"))
    else {
        return Err("--progress-menu는 --headless --screenshot과 함께 파일 이름을 넣어 주세요.");
    };
    let _ = DEMO_MENU.set(name.clone());
    args.drain(i..i + 2);
    Ok(())
}

fn mark_slot(row: egui::Rect, left: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(left, row.top()), egui::vec2(SLOT, row.height()))
}

pub fn row_mark(
    ui: &mut egui::Ui,
    row: egui::Rect,
    left: f32,
    id: egui::Id,
    target: Target,
    state: Option<State>,
    stamp: Option<Stamp>,
    connected: bool,
) -> Option<(ActionSource, Pick)> {
    let rect = mark_slot(row, left);
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let takm = tak_core::takm::is_takm_path(target.path());
    let enabled = takm && state.is_some() && connected;
    let resp = ui.interact(rect, id, egui::Sense::click());
    let popup = id.with("progress-menu");
    let previewed = egui::Id::new("progress-menu-preview");
    if resp.clicked()
        || (DEMO_MENU.get().is_some_and(|name| {
            target
                .path()
                .file_name()
                .is_some_and(|s| s == name.as_str())
        }) && !ui.data(|d| d.get_temp::<bool>(previewed).unwrap_or(false)))
    {
        ui.memory_mut(|m| m.toggle_popup(popup));
        if DEMO_MENU.get().is_some() {
            ui.data_mut(|d| d.insert_temp(previewed, true));
        }
    }
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, egui::Color32::from_rgb(0x2a, 0x2d, 0x2e));
    }
    if let Some(state) = state {
        let (text, color) = state.mark();
        let font = egui::FontId::proportional(12.0);
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let galley = painter.layout_no_wrap(text.clone().into_owned(), font.clone(), color);
        let galley = if galley.size().x > SLOT - 2.0 {
            painter.layout_no_wrap(
                text.into_owned(),
                egui::FontId::proportional(font.size * (SLOT - 2.0) / galley.size().x),
                color,
            )
        } else {
            galley
        };
        painter.galley(rect.center() - galley.size() * 0.5, galley, color);
    }
    let resp = if let Some(state) = state.filter(|_| !ui.memory(|m| m.is_popup_open(popup))) {
        resp.on_hover_text(state.label())
    } else {
        resp
    };
    if !ui.memory(|m| m.is_popup_open(popup)) {
        return None;
    }
    let style = ui.style_mut();
    let original_fill = style.visuals.window_fill;
    style.visuals.window_fill = egui::Color32::from_rgb(0x2a, 0x2d, 0x2e);
    let chosen = egui::popup::popup_below_widget(
        ui,
        popup,
        &resp,
        egui::popup::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(112.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut chosen = None;
            let current = state.and_then(State::choice);
            let color = if enabled {
                egui::Color32::from_gray(0xd2)
            } else {
                egui::Color32::from_gray(0x8c)
            };
            for (i, word) in WORDS.iter().enumerate() {
                let (item, response) =
                    ui.allocate_exact_size(egui::vec2(112.0, 20.0), egui::Sense::click());
                let font = egui::FontId::proportional(12.0);
                if enabled && response.hovered() {
                    ui.painter()
                        .rect_filled(item, 0.0, egui::Color32::from_rgb(0x09, 0x47, 0x71));
                }
                ui.painter().text(
                    egui::pos2(item.left() + 4.0, item.center().y),
                    egui::Align2::LEFT_CENTER,
                    word,
                    font.clone(),
                    color,
                );
                if current == Some(i) {
                    let p = egui::pos2(item.right() - 8.0, item.center().y);
                    ui.painter().add(egui::Shape::line(
                        vec![
                            p + egui::vec2(-3.5, 0.0),
                            p + egui::vec2(-1.5, 2.0),
                            p + egui::vec2(3.0, -2.5),
                        ],
                        egui::Stroke::new(1.2_f32, color),
                    ));
                }
                if enabled && response.clicked() && current != Some(i) {
                    chosen = Some((widget_source(&response, Via::Menu), State(Some(i as i64))));
                }
                if takm && !enabled {
                    response.on_hover_text(if connected {
                        "진행 상태를 읽지 못했어요."
                    } else {
                        "SSH를 다시 연결해 주세요."
                    });
                }
            }
            if !takm {
                ui.label(egui::RichText::new(".takm only").color(egui::Color32::from_gray(0x8c)));
            }
            chosen
        },
    )
    .flatten();
    ui.style_mut().visuals.window_fill = original_fill;
    chosen.zip(state).map(|((source, after), before)| (source, Pick {
        target,
        before,
        after,
        stamp,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_progress_mapping_and_menu_tick_agree() {
        for (value, word, mark, tick) in [
            (None, "Empty", "·", Some(0)),
            (Some(0), "Empty", "·", Some(0)),
            (Some(1), "Recorded", "R", Some(1)),
            (Some(2), "Reviewed", "V", Some(2)),
            (Some(3), "Cleaned", "C", Some(3)),
            (Some(4), "Labeled", "L", Some(4)),
            (Some(5), "Exported", "E", Some(5)),
            (Some(7), "Progress 7", "7", None),
        ] {
            let state = State(value);
            assert_eq!(state.label(), word);
            assert_eq!(state.mark().0, mark);
            assert_eq!(state.choice(), tick);
        }
    }

    #[test]
    fn fixed_slot_and_menu_use_the_mark_without_stealing_row_space() {
        let ctx = egui::Context::default();
        let menu_id = egui::Id::new("progress-test");
        let state = State(Some(3));
        let row = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(260.0, 22.0));
        let mark = mark_slot(row, 16.0);
        assert_eq!(mark.width(), SLOT);
        assert_eq!(mark.right(), 16.0 + SLOT);

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let pick = row_mark(
                            ui,
                            row,
                            16.0,
                            menu_id,
                            Target::Local("real-looking.tak".into()),
                            Some(state),
                            None,
                            true,
                        );
                        assert!(pick.is_none(), "TAK choice is disabled");
                    });
                },
            )
        };
        let pointer = |pressed| egui::Event::PointerButton {
            pos: mark.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![]);
        draw(vec![
            egui::Event::PointerMoved(mark.center()),
            pointer(true),
        ]);
        let _ = draw(vec![pointer(false)]);
        assert!(ctx.memory(|m| m.is_popup_open(menu_id.with("progress-menu"))));
        let output = draw(vec![]);
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for word in WORDS {
            assert!(texts.contains(&word), "{texts:?}");
        }
        let ticks = output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, egui::Shape::Path(path)
            if path.points.len() == 3 && !path.closed && path.stroke.width == 1.2)
            })
            .count();
        assert_eq!(ticks, 1);
        assert!(texts.contains(&".takm only"));
    }
}
