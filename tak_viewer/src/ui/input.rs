//! Input shared by panes: navigation of the 3D scene and marker graph, and one-line name and
//! number fields. Keys that run a function belong to `app/input/keys.rs`.

use eframe::egui::{text::{CCursor, CCursorRange}, Context, Event, Id, Key, PointerButton, Response, TextEdit, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PrimaryNavigation {
    Orbit,
    Pan,
}

/// Latch the navigation mode from the press through the release. Releasing Option
/// first must not turn the rest of a drag into marker or frame selection.
pub(super) fn primary_navigation(ui: &Ui, response: &Response) -> Option<PrimaryNavigation> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let id = response.id.with("primary_navigation");
    let owns_press = ui.is_enabled()
        && (response.is_pointer_button_down_on()
            || response.clicked_by(PointerButton::Primary)
            || response.drag_stopped_by(PointerButton::Primary));
    let (press, down, released) = ui.input(|input| {
        let press = input.events.iter().rev().find_map(|event| match event {
            Event::PointerButton {
                button: PointerButton::Primary,
                pressed: true,
                modifiers,
                ..
            } => Some(*modifiers),
            _ => None,
        });
        (
            press,
            input.pointer.primary_down(),
            input.pointer.primary_released(),
        )
    });
    ui.data_mut(|data| {
        let navigation = match press {
            Some(modifiers) => {
                (owns_press && modifiers.alt && !modifiers.command && !modifiers.ctrl).then_some(
                    if modifiers.shift {
                        PrimaryNavigation::Pan
                    } else {
                        PrimaryNavigation::Orbit
                    },
                )
            }
            None if ui.is_enabled() && (down || released) => data.get_temp(id),
            None => None,
        };
        if let Some(navigation) = navigation.filter(|_| down) {
            data.insert_temp(id, navigation);
        } else {
            data.remove::<PrimaryNavigation>(id);
        }
        navigation
    })
}

/// Scroll points plus native pinch. Egui's computed zoom also counts Command-scroll,
/// so use the raw pinch events to avoid applying the same wheel movement twice.
pub(super) fn zoom_scroll(ui: &Ui) -> f32 {
    ui.input(|input| {
        let mut scroll = input.raw_scroll_delta.y;
        if cfg!(target_os = "macos") {
            scroll += input
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::Zoom(factor) if factor.is_finite() && *factor > 0.0 => {
                        Some(factor.ln() / crate::model::camera::ZOOM_SPEED)
                    }
                    _ => None,
                })
                .sum::<f32>();
        }
        scroll
    })
}

/// The whole text, counted in characters as egui does, not in bytes.
pub(super) fn whole(text: &str) -> CCursorRange {
    CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))
}

/// Mark the whole text of the field `id`, so that typing replaces it. Works before the field is
/// drawn for the first time.
pub(crate) fn select_all(ctx: &Context, id: Id, text: &str) {
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(whole(text)));
    state.store(ctx, id);
}

/// `key` went down with nothing else held, for a name field that is drawn after the key rules of
/// the app: they may have used the key up, so this looks at what came in.
pub(super) fn raw_press(ui: &Ui, key: Key) -> bool {
    ui.input(|input| input.raw.events.iter().any(|event| matches!(event,
        Event::Key { key: pressed, modifiers, pressed: true, .. } if *pressed == key && modifiers.is_none())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_all_marks_every_character_of_any_script() {
        let ctx = Context::default();
        let id = Id::new("field");
        for (text, characters) in [("", 0), ("LKNE", 4), ("왼쪽 무릎", 5), ("e\u{301}🦵🏽", 4)] {
            select_all(&ctx, id, text);
            let range = TextEdit::load_state(&ctx, id).unwrap().cursor.char_range().unwrap();
            assert_eq!(range, CCursorRange::two(CCursor::new(0), CCursor::new(characters)), "{text}");
        }
    }
}
