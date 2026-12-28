//! Comments of a file: targets, new and held Comments, edits, writes and the COMMENTS pane.
//! Below: types, note entry and edits across multiple Comments.
pub(in crate::app) mod multi;
pub(in crate::app) mod note;
pub(in crate::app) mod types;

use super::*;
use crate::ui::comment_list::ListAction;
use crate::model::action_source::{ActionSource, By, Via};
use crate::ui::action_queue::widget_source;
use self::note as comment_note;

/// The status bar says "saved" this long after a comment was written (seconds).
pub(super) const SAVED_NOTE_S: f64 = 3.0;

/// A comment being made by holding `M` (v0.15.0): which view and file, the frame and the
/// selected markers when `M` went down, and the view's `Playback::wraps` then.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hold {
    pub(super) source: ActionSource,
    pub(super) slot: usize,
    pub(super) file_id: usize,
    pub(super) start: i64,
    pub(super) markers: Vec<String>,
    pub(super) wraps: u64,
}

/// Right after a Comment is made, the type buttons float by the `Comment` button of its view's
/// bar. A click on one gives the
/// comment that type; the next action elsewhere (a key other than `T`, a press outside it, the
/// wheel) closes it and still does what it always did. Mouse moves and playback leave it.
/// Enter opens a text field in it (`app/comment/note.rs`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TypeStrip {
    pub(super) slot: usize,
    pub(super) file_id: usize,
    pub(super) id: u64,
    /// The number last shown for it, for a message after the Comment or its file is gone.
    pub(super) number: usize,
    /// Where it was drawn last (presses inside it do not close it).
    pub(super) rect: egui::Rect,
    /// The Comment's text while it is typed here.
    pub(super) note: Option<comment_note::StripNote>,
    /// Its buttons as drawn last (tests click them).
    #[cfg(test)]
    pub(super) buttons: Vec<egui::Rect>,
    /// Shown for a picture only (`--type-strip`, a command run that writes nothing).
    pub(super) shot: bool,
}

/// Stroke, pressed and repeat of each `M` event, for a held Comment. Presses with Ctrl / Alt or
/// into a text field stay for others; key-ups are always taken (they matter only to a hold).
pub(in crate::app) fn hold_keys(ctx: &egui::Context, typing: bool) -> Vec<(hotkeys::Stroke, bool, bool)> {
    keys::take_events(ctx, |event| match event {
        egui::Event::Key { key: Key::M, pressed, repeat, modifiers, .. } => {
            let plain = !(modifiers.ctrl || modifiers.command || modifiers.alt || modifiers.mac_cmd);
            if *pressed && (typing || !plain) { return None; }
            Some((keys::stroke_that_ran(event)?, *pressed, *repeat))
        }
        _ => None,
    })
}

impl TakViewerApp {
    /// Whether view `slot` can take a new comment now: Ok(hover text of the `Comment` button)
    /// or Err(why not, plain Korean).
    pub(super) fn comment_ready(&self, slot: usize) -> Result<String, String> {
        let path = self.comment_writable(slot)?;
        if self.views[slot].remote.is_none() && self.views[slot].comments.id_pool.as_ref().is_none_or(|ids| ids.is_empty()) {
            return Err(self.views[slot].comments.id_error.clone().unwrap_or_else(|| "Comment 번호를 준비 중이에요. 잠시 뒤 다시 눌러 주세요.".into()));
        }
        if let Some(e) = &self.comment_edit {
            if e.field == Field::Type {
                return Err(format!("Comment {}의 유형 목록이 열려 있어요. 고르거나 Esc로 닫은 뒤에 새로 만들 수 있어요.", e.number));
            }
            return Err(format!("Comment {}을 고치는 중이에요. Enter = 저장, Esc = 취소 뒤에 새로 만들 수 있어요.", e.number));
        }
        let v = &self.views[slot];
        // No marker selected is fine: the comment then has frames only.
        let frames = match v.range {
            Some((a, b)) if a != b => format!("Frames {a}–{b}"),
            Some((a, _)) => format!("Frame {a}"),
            None => format!("Frame {}", v.pb.frame),
        };
        let markers = match v.selected.len() {
            0 => "no markers".to_owned(),
            1 => "1 marker".to_owned(),
            n => format!("{n} markers"),
        };
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let save_note=if v.remote.as_ref().is_some_and(|r|r.path.to_ascii_lowercase().ends_with(".tak")) {concat!(command_key!(), "+S saves to the server.")} else {"Saves in this file."};
        Ok(format!(
            "Tap M: {frames} + {markers}.\nHold M during play to mark those frames.\n{key}+click in 3D or Labeling to pick more markers.\n{name} · {save_note} {key}+Z to undo.",
            key = command_key!(),
        ))
    }

    /// Whether view `slot`'s comments can be written now (new ones, notes, deletes): Ok(the
    /// comment file) or Err(why not, plain Korean; the `Comment` button and the COMMENTS pane
    /// show it).
    pub(super) fn comment_writable(&self, slot: usize) -> Result<&Path, String> {
        let v = &self.views[slot];
        if self.marker_saving(slot) { return Err("저장이 끝날 때까지 기다려 주세요.".into()); }
        if v.data.is_none() {
            return Err("파일을 열면 Comment를 남길 수 있어요.".into());
        }
        if v.remote.is_some() {
            if v.is_ssh_preview() { return Err("전체 마커를 읽은 뒤 Comment를 고칠 수 있어요.".into()); }
            if self.no_persist && !self.remote.write_probe { return Err("명령 실행은 서버에 쓰지 않아요.".into()); }
            if v.remote.as_ref().and_then(|location|self.remote.manager.documents.get(location)).is_some_and(|document|document.next_comment_id==0) {
                return Err("서버의 Comment 번호를 준비하는 중이에요. 잠시 뒤 다시 눌러 주세요.".into());
            }
            return v.comments.target.as_ref().ok_or("Comment를 읽는 중이에요.")?.as_ref().map(|p| p.as_path()).map_err(Clone::clone);
        }
        // A TAK takes no Comments, also in a command run.
        if self.shows_tak(slot) {
            return Err(self.no_comment_reason(slot).into());
        }
        if self.no_persist {
            return Err("명령 실행(--screenshot · --capture · --headless · --bench)은 Comment 파일을 쓰지 않아요.".into());
        }
        match &v.comments.target {
            None => Err("Comment 파일을 읽는 중이에요. 잠깐 뒤에 다시 누르세요.".into()),
            Some(Err(why)) => Err(why.clone()),
            Some(Ok(p)) => Ok(p),
        }
    }

    /// Names of view `slot`'s selected markers, in Labels order.
    fn selected_names(&self, slot: usize) -> Vec<String> {
        self.views[slot].selected_names()
    }

    /// Where changes of view `slot`'s comments are written: (comment file, `file_a` label).
    /// None when nothing may be written (command run, no file, its comment file still being read
    /// or refused).
    pub(super) fn comment_target(&self, slot: usize) -> Option<(PathBuf, String)> {
        if (self.no_persist && !(self.remote.write_probe && self.views[slot].remote.is_some())) || self.marker_saving(slot) {
            return None;
        }
        let v = &self.views[slot];
        if v.is_ssh_preview() { return None; }
        match (&v.data, &v.comments.target) {
            (Some(d), Some(Ok(p))) => {
                let remote_label=v.remote.as_ref().and_then(|location|self.remote.manager.documents.get(location)
                    .map(|document|remote_ui::remote_comment_label(location,document.fixed_len,d.take.file_size)));
                Some((p.clone(),remote_label.or_else(||v.comments.label.clone()).unwrap_or_else(||comments::file_label(&d.take.path,d.take.file_size))))
            },
            _ => None,
        }
    }

    /// View `slot` shows a file that is not a `.takm` (a TAK: no Comments).
    fn shows_tak(&self, slot: usize) -> bool {
        self.views[slot].remote.is_none() && self.views[slot].path().is_some_and(|p| !tak_core::takm::is_takm_path(p))
    }

    /// `M`, the `Comment` button or `T` on a TAK: why nothing happens, in the status bar.
    fn no_comment_reason(&self, slot: usize) -> &'static str {
        if self.views[slot].path().is_some_and(tak_core::c3d::command::is_c3d) {
            views::C3D_NO_COMMENTS
        } else { views::TAK_NO_COMMENTS }
    }

    fn say_no_comments(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views[slot].remote.is_some() {
            let reason=self.comment_writable(slot).err().unwrap_or_else(||"진행 중인 작업을 마친 뒤 다시 눌러 주세요.".into());
            self.ssh_note = Some((reason, ctx.input(|i| i.time)));
            return;
        }
        if self.shows_tak(slot) {
            self.takm_note = Some((self.no_comment_reason(slot).to_owned(), ctx.input(|i| i.time)));
        }
    }

    /// Append one line about comment `c` (`add` = new or brought back, `delete`) for view
    /// `slot`: the list changes at once, the writer thread writes. False when nothing may be
    /// written there (then nothing changes).
    pub(super) fn write_change(&mut self, ctx: &egui::Context, slot: usize, kind: EventKind, c: &Comment) -> bool {
        if self.dirty_prompt.is_some() { return false; }
        self.views[slot].sync_shared();
        if kind != EventKind::Add && self.views[slot].comments.list.id_is_ambiguous(c.id) {
            self.notice = Some("Comment 번호가 겹쳐서 고칠 수 없어요.".into());
            return false;
        }
        let Some((path, file_a)) = self.comment_target(slot) else { return false };
        let event = Self::comment_event(&self.views[slot], kind, c, file_a);
        self.views[slot].comments.list.apply(&event);
        self.send_comment_events(ctx, slot, path, vec![event], true);
        self.views[slot].publish_shared_file();
        true
    }

    fn comment_event(v: &View, kind: EventKind, c: &Comment, file_a: String) -> Event {
        let mut event = Event::of(kind, c, capture::local_iso_time(), file_a);
        if kind != EventKind::Add { event.expected = v.comments.list.get(c.id).cloned(); }
        let label = |o: &views::Overlay| o.owner().comments.label.clone().unwrap_or_else(|| {
            if tak_core::takm::is_takm_path(&o.path) {
                o.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
            } else { comments::file_label(&o.path, o.data.take.file_size) }
        });
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        event.shown_a = flag(!v.has_overlays() || v.shown[0]);
        if let Some(o) = &v.overlays[0] {
            event.shown_b = flag(v.shown[1]);
            event.file_b = label(o);
        }
        if let Some(o) = &v.overlays[1] {
            event.shown_c = flag(v.shown[2]);
            event.file_c = label(o);
        }
        event
    }

    /// A short press of `M` / `Comment` button / ⋯ item: a comment of view `slot`'s selected
    /// markers and its range (no range = the current frame). Nothing happens when
    /// `comment_ready` says no.
    pub(super) fn make_comment(&mut self, ctx: &egui::Context, slot: usize) {
        self.make_typed_comment(ctx, slot, "", None);
    }

    pub(super) fn make_typed_comment(&mut self, ctx: &egui::Context, slot: usize, name: &str, meaning: Option<String>) {
        if self.comment_ready(slot).is_err() {
            self.retry_comment_ids(ctx, slot);
            self.say_no_comments(ctx, slot);
            return;
        }
        let v = &self.views[slot];
        let (start, end) = v.range.unwrap_or((v.pb.frame, v.pb.frame));
        let markers = self.selected_names(slot);
        self.add_typed_comment(ctx, slot, markers, (start, end), name.to_owned(), meaning);
    }

    /// A new comment in view `slot`: shown at once, appended by the writer thread, kept for
    /// Ctrl+Z (the redo part goes). The range is cleared, the selection stays; the cleared range
    /// is part of the same undo action (v0.15.1).
    pub(super) fn add_comment(&mut self, ctx: &egui::Context, slot: usize, markers: Vec<String>, start: i64, end: i64) {
        self.add_typed_comment(ctx, slot, markers, (start, end), String::new(), None);
    }

    fn add_typed_comment(
        &mut self, ctx: &egui::Context, slot: usize, markers: Vec<String>, (start, end): (i64, i64),
        comment_type: String, type_meaning: Option<String>,
    ) {
        self.views[slot].sync_shared();
        let next = if let Some(location)=&self.views[slot].remote { Some(self.views[slot].comments.list.next_id().max(self.remote.manager.documents.get(location).map_or(1,|doc|doc.next_comment_id))) }
            else { self.views[slot].comments.id_pool.as_mut().and_then(Iterator::next) };
        let Some(id) = next else {
            self.notice = Some("Comment 번호를 준비 중이에요. 잠시 뒤 다시 눌러 주세요.".into());
            return;
        };
        let c = Comment { id, markers, start, end, comment_type, type_meaning, text: String::new() };
        // What changed before it (e.g. frames moved while `M` was held) comes first.
        self.observe(true);
        if !self.write_change(ctx, slot, EventKind::Add, &c) {
            return;
        }
        let cleared = self.views[slot].range.take();
        // The new comment is the selected one (v0.17.1), in the same action.
        self.views[slot].picked = Some(c.id);
        self.views[slot].comment_selection.single(c.id);
        self.comment_scroll = Some((self.views[slot].file_id, c.id));
        // The type strip for it (only here, where it was written).
        let file_id = self.views[slot].file_id;
        self.type_strip = Some(TypeStrip { slot, file_id, id: c.id, number: self.views[slot].comments.list.number(c.id), rect: egui::Rect::NOTHING, note: None, #[cfg(test)] buttons: Vec::new(), shot: false });
        self.push_comment(slot, Change::Added(c), cleared);
    }

    /// View `slot`'s comment `id` gets type `t`: one `edit` line and one undo
    /// action (consecutive type changes of one comment are one action, `app/history/undo.rs`); the same
    /// type = nothing. A short note in the status bar says what it is now.
    pub(super) fn set_comment_type(&mut self, ctx: &egui::Context, slot: usize, id: u64, t: &str) -> bool {
        let Some(c) = self.views[slot].comments.list.get(id).cloned() else { return false };
        if c.comment_type == t || !self.comment_types.ready() { return false; }
        let type_meaning = self.comment_types.types.meaning(t).map(str::to_owned);
        if !t.is_empty() && type_meaning.is_none() { return false; }
        self.observe(true);
        if !self.edit_comment(ctx, slot, Comment { comment_type: t.to_owned(), type_meaning, ..c }) {
            return false;
        }
        let shown = if t.is_empty() { "no type" } else { t };
        self.history.note = Some((format!("Comment {} · {shown}", self.views[slot].comments.list.number(id)), ctx.input(|i| i.time)));
        true
    }

    /// `T`: the selected Comment of the active view goes to its next type. Nothing with no Comment
    /// selected, during a cell edit or with the type list open, while `M` is held, or where
    /// comments cannot be written (the key
    /// is used up either way; while a text field has the keys it never gets here). The strip
    /// stays open when it is this comment's.
    pub(super) fn cycle_type(&mut self, ctx: &egui::Context) {
        let slot = self.active;
        let v = &self.views[slot];
        let target = v.picked.filter(|_| self.hold.is_none() && self.comment_edit.is_none() && self.comment_writable(slot).is_ok());
        let Some((id, now)) = target.and_then(|id| Some((id, v.comments.list.get(id)?.comment_type.clone()))) else {
            self.type_strip = None;
            self.say_no_comments(ctx, slot);
            return;
        };
        let file_id = v.file_id;
        let next = self.comment_types.types.next(&now).to_owned();
        self.set_comment_type(ctx, slot, id, &next);
        if !self.type_strip.as_ref().is_some_and(|s| (s.slot, s.file_id, s.id) == (slot, file_id, id)) {
            self.type_strip = None;
        }
    }

    /// Start of every frame (before any key or click is used): the type strip closes when its
    /// comment, file or the right to write is gone, a capture runs, or on the next action
    /// elsewhere: a key press (not a plain `T`, which `cycle_type` handles), a mouse button
    /// pressed outside it, the wheel. Nothing is used up: that key or click still does what it
    /// always did.
    pub(super) fn type_strip_input(&mut self, ctx: &egui::Context) {
        if let Some(s) = &mut self.type_strip {
            let v = &self.views[s.slot];
            if v.file_id == s.file_id && v.comments.list.get(s.id).is_some() { s.number = v.comments.list.number(s.id); }
        }
        let Some(s) = &self.type_strip else { return };
        let v = &self.views[s.slot];
        let gone = v.file_id != s.file_id || v.data.is_none() || v.comments.list.get(s.id).is_none() || self.capture.is_some();
        let unwritable = !s.shot && self.comment_target(s.slot).is_none();
        let typing = self.typing(ctx);
        let rect = s.rect;
        let elsewhere = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => !(*key == Key::T && modifiers.is_none() && !typing),
                egui::Event::PointerButton { pos, pressed: true, .. } => !rect.contains(*pos),
                egui::Event::MouseWheel { .. } => true,
                _ => false,
            })
        });
        if gone {
            self.drop_strip_note();
        } else if unwritable && !self.strip_writing() {
            self.type_strip = None;
        } else if !self.strip_note_input(ctx) && elsewhere {
            self.type_strip = None;
        }
    }

    /// View `slot`'s comment becomes `after` (an edit of the COMMENTS pane): an `edit` line and
    /// one undo action, with the selection change it brings (`push_comment`). Call
    /// `observe(true)` first. False (nothing written) when it is the same, gone, or nothing may
    /// be written.
    pub(super) fn edit_comment(&mut self, ctx: &egui::Context, slot: usize, after: Comment) -> bool {
        let Some(before) = self.views[slot].comments.list.get(after.id).cloned() else { return false };
        if after == before || !self.write_change(ctx, slot, EventKind::Edit, &after) {
            return false;
        }
        self.push_comment(slot, Change::Edited { before, after }, None);
        true
    }

    /// The view and file of a marker edit going on (its selection is the draft: the undo
    /// history does not compare it meanwhile).
    pub(super) fn marker_edit(&self) -> Option<(usize, usize)> {
        self.comment_edit.as_ref().filter(|e| e.field == Field::Markers).map(|e| (e.slot, e.file_id))
    }

    /// A double click on a cell of the active view's comment `id` (v0.17.1): edit it. Only
    /// where comments can be written; another edit going on is cancelled first.
    pub(super) fn start_comment_edit(&mut self, id: u64, field: Field) {
        self.cancel_comment_edit();
        let slot = self.active;
        if self.comment_writable(slot).is_err() {
            return;
        }
        let v = &self.views[slot];
        let Some(c) = v.comments.list.get(id) else { return };
        // What changed so far is recorded first (the first click of the double click).
        let e = comment_list::Edit::new(slot, v.file_id, c, v.comments.list.number(id), field, v.selection());
        self.observe(true);
        self.views[slot].comment_selection.single(id);
        self.views[slot].picked = Some(id);
        self.views[slot].comment_marker_draft = field == Field::Markers;
        self.comment_edit = Some(e);
        self.log_action("comment_edit_start", "Started editing Comment", ||
            serde_json::json!({"id":id, "field":format!("{field:?}")}));
    }

    /// Esc (or the edit cannot go on: another row clicked, its list not drawn, a delete): the
    /// edit ends with nothing written. A marker edit puts the selection from its start back, so
    /// nothing of it is left in the undo history.
    pub(super) fn cancel_comment_edit(&mut self) {
        let Some(e) = self.comment_edit.take() else { return };
        self.log_action("comment_edit_cancel", "Cancelled Comment edit", ||
            serde_json::json!({"id":e.id, "field":format!("{:?}", e.field)}));
        if e.frame_before.is_some() && self.views[e.slot].file_id == e.file_id && self.views[e.slot].pb.playing {
            self.action_log.playback_edit(e.slot, self.action_source());
        }
        let v = &mut self.views[e.slot];
        v.comment_marker_draft = false;
        if e.field == Field::Markers && v.file_id == e.file_id && v.data.is_some() {
            v.set_selection(e.before);
        }
        // A Frames edit whose boxes were dragged: the frame goes back to where it was before the
        // first drag (v0.17.3), so nothing of it is left to undo.
        if let (Some(f), true) = (e.frame_before, v.file_id == e.file_id && v.data.is_some()) {
            v.pb.playing = false;
            v.pb.set_frame(f, 0.0);
        }
    }

    /// The view and file of a Frames edit whose boxes have moved the view's frame (v0.17.3):
    /// that frame is the edit's draft until Enter (one action with the comment) or Esc (put
    /// back), so the undo history does not compare it meanwhile.
    pub(super) fn frame_edit(&self) -> Option<(usize, usize)> {
        self.comment_edit.as_ref().filter(|e| e.field == Field::Frames && e.frame_before.is_some()).map(|e| (e.slot, e.file_id))
    }

    /// The comment of a Frames edit in view `slot` and the frames in its boxes now, for the band
    /// (v0.17.3: its block follows the typing and the dragging; saved as `typed_frames`).
    pub(super) fn frames_draft(&self, slot: usize) -> Option<(u64, i64, i64)> {
        let e = self.comment_edit.as_ref().filter(|e| e.slot == slot && e.field == Field::Frames)?;
        let v = &self.views[slot];
        let c = v.comments.list.get(e.id).filter(|_| v.file_id == e.file_id)?;
        let (start, end) = comment_list::typed_frames(&e.start, &e.end, c, v.pb.first, v.pb.last);
        Some((e.id, start, end))
    }

    /// A frame box of the Frames edit is dragged to `frame` (v0.17.3): the view goes there
    /// (paused), so the 3D shows that frame. The first drag of the edit records what changed
    /// before it and keeps the frame it started from (Esc goes back there).
    fn scrub_comment_frame(&mut self, frame: i64, now: f64) {
        let Some(e) = self.comment_edit.as_ref().filter(|e| e.field == Field::Frames) else { return };
        let slot = e.slot;
        if self.views[slot].file_id != e.file_id {
            return;
        }
        if e.frame_before.is_none() {
            self.observe(true);
            let before = self.views[slot].pb.frame;
            if let Some(e) = self.comment_edit.as_mut() {
                e.frame_before = Some(before);
            }
        }
        if self.views[slot].pb.playing { self.action_log.playback_edit(slot, self.action_source()); }
        let v = &mut self.views[slot];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
    }

    /// Whether the draft holds something the Comment did not have when the edit began.
    fn comment_edit_touched(&self, e: &comment_list::Edit) -> bool {
        match e.field {
            Field::Text => e.text != e.base.text,
            Field::Frames => (&e.start, &e.end) != (&e.base.start.to_string(), &e.base.end.to_string()),
            Field::Markers => self.views[e.slot].file_id == e.file_id && self.views[e.slot].selection() != e.before,
            Field::Type => false,
        }
    }

    /// The cell being edited is left (another row or panel, file, tab, closing): stored like
    /// Enter. False when it could not be written: it stays open and a Notice says so.
    /// An open type list only closes.
    pub(super) fn leave_comment_edit(&mut self, ctx: &egui::Context) -> bool {
        match &self.comment_edit {
            None => return true,
            Some(e) if e.field == Field::Type => self.cancel_comment_edit(),
            Some(e) if matches!(e.field, Field::Text | Field::Frames)
                && [Via::List, Via::Button].iter().any(|&via| self.action_source() == ActionSource::user(By::Mouse, Some(via))) => {
                self.with_source(ActionSource::user(By::Mouse, Some(Via::TextField)), |app| app.save_comment_edit(ctx));
            }
            Some(_) => self.save_comment_edit(ctx),
        }
        self.comment_edit.is_none()
    }

    /// The cell cannot stay open. Typed text that nothing took is shown, not dropped.
    fn drop_comment_edit(&mut self) {
        if let Some(e) = self.comment_edit.as_ref().filter(|e| e.field == Field::Text && self.comment_edit_touched(e)) {
            self.notice = Some(format!("Comment {}에 쓰던 글을 저장하지 못했어요. 필요하면 복사해 두세요.\n{}", e.number, e.text));
        }
        self.cancel_comment_edit();
    }

    fn keep_comment_edit(&mut self, e: comment_list::Edit, reason: String) {
        self.views[e.slot].comment_marker_draft = e.field == Field::Markers;
        self.notice = Some(reason);
        self.comment_edit = Some(comment_list::Edit { fresh: true, ..e });
    }

    /// A press that leaves the cell: outside the COMMENTS pane. Markers are picked in the other
    /// panels, so a Markers edit goes on there and ends only outside them (files, tabs, menus).
    fn press_leaves_comment_edit(&self, ctx: &egui::Context, e: &comment_list::Edit) -> bool {
        let presses: Vec<_> = ctx.input(|i| i.events.iter().filter_map(|event| match event {
            egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
            _ => None,
        }).collect());
        presses.into_iter().any(|pos| {
            let own = self.comment_area.is_some_and(|(rect, layer)| rect.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l == layer));
            let picking = e.field == Field::Markers && self.dock.iter_all_nodes().any(|(_, node)| match node {
                egui_dock::Node::Leaf { viewport, tabs, active, .. } => viewport.contains(pos)
                    && matches!(tabs.get(active.0), Some(Pane::View(_) | Pane::Graph | Pane::Labeling | Pane::Selected)),
                _ => false,
            });
            !own && !picking
        })
    }

    /// Enter: the cell being edited is saved (one `edit` line, one undo action). Markers = the
    /// selection now (Labels order, names this file does not have stay; empty = a comment
    /// without markers), Frames = the typed boxes (`typed_frames`), Comment = the note
    /// (`clean_text`). No change = nothing written and no action (a marker edit then puts the
    /// selection from its start back, like Esc).
    fn save_comment_edit(&mut self, ctx: &egui::Context) {
        let Some(e) = self.comment_edit.clone() else { return };
        // Frame moves etc. before Enter are their own actions; the draft selection (and the
        // frame a dragged frame box moved, v0.17.3) is not compared while the edit is still on:
        // `push_comment` takes it into the edit's action.
        self.observe(true);
        self.comment_edit = None;
        self.views[e.slot].comment_marker_draft = false;
        let v = &self.views[e.slot];
        let Some(c) = v.comments.list.get(e.id).cloned().filter(|_| v.file_id == e.file_id) else {
            self.comment_edit = Some(e);
            self.drop_comment_edit();
            return;
        };
        if c != e.base {
            let number = v.comments.list.number(e.id);
            if self.comment_edit_touched(&e) {
                let message = format!("Comment {} changed in another window. Yours is not saved yet. Enter saves yours. Esc drops it.", number);
                self.keep_comment_edit(comment_list::Edit { base: c, ..e }, message);
            } else {
                let message = format!("Comment {} changed in another window · reloaded", number);
                self.history.note = Some((message.clone(), ctx.input(|i| i.time)));
                self.notice = Some(message);
            }
            return;
        }
        // A type picked in the list (type-combo): the same path as the strip and `T` (one
        // `edit` line, one action that merges with type changes of this comment in a row, the
        // short note `Comment 2 · File bad`; the same type = nothing).
        if e.field == Field::Type {
            self.set_comment_type(ctx, e.slot, e.id, &e.choice);
            return;
        }
        let after = match e.field {
            Field::Markers => match v.markers_for(&c) {
                Some(markers) => Comment { markers, ..c.clone() },
                None => c.clone(),
            },
            Field::Frames => {
                let (start, end) = comment_list::typed_frames(&e.start, &e.end, &c, v.pb.first, v.pb.last);
                Comment { start, end, ..c.clone() }
            }
            Field::Text if e.text == c.text => c.clone(),
            Field::Text => Comment { text: comments::clean_text(&e.text), ..c.clone() },
            Field::Type => unreachable!("handled above"),
        };
        if self.views[e.slot].comments.list.get(e.id) == Some(&after) {
            if e.field == Field::Markers { self.views[e.slot].set_selection(e.before); }
        } else {
            let slot = e.slot;
            let refused = self.comment_writable(slot).err();
            let notice = self.notice.take();
            if !self.edit_comment(ctx, slot, after) {
                let reason = refused.or(self.notice.take()).unwrap_or_else(|| "지금은 저장할 수 없어요.".into());
                self.keep_comment_edit(e, format!("Comment를 저장하지 못했어요. 쓰던 내용은 칸에 그대로 있어요.\n{reason}"));
            } else if self.notice.is_none() {
                self.notice = notice;
            }
        }
    }

    /// Every frame, before the other keys: an edit whose comment or file went away is
    /// cancelled; Enter saves it, Esc cancels it (also while its box has the keyboard: egui
    /// lets go of a box on Esc before the app sees the key).
    pub(super) fn comment_edit_keys(&mut self, ctx: &egui::Context) {
        let Some(e) = &self.comment_edit else { return };
        let v = &self.views[e.slot];
        if v.file_id != e.file_id || v.data.is_none() || v.comments.list.get(e.id).is_none() {
            self.with_source(ActionSource::program(), |app| app.drop_comment_edit());
            return;
        }
        let number = v.comments.list.number(e.id);
        if let Some(e) = &mut self.comment_edit { e.number = number; }
        let Some(e) = &self.comment_edit else { return };
        if e.field != Field::Type && self.press_leaves_comment_edit(ctx, e) {
            self.with_source(ActionSource::user(By::Mouse, Some(Via::TextField)), |app| app.leave_comment_edit(ctx));
            return;
        }
        // The type list (type-combo): a mouse button pressed outside the list and its box, or
        // the wheel, closes it with nothing changed. Nothing is used up: that click or wheel
        // still does what it always does (like the type strip). A press on its own box is left
        // to the box (a click there closes it).
        if e.field == Field::Type {
            let (list, anchor) = (e.list, e.anchor);
            let elsewhere = ctx.input(|i| {
                i.events.iter().any(|ev| match ev {
                    egui::Event::PointerButton { pos, pressed: true, .. } => !list.contains(*pos) && !anchor.contains(*pos),
                    egui::Event::MouseWheel { .. } => true,
                    _ => false,
                })
            });
            if elsewhere {
                self.with_source(ActionSource::user(By::Mouse, Some(Via::List)), |app| app.cancel_comment_edit());
                return;
            }
        }
        // Another text field with the keyboard (e.g. the Labels search) keeps its keys.
        let route = if e.field == Field::Type { Via::List } else { Via::TextField };
        let own = |f: egui::Id| (0..3).any(|w| f == comment_list::box_id(e.file_id, e.id, w));
        if ctx.memory(|m| m.focused()).is_some_and(|f| !own(f)) {
            return;
        }
        // The type list: ↑ ↓ move its highlight (then they do not step frames).
        if e.field == Field::Type {
            let (up, down) = (loose_key(ctx, Key::ArrowUp).is_some(), loose_key(ctx, Key::ArrowDown).is_some());
            if let Some(e) = self.comment_edit.as_mut().filter(|_| up != down) {
                e.choice = comment_list::step_item(&self.comment_types.types, &e.choice, up).to_owned();
            }
        }
        let (enter, esc) = (loose_key(ctx, Key::Enter).is_some(), loose_key(ctx, Key::Escape).is_some());
        if enter {
            self.with_source(ActionSource::user(By::Keyboard, Some(route)), |app| app.save_comment_edit(ctx));
        } else if esc {
            self.with_source(ActionSource::user(By::Keyboard, Some(route)), |app| app.cancel_comment_edit());
        }
        if enter || esc {
            // Its boxes are gone: they let go of the keyboard.
            ctx.memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
        }
    }

    /// Right click on a block: a delete line (with the comment's fields, for people reading the
    /// file) is appended, the block goes, Ctrl+Z can bring it back; a note in the status bar.
    pub(super) fn delete_comment(&mut self, ctx: &egui::Context, slot: usize, id: u64) {
        self.delete_comments(ctx, slot, &[id], true);
    }

    /// `M` held (v0.15.0), run every frame before the other keys. Cancels first (the window lost
    /// focus, so its fake key-up saves nothing; a capture runs; the active view or its file
    /// changed; Esc, which is then used up), closes at the outgoing frame when playback wrapped,
    /// then takes the `M` key events in order: a real press (not an auto-repeat, no text field
    /// focused, a comment possible) starts, a release ends and saves (`end_hold`).
    pub(super) fn handle_hold(&mut self, ctx: &egui::Context) {
        let lost = ctx.input(|i| !i.focused || i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))));
        if let Some(h) = &self.hold {
            let v = &self.views[h.slot];
            if lost || self.capture.is_some() || self.active != h.slot || v.file_id != h.file_id || v.data.is_none() {
                self.hold = None;
            }
        }
        self.close_hold_on_wrap(ctx);
        let typing = self.typing(ctx);
        if self.hold.is_some() && !typing && loose_key(ctx, Key::Escape).is_some() {
            self.hold = None;
        }
        for (stroke, pressed, repeat) in hold_keys(ctx, typing || key_focus::control_has_keys(ctx)) {
            match (pressed, repeat) {
                (true, false) if self.hold.is_none() && !lost && self.capture.is_none() => {
                    if !self.edit_key_refused(ctx, "Comment") { self.with_source(stroke.source(), |app| app.start_hold(ctx)); }
                }
                (true, _) => {}
                (false, _) => self.end_hold(ctx, false),
            }
        }
    }

    /// `M` went down in the active view: remember the frame and the selected markers (none is
    /// fine since v0.15.2; nothing when `comment_ready` says no, e.g. a command run).
    fn start_hold(&mut self, ctx: &egui::Context) {
        let slot = self.active;
        if self.comment_ready(slot).is_err() {
            self.retry_comment_ids(ctx, slot);
            self.say_no_comments(ctx, slot);
            return;
        }
        let markers = self.selected_names(slot);
        let v = &self.views[slot];
        self.hold = Some(Hold { source: self.action_source(), slot, file_id: v.file_id, start: v.pb.frame, markers, wraps: v.pb.wraps });
    }

    /// The hold ends: `M` went up (`wrapped` false) at the current frame, or playback wrapped
    /// (`wrapped` true) and the range closes at the outgoing endpoint. A short press (same frame up as
    /// down) is the v0.14.0 comment: the picked range, else that frame. Otherwise the held range
    /// (in order) with the markers selected at key down, and a picked range is dropped.
    fn end_hold(&mut self, ctx: &egui::Context, wrapped: bool) {
        let Some(h) = self.hold.take() else { return };
        let v = &self.views[h.slot];
        if v.file_id != h.file_id || v.data.is_none() {
            return;
        }
        let end = if wrapped { v.pb.outgoing_endpoint() } else { v.pb.frame };
        let (start, end) = if !wrapped && end == h.start { v.range.unwrap_or((end, end)) } else { tak_core::frame_ranges::ordered_range(h.start, end, v.pb.first, v.pb.last) };
        self.with_source(h.source, |app| app.add_comment(ctx, h.slot, h.markers, start, end));
    }

    /// Playback wrapped while `M` is held: close at the outgoing endpoint once.
    pub(super) fn close_hold_on_wrap(&mut self, ctx: &egui::Context) {
        if self.hold.as_ref().is_some_and(|h| self.views[h.slot].pb.wraps != h.wraps) {
            self.end_hold(ctx, true);
        }
    }

    /// Single edits report registration errors immediately. List actions and
    /// retries also schedule a repaint after an immediate submission.
    fn send_comment_events(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, events: Vec<Event>, single: bool) {
        if self.views[slot].remote.is_some() { self.queue_remote_comments(ctx, slot, events); return; }
        let tag = self.views[slot].file_id;
        self.ensure_comment_writer(ctx);
        let reason = if let Some(reason) = self.comments.writer_start_error.clone() {
            if single && events[0].kind == EventKind::Edit { self.notice = Some(comment_write_failed(&reason)); }
            reason
        } else {
            let waiting = self.comments.writer_start.is_some();
            if waiting || self.comments.writer.as_ref().is_some_and(|w| w.send_batch(tag, path.clone(), events.clone())) {
                self.views[slot].comments.queued_here(events.len());
                self.comments.outstanding += events.len();
                if waiting { self.comments.waiting.push((tag, path, events)); }
                if waiting || !single { ctx.request_repaint_after(Duration::from_millis(30)); }
                return;
            }
            "저장 작업이 멈췄어요.".into()
        };
        self.views[slot].comments.failed = Some(reason);
        self.comments.failed.extend(events.into_iter().map(|event| (tag, path.clone(), event)));
    }

    pub(super) fn ensure_comment_writer(&mut self, ctx: &egui::Context) {
        if self.comments.writer.is_some() || self.comments.writer_start_error.is_some() { return; }
        let wake = ctx.clone();
        let writer = comments::Writer::spawn(Box::new(move || wake.request_repaint()));
        match writer.registration_barrier() {
            Ok(rx) => self.comments.writer_start = Some(rx),
            Err(error) => self.comments.writer_start_error = Some(error.to_string()),
        }
        self.comments.writer = Some(writer);
    }

    /// Reserve ids off the drawing thread; the on-disk reservation also covers other windows.
    pub(super) fn poll_comment_ids(&mut self, ctx: &egui::Context) {
        if self.no_persist { return; }
        for slot in self.open_views() {
            if self.views[slot].remote.is_some() { continue; }
            let state = &mut self.views[slot].comments;
            if let Some(rx) = &state.id_rx {
                match rx.try_recv() {
                    Ok(Ok(ids)) => { state.id_pool = Some(ids); state.id_error = None; state.id_rx = None; }
                    Ok(Err(reason)) => { state.id_error = Some(reason); state.id_rx = None; }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        state.id_error = Some("Comment ID preparation stopped.".into()); state.id_rx = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                }
            }
            if state.id_rx.is_some() || state.id_error.is_some() || state.id_pool.as_ref().is_some_and(|ids| !ids.is_empty()) { continue; }
            let Some(Ok(path)) = state.target.clone() else { continue };
            if !tak_core::takm::is_takm_path(&path) { continue; }
            state.id_rx = Some(work_queue::spawn(ctx, move || comments::reserve_takm_ids(&path, 1024).map_err(|e| e.to_string())));
        }
    }

    fn retry_comment_ids(&mut self, ctx: &egui::Context, slot: usize) {
        if self.views.get(slot).is_some_and(|v| v.comments.id_error.is_some()) {
            self.views[slot].comments.id_error = None;
            self.poll_comment_ids(ctx);
        }
    }

    /// Writes the writer thread finished: "saved" or the failure, in the view still showing
    /// that file (its `file_id` is the tag).
    pub(super) fn poll_comment_writes(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.comments.writer_start {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {} // Registration reply wakes the viewer.
                result => {
                    self.comments.writer_start = None;
                    let status = result.unwrap_or_else(|_| Err("Comment 저장 준비가 중단됐어요.".into()));
                    if let Err(reason) = status { self.comments.writer_start_error = Some(reason); }
                    for (tag, path, events) in std::mem::take(&mut self.comments.waiting) {
                        let submitted = self.comments.writer_start_error.is_none() && self.comments.writer.as_ref().is_some_and(|w| w.send_batch(tag, path.clone(), events.clone()));
                        if !submitted {
                            self.comments.failed.extend(events.iter().cloned().map(|event| (tag, path.clone(), event)));
                            self.comments.outstanding = self.comments.outstanding.saturating_sub(events.len());
                            for (_, host) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
                                let Some(view) = view_walk::owner_in(host, |view| view.file_id == tag) else { continue };
                                view.sync_shared();
                                view.comments.settle(events.len());
                                view.comments.failed = Some(self.comments.writer_start_error.clone().unwrap_or_else(|| "Comment 저장이 중단됐어요.".into()));
                                view.publish_shared_file();
                            }
                        }
                    }
                }
            }
        }
        let Some(w) = &self.comments.writer else { return };
        let done = w.poll();
        let now = ctx.input(|i| i.time);
        for d in done {
            self.finish_comment_batch_event(&d);
            self.comments.outstanding = self.comments.outstanding.saturating_sub(1);
            if d.result.is_err() && d.conflict.is_none() && !d.cancelled {
                self.comments.failed.push((d.tag, d.path.clone(), d.event.clone()));
            }
            if let Some(conflict) = &d.conflict {
                self.log_action_from(ActionSource::program(), "comment_reload", "Reloaded Comment after conflict", ||
                    serde_json::json!({"file_id":d.tag, "id":conflict.id}));
                self.history.forget_comment(&d.path, conflict.id);
            }
            for (_, host) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
                let Some(v) = view_walk::owner_in(host, |view| view.file_id == d.tag && view.data.is_some()) else { continue };
                v.sync_shared();
                v.comments.settle(1);
                if d.cancelled { v.publish_shared_file(); continue; }
                if let Some(conflict) = &d.conflict {
                    v.comments.list.reload_one(conflict.id, conflict.latest.clone());
                    if conflict.latest.is_none() {
                        let ids: Vec<_> = v.comments.list.list().iter().map(|c| c.id).collect();
                        v.comment_selection.remove(conflict.id, &ids);
                        v.picked = v.comment_selection.representative;
                    }
                    let message = conflict_message(&d, conflict, v.comments.list.number(conflict.id));
                    self.history.note = Some((message.clone(), now));
                    self.notice = Some(message);
                    v.publish_shared_file();
                    continue;
                }
                if let Some(change) = d.source_stamp.as_ref().filter(|_| d.result.is_ok()) { self.action_log.recordings.comment_written(change); }
                if d.result.is_ok() {
                    if let (Some(change), Some(stamp)) = (&d.source_stamp, &v.source_stamp) {
                        if let Ok(mut known) = stamp.lock() {
                            if known.as_ref() == Some(&change.before) { *known = Some(change.after.clone()); }
                        }
                    }
                }
                match d.result {
                    Ok(()) => v.comments.saved_at = Some(now),
                    Err(ref e) => {
                        v.comments.failed = Some(e.clone());
                        if d.event.kind == EventKind::Edit { self.notice = Some(comment_write_failed(e)); }
                    }
                }
                v.publish_shared_file();
            }
        }
        self.poll_comment_retry_transition(ctx);
    }

    /// Status bar item of view `slot`'s comments: text, hover text, and whether it is a warning.
    /// None while the comment file is still being read.
    pub(super) fn comment_status(&self, slot: usize, now: f64) -> Option<(String, String, bool)> {
        let c = &self.views[slot].comments;
        let target = c.target.as_ref()?;
        let mut text = format!("Comments {}", c.list.len());
        let mut tip = match target {
            Ok(p) => format!("Comment file: {}", p.display()),
            Err(why) => format!("Comment는 저장하지 않아요: {why}"),
        };
        if self.no_persist {
            tip = "명령 실행은 Comment 파일을 읽기만 해요.".into();
        }
        if c.skipped > 0 {
            tip += &format!("\nSkipped {} unreadable lines.", c.skipped);
        }
        let warn = c.failed.is_some();
        if let Some(e) = c.failed.as_ref().filter(|_| self.remote_saved_unread(slot)) {
            text += " · 다시 읽지 못함";
            tip += &format!("\n\n{e}");
        } else if let Some(e) = &c.failed {
            text += " · 저장 못 함";
            tip += &format!("\n\n새 Comment를 파일에 저장하지 못했어요. 화면에는 있지만 뷰어를 끄면 사라져요.\n이유: {e}");
        } else if c.pending > 0 {
            if self.views[slot].remote.as_ref().is_some_and(|r|r.path.to_ascii_lowercase().ends_with(".tak")) && !self.remote_saving(slot) {text += concat!(" · ", command_key!(), "+S");} else {text += " · saving…";}
        } else if c.saved_at.is_some_and(|t| now - t < SAVED_NOTE_S) {
            text += " · saved";
        }
        Some((text, tip, warn))
    }

    /// The COMMENTS pane (v0.17.0): the active view's comments (`ui/comment_list.rs`); during an
    /// edit, the edited view's (v0.17.1). What a click asks is kept in `comment_out` and done
    /// after drawing (`after_comments_tab`).
    pub(super) fn comments_tab(&mut self, ui: &mut egui::Ui) {
        self.comment_area = Some((ui.clip_rect(), ui.layer_id()));
        let slot = self.comment_edit.as_ref().map_or(self.active, |e| e.slot);
        // The replay writes nothing, but the recorded window did.
        let write = if self.anatomy.replay { Ok(()) } else { self.comment_writable(slot).map(|_| ()) };
        if self.views[slot].remote.as_ref().is_some_and(|r| !r.path.to_ascii_lowercase().ends_with(".takm")) {
            ui.label(RichText::new(concat!(command_key!(), "+S saves Comments to the server.")).size(11.0).color(theme::TEXT_DIM));
        }
        if self.shows_tak(slot) {
            self.tak_comments_tab(ui, slot);
            return;
        }
        if let Some(reason) = self.views[slot].comments.id_error.clone() {
            ui.label(RichText::new(format!("Comment 번호를 준비하지 못했어요. {reason}")).color(theme::WARN));
            let retry = ui.button("Retry Comment IDs");
            if retry.clicked() {
                self.log_action_from(widget_source(&retry, Via::Button), "comment_retry_ids",
                    "Retry Comment IDs", || serde_json::json!({"view":slot + 1}));
                let ctx = ui.ctx().clone();
                self.retry_comment_ids(&ctx, slot);
            }
        }
        let v = &self.views[slot];
        let waiting = match (&v.data, &v.comments.target) {
            (None, _) => Some("Open a take to start."),
            (Some(_), None) => Some("Loading Comments…"),
            _ => None,
        };
        if let Some(t) = waiting {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(t).color(theme::TEXT_DIM));
            });
            return;
        }
        let scroll_to = self.comment_scroll.filter(|(f, _)| *f == v.file_id).map(|(_, id)| id);
        // During a marker edit its cell shows the selection now.
        let live_markers = (self.marker_edit() == Some((slot, v.file_id))).then(|| v.selected_names().join(", "));
        let (first, last) = (v.pb.first, v.pb.last);
        let input = comment_list::ListIn { list: &v.comments.list, types: &self.comment_types.types, file_id: v.file_id, frame: v.pb.frame, sort: self.comment_sort, write, scroll_to, picked: v.picked, selection: &v.comment_selection, live_markers, first, last };
        let show = comment_list::show;
        let mut out = show(ui, input, &mut self.comment_order, &mut self.comment_edit);
        #[cfg(test)]
        {
            self.comment_rows = out.rows.clone();
            self.type_items = out.items.clone();
        }
        if scroll_to.is_some() {
            self.comment_scroll = None;
        }
        out.slot = slot;
        self.comment_out = out;
    }

    /// The COMMENTS pane for a TAK (no Comments): why, and the `.takm으로 저장` button (dim with
    /// the reason under it when it cannot be used now). No hover text.
    fn tak_comments_tab(&mut self, ui: &mut egui::Ui, slot: usize) {
        let tak = self.views[slot].path().map(Path::to_path_buf);
        let allowed = self.takm_allowed(tak.as_deref());
        let line = |ui: &mut egui::Ui, t: String, color| {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t).size(comment_list::LINE_FONT).color(color)).wrap());
            });
        };
        ui.add_space(6.0);
        line(ui, self.no_comment_reason(slot).to_owned(), theme::WARN);
        if tak.as_deref().is_some_and(tak_core::c3d::command::is_c3d) { return; }
        ui.add_space(4.0);
        let mut clicked = None;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let button = ui.add_enabled(allowed.is_ok(), egui::Button::new("Save as .takm"));
            clicked = button.clicked().then(|| widget_source(&button, Via::Button));
        });
        match (&allowed, self.takm_working()) {
            (_, Some(w)) => line(ui, w, theme::TEXT_DIM),
            (Err(why), None) => line(ui, why.clone(), theme::TEXT_DIM),
            (Ok(_), None) => line(ui, "Save and open a .takm copy.".to_owned(), theme::TEXT_DIM),
        }
        if let (Some(source), Ok(tak)) = (clicked, allowed) {
            let ctx = ui.ctx().clone();
            self.with_source(source, |app| app.save_takm(&ctx, tak));
        }
    }

    /// After drawing: an edit whose list was not drawn (its tab closed or behind another) is
    /// cancelled; then the click of the COMMENTS pane (another row than the one being edited
    /// cancels the edit first; the edited row itself does nothing): a single click on a row =
    /// select that comment and its markers, the frame and playback stay; a double click on its `#`
    /// = the band block's click (go there), one undo action with the selection its first click
    /// made; ✕ = the block's right click, a column name = sort, a double click on a cell = edit it
    /// (no move).
    pub(super) fn after_comments_tab(&mut self, now: f64, ctx: &egui::Context) {
        let out = std::mem::take(&mut self.comment_out);
        let source = out.source.unwrap_or_else(ActionSource::program);
        self.with_source(source, |app| app.apply_comment_action(now, ctx, out));
    }

    fn apply_comment_action(&mut self, now: f64, ctx: &egui::Context, out: comment_list::ListOut) {
        if !out.drawn && !self.leave_comment_edit(ctx) {
            self.drop_comment_edit();
        }
        if let Some(frame) = out.scrub {
            self.remember_frame_source(out.slot, "Comment frame", ActionSource::user(By::Mouse, Some(Via::TextField)));
            self.scrub_comment_frame(frame, now);
        }
        let slot = out.slot;
        let editing = self.comment_edit.as_ref().map(|e| e.id);
        match out.action {
            Some(ListAction::Select(id) | ListAction::Goto(id) | ListAction::Edit(id, _)) if editing == Some(id) => {}
            // Another row leaves the cell first. One that could not be stored stays open instead.
            Some(ListAction::MultiSelect { .. } | ListAction::Select(_) | ListAction::Goto(_) | ListAction::Edit(..))
                if !self.leave_comment_edit(ctx) => {}
            Some(ListAction::MultiSelect { id, ctrl, shift }) => {
                self.remember_view_source(slot, "selection", self.action_source());
                self.comment_gesture(slot, id, ctrl, shift);
            }
            Some(ListAction::Select(id)) => {
                self.select_row(slot, id);
            }
            Some(ListAction::Goto(id)) => {
                self.remember_view_source(slot, "selection", self.action_source());
                self.remember_frame_source(slot, "Comment", self.action_source());
                self.views[slot].goto_comment(id, now);
            }
            Some(ListAction::Delete(id)) => self.delete_comment(ctx, slot, id),
            Some(ListAction::Sort(key)) => {
                self.remember_app_source("sort", self.action_source());
                self.set_comment_sort(self.comment_sort.clicked(key));
            }
            Some(ListAction::Edit(id, field)) => {
                if slot == self.active {
                    self.start_comment_edit(id, field);
                }
            }
            // A click on a Type box (type-combo): a row's single click (select, no frame move
            // since v0.27.3; another edit going on is cancelled first) and its list opens. A
            // single click on the box whose list is open closes it; the second click of a
            // double click keeps it open (and does not move either).
            Some(ListAction::TypeBox(id, double)) => {
                let open = self.comment_edit.as_ref().is_some_and(|e| e.id == id && e.field == Field::Type);
                if open && double {
                    return; // (the last thing here)
                }
                if !self.leave_comment_edit(ctx) { return; }
                self.select_row(slot, id);
                if !open && slot == self.active {
                    self.start_comment_edit(id, Field::Type);
                }
            }
            Some(ListAction::SetType(id, index)) => {
                if let Some(row) = self.comment_types.types.rows().get(index) {
                    let name = row.name.clone();
                    self.set_comment_type(ctx, slot, id, &name);
                }
            }
            // A click on an item of the type list (it is in the edit already): saved at once.
            Some(ListAction::SaveEdit) => self.save_comment_edit(ctx),
            None => {}
        }
    }

    /// A single click on comment `id`'s row (or Type box) in view `slot` (v0.27.3): the comment
    /// and its markers are selected, the frame and playback stay (`View::select_comment`).
    fn select_row(&mut self, slot: usize, id: u64) {
        self.remember_view_source(slot, "selection", self.action_source());
        self.views[slot].select_comment(id);
    }
}

/// Another window changed row `number` first: what happened to the row, and the text that was not saved.
pub(super) fn conflict_message(d: &comments::Done, conflict: &tak_core::takm::CommentConflict, number: usize) -> String {
    let mut message = match &d.result {
        Err(reason) if d.reload_failed => reason.clone(),
        _ => format!("Comment {number} changed in another window · reloaded"),
    };
    let was = d.event.expected.as_ref().map_or("", |c| c.text.as_str());
    if d.event.kind == EventKind::Edit && d.event.text != was && conflict.latest.as_ref().is_none_or(|c| c.text != d.event.text) {
        message += &format!("\nNot saved: {}", d.event.text);
    }
    message
}

fn comment_write_failed(reason: &str) -> String {
    format!("Comment를 파일에 저장하지 못했어요. 쓴 내용은 화면에 남아 있어요.\n파일을 닫을 때 Save를 누르면 다시 저장해요.\n이유: {reason}")
}
