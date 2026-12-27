//! Text of a new Comment, typed in the strip over the 3D. It opens on Enter only, so `M` during
//! playback, `T` and every other key keep working right after the Comment is made.
use crate::app::*;
use crate::app::keys::plain_key_once;
use crate::model::action_source::{ActionSource, By, Via};

/// The text being typed. Enter sets `store`, done after drawing, so letters of the same frame
/// are still taken. Esc goes through `app/input/escape.rs`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct StripNote {
    pub text: String,
    pub store: bool,
    /// The Comment's own text when typing began.
    base: String,
}

impl TakViewerApp {
    pub(in crate::app) fn strip_writing(&self) -> bool {
        self.type_strip.as_ref().is_some_and(|s| s.note.is_some())
    }

    /// Before other keys. True while the strip owns the keyboard, or Enter just opened its text.
    pub(in crate::app) fn strip_note_input(&mut self, ctx: &egui::Context) -> bool {
        let Some(s) = &self.type_strip else { return false };
        if s.note.is_some() {
            let rect = s.rect;
            if plain_key_once(ctx, Key::Enter).is_some() {
                if let Some(note) = self.type_strip.as_mut().and_then(|s| s.note.as_mut()) { note.store = true; }
            }
            // A click elsewhere stores what was typed, then does what it always does.
            let elsewhere = ctx.input(|i| i.events.iter().any(|e|
                matches!(e, egui::Event::PointerButton { pos, pressed: true, .. } if !rect.contains(*pos))));
            if elsewhere {
                self.with_source(ActionSource::user(By::Mouse, Some(Via::TextField)), |app| app.finish_strip_note(ctx));
            }
            return true;
        }
        let free = !s.shot && self.hold.is_none() && self.comment_edit.is_none() && self.dirty_prompt.is_none()
            && !self.hotkey_window.open && !self.scene_marker_menu.is_open() && !self.typing(ctx)
            && !ctx.memory(|m| m.any_popup_open()) && ctx.input(|i| i.focused);
        if free && plain_key_once(ctx, Key::Enter).is_some() {
            if let Some(s) = &mut self.type_strip { s.note = Some(StripNote::default()); }
            return true;
        }
        false
    }

    fn close_strip_note(&mut self, ctx: &egui::Context) {
        self.type_strip = None;
        ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) });
    }

    /// Esc: the Comment stays as it was.
    pub(in crate::app) fn cancel_strip_note(&mut self, ctx: &egui::Context) {
        if self.strip_writing() { self.close_strip_note(ctx); }
    }

    /// The strip cannot stay open. Typed text that nothing took is shown, as for a COMMENTS cell.
    pub(in crate::app) fn drop_strip_note(&mut self) {
        let Some(s) = self.type_strip.take() else { return };
        if let Some(note) = s.note.filter(|n| n.text != n.base) {
            self.notice = Some(format!("Comment {}에 쓰던 글을 저장하지 못했어요. 필요하면 복사해 두세요.\n{}", s.number, note.text));
        }
    }

    /// Enter or leaving: the text goes into its Comment, one undo step. False when it could not
    /// be written: the field stays open with the text and a Notice says why.
    pub(in crate::app) fn finish_strip_note(&mut self, ctx: &egui::Context) -> bool {
        if self.type_strip.as_ref().and_then(|s| s.note.as_ref()).is_some_and(|n| n.store) {
            return self.with_source(ActionSource::user(By::Keyboard, Some(Via::TextField)), |app| app.store_strip_note(ctx));
        }
        self.store_strip_note(ctx)
    }

    fn store_strip_note(&mut self, ctx: &egui::Context) -> bool {
        let Some(s) = self.type_strip.as_mut() else { return true };
        let (slot, id, file_id) = (s.slot, s.id, s.file_id);
        let Some(note) = &mut s.note else { return true };
        note.store = false;
        let text = comments::clean_text(&note.text);
        let v = &self.views[slot];
        let Some(c) = v.comments.list.get(id).cloned().filter(|_| v.file_id == file_id) else {
            self.drop_strip_note();
            return true;
        };
        if text == note.base {
            self.close_strip_note(ctx);
            return true;
        }
        if c.text != note.base {
            note.base = c.text;
            let number = v.comments.list.number(id);
            self.notice = Some(format!("Comment {number} changed in another window. Yours is not saved yet. Enter saves yours. Esc drops it."));
            return false;
        }
        self.observe(true);
        let refused = self.comment_writable(slot).err();
        let notice = self.notice.take();
        if !self.edit_comment(ctx, slot, Comment { text, ..c }) {
            let reason = refused.or(self.notice.take()).unwrap_or_else(|| "지금은 저장할 수 없어요.".into());
            self.notice = Some(format!("Comment를 저장하지 못했어요. 쓰던 내용은 칸에 그대로 있어요.\n{reason}"));
            return false;
        }
        if self.notice.is_none() { self.notice = notice; }
        let number = self.views[slot].comments.list.number(id);
        self.history.note = Some((format!("Comment {number} · text added"), ctx.input(|i| i.time)));
        self.close_strip_note(ctx);
        true
    }
}
