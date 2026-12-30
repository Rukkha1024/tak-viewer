//! One Esc press has one owner. Topmost first: menu or popup, Notice or error, the unsaved box,
//! a focused text or number field, then the top app window. Only with none of them open does
//! the key reach the pane rules (range, picks, Reorder, SSH work). An enlarged GRAPH cell goes
//! back before the range does.
use crate::app::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppWindow { Error, Notice, Warnings, Path, Captures, Hotkey, Settings, Help, Updates, AnatomyAbout, C3dExport }

impl AppWindow {
    fn layer(self) -> egui::LayerId {
        let (order, id) = match self {
            Self::Error => (egui::Order::Tooltip, "파일을 열 수 없어요"),
            Self::Notice => (egui::Order::Tooltip, "알림"),
            Self::Warnings => (egui::Order::Middle, "읽기 경고"),
            Self::Path => (egui::Order::Middle, "경로로 열기"),
            Self::Captures => (egui::Order::Middle, "캡처를 저장했어요"),
            Self::Hotkey => (egui::Order::Middle, "Hotkey"),
            Self::Settings => (egui::Order::Middle, "설정"),
            Self::Help => (egui::Order::Middle, "Controls"),
            Self::Updates => (egui::Order::Middle, "Updates"),
            Self::AnatomyAbout => (egui::Order::Middle, "About TAK Viewer"),
            Self::C3dExport => (egui::Order::Middle, "c3d export"),
        };
        egui::LayerId::new(order, egui::Id::new(id))
    }
}

#[test]
fn layout_strip_below_app_windows() {
    use self::AppWindow::*;
    let strip = crate::app::frame::layout_strip_layer().order;
    for window in [Settings, Hotkey, Help, C3dExport, Updates, Path, Captures, Warnings,
                   AnatomyAbout, Error, Notice] {
        assert!(strip < window.layer().order, "{:?}", window.layer());
    }
    // Unsaved changes and Watch use egui::Window's default order.
    assert!(strip < egui::Order::Middle);
}

#[derive(Default)]
pub(in crate::app) struct Escape {
    /// Taken from the app's key rules, given back to egui while the window is drawn.
    kept: Vec<egui::Event>,
    popup: bool,
    /// This press already closed something; its key repeats do nothing.
    spent: bool,
    /// egui drops text focus on Esc before the app sees the key, so the last frame's is kept.
    text: Option<egui::Id>,
    pub(in crate::app) cancel_dirty: Option<crate::model::action_source::ActionSource>,
    /// Esc in the Reconstruct question (= Cancel).
    pub(in crate::app) cancel_reconstruct: Option<crate::model::action_source::ActionSource>,
    /// Windows in the order they appeared, for when egui's top layer is not one of them.
    shown: Vec<AppWindow>,
}

fn is_escape(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key: Key::Escape, pressed: true, modifiers, .. } if modifiers.is_none())
}

fn take(ctx: &egui::Context) -> Vec<egui::Event> {
    ctx.input_mut(|i| {
        let (esc, rest) = std::mem::take(&mut i.events).into_iter().partition(is_escape);
        i.events = rest;
        esc
    })
}

fn popup_open(ctx: &egui::Context) -> bool {
    key_focus::other_popup_open(ctx, egui::Id::NULL)
}

impl TakViewerApp {
    fn window_open(&self, window: AppWindow) -> bool {
        match window {
            AppWindow::Error => self.error.is_some(),
            AppWindow::Notice => self.notice.is_some(),
            AppWindow::Warnings => self.show_warnings,
            AppWindow::Path => self.path_input.is_some(),
            AppWindow::Captures => self.capture_done.is_some(),
            AppWindow::Hotkey => self.hotkey_window.open,
            AppWindow::Settings => self.show_settings,
            AppWindow::Help => self.show_help,
            AppWindow::Updates => self.updater.is_open(),
            AppWindow::AnatomyAbout => self.anatomy.show_about,
            AppWindow::C3dExport => self.c3d_window.is_some(),
        }
    }

    fn top_window(&self, ctx: &egui::Context, order: egui::Order) -> Option<AppWindow> {
        let open = || self.escape.shown.iter().rev().copied()
            .filter(|w| w.layer().order == order && self.window_open(*w));
        let top = ctx.memory(|m| m.areas().top_layer_id(order));
        open().find(|w| Some(w.layer()) == top).or_else(|| open().next())
    }

    /// The same as the window's own close button.
    fn close_window(&mut self, window: AppWindow) {
        self.log_action("escape", "Closed window with Esc", || serde_json::json!({"window": format!("{window:?}")}));
        match window {
            AppWindow::Error => self.error = None,
            AppWindow::Notice => self.notice = None,
            AppWindow::Warnings => self.show_warnings = false,
            AppWindow::Path => self.path_input = None,
            AppWindow::Captures => self.capture_done = None,
            AppWindow::Hotkey => self.hotkey_window.close(),
            AppWindow::Settings => {
                self.close_comment_type_settings();
                self.show_settings = false;
            }
            AppWindow::Help => self.show_help = false,
            AppWindow::Updates => self.updater.close(),
            AppWindow::AnatomyAbout => self.anatomy.show_about = false,
            AppWindow::C3dExport => self.close_c3d_export(),
        }
    }

    /// Start of the frame, before any key rule.
    pub(in crate::app) fn route_escape(&mut self, ctx: &egui::Context) {
        self.escape.kept.clear();
        self.escape.popup = false;
        self.escape.cancel_reconstruct = None;
        let presses: Vec<bool> = ctx.input(|i| i.events.iter().filter(|e| is_escape(e))
            .map(|e| matches!(e, egui::Event::Key { repeat: true, .. })).collect());
        if presses.is_empty() { return; }
        if self.escape.spent && presses.iter().all(|repeat| *repeat) {
            take(ctx);
            return;
        }
        // is_escape accepts only unmodified Escape presses.
        let source = crate::model::action_source::ActionSource::key(Key::Escape, Modifiers::NONE);
        self.with_source(source, |app| app.dispatch_escape(ctx));
    }

    fn dispatch_escape(&mut self, ctx: &egui::Context) {
        self.escape.spent = false;
        let asking = self.asking() || self.overlay_prompt().is_some();
        // A capture, a held M and a key being recorded keep their own Esc.
        if self.capture.is_some() || self.hold.is_some() || (!asking && self.hotkey_window.records_keys()) { return; }
        if self.action_log.recordings.list.open {
            take(ctx);
            self.action_log.recordings.list.open = false;
            self.log_action("escape", "Closed window with Esc", || serde_json::json!({"window": "Recordings"}));
        } else if popup_open(ctx) {
            self.escape.kept = take(ctx);
            self.escape.popup = true;
        } else if let Some(window) = self.top_window(ctx, egui::Order::Tooltip) {
            take(ctx);
            self.close_window(window);
        } else if asking {
            take(ctx);
            if self.reconstruct_prompt.is_some() {
                self.escape.cancel_reconstruct = Some(self.action_source());
            } else {
                self.escape.cancel_dirty = Some(self.action_source());
            }
        } else if self.strip_writing() {
            // The text field of a new Comment: its Comment stays without text.
            take(ctx);
            self.cancel_strip_note(ctx);
        } else {
            let window = self.top_window(ctx, egui::Order::Middle);
            // These two open with their field focused; one press closes them.
            let at_once = matches!(window, Some(AppWindow::Path | AppWindow::Hotkey));
            if let Some(field) = self.escape.text.filter(|_| !at_once) {
                let cell = self.comment_edit.as_ref()
                    .is_some_and(|e| (0..3).any(|w| field == comment_list::box_id(e.file_id, e.id, w)));
                if cell { return; }
                self.escape.kept = take(ctx);
            } else if let Some(window) = window {
                take(ctx);
                self.close_window(window);
            } else if self.view_picks.is_empty() && self.shrink_graph_cell(ctx) {
                take(ctx);
            } else if !std::mem::take(&mut self.anatomy.panel.chosen).is_empty() {
                take(ctx);
                self.log_action("escape", "Cleared anatomy pick", || serde_json::json!({"view": self.active + 1, "pick": null}));
            } else {
                return;
            }
        }
        self.escape.spent = true;
    }

    /// Before the window is drawn: the open menu or the field that had the keyboard gets the key.
    pub(in crate::app) fn give_escape(&mut self, ctx: &egui::Context) {
        let kept = std::mem::take(&mut self.escape.kept);
        if !kept.is_empty() { ctx.input_mut(|i| i.events.extend(kept)); }
    }

    /// After the window is drawn, before the pane key rules.
    pub(in crate::app) fn end_escape(&mut self, ctx: &egui::Context) {
        if self.escape.spent { take(ctx); }
        if std::mem::take(&mut self.escape.popup) { ctx.memory_mut(|m| m.close_popup()); }
        self.escape.text = ctx.memory(|m| m.focused()).filter(|_| key_focus::text_input_focused(ctx));
        let all = [AppWindow::Error, AppWindow::Notice, AppWindow::Warnings, AppWindow::Path, AppWindow::Captures,
            AppWindow::Hotkey, AppWindow::Settings, AppWindow::Help, AppWindow::Updates, AppWindow::AnatomyAbout, AppWindow::C3dExport];
        let mut shown = std::mem::take(&mut self.escape.shown);
        shown.retain(|w| self.window_open(*w));
        shown.extend(all.into_iter().filter(|w| self.window_open(*w)).filter(|w| !shown.contains(w)).collect::<Vec<_>>());
        self.escape.shown = shown;
    }
}
