//! Preserve legacy selection and context alongside the structured marker request.
use super::*;

impl TakViewerApp {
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
    pub(in crate::app) fn edit_result(&self, ticket: Option<Request>, status: &'static str, reason: Option<&str>) {
        self.edit_outcome(ticket, status, reason, None);
    }

    pub(in crate::app) fn edit_outcome(&self, ticket: Option<Request>, status: &'static str, reason: Option<&str>, changed: Option<bool>) {
        if let Some(ticket) = ticket {
            self.result(&ticket, "edit_result", match status {
                "accepted" => "Edit accepted",
                "refused" => "Edit refused",
                _ => "Edit failed",
            }, || json!({"status":status, "accepted":status == "accepted", "reason":reason, "changed":changed}));
        }
    }
}
