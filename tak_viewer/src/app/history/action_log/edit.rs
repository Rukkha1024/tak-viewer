//! Preserve legacy selection and context alongside the structured marker request.
use super::*;

impl ActionLog {
    pub(in crate::app) fn saved_as(&mut self, old: Option<&Path>, destination: &Path) {
        if self.records(old) && self.writer.as_ref().and_then(Writer::resolved).is_some() && !self.records(Some(destination)) {
            self.switched_file = true;
            self.recordings.moved_to = Some(destination.to_owned());
            self.stop();
        } else if let Some(p) = self.recordings.previous.as_mut().filter(|p| p.now.is_some() && p.now.as_deref() == old) {
            p.now = Some(destination.to_owned());
        }
    }

    pub(super) fn poll(&mut self, at: f64) {
        let mut saved = None;
        let mut failed = None;
        let mut limit = None;
        let mut id = None;
        let mut receive = |outcome| match outcome {
            ResultMessage::Saved(path) => saved = Some(path),
            ResultMessage::Failed(why) => failed = Some(why),
        };
        if let Some(outcome) = self.writer.as_ref().and_then(Writer::result) {
            let writer = self.writer.take().unwrap();
            limit = writer.limit_notice();
            if limit.is_some() {
                id = writer.id();
                self.recordings.resolved = writer.resolved().cloned();
            }
            self.stop();
            receive(outcome);
        }
        self.closing.retain(|writer| {
            if let Some(outcome) = writer.result() {
                if matches!(outcome, ResultMessage::Saved(_)) {
                    limit = writer.limit_notice();
                    id = writer.id();
                    self.recordings.resolved = writer.resolved().cloned();
                }
                receive(outcome);
                false
            } else {
                true
            }
        });
        if saved.is_some() || failed.is_some() {
            self.recordings.saved = saved.clone().map(|path| history::watch::bar::Saved { path, id: id.clone(), at });
            self.recordings.settling = saved.as_ref().and(id.clone());
            self.recordings.catalog.refresh();
        }
        if let Some(note) = failed.map(|why| format!("행동 기록을 저장할 수 없어요. {why}"))
            .or_else(|| limit.map(str::to_owned))
            .or_else(|| saved.map(|path| if self.switched_file {
                format!("녹화를 멈췄어요. 녹화는 {}에 있어요.", path.file_name().unwrap_or_default().to_string_lossy())
            } else { history::watch::bar::SAVED_HERE.into() })) {
            let now = self.recordings.moved_to.take();
            self.recordings.previous = self.recordings.saved.as_ref().filter(|_| self.switched_file)
                .map(|s| history::watch::bar::Previous { path: s.path.clone(), id, now });
            self.switched_file = false;
            self.note = Some((note, at));
        }
    }
}

impl TakViewerApp {
    pub(in crate::app) fn log_marker_discard(&self, slot: usize, saved: tak_core::edit::DocumentSnapshot) {
        use crate::model::action_replay::markers::Track;
        let Some(writer) = &self.action_log.writer else { return };
        let Some(path) = self.views[slot].target().map(Path::to_path_buf) else { return };
        writer.emit_deferred(self.action_source(), "marker_discard", "Discarded marker edits", move || {
            let order: Vec<_> = saved.track_order().iter().filter_map(|id| saved.track(id))
                .map(|t| Track::new(t)).collect();
            json!({"data":{"file":path_text(&path), "saved":Track::fingerprint(&order)}})
        });
    }

    pub(in crate::app) fn log_edit_request(
        &self, slot: usize, source: ActionSource, text: &'static str,
        request: impl FnOnce() -> Value + Send + 'static,
    ) -> Option<Request> {
        if let Some(ticket) = self.action_log.active_agent_request(source) { return Some(ticket.clone()); }
        let writer = self.action_log.writer.as_ref()?;
        let active = self.active + 1;
        let tab = self.layout_tabs.active_id();
        let file = self.view().target().map(Path::to_path_buf);
        let frame = self.view().pb.frame;
        let keys = self.action_log.keys_for(source).to_vec();
        let view = &self.views[slot];
        let file_id = view.file_id;
        let data = view.data.clone();
        let indices = view.ordered_selection();
        let primary = view.primary;
        let comment = view.picked;
        // Do not clone the sort order or range base from CommentSelection.
        let comments = view.comment_selection.shared_ranks();
        writer.request_deferred(source, "edit_request", text, move || {
            let name = |i: usize| data.as_ref()?.markers.get(i).map(|m| &m.name);
            let markers: Vec<_> = indices.iter().copied().filter_map(name).collect();
            json!({
                "context":{"view":active, "layout_tab":tab, "file":file.as_deref().map(path_text), "frame":frame},
                "keys":keys,
                "data":{"view":slot + 1, "file_id":file_id, "selection":{
                    "markers":markers, "indices":indices, "primary":primary.and_then(name),
                    "comment":comment, "comments":comments.keys().collect::<Vec<_>>(),
                }},
                "request":request(),
            })
        })
    }
}

impl ActionLog {
    pub(in crate::app) fn marker_start(patch: &tak_core::edit::EditPatch, undo: bool) -> Value {
        // Writer::spawn_with owns one dedicated thread per recording. No shared lock,
        // no state retained by the app after stop, even if a second log starts early.
        use crate::model::action_replay::markers::Archive;
        thread_local! { static LOG: std::cell::RefCell<Archive> = Default::default(); }
        LOG.with(|log| log.borrow_mut().record(patch, undo))
    }

    pub(in crate::app) fn edit_result(&self, ticket: Option<Request>, status: &'static str, reason: Option<&str>) {
        self.edit_outcome(ticket, status, reason, None, None);
    }

    pub(in crate::app) fn edit_outcome(&self, ticket: Option<Request>, status: &'static str, reason: Option<&str>, changed: Option<bool>, proof: Option<(std::sync::Arc<[tak_core::edit::TrackChange]>, tak_core::edit::DocumentSnapshot)>) {
        if let (Some(ticket), Some(writer)) = (ticket, &self.writer) {
            let reason = reason.map(str::to_owned);
            writer.emit_deferred(self.result_source(&ticket), "edit_result", match status {
                "accepted" => "Edit accepted",
                "refused" => "Edit refused",
                _ => "Edit failed",
            }, move || {
                let mut data = json!({"status":status, "accepted":status == "accepted", "reason":reason, "changed":changed});
                if let Some((changes,snapshot)) = proof {
                    data["marker_sha256"] = crate::app::edit::watch::digest(&changes,&snapshot).into();
                }
                data
            });
        }
    }
}
