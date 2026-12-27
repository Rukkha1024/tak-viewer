//! Local requests follow the worker when its view moves to another tab or overlay.
use super::*;

impl TakViewerApp {
    fn local_save_owner(&mut self, document: DocumentId) -> Option<&mut MarkerUi> {
        let hidden = self.layout_tabs.tabs_mut().iter_mut()
            .filter_map(|tab| tab.layout.as_mut())
            .flat_map(|runtime| runtime.marker_ui.iter_mut());
        self.marker_ui.iter_mut().chain(hidden).chain(self.overlay_marker_ui.values_mut())
            .find(|ui| match &ui.save {
                Some(SaveJob::Waiting(intent)) => intent.snapshot.document_id() == document,
                Some(SaveJob::Running { document: id, .. }) => *id == document,
                None => false,
            })
    }

    pub(super) fn queue_local_save(&mut self, mut intent: SaveIntent) -> bool {
        let Some(owner) = self.local_save_owner(intent.snapshot.document_id()) else {
            return false;
        };
        let mut displaced = owner.next_save.take();
        if let Some(previous) = &mut displaced {
            if let Some(save_jobs::C3dChoice::Dialog(_, prior)) = &mut intent.choice {
                // The new choice supersedes the waiting save only on confirmation.
                intent.close_after |= previous.close_after;
                *prior = displaced.take().map(Box::new);
                owner.next_save = Some(intent);
                return true;
            }
            // A later Ctrl+S still belongs to the chosen Save As destination.
            if !intent.explicit() {
                intent.destination = previous.destination.take();
                intent.choice = previous.choice.take();
                intent.target_check = previous.target_check.take();
            }
            intent.close_after |= previous.close_after;
        }
        owner.next_save = Some(intent);
        if let Some(previous) = displaced {
            previous.log_discard(&self.action_log);
            drop_later(Some(previous));
        }
        true
    }

    pub(super) fn continue_local_save(&mut self, ctx: &egui::Context, slot: usize, succeeded: bool) -> bool {
        let Some(mut intent) = self.marker_ui[slot].next_save.take() else { return false };
        if !succeeded {
            let mut current = &mut intent;
            while let Some(save_jobs::C3dChoice::Dialog(_, prior)) = &mut current.choice {
                if prior.as_ref().is_some_and(|p| !p.explicit()) {
                    // The failed write cannot supply the name for this Ctrl+S.
                    if let Some(earlier) = prior.take() {
                        earlier.log_discard(&self.action_log);
                        drop_later(Some(earlier));
                    }
                    break;
                }
                let Some(earlier) = prior else { break };
                current = earlier;
            }
        }
        // A repeat belongs to the file the first request should have produced.
        // A failed Save As must never turn it into an overwrite of the source.
        if !succeeded && !intent.explicit() {
            intent.log_discard(&self.action_log);
            drop_later(Some(intent));
            return false;
        }
        // A repeated revision still verifies the file and imports late Comments.
        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
        self.marker_ui[slot].save_started = Some(Instant::now());
        ctx.request_repaint();
        true
    }
}
