use crate::app::*;
use crate::model::action_source::{ActionSource, By, Via};
use crate::ui::action_queue::{text_source, ui_action_from, widget_source};
use serde_json::json;
use egui::Color32;
use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;
use tak_core::comment_types::{Definition, TypeList};

const CTRL: u8 = 1;
const ALT: u8 = 2;
const SHIFT: u8 = 4;
const CMD: u8 = 8;
const COMMAND: u8 = if cfg!(target_os = "macos") { CMD } else { CTRL };
use crate::model::action_source::MODIFIERS;

impl ActionSource {
    pub(crate) fn key(key: Key, modifiers: Modifiers) -> Self {
        Stroke::new(key, modifiers).source()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Stroke {
    key: Key,
    mods: u8,
}

impl Stroke {
    pub(in crate::app) fn source(self) -> ActionSource {
        ActionSource::stroke(self.key.name(), self.mods)
    }

    pub(in crate::app) fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            key,
            mods: (u8::from(modifiers.ctrl || (modifiers.command && !modifiers.mac_cmd)) * CTRL)
                | (u8::from(modifiers.alt) * ALT)
                | (u8::from(modifiers.shift) * SHIFT)
                | (u8::from(modifiers.mac_cmd) * CMD),
        }
    }

    fn modifiers(self) -> impl Iterator<Item = &'static str> {
        MODIFIERS
            .into_iter()
            .filter_map(move |(name, bit)| (self.mods & bit != 0).then_some(name))
    }
}

const DIGITS: [Key; 10] = [
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

#[cfg(any(windows, test))]
thread_local! {
    // One note per native digit press, including unmodified presses and repeats. egui
    // gives the number row and keypad the same physical digit and drops Num Lock itself.
    static NATIVE_DIGITS: std::cell::RefCell<std::collections::VecDeque<(Key, bool)>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

#[cfg(any(windows, test))]
pub(in crate::app) fn note_native_digit(digit: Key, shift_stripped: bool) {
    NATIVE_DIGITS.with_borrow_mut(|presses| presses.push_back((digit, shift_stripped)));
}

#[cfg(windows)]
pub(crate) fn install_keypad_message_hook(
    builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>,
) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CLEAR, VK_NUMLOCK, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    use winit::platform::windows::EventLoopBuilderExtWindows as _;

    const KEYPAD_ZERO_SCAN: u16 = 0x52;
    let mut remapped_zero = false;
    builder.with_msg_hook(move |message| {
        // SAFETY: winit passes a valid MSG for the duration of this callback.
        let message = unsafe { &*message.cast::<MSG>() };
        let scan = (message.lParam >> 16) as u16 & 0x01ff;
        let vkey = message.wParam as u16;
        let mut remap = false;
        if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            if let Some((digit, navigation)) = windows_digit(scan, vkey) {
                // GetKeyState follows this thread's message queue, so the toggle belongs
                // to this press even if Num Lock changes before egui paints its next frame.
                // SAFETY: takes a key number and touches no memory.
                let num_lock_on = unsafe { GetKeyState(VK_NUMLOCK.into()) & 1 != 0 };
                let shift_stripped = navigation && num_lock_on;
                if scan == KEYPAD_ZERO_SCAN {
                    // SAFETY: as above.
                    remapped_zero = shift_stripped || unsafe { GetKeyState(VK_SHIFT.into()) < 0 };
                    remap = remapped_zero;
                    if !remap && !num_lock_on {
                        // This Insert may be replaced by a clipboard action with no key event.
                        return false;
                    }
                }
                note_native_digit(digit, shift_stripped);
            }
        } else if matches!(message.message, WM_KEYUP | WM_SYSKEYUP) && scan == KEYPAD_ZERO_SCAN {
            remap = std::mem::take(&mut remapped_zero);
        }
        if remap {
            // egui-winit consumes Ctrl+Insert / Shift+Insert before RawInput.
            // egui has no Clear key, so VK_CLEAR makes it fall back to the original
            // keypad scan code on both press and release, regardless of Num Lock.
            let digit = MSG {
                wParam: VK_CLEAR.into(),
                ..*message
            };
            // SAFETY: a copy of the message that winit would dispatch, with another key.
            unsafe { DispatchMessageW(&digit) };
        }
        remap
    });
}

#[cfg(windows)]
fn windows_digit(scan: u16, vkey: u16) -> Option<(Key, bool)> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CLEAR, VK_DOWN, VK_END, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_NUMPAD0, VK_PRIOR,
        VK_RIGHT, VK_UP,
    };

    // Bit 8 is the extended-key flag. Dedicated navigation keys have it set.
    let row = [0x0b, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a];
    let pad = [0x52, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48, 0x49];
    let navigation = [
        VK_INSERT, VK_END, VK_DOWN, VK_NEXT, VK_LEFT, VK_CLEAR, VK_RIGHT, VK_HOME, VK_UP, VK_PRIOR,
    ];
    if let Some(index) = row.iter().position(|&code| code == scan) {
        return (vkey == u16::from(b'0') + index as u16).then_some((DIGITS[index], false));
    }
    let index = pad.iter().position(|&code| code == scan)?;
    if vkey == navigation[index] {
        Some((DIGITS[index], true))
    } else {
        (vkey == VK_NUMPAD0 + index as u16).then_some((DIGITS[index], false))
    }
}

#[cfg(any(windows, test))]
pub(in crate::app) fn restore_keypad_shift(
    raw: &mut egui::RawInput,
    recording: bool,
    commands: Option<(&TypeList, &Bindings)>,
) {
    NATIVE_DIGITS.with_borrow_mut(|presses| {
        if !raw.focused {
            presses.clear();
            return;
        }
        if presses.is_empty() {
            return;
        }
        for event in &mut raw.events {
            let egui::Event::Key {
                key,
                physical_key: Some(digit),
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if (*key, *digit) == (Key::Insert, Key::Num0) {
                continue;
            }
            let Some(index) = presses.iter().position(|(physical, _)| physical == digit) else {
                continue;
            };
            let Some((_, true)) = presses.remove(index) else {
                continue;
            };
            if modifiers.shift {
                continue;
            }
            let reported = Stroke::new(*key, *modifiers);
            let restored = Stroke::new(
                *digit,
                Modifiers {
                    shift: true,
                    ..*modifiers
                },
            );
            if recording
                || commands.is_some_and(|(types, bindings)| {
                    comment_command(restored, types, bindings).is_some()
                        || comment_command(reported, types, bindings).is_some()
                })
            {
                // Keep the logical key for egui's press/release tracking. Restore Shift
                // before core shortcuts can mistake this for unmodified navigation.
                modifiers.shift = true;
            }
        }
    });
}

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for modifier in self.modifiers() {
            write!(f, "{modifier}+")?;
        }
        f.write_str(self.key.name())
    }
}

impl FromStr for Stroke {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.trim().rsplit('+');
        let name = parts.next().ok_or(())?.trim();
        let key = Key::from_name(name)
            .or_else(|| {
                Key::ALL
                    .iter()
                    .copied()
                    .find(|k| k.name().eq_ignore_ascii_case(name))
            })
            .ok_or(())?;
        let mut mods = 0;
        for part in parts {
            let (_, bit) = MODIFIERS
                .iter()
                .find(|(label, _)| label.eq_ignore_ascii_case(part.trim()))
                .ok_or(())?;
            if mods & bit != 0 {
                return Err(());
            }
            mods |= bit;
        }
        Ok(Self { key, mods })
    }
}

// Viewer and editor commands with dedicated input paths keep their existing keys.
const CORE: &[(&str, Key, u8, &str)] = &[
    ("Play or Stop", Key::Space, 0, "Playback"),
    ("Next Frame", Key::ArrowRight, 0, "Playback"),
    ("Previous Frame", Key::ArrowLeft, 0, "Playback"),
    ("Next 10 Frames", Key::ArrowUp, 0, "Playback"),
    ("Previous 10 Frames", Key::ArrowDown, 0, "Playback"),
    ("Fit All", Key::F, SHIFT, "3D, Graph or Playback"),
    ("Add Comment (Hold or Tap)", Key::M, 0, "Comments"),
    ("Next Comment Type", Key::T, 0, "Comments"),
    ("Open File", Key::O, COMMAND, "Viewer"),
    ("Save", Key::S, COMMAND, "Viewer"),
    ("Add Folder", Key::O, COMMAND | SHIFT, "Viewer"),
    ("Open by Path", Key::L, COMMAND, "Viewer"),
    ("Save Captures", Key::S, COMMAND | SHIFT, "Viewer"),
    ("Undo", Key::Z, COMMAND, "Viewer"),
    ("Undo", Key::Z, COMMAND | ALT, "Viewer"),
    ("Redo", Key::Y, COMMAND, "Viewer"),
    ("Redo", Key::Z, COMMAND | SHIFT, "Viewer"),
    ("New Tab", Key::T, COMMAND, "Tabs"),
    ("Reopen Closed", Key::T, COMMAND | SHIFT, "Tabs"),
    ("Close View", Key::W, CTRL, "Tabs"),
    ("Next Tab", Key::Tab, COMMAND, "Tabs"),
    ("Next Tab", Key::PageDown, COMMAND, "Tabs"),
    ("Previous Tab", Key::Tab, COMMAND | SHIFT, "Tabs"),
    ("Previous Tab", Key::PageUp, COMMAND, "Tabs"),
    ("Rename", Key::F2, 0, "Tabs or Workspace"),
    ("Next File", Key::PageDown, 0, "Viewer"),
    ("Previous File", Key::PageUp, 0, "Viewer"),
    ("Toggle Left Panels", Key::B, COMMAND, "Viewer"),
    ("Toggle Right Panels", Key::B, COMMAND | ALT, "Viewer"),
    ("Toggle Bottom Panels", Key::J, COMMAND, "Viewer"),
    ("First Frame", Key::Home, 0, "Playback"),
    ("Last Frame", Key::End, 0, "Playback"),
    ("Next Gap", Key::Z, 0, "Markers"),
    ("Previous Gap", Key::Z, SHIFT, "Markers"),
    ("Set Edit Start", Key::V, 0, "Playback"),
    ("Set Edit End", Key::B, 0, "Playback"),
    ("Clear Edit Range", Key::B, SHIFT, "Playback"),
    ("Select Full Edit Range", Key::V, SHIFT, "Playback"),
    ("Set Work Start", Key::OpenBracket, 0, "Playback"),
    ("Set Work End", Key::CloseBracket, 0, "Playback"),
    ("Reset Work Range", Key::OpenBracket, SHIFT, "Playback"),
    ("Reset Work Range", Key::CloseBracket, SHIFT, "Playback"),
    ("Show or Hide Take", Key::Num1, 0, "Overlay"),
    ("Show or Hide File 2", Key::Num2, 0, "Overlay"),
    ("Show or Hide File 3", Key::Num3, 0, "Overlay"),
    ("Follow Selected", Key::G, 0, "3D"),
    ("Show Marker Names", Key::L, 0, "3D"),
    ("Fit Selection or Range", Key::F, 0, "3D, Graph or Playback"),
    ("Toggle QuickLabel", Key::D, 0, "Markers"),
    ("Toggle QuickLabel", Key::Q, 0, "Markers"),
    ("Next Label", Key::S, 0, "Markers"),
    ("Previous Label", Key::A, 0, "Markers"),
    ("Unlabel", Key::D, SHIFT, "Markers"),
    ("Fill Gap", Key::C, 0, "Markers"),
    ("Fill Gap with Pattern", Key::C, SHIFT, "Markers"),
    ("Model Based (unavailable)", Key::C, COMMAND | SHIFT, "Markers"),
    ("Smooth Selected Markers", Key::X, 0, "Markers"),
    ("Smooth All in Range", Key::X, SHIFT, "Markers"),
    ("Smooth Full Take", Key::X, COMMAND | ALT, "Markers"),
    ("Reconstruct", Key::R, SHIFT, "Markers"),
    ("Select All", Key::A, COMMAND, "Focused List or 3D"),
    ("Delete", Key::Delete, 0, "Focused Area"),
    ("Clear or Cancel", Key::Escape, 0, "Focused Area"),
    ("Open or Accept", Key::Enter, 0, "Focused Area"),
    ("Open Beside", Key::Enter, COMMAND, "Workspace"),
    ("Copy", Key::C, COMMAND, "Workspace"),
    ("Cut", Key::X, COMMAND, "Workspace"),
    ("Paste", Key::V, COMMAND, "Workspace"),
    ("Copy Path", Key::C, SHIFT | ALT, "Workspace"),
    ("Show in File Explorer", Key::R, SHIFT | ALT, "Workspace"),
    ("Find in Folder", Key::F, SHIFT | ALT, "Workspace"),
    ("Next Control", Key::Tab, 0, "Window"),
    ("Previous Control", Key::Tab, SHIFT, "Window"),
];

type Bindings = BTreeMap<String, String>;

/// Use registered shortcuts only. Text and clipboard events never enter the log.
pub(in crate::app) fn action_log_keys(events: &[egui::Event], bindings: &Bindings) -> Vec<String> {
    events.iter().filter_map(pressed_key_stroke).filter(|stroke| {
        CORE.iter().any(|&(_, key, mods, _)| *stroke == Stroke { key, mods }) ||
            bindings.values().any(|value| value.parse::<Stroke>().ok() == Some(*stroke))
    }).map(|stroke| stroke.to_string()).collect()
}

fn binding(bindings: &Bindings, name: &str) -> Option<Stroke> {
    bindings.get(name)?.parse().ok()
}

#[derive(Debug, PartialEq, Eq)]
enum Conflict<'a> {
    Viewer(&'static str),
    Comment(&'a str),
}

impl fmt::Display for Conflict<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Viewer(command) => f.write_str(command),
            Self::Comment(name) => write!(f, "Add Comment: {name}"),
        }
    }
}

fn conflict<'a>(
    stroke: Stroke,
    name: &str,
    types: &'a TypeList,
    bindings: &Bindings,
) -> Option<Conflict<'a>> {
    let core = CORE.iter().find(|(_, key, mods, _)| {
        let alias = COMMAND == CMD && *mods & CMD != 0 && (*mods ^ CMD ^ CTRL) == stroke.mods;
        *key == stroke.key && (*mods == stroke.mods || alias)
    });
    if let Some((command, _, _, _)) = core {
        return Some(Conflict::Viewer(command));
    }
    match (stroke.key, stroke.mods) {
        // The held-key check reserves M regardless of modifiers.
        (Key::M, _) => return Some(Conflict::Viewer("Add Comment (Hold or Tap)")),
        _ => {}
    }
    // The window backend transforms these presses into clipboard events before egui sees them.
    if stroke.mods & COMMAND != 0 || matches!(stroke.key, Key::Copy | Key::Cut | Key::Paste) {
        match stroke.key {
            Key::C | Key::Copy => return Some(Conflict::Viewer("Copy")),
            Key::X | Key::Cut => return Some(Conflict::Viewer("Cut")),
            Key::V | Key::Paste => return Some(Conflict::Viewer("Paste")),
            _ => {}
        }
    }
    if cfg!(target_os = "windows") {
        match stroke.key {
            Key::Insert if stroke.mods & CTRL != 0 => return Some(Conflict::Viewer("Copy")),
            Key::Insert if stroke.mods & SHIFT != 0 => return Some(Conflict::Viewer("Paste")),
            Key::Delete if stroke.mods & SHIFT != 0 => return Some(Conflict::Viewer("Cut")),
            _ => {}
        }
    }
    types
        .names()
        .find(|other| *other != name && binding(bindings, other) == Some(stroke))
        .map(Conflict::Comment)
}

fn comment_command<'a>(
    stroke: Stroke,
    types: &'a TypeList,
    bindings: &Bindings,
) -> Option<&'a Definition> {
    let row = types
        .rows()
        .iter()
        .find(|row| binding(bindings, &row.name) == Some(stroke))?;
    conflict(stroke, &row.name, types, bindings)
        .is_none()
        .then_some(row)
}

impl TakViewerApp {
    pub(in crate::app) fn comment_type_hotkey(&mut self, ctx: &egui::Context) {
        if self.settings.comment_hotkeys.is_empty()
            || !self.comment_types.ready()
            || self.typing(ctx)
            || key_focus::keys_blocked(ctx)
            || self.capture.is_some()
            || self.dirty_prompt.is_some()
            || self.hold.is_some()
            || self.comment_edit.is_some()
            || self.scene_marker_menu.is_open()
            || !matches!(
                key_focus::target(ctx),
                key_focus::Target::Scene(_)
                    | key_focus::Target::Markers(_)
                    | key_focus::Target::PlaybackBand(_)
                    | key_focus::Target::Graph(..)
                    | key_focus::Target::GraphCell(..)
                    | key_focus::Target::NamedMarkers(_)
                    | key_focus::Target::UnlabeledMarkers(_)
                    | key_focus::Target::Comments
            )
        {
            return;
        }
        let commands = keys::take_events(ctx, |event| {
            let stroke = pressed_key_stroke(event)?;
            comment_command(stroke, &self.comment_types.types, &self.settings.comment_hotkeys)
                .map(|row| (stroke, row.clone()))
        });
        let refused = !commands.is_empty() && self.edit_key_refused(ctx, "Comment");
        for (stroke, row) in commands {
            if refused { break; }
            self.with_source(stroke.source(), |app| app.make_typed_comment(ctx, app.active, &row.name, Some(row.meaning)));
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct Window {
    pub open: bool,
    binding_source: Option<ActionSource>,
    filter: String,
    record_keys: bool,
    recorded: Option<Stroke>,
    sort_by_precedence: bool,
    selected: Option<egui::Id>,
    last_row_click: Option<egui::Id>,
    focus_search: bool,
    draft: Option<Draft>,
}

struct Draft {
    name: String,
    stroke: Option<Stroke>,
    decision: Option<Decision>,
}

enum Decision {
    Save,
    Cancel,
}

enum RowAction {
    Edit,
    Clear,
    Reset,
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(RowAction) = |action| match action {
    RowAction::Edit { .. } | RowAction::Clear { .. } | RowAction::Reset { .. } => (),
};

const ROW_HEIGHT: f32 = 26.0;
const GUTTER: f32 = 28.0;
const SEARCH_HINT: &str = "Type to search in keybindings";
const CAPTURE_PROMPT: &str = "Press desired key combination and then press ENTER.";
const SELECTED: Color32 = Color32::from_rgb(0x04, 0x39, 0x5e);
const ZEBRA: Color32 = Color32::from_rgb(0x24, 0x24, 0x25);
const SEARCH_BG: Color32 = Color32::from_rgb(0x30, 0x30, 0x31);

impl Window {
    pub(in crate::app) fn binding_source(&self) -> ActionSource {
        self.binding_source.unwrap_or_else(ActionSource::program)
    }

    pub(in crate::app) fn open(&mut self) {
        self.open = true;
        self.focus_search = !self.record_keys;
    }

    pub(in crate::app) fn close(&mut self) {
        self.open = false;
        self.draft = None;
        self.selected = None;
        self.last_row_click = None;
    }

    pub(in crate::app) fn records_keys(&self) -> bool {
        self.open && (self.draft.is_some() || self.record_keys)
    }

    pub(in crate::app) fn read_keys(&mut self, ctx: &egui::Context) {
        if self.draft.is_none() && !self.record_keys {
            return;
        }
        let mut searched = false;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                if let Some(stroke) = pressed_stroke(event) {
                    if let Some(draft) = &mut self.draft {
                        if draft.decision.is_none() {
                            match (stroke.key, stroke.mods) {
                                (Key::Escape, 0) => draft.decision = Some(Decision::Cancel),
                                (Key::Enter, 0) => draft.decision = Some(Decision::Save),
                                _ => draft.stroke = Some(stroke),
                            }
                        }
                    } else if self.record_keys {
                        searched = true;
                        if (stroke.key, stroke.mods) == (Key::Escape, 0) {
                            self.record_keys = false;
                            self.focus_search = true;
                        } else {
                            self.recorded = Some(stroke);
                        }
                    }
                }
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::Text(_)
                )
            });
        });
        if searched {
            ui_action_from(ctx, ActionSource::user(By::Keyboard, Some(Via::TextField)),
                "hotkey_search", "Changed shortcut search", || json!({"record":self.record_keys}));
        }
    }

    pub(in crate::app) fn show(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        types: &TypeList,
        bindings: &mut Bindings,
        can_edit: bool,
        locked: bool,
    ) -> bool {
        self.binding_source = None;
        if !locked {
            self.finish_edit(ctx, types, bindings, can_edit);
        }
        let mut close = false;
        let mut back = false;
        let width = (area.width() - 20.0).clamp(220.0, 760.0);
        let frame =
            egui::Frame::window(&ctx.style()).inner_margin(egui::Margin::symmetric(9.0, 8.0));
        let window = egui::Window::new("Hotkey")
            .frame(frame)
            .title_bar(false)
            .collapsible(false)
            .fade_in(false)
            .resizable([true, false])
            .default_width(width)
            .min_width(220.0)
            .max_width((area.width() - 20.0).max(width))
            .default_pos(egui::pos2(
                area.center().x - (width + 20.0) / 2.0,
                area.top() + 42.0,
            ))
            .constrain_to(area)
            .show(ctx, |ui| {
                if locked {
                    ui.disable();
                }
                let (header, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 22.0),
                    egui::Sense::hover(),
                );
                ui.add_enabled_ui(self.draft.is_none(), |ui| {
                    let back_rect =
                        egui::Rect::from_min_size(header.min, egui::vec2(88.0, header.height()));
                    let back_button = ui
                        .put(
                            back_rect,
                            egui::Button::new(RichText::new("< Settings").color(theme::TEXT_DIM))
                                .frame(false),
                        );
                    back = back_button.clicked();
                    if back {
                        ui_action_from(ctx, widget_source(&back_button, Via::Button),
                            "hotkey_back", "Returned to Settings", || json!({}));
                    }
                    let close_rect = egui::Rect::from_min_size(
                        egui::pos2(header.right() - 22.0, header.top()),
                        egui::vec2(22.0, header.height()),
                    );
                    let close_button = icon_button(ui, close_rect, Icon::Clear, "Close Hotkey", false);
                    close = close_button.clicked();
                    if close {
                        ui_action_from(ctx, widget_source(&close_button, Via::Button),
                            "window_close", "Closed Hotkey", || json!({"window":"Hotkey"}));
                    }
                });
                paint_text(
                    ui,
                    header,
                    "Hotkey",
                    14.0,
                    theme::TEXT,
                    egui::Align2::CENTER_CENTER,
                );
                divider(ui, header);
                ui.add_space(3.0);
                self.search(ui);
                ui.add_space(7.0);
                if !can_edit {
                    ui.label("이 창에서는 단축키를 저장할 수 없어요.");
                }
                let height = (area.height() - 140.0).clamp(52.0, 376.0);
                if let Some((name, action, source)) = self.table(ui, types, bindings, height, can_edit) {
                    match action {
                        RowAction::Edit => {
                            ui_action_from(ctx, source, "hotkey_edit", "Started shortcut edit", || json!({"name":name}));
                            self.draft = Some(Draft {
                                name: name.to_owned(),
                                stroke: None,
                                decision: None,
                            });
                        }
                        RowAction::Clear => {
                            self.binding_source = Some(source);
                            bindings.insert(name.to_owned(), String::new());
                        }
                        RowAction::Reset => {
                            self.binding_source = Some(source);
                            bindings.remove(name);
                        }
                    }
                    ui.ctx().request_repaint();
                }
                ui.separator();
                ui.label(
                    RichText::new("Double-click a Comment Type row to set a key · Delete to clear")
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
            });
        if close || back {
            self.close();
        } else if let (Some(window), Some(draft)) = (window.filter(|_| !locked), &self.draft) {
            let taken = draft
                .stroke
                .and_then(|stroke| conflict(stroke, &draft.name, types, bindings));
            show_capture(ctx, window.response.rect, draft, taken);
        }
        back
    }

    fn search(&mut self, ui: &mut egui::Ui) {
        let interactive = self.draft.is_none() && ui.is_enabled();
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, SEARCH_BG);
        let mut right = rect.right() - 6.0;
        let mut tool_rect = || {
            let icon = egui::Rect::from_center_size(
                egui::pos2(right - 10.0, rect.center().y),
                egui::Vec2::splat(20.0),
            );
            right -= 24.0;
            icon
        };
        let sort = icon_button(
            ui,
            tool_rect(),
            Icon::Sort,
            "Sort by Precedence",
            self.sort_by_precedence,
        );
        if sort.clicked() && interactive {
            self.sort_by_precedence = !self.sort_by_precedence;
            ui_action_from(ui.ctx(), widget_source(&sort, Via::Button), "hotkey_sort",
                "Sorted shortcuts", || json!({"precedence":self.sort_by_precedence}));
        }
        let record = icon_button(
            ui,
            tool_rect(),
            Icon::Record,
            "Record Keys",
            self.record_keys,
        );
        if record.clicked() && interactive {
            self.record_keys = !self.record_keys;
            self.focus_search = !self.record_keys;
            ui_action_from(ui.ctx(), widget_source(&record, Via::Button), "hotkey_record",
                "Changed Record Keys", || json!({"record":self.record_keys}));
        }
        let has_query = if self.record_keys {
            self.recorded.is_some()
        } else {
            !self.filter.is_empty()
        };
        let clear = has_query.then(|| icon_button(ui, tool_rect(), Icon::Clear, "Clear search", false));
        if let Some(clear) = clear.filter(|r| r.clicked() && interactive) {
            ui_action_from(ui.ctx(), widget_source(&clear, Via::Button), "hotkey_search",
                "Cleared shortcut search", || json!({"cleared":true}));
            if self.record_keys {
                self.recorded = None;
            } else {
                self.filter.clear();
                self.focus_search = true;
            }
        }

        let field = egui::Rect::from_min_max(
            rect.left_top() + egui::vec2(9.0, 3.0),
            egui::pos2(right, rect.bottom() - 3.0),
        );
        let focused = if self.record_keys {
            if self.recorded.is_some() {
                keycaps(ui, field, self.recorded, false);
            } else {
                paint_text(
                    ui,
                    field,
                    "Press a key to search",
                    12.0,
                    theme::TEXT_DIM,
                    egui::Align2::LEFT_CENTER,
                );
            }
            true
        } else {
            let input = ui.put(
                field,
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(RichText::new(SEARCH_HINT).color(theme::TEXT_DIM))
                    .font(egui::FontId::proportional(12.0))
                    .margin(egui::Margin::symmetric(0.0, 2.0))
                    .frame(false)
                    .interactive(interactive)
                    .desired_width(field.width()),
            );
            if interactive && ui.is_visible() && std::mem::take(&mut self.focus_search) {
                input.request_focus();
            }
            if input.changed() {
                ui_action_from(ui.ctx(), text_source(&input), "hotkey_search",
                    "Changed shortcut search", || json!({"cleared":self.filter.is_empty()}));
            }
            interactive && input.has_focus()
        };
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            2.0,
            egui::Stroke::new(
                1.0_f32,
                if focused {
                    theme::ACTIVE_VIEW
                } else {
                    theme::GRAPH_SEP
                },
            ),
        );
    }

    fn table<'a>(
        &mut self,
        ui: &mut egui::Ui,
        types: &'a TypeList,
        bindings: &Bindings,
        height: f32,
        can_edit: bool,
    ) -> Option<(&'a str, RowAction, ActionSource)> {
        let id = ui.make_persistent_id("hotkey_rows");
        let interactive = self.draft.is_none() && ui.is_enabled();
        let query = self.filter.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let mut rows = shortcut_rows(id, types, bindings);
        rows.retain(|row| {
            if self.record_keys {
                self.recorded
                    .is_none_or(|stroke| row.stroke == Some(stroke))
            } else {
                row.matches(&words)
            }
        });
        if self.sort_by_precedence {
            rows.sort_by_key(|row| !(row.name.is_some() && row.stroke.is_some()));
        }
        self.selected = self
            .selected
            .filter(|selected| rows.iter().any(|row| &row.id == selected));

        let scroll_style = egui::style::ScrollStyle::solid();
        let scroll_width =
            scroll_style.bar_width + scroll_style.bar_inner_margin + scroll_style.bar_outer_margin;
        ui.spacing_mut().scroll = scroll_style;
        ui.spacing_mut().item_spacing.y = 0.0;
        let (heading, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ROW_HEIGHT),
            egui::Sense::hover(),
        );
        let mut heading_cells = heading;
        heading_cells.max.x -= scroll_width;
        for (cell, label) in
            columns(heading_cells)
                .into_iter()
                .zip(["Command", "Keybinding", "When", "Source"])
        {
            paint_text(
                ui,
                cell,
                label,
                12.0,
                theme::TEXT,
                egui::Align2::LEFT_CENTER,
            );
        }
        divider(ui, heading);

        // egui counts nearby clicks across widgets. Only clicks on the same row open it.
        let primary = egui::PointerButton::Primary;
        let primary_clicked = ui.input(|input| input.pointer.button_clicked(primary));
        let previous_row_click = self.last_row_click.take_if(|_| primary_clicked);
        let mut action = None;
        let rows_height = (height / ROW_HEIGHT).floor() * ROW_HEIGHT;
        egui::ScrollArea::vertical()
            .id_salt(id)
            .enable_scrolling(interactive)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .min_scrolled_height(rows_height)
            .max_height(rows_height)
            .auto_shrink([false, false])
            .show_rows(ui, ROW_HEIGHT, rows.len().max(1), |ui, visible| {
                if rows.is_empty() {
                    ui.label("No shortcuts found.");
                    return;
                }
                for index in visible {
                    let row = &rows[index];
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), ROW_HEIGHT),
                        egui::Sense::hover(),
                    );
                    let sense = if interactive {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    };
                    let response = ui.interact(rect, row.id, sense);
                    if response.clicked_by(primary) {
                        self.last_row_click = Some(row.id);
                    }
                    if response.clicked() || response.secondary_clicked() {
                        response.request_focus();
                        self.selected = Some(row.id);
                    }
                    let picked = self.selected == Some(row.id);
                    let hovered = ui.rect_contains_pointer(rect);
                    let bg = if picked {
                        SELECTED
                    } else if hovered && interactive {
                        theme::ROW_ALT
                    } else if index % 2 != 0 {
                        ZEBRA
                    } else {
                        theme::PANEL_BG_DARK
                    };
                    ui.painter().rect_filled(rect, 0.0, bg);
                    if picked {
                        ui.painter().rect_stroke(
                            rect.shrink(0.5),
                            0.0,
                            egui::Stroke::new(1.0_f32, theme::ACTIVE_VIEW),
                        );
                    }

                    let [command, key, when, source] = columns(rect);
                    let blocked = row.stroke.zip(row.name).is_some_and(|(stroke, name)| {
                        conflict(stroke, name, types, bindings).is_some()
                    });
                    let command_color = if blocked {
                        theme::WARN
                    } else if picked {
                        theme::TAB_TEXT_ACTIVE
                    } else {
                        theme::TEXT
                    };
                    let detail_color = if picked { theme::TEXT } else { theme::TEXT_DIM };
                    paint_text(
                        ui,
                        command,
                        &row.command,
                        12.0,
                        command_color,
                        egui::Align2::LEFT_CENTER,
                    );
                    paint_text(
                        ui,
                        when,
                        row.scope,
                        12.0,
                        detail_color,
                        egui::Align2::LEFT_CENTER,
                    );
                    paint_text(
                        ui,
                        source,
                        row.source,
                        12.0,
                        detail_color,
                        egui::Align2::LEFT_CENTER,
                    );
                    keycaps(ui, key, row.stroke, false);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            ui.is_enabled(),
                            picked,
                            &*row.command,
                        )
                    });
                    let response = if blocked && interactive {
                        response.on_hover_text("이 단축키는 다른 동작과 겹쳐서 쓸 수 없어요.")
                    } else {
                        response
                    };
                    let Some(name) = row.name.filter(|_| can_edit) else {
                        continue;
                    };
                    let pencil_rect = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + 14.0, rect.center().y),
                        egui::Vec2::splat(20.0),
                    );
                    let pencil = (picked || (hovered && interactive))
                        .then(|| icon_button(
                            ui,
                            pencil_rect,
                            Icon::Pencil(row.id),
                            "Edit keybinding",
                            false,
                        )).filter(|r| r.clicked());
                    if !interactive {
                        continue;
                    }
                    let double_click = previous_row_click == Some(row.id)
                        && (response.double_clicked_by(primary)
                            || response.triple_clicked_by(primary));
                    if pencil.is_some() || double_click {
                        self.selected = Some(row.id);
                        let source = pencil.as_ref().map_or_else(
                            || widget_source(&response, Via::List), |r| widget_source(r, Via::Button));
                        action = Some((name, RowAction::Edit, source));
                    }
                    if picked
                        && response.has_focus()
                        && !self.record_keys
                        && bindings.get(name).is_some_and(|key| !key.is_empty())
                    {
                        let clear = loose_key(ui.ctx(), Key::Delete).or(loose_key(ui.ctx(), Key::Backspace));
                        if clear.is_some() {
                            action = Some((name, RowAction::Clear, ActionSource::user(By::Keyboard, Some(Via::List))));
                        }
                    }
                    response.context_menu(|ui| {
                        for (label, enabled, command) in [
                            ("Edit keybinding", true, RowAction::Edit),
                            (
                                "Clear",
                                bindings.get(name).is_some_and(|key| !key.is_empty()),
                                RowAction::Clear,
                            ),
                            (
                                "Reset to Default",
                                bindings.contains_key(name),
                                RowAction::Reset,
                            ),
                        ] {
                            let item = ui.add_enabled(enabled, egui::Button::new(label));
                            if item.clicked() {
                                action = Some((name, command, widget_source(&item, Via::ContextMenu)));
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
        let (bottom, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height - rows_height),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(bottom, 0.0, theme::PANEL_BG_DARK);
        ui.add_space(8.0);
        action
    }

    fn finish_edit(
        &mut self,
        ctx: &egui::Context,
        types: &TypeList,
        bindings: &mut Bindings,
        can_edit: bool,
    ) {
        let Some(draft) = &mut self.draft else { return };
        if !can_edit || !types.names().any(|name| name == draft.name) {
            self.draft = None;
            return;
        }
        let Some(decision) = draft.decision.take() else {
            return;
        };
        if matches!(decision, Decision::Save) {
            let Some(stroke) = draft.stroke else { return };
            if conflict(stroke, &draft.name, types, bindings).is_some() {
                return;
            }
            bindings.insert(draft.name.clone(), stroke.to_string());
            self.binding_source = Some(ActionSource::user(By::Keyboard, Some(Via::Dialog)));
        };
        self.draft = None;
        if let Some(id) = self.selected {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }
}

fn show_capture(
    ctx: &egui::Context,
    window: egui::Rect,
    draft: &Draft,
    taken: Option<Conflict<'_>>,
) {
    let id = egui::Id::new("hotkey_capture");
    let size = egui::vec2(
        (window.width() - 20.0).min(420.0),
        if taken.is_some() { 130.0 } else { 106.0 },
    );
    let bounds = egui::Rect::from_center_size(window.center(), size);
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(bounds.min)
        .default_size(size)
        .fade_in(false)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter().add(
                egui::epaint::Shadow {
                    offset: [0.0, 7.0].into(),
                    blur: 16.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(145),
                }
                .as_shape(rect, 3.0),
            );
            ui.painter().rect_filled(rect, 3.0, theme::PANEL_BG);
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                3.0,
                egui::Stroke::new(1.0_f32, theme::GRAPH_SEP),
            );
            let line = |top, height| {
                egui::Rect::from_min_size(
                    rect.min + egui::vec2(18.0, top),
                    egui::vec2(rect.width() - 36.0, height),
                )
            };
            paint_text(
                ui,
                line(12.0, 20.0),
                CAPTURE_PROMPT,
                12.0,
                theme::TEXT,
                egui::Align2::CENTER_CENTER,
            );
            let input = line(39.0, 30.0);
            ui.painter().rect_filled(input, 1.0, theme::PANEL_BG_DARK);
            let color = if taken.is_some() {
                theme::WARN
            } else {
                theme::ACTIVE_VIEW
            };
            ui.painter()
                .rect_stroke(input.shrink(0.5), 1.0, egui::Stroke::new(1.0_f32, color));
            keycaps(ui, input, draft.stroke, true);
            if let Some(command) = taken {
                paint_text(
                    ui,
                    line(73.0, 20.0),
                    &format!("같은 키를 ‘{command}’에서 쓰고 있어요."),
                    12.0,
                    theme::WARN,
                    egui::Align2::CENTER_CENTER,
                );
            }
            paint_text(
                ui,
                line(rect.height() - 32.0, 20.0),
                &format!("Add Comment: {} · Esc to cancel", draft.name),
                11.0,
                theme::TEXT_DIM,
                egui::Align2::CENTER_CENTER,
            );
            response.request_focus();
        });
}

/// The stroke of a key event, held keys and key-ups too, or of a clipboard action: egui-winit can
/// deliver one in place of the key press.
pub(in crate::app) fn event_stroke(event: &egui::Event) -> Option<Stroke> {
    let key = match event {
        egui::Event::Copy => Key::C,
        egui::Event::Cut => Key::X,
        egui::Event::Paste(_) => Key::V,
        egui::Event::Key { key, physical_key, modifiers, .. } => {
            let digit = physical_key.filter(|key| modifiers.shift && DIGITS.contains(key));
            return Some(Stroke::new(digit.unwrap_or(*key), *modifiers));
        }
        _ => return None,
    };
    Some(Stroke { key, mods: COMMAND })
}

fn pressed_key_stroke(event: &egui::Event) -> Option<Stroke> {
    matches!(event, egui::Event::Key { pressed: true, repeat: false, .. }).then(|| event_stroke(event)).flatten()
}

fn pressed_stroke(event: &egui::Event) -> Option<Stroke> {
    if matches!(event, egui::Event::Key { .. }) { pressed_key_stroke(event) } else { event_stroke(event) }
}

fn shortcut_rows<'a>(id: egui::Id, types: &'a TypeList, bindings: &Bindings) -> Vec<Row<'a>> {
    let mut rows = Vec::with_capacity(types.rows().len() + CORE.len());
    rows.extend(types.names().map(|name| Row {
        id: id.with(("comment", name)),
        command: Cow::Owned(format!("Add Comment: {name}")),
        name: Some(name),
        stroke: binding(bindings, name),
        scope: "Writable Take",
        source: if bindings.contains_key(name) {
            "User"
        } else {
            "Default"
        },
    }));
    rows.extend(
        CORE.iter()
            .enumerate()
            .map(|(index, &(command, key, mods, scope))| Row {
                id: id.with(index),
                command: Cow::Borrowed(command),
                name: None,
                stroke: Some(Stroke { key, mods }),
                scope,
                source: "Default",
            }),
    );
    rows.push(Row {
        id: id.with("record_actions"),
        command: Cow::Borrowed(crate::app::history::action_log_writer::LABEL),
        name: None,
        stroke: None,
        scope: "Viewer",
        source: "Default",
    });
    rows
}

pub(crate) fn shortcuts(types: &TypeList, bindings: &Bindings, query: &str) -> serde_json::Value {
    let lower = query.to_lowercase();
    let words = lower.split_whitespace().collect::<Vec<_>>();
    let rows = shortcut_rows(egui::Id::new("keys"), types, bindings);
    json!(rows.iter().filter(|row| row.matches(&words)).map(|r| json!({
        "command": r.command, "key": r.name, "editable": r.name.is_some(), "scope": r.scope, "source": r.source,
        "value": r.name.and_then(|n| bindings.get(n).cloned()).or_else(|| r.stroke.map(|s| s.to_string()))
    })).collect::<Vec<_>>())
}

pub(crate) fn same_shortcut(a: &str, b: &str) -> bool {
    a == b || matches!((a.parse::<Stroke>(), b.parse::<Stroke>()), (Ok(x), Ok(y)) if x == y)
}

pub(crate) fn set_shortcut(types: &TypeList, bindings: &mut Bindings, name: &str, value: Option<&str>) -> Result<(), String> {
    match value {
        None => { bindings.remove(name); }
        Some("") => { bindings.insert(name.into(), String::new()); }
        Some(text) => {
            let stroke: Stroke = text.parse().map_err(|_| "단축키를 확인해 주세요.")?;
            if !cfg!(target_os = "macos") && stroke.mods & CMD != 0 {
                return Err("이 컴퓨터에서는 Cmd 키를 받을 수 없어요. 맥에서만 쓸 수 있어요.".into());
            }
            if let Some(other) = conflict(stroke, name, types, bindings) {
                return Err(format!("이미 쓰는 단축키예요. {other}"));
            }
            bindings.insert(name.into(), stroke.to_string());
        }
    }
    Ok(())
}

struct Row<'a> {
    id: egui::Id,
    command: Cow<'a, str>,
    name: Option<&'a str>,
    stroke: Option<Stroke>,
    scope: &'static str,
    source: &'static str,
}

impl Row<'_> {
    fn matches(&self, words: &[&str]) -> bool {
        if words.is_empty() {
            return true;
        }
        let keys = self.stroke.map_or_else(String::new, |key| key.to_string());
        let caps = self.stroke.map_or_else(String::new, |key| {
            key.modifiers()
                .chain([key.key.symbol_or_name()])
                .collect::<Vec<_>>()
                .join("+")
        });
        let text = format!(
            "{} {keys} {caps} {} {}",
            self.command, self.scope, self.source
        )
        .to_lowercase();
        words.iter().all(|word| text.contains(word))
    }
}

fn columns(rect: egui::Rect) -> [egui::Rect; 4] {
    let left = rect.left() + GUTTER;
    let width = (rect.width() - GUTTER).max(0.0);
    let edges = [0.0, 294.0, 462.0, 624.0, 722.0].map(|offset| left + width * offset / 722.0);
    std::array::from_fn(|i| {
        egui::Rect::from_x_y_ranges(edges[i]..=(edges[i + 1] - 4.0), rect.y_range())
    })
}

fn divider(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        egui::Stroke::new(1.0_f32, theme::GRAPH_SEP),
    );
}

fn paint_text(
    ui: &egui::Ui,
    rect: egui::Rect,
    text: &str,
    size: f32,
    color: Color32,
    align: egui::Align2,
) {
    let job = egui::text::LayoutJob::simple(text.to_owned(), egui::FontId::proportional(size), color, f32::INFINITY);
    let galley = ui.fonts(|fonts| fonts.layout_job(theme::one_line(job, rect.width())));
    let pos = align.align_size_within_rect(galley.size(), rect).min;
    ui.painter().with_clip_rect(rect).galley(pos, galley, color);
}

fn keycaps(ui: &egui::Ui, rect: egui::Rect, stroke: Option<Stroke>, centered: bool) {
    let Some(stroke) = stroke else { return };
    let font = egui::FontId::proportional(11.0);
    let caps: Vec<_> = stroke
        .modifiers()
        .chain([stroke.key.symbol_or_name()])
        .map(|label| {
            ui.fonts(|fonts| fonts.layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT))
        })
        .collect();
    let gap = 10.0;
    let width =
        caps.iter().map(|cap| cap.size().x + 10.0).sum::<f32>() + gap * (caps.len() - 1) as f32;
    let mut left = if centered {
        rect.center().x - width / 2.0
    } else {
        rect.left()
    };
    let painter = ui.painter().with_clip_rect(rect);
    for (index, cap) in caps.into_iter().enumerate() {
        if index != 0 {
            painter.text(
                egui::pos2(left - gap / 2.0, rect.center().y),
                egui::Align2::CENTER_CENTER,
                "+",
                font.clone(),
                theme::TEXT_DIM,
            );
        }
        let key = egui::Rect::from_min_size(
            egui::pos2(left, rect.center().y - 9.0),
            egui::vec2(cap.size().x + 10.0, 18.0),
        );
        painter.rect_filled(
            key.translate(egui::vec2(0.0, 1.0)),
            3.0,
            Color32::from_gray(22),
        );
        painter.rect_filled(key, 3.0, theme::TAB_BG_INACTIVE);
        painter.rect_stroke(
            key.shrink(0.5),
            3.0,
            egui::Stroke::new(1.0_f32, Color32::from_gray(75)),
        );
        painter.galley(key.center() - cap.size() / 2.0, cap, theme::TEXT);
        left += key.width() + gap;
    }
}

#[derive(Clone, Copy, Hash)]
enum Icon {
    Record,
    Sort,
    Clear,
    Pencil(egui::Id),
}

fn icon_button(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: Icon,
    label: &str,
    selected: bool,
) -> egui::Response {
    let response = ui.interact(rect, ui.id().with((icon, label)), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    let painter = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 2.0, if selected { SELECTED } else { theme::MENU_BG });
    }
    let color = if selected || response.hovered() {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    let stroke = egui::Stroke::new(1.0_f32, color);
    let center = rect.center();
    let at = |x, y| center + egui::vec2(x, y);
    let line = |x1, y1, x2, y2| painter.line_segment([at(x1, y1), at(x2, y2)], stroke);
    match icon {
        Icon::Record => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(12.0, 9.0)),
                1.0,
                stroke,
            );
            for x in [-3.0, 0.0, 3.0] {
                painter.circle_filled(at(x, -1.5), 0.6, color);
            }
            line(-3.0, 1.5, 3.0, 1.5);
        }
        Icon::Sort => {
            line(-4.0, -5.0, -4.0, 4.0);
            line(-4.0, 4.0, -6.0, 2.0);
            line(-4.0, 4.0, -2.0, 2.0);
            line(-1.0, -4.0, 6.0, -4.0);
            line(-1.0, -1.0, 4.0, -1.0);
            line(-1.0, 2.0, 2.0, 2.0);
        }
        Icon::Clear => theme::paint_cross(painter, center, 4.0, false, stroke),
        Icon::Pencil(_) => {
            painter.add(egui::Shape::closed_line(
                vec![
                    at(-5.0, 5.0),
                    at(-4.0, 1.0),
                    at(2.5, -5.5),
                    at(5.5, -2.5),
                    at(-1.0, 4.0),
                ],
                stroke,
            ));
            line(0.5, -3.5, 3.5, -0.5);
        }
    }
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Motive live2 §9. Every installed chord has exactly one viewer owner.
    #[test]
    fn live2_installed_marker_hotkeys() {
        for (key, mods, action) in [
            (Key::D, 0, "Toggle QuickLabel"), (Key::D, SHIFT, "Unlabel"),
            (Key::A, 0, "Previous Label"), (Key::S, 0, "Next Label"),
            (Key::V, 0, "Set Edit Start"), (Key::B, 0, "Set Edit End"),
            (Key::B, SHIFT, "Clear Edit Range"), (Key::V, SHIFT, "Select Full Edit Range"),
            (Key::Z, COMMAND, "Undo"), (Key::Z, COMMAND | ALT, "Undo"),
            (Key::Y, COMMAND, "Redo"), (Key::L, 0, "Show Marker Names"),
            (Key::Z, COMMAND | SHIFT, "Redo"),
            (Key::C, COMMAND | SHIFT, "Model Based (unavailable)"),
            (Key::G, 0, "Follow Selected"), (Key::F, 0, "Fit Selection or Range"),
            (Key::F, SHIFT, "Fit All"), (Key::Q, 0, "Toggle QuickLabel"),
            (Key::Z, 0, "Next Gap"), (Key::Z, SHIFT, "Previous Gap"),
            (Key::C, 0, "Fill Gap"), (Key::C, SHIFT, "Fill Gap with Pattern"),
            (Key::X, 0, "Smooth Selected Markers"), (Key::X, SHIFT, "Smooth All in Range"),
            (Key::X, COMMAND | ALT, "Smooth Full Take"),
        ] {
            let matches: Vec<_> = CORE.iter().filter(|r| (r.1, r.2) == (key, mods)).map(|r| r.0).collect();
            assert_eq!(matches, [action], "{key:?} {mods}");
        }
    }

    const CTRL_ALT: Modifiers = Modifiers {
        ctrl: true,
        alt: true,
        command: true,
        ..Modifiers::NONE
    };

    fn digit_event(logical: Key, physical_key: Option<Key>, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key: logical,
            physical_key,
            modifiers,
            pressed: true,
            repeat: false,
        }
    }

    #[test]
    fn hotkey_keypad_restores_shift_only_with_native_evidence() {
        let navigation = [
            Key::Num0,
            Key::End,
            Key::ArrowDown,
            Key::PageDown,
            Key::ArrowLeft,
            Key::Num5,
            Key::ArrowRight,
            Key::Home,
            Key::ArrowUp,
            Key::PageUp,
        ];
        let shifted = Modifiers {
            shift: true,
            ..CTRL_ALT
        };
        for (digit, logical) in DIGITS.into_iter().zip(navigation) {
            let stripped = digit_event(logical, Some(digit), CTRL_ALT);
            let mut raw = egui::RawInput {
                focused: true,
                modifiers: CTRL_ALT,
                events: vec![
                    stripped.clone(),
                    stripped,
                    digit_event(logical, Some(digit), shifted),
                    digit_event(digit, Some(digit), shifted),
                ],
                ..Default::default()
            };
            for stripped in [false, true, true, false] {
                note_native_digit(digit, stripped);
            }
            restore_keypad_shift(&mut raw, true, None);
            assert_eq!(
                raw.modifiers, CTRL_ALT,
                "frame modifiers still reflect the backend"
            );
            let expected = [
                Stroke::new(logical, CTRL_ALT),
                Stroke::new(digit, shifted),
                Stroke::new(digit, shifted),
                Stroke::new(digit, shifted),
            ];
            for (event, stroke) in raw.events.iter().zip(expected) {
                assert_eq!(pressed_key_stroke(event), Some(stroke));
                assert_eq!(pressed_stroke(event), Some(stroke));
            }
        }
        for physical in [Some(Key::End), None] {
            assert_eq!(
                pressed_key_stroke(&digit_event(Key::End, physical, CTRL_ALT)),
                Some(Stroke::new(Key::End, CTRL_ALT))
            );
        }
        for mods in [Modifiers::NONE, CTRL_ALT] {
            let mut raw = egui::RawInput {
                events: vec![digit_event(Key::End, Some(Key::Num1), mods)],
                ..Default::default()
            };
            note_native_digit(Key::Num1, false);
            restore_keypad_shift(&mut raw, true, None);
            assert_eq!(
                pressed_key_stroke(&raw.events[0]),
                Some(Stroke::new(Key::End, mods))
            );
        }
    }

    #[test]
    fn hotkey_shifted_symbols_keep_their_key_unless_they_come_from_a_digit() {
        let shifted = Modifiers {
            shift: true,
            ..CTRL_ALT
        };
        assert_eq!(
            Key::from_name("!"),
            None,
            "egui 0.29 uses the physical fallback"
        );
        for (logical, physical) in [
            (Key::Questionmark, Key::Slash),
            (Key::Colon, Key::Semicolon),
            (Key::Pipe, Key::Backslash),
            (Key::Plus, Key::Equals),
        ] {
            assert_eq!(
                pressed_key_stroke(&digit_event(logical, Some(physical), shifted)),
                Some(Stroke::new(logical, shifted))
            );
        }
        assert_eq!(
            pressed_key_stroke(&digit_event(Key::Plus, Some(Key::Num1), shifted)),
            Some(Stroke::new(Key::Num1, shifted))
        );
    }

    #[test]
    fn hotkey_shifted_keypad_zero_survives_clipboard_translation() {
        let mut raw = egui::RawInput {
            // The Windows message hook makes egui fall back to the digit's scan code,
            // while ordinary Ctrl+Insert still produces Copy.
            events: vec![
                digit_event(Key::Num0, Some(Key::Num0), CTRL_ALT),
                egui::Event::Copy,
            ],
            ..Default::default()
        };
        note_native_digit(Key::Num0, true);
        restore_keypad_shift(&mut raw, true, None);
        assert_eq!(
            pressed_stroke(&raw.events[0]),
            "Ctrl+Alt+Shift+0".parse().ok()
        );
        assert_eq!(
            pressed_stroke(&raw.events[1]),
            Some(Stroke {
                key: Key::C,
                mods: COMMAND
            })
        );
        assert_eq!(pressed_key_stroke(&raw.events[1]), None);
    }

    #[cfg(windows)]
    #[test]
    fn hotkey_windows_digit_messages_distinguish_keypad_and_dedicated_navigation() {
        let navigation = [
            (0x52, 0x2d),
            (0x4f, 0x23),
            (0x50, 0x28),
            (0x51, 0x22),
            (0x4b, 0x25),
            (0x4c, 0x0c),
            (0x4d, 0x27),
            (0x47, 0x24),
            (0x48, 0x26),
            (0x49, 0x21),
        ];
        for (i, (scan, vk)) in navigation.into_iter().enumerate() {
            assert_eq!(windows_digit(scan, vk), Some((DIGITS[i], true)));
            assert_eq!(windows_digit(scan | 0x100, vk), None);
            assert_eq!(
                windows_digit(scan, 0x60 + i as u16),
                Some((DIGITS[i], false))
            );
            assert_eq!(windows_digit(scan, 0x10), None, "fake Shift message");
            let row = if i == 0 { 0x0b } else { i as u16 + 1 };
            assert_eq!(
                windows_digit(row, 0x30 + i as u16),
                Some((DIGITS[i], false))
            );
        }
    }

    #[test]
    fn native_personal_settings_modifiers() {
        let stored: Stroke = "Cmd+F9".parse().unwrap();
        let mac = cfg!(target_os = "macos");
        let event = Modifiers { command: true, mac_cmd: mac, ctrl: !mac, ..Modifiers::NONE };
        assert_eq!(Stroke::new(Key::F9, event) == stored, mac);
        assert_eq!(stored.to_string(), "Cmd+F9");
    }

    #[test]
    fn hotkey_parse_format_round_trip_and_exact_modifiers() {
        for &key in Key::ALL {
            let stroke = Stroke {
                key,
                mods: CTRL | ALT | SHIFT,
            };
            assert_eq!(stroke.to_string().parse(), Ok(stroke));
        }
        let stroke = "shift + ctrl + k".parse::<Stroke>().unwrap();
        assert_eq!(stroke.to_string(), "Ctrl+Shift+K");
        let ctrl_shift = Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(Stroke::new(Key::K, ctrl_shift), stroke);
        assert_ne!(Stroke::new(Key::K, Modifiers::CTRL), stroke);
        for text in ["", "Ctrl+NoSuchKey", "Ctrl+Alt", "Ctrl+Ctrl+K", "Ctrl++K"] {
            assert!(text.parse::<Stroke>().is_err(), "{text}");
        }
    }

    #[test]
    fn hotkey_conflicts_and_unbound_defaults() {
        let types = TypeList::default();
        let mut bindings = Bindings::new();
        let stroke = "Alt+K".parse::<Stroke>().unwrap();
        assert_eq!(comment_command(stroke, &types, &bindings), None);
        assert_eq!(
            conflict("Space".parse().unwrap(), "Range OK", &types, &bindings),
            Some(Conflict::Viewer("Play or Stop"))
        );
        assert_eq!(
            conflict("Shift+M".parse().unwrap(), "Range OK", &types, &bindings),
            Some(Conflict::Viewer("Add Comment (Hold or Tap)"))
        );
        bindings.insert("Range OK".into(), "bad key".into());
        assert_eq!(binding(&bindings, "Range OK"), None);
        bindings.insert("Range OK".into(), stroke.to_string());
        bindings.insert("Removed type".into(), stroke.to_string());
        assert!(conflict(stroke, "Range OK", &types, &bindings).is_none());
        assert_eq!(
            comment_command(stroke, &types, &bindings).unwrap().name,
            "Range OK"
        );
        bindings.insert("File bad".into(), stroke.to_string());
        assert_eq!(
            conflict(stroke, "Range OK", &types, &bindings),
            Some(Conflict::Comment("File bad"))
        );
        assert_eq!(comment_command(stroke, &types, &bindings), None);
        bindings.insert("File bad".into(), String::new());
        assert_eq!(
            comment_command(stroke, &types, &bindings).unwrap().name,
            "Range OK"
        );
        bindings.remove("Range OK");
        assert_eq!(comment_command(stroke, &types, &bindings), None);
    }

    #[test]
    fn hotkey_legacy_json_and_ron_keep_existing_settings() {
        let ron: Settings =
            ron::from_str(r#"(workspace_roots:["/old"], speed:2.0, graph_opacity:31)"#).unwrap();
        let json: Settings =
            serde_json::from_str(r#"{"workspace_roots":["/old"],"speed":2.0,"graph_opacity":31}"#)
                .unwrap();
        for mut settings in [ron, json] {
            assert_eq!(settings.workspace_roots, ["/old"]);
            assert_eq!(settings.speed, 2.0);
            assert_eq!(settings.graph_opacity, 31);
            assert!(settings.comment_hotkeys.is_empty());
            settings
                .comment_hotkeys
                .insert("Range OK".into(), "Ctrl+K".into());
            let saved = ron::to_string(&settings).unwrap();
            let read: Settings = ron::from_str(&saved).unwrap();
            assert_eq!(read.workspace_roots, settings.workspace_roots);
            assert_eq!(read.comment_hotkeys, settings.comment_hotkeys);
        }
    }

    #[test]
    fn clear_mark_keeps_its_two_strokes() {
        let place = egui::Rect::from_center_size(egui::pos2(20.25, 10.0), egui::vec2(20.0, 20.0));
        let stroke = egui::Stroke::new(1.0_f32, theme::TEXT_DIM);
        assert_eq!(theme::drawn(|ui| { icon_button(ui, place, Icon::Clear, "Clear", false); }), [
            egui::Shape::line_segment([egui::pos2(16.25, 6.0), egui::pos2(24.25, 14.0)], stroke),
            egui::Shape::line_segment([egui::pos2(16.25, 14.0), egui::pos2(24.25, 6.0)], stroke),
        ]);
    }
}
