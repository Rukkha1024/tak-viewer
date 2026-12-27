//! Saving can only rescue the failed events in the requesting view's own queue.
use super::*;

impl TakViewerApp {
    pub(in crate::app) fn save_comment_conflict(&self, slot: usize, save_as: bool) -> Option<String> {
        let source = &self.views[slot];
        let failed = |tag| self.comments.failed.iter().any(|(id, _, _)| *id == tag);
        let rescue = save_as && failed(source.file_id);
        if !save_as && failed(source.file_id) {
            return Some("Comment 저장에 실패해 마커 저장을 중단했어요. File → Save As…로 새 이름에 저장하면 모두 남아요.".into());
        }
        let tabs = self.layout_tabs.tabs();
        let active = tabs.iter().position(|tab| Some(tab.id) == self.layout_tabs.active_id()).unwrap_or(0);
        let hidden = tabs.iter().enumerate().filter_map(|(index, tab)| {
            tab.layout.as_ref().map(|layout| (index, &layout.views))
        });
        let mut fallback = None;
        for (tab, views) in std::iter::once((active, &self.views)).chain(hidden) {
            for (index, host) in views.iter().enumerate() {
                for view in std::iter::once(host).chain(host.overlay_owners()) {
                    if !source.shares_document(view) { continue; }
                    let tag = view.file_id;
                    let location = || format!("{}번 탭 {}번 화면", tab + 1, index + 1);
                    let failure = || format!("{}에서 댓글(Comment)을 저장하지 못했어요. 그 화면에서 다른 이름으로 저장해 주세요.", location());
                    // A shared failure flag can appear on every view. Prefer the actual failed queue.
                    if failed(tag) && !(rescue && tag == source.file_id) { return Some(failure()); }
                    let (pending, _, error, _) = view.comment_write_state();
                    if tag != source.file_id && pending > 0 {
                        let reason = format!("{}에서 댓글(Comment)을 저장 중이에요. 끝난 뒤 다시 저장해 주세요.", location());
                        if view.comments.pending_here > 0 {
                            return Some(reason);
                        }
                        // A follower mirrors our own writes. Unknown owners still block Save.
                        if pending > source.comments.pending_here { fallback.get_or_insert(reason); }
                    }
                    if !rescue && error.is_some() { fallback.get_or_insert_with(failure); }
                }
            }
        }
        fallback
    }
}
