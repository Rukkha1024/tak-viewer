//! Comment list gestures and one-job/one-history batch writes.
use crate::app::*;

pub(in crate::app) struct PendingBatch {
    pub tag: usize,
    pub tokens: Vec<String>,
    pub before: Vec<(u64, Option<Comment>)>,
    pub selection: views::Selection,
}

impl TakViewerApp {
    pub(in crate::app) fn set_comment_sort(&mut self, sort: comment_list::Sort) {
        self.comment_sort = sort;
        for (_, host) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
            view_walk::with_owners(host, |view| {
                let list = view.comments.list.list();
                let order: Vec<_> = comment_list::sorted(list, sort, &self.comment_types.types).into_iter().map(|i| list[i].id).collect();
                view.comment_selection.set_order(&order);
            });
        }
    }

    fn comment_ids_in_order(&self, slot: usize) -> Vec<u64> {
        let list = self.views[slot].comments.list.list();
        comment_list::sorted(list, self.comment_sort, &self.comment_types.types).into_iter().map(|i| list[i].id).collect()
    }

    pub(in crate::app) fn comment_gesture(&mut self, slot: usize, id: u64, ctrl: bool, shift: bool) {
        let order = self.comment_ids_in_order(slot);
        let v = &mut self.views[slot];
        v.comment_selection.click(id, ctrl, shift, &order);
        self.follow_comment_representative(slot);
    }

    fn follow_comment_representative(&mut self, slot: usize) {
        let v = &mut self.views[slot];
        let state = v.comment_selection.clone();
        v.picked = state.representative;
        if let Some(id) = v.picked { v.select_comment(id); }
        v.comment_selection = state;
    }

    pub(in crate::app) fn comment_list_keys(&mut self, ctx: &egui::Context) {
        if key_focus::target(ctx) != key_focus::Target::Comments || key_focus::keys_blocked(ctx) { return; }
        let slot = self.active;
        if let Some(stroke) = exact_key(ctx, Key::A, true, false, false) {
            self.remember_view_source(slot, "selection", stroke.source());
            let ids = self.comment_ids_in_order(slot);
            self.views[slot].comment_selection.all(&ids);
            self.follow_comment_representative(slot);
        }
        if let Some(stroke) = exact_key(ctx, Key::Escape, false, false, false) {
            self.remember_view_source(slot, "selection", stroke.source());
            self.views[slot].clear_selection();
        }
        if let Some(stroke) = exact_key(ctx, Key::Delete, false, false, false) {
            let ids: Vec<_> = self.views[slot].comment_selection.ids().collect();
            self.with_source(stroke.source(), |app| app.delete_comments(ctx, slot, &ids, false));
        }
    }

    pub(in crate::app) fn delete_comments(&mut self, ctx: &egui::Context, slot: usize, ids: &[u64], single: bool) {
        if ids.is_empty() { return; }
        if let Err(reason) = self.comment_writable(slot) {
            self.takm_note = Some((reason, ctx.input(|i| i.time)));
            return;
        }
        if self.comment_edit.as_ref().is_some_and(|e| ids.contains(&e.id)) { self.cancel_comment_edit(); }
        else if !self.leave_comment_edit(ctx) { return; }
        self.observe(true);
        let items: Vec<_> = self.views[slot].comments.list.list().iter().filter(|c| ids.contains(&c.id)).cloned().collect();
        if items.is_empty() || !self.write_comment_batch(ctx, slot, EventKind::Delete, &items) { return; }
        let order = self.comment_ids_in_order(slot);
        if single {
            for id in ids { self.views[slot].comment_selection.remove(*id, &order); }
            self.follow_comment_representative(slot);
        } else {
            self.views[slot].comment_selection.clear();
            self.views[slot].picked = None;
        }
        let count = items.len();
        let key = command_key!();
        let label = if count == 1 { format!("Comment {} deleted · {key}+Z", self.views[slot].comments.list.number(items[0].id)) } else { format!("{count} Comments deleted · {key}+Z") };
        self.push_comment(slot, if count == 1 && single { Change::Deleted(items[0].clone()) } else { Change::DeletedMany(items.into()) }, None);
        self.history.merge_open = false;
        self.history.note = Some((label, ctx.input(|i| i.time)));
    }

    pub(in crate::app) fn write_comment_batch(&mut self, ctx: &egui::Context, slot: usize, kind: EventKind, items: &[Comment]) -> bool {
        if self.dirty_prompt.is_some() { return false; }
        self.views[slot].sync_shared();
        if items.is_empty() || self.comment_writable(slot).is_err() { return false; }
        let v = &self.views[slot];
        if kind != EventKind::Add && items.iter().any(|c| v.comments.list.id_is_ambiguous(c.id)) {
            self.notice = Some("Comment 번호가 겹쳐서 안전하게 지울 수 없어요.".into()); return false;
        }
        let Some((path, file_a)) = self.comment_target(slot) else { return false; };
        let before = items.iter().map(|c| (c.id, v.comments.list.get(c.id).cloned())).collect();
        let selection = v.selection();
        let tag = v.file_id;
        let mut events = Vec::with_capacity(items.len());
        for c in items {
            let mut event = Event::of(kind, c, capture::local_iso_time(), file_a.clone());
            if kind != EventKind::Add { event.expected = v.comments.list.get(c.id).cloned(); }
            Self::record_comment_files(v, &mut event);
            events.push(event);
        }
        self.comments.batches.push(PendingBatch { tag, tokens: events.iter().filter_map(|e| e.operation.clone()).collect(), before, selection });
        for event in &events { self.views[slot].comments.list.apply(event); }
        self.send_comment_events(ctx, slot, path, events);
        self.views[slot].publish_shared_file();
        true
    }

    fn send_comment_events(&mut self, ctx: &egui::Context, slot: usize, path: PathBuf, events: Vec<Event>) {
        if self.views[slot].remote.is_some() { self.queue_remote_comments(ctx, slot, events); return; }
        let tag = self.views[slot].file_id;
        self.ensure_comment_writer(ctx);
        if let Some(reason) = self.comments.writer_start_error.clone() {
            self.views[slot].comments.failed = Some(reason);
            self.comments.failed.extend(events.into_iter().map(|event| (tag, path.clone(), event)));
        } else {
            let sent = self.comments.writer_start.is_none() && self.comments.writer.as_ref().is_some_and(|w| w.send_batch(tag, path.clone(), events.clone()));
            if sent || self.comments.writer_start.is_some() {
                let count = events.len();
                self.views[slot].comments.queued_here(count);
                self.comments.outstanding += count;
                if !sent { self.comments.waiting.push((tag, path, events)); }
                ctx.request_repaint_after(Duration::from_millis(30));
            } else {
                self.views[slot].comments.failed = Some("저장 작업이 멈췄어요.".into());
                self.comments.failed.extend(events.into_iter().map(|event| (tag, path.clone(), event)));
            }
        }
    }

    pub(in crate::app) fn retry_comment_events(&mut self, ctx: &egui::Context, slot: usize, retry: Vec<(usize, PathBuf, Event)>) {
        let mut queue = retry.into_iter().peekable();
        while let Some((_, path, first)) = queue.next() {
            let group = first.operation.as_ref().and_then(|token| self.comments.batches.iter().find(|b| b.tokens.contains(token))).map(|b| b.tokens.clone());
            let mut events = vec![first];
            if let Some(tokens) = group {
                while queue.peek().is_some_and(|(_, p, e)| *p == path && e.operation.as_ref().is_some_and(|token| tokens.contains(token))) {
                    events.push(queue.next().unwrap().2);
                }
            }
            self.send_comment_events(ctx, slot, path, events);
        }
    }

    pub(in crate::app) fn finish_comment_batch_event(&mut self, done: &comments::Done) {
        let Some(token) = &done.event.operation else { return; };
        let Some(index) = self.comments.batches.iter().position(|b| b.tag == done.tag && b.tokens.contains(token)) else { return; };
        if done.conflict.is_some() {
            let batch = self.comments.batches.remove(index);
            for (_, host) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
                let Some(v) = view_walk::owner_in(host, |view| view.file_id == batch.tag) else { continue };
                v.sync_shared();
                if let Some(latest) = &done.batch_latest {
                    for (id, _) in &batch.before { v.comments.list.reload_one(*id, latest.get(*id).cloned()); }
                    v.set_selection(batch.selection.clone());
                } else if batch.before.len() == 1 {
                    for (id, before) in &batch.before { v.comments.list.reload_one(*id, before.clone()); }
                    v.set_selection(batch.selection.clone());
                } else {
                    v.comments.failed = Some("다른 창의 Comment와 달라졌고 파일을 다시 읽지 못했어요. 파일을 다시 열어 주세요.".into());
                }
                let order: Vec<_> = comment_list::sorted(v.comments.list.list(), self.comment_sort, &self.comment_types.types).into_iter().map(|i| v.comments.list.list()[i].id).collect();
                let gone: Vec<_> = v.comment_selection.ids().filter(|id| v.comments.list.get(*id).is_none()).collect();
                for id in gone { v.comment_selection.remove(id, &order); }
                v.picked = v.comment_selection.representative;
                v.publish_shared_file();
            }
            for (id, _) in batch.before { self.history.forget_comment(&done.path, id); }
        } else if done.result.is_ok() || done.cancelled {
            self.comments.batches[index].tokens.retain(|t| t != token);
            if self.comments.batches[index].tokens.is_empty() { self.comments.batches.remove(index); }
        }
    }
}
