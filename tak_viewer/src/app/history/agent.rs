//! A command is one request, even when it changes several controls or starts a job.
use crate::app::TakViewerApp;
use crate::model::action_source::{ActionSource, Request as Origin};
use crate::platform::control::Request;
use serde_json::{json, Value};

fn command(r: &Request) -> &'static str {
    if r.undo { "undo" }
    else if r.redo { "redo" }
    else if r.record == Some(true) { "start_recording" }
    else if r.record == Some(false) { "stop_recording" }
    else if r.restore_recording.is_some() { "restore_recording" }
    else if r.edit.is_some() { "edit" }
    else if r.export_c3d.is_some() || r.export_c3d_batch.is_some() { "export_c3d" }
    else if r.save_as.is_some() { "save_as" }
    else if r.save { "save" }
    else if r.open.is_some() { "open" }
    else if r.next { "next" }
    else if r.previous { "previous" }
    else if r.close { "close" }
    else if r.exit { "exit" }
    else if r.set.is_some() { "set" }
    else { "view" }
}

impl TakViewerApp {
    pub(in crate::app) fn live_command_origin(&self) -> Origin {
        self.action_log.agent_request.clone().unwrap_or_else(|| Origin::detached(ActionSource::agent()))
    }

    pub(in crate::app) fn with_live_command<T>(&mut self, origin: Origin, run: impl FnOnce(&mut Self) -> T) -> T {
        let source = self.result_source(&origin);
        let previous = self.action_log.agent_request.replace(origin);
        let result = self.with_source(source, run);
        self.action_log.agent_request = previous;
        result
    }

    pub(in crate::app) fn live_navigation_finished(&mut self, origin: &Origin, command: &str, ok: bool) {
        if ok && command == "open" {
            self.remember_logged_app_source("layout", self.result_source(origin));
        }
        self.action_log.result(origin, "agent_result", "Finished window command", ||
            json!({"command":command,"ok":ok}));
    }

    pub(in crate::app) fn run_agent_change(
        &mut self, r: &Request, setting: Option<&'static str>,
        run: impl FnOnce(&mut Self) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let agent = ActionSource::agent();
        if !self.action_log.on() { return self.with_source(agent, run); }
        // Log only the command vocabulary. IDs, edits, searches and setting values
        // can contain arbitrary text. The drawn state carries the absolute result.
        let origin = self.with_source(agent, |app| app.action_request("agent", "Requested window command", ||
            json!({"command":command(r),"setting":setting,"tab":r.tab,"tab_id":r.tab_id,
                "view":r.view,"frame":r.frame,"selection":r.select.is_some(),"range":r.range,
                "clear_range":r.clear_range,"dry_run":r.dry_run})));
        let source = self.result_source(&origin);
        let result = self.with_live_command(origin.clone(), run);
        if result.is_ok() {
            self.note_command_parts(r, setting, source);
            self.queue_agent_motion(source);
        } else {
            self.action_log.result(&origin, "agent_result", "Window command refused", ||
                json!({"command":command(r),"ok":false}));
        }
        result
    }

    // Do not force an undo comparison here. It would split a person's gesture.
    // The normal comparison will keep these parts in history, skipping only their output.
    fn note_command_parts(&mut self, r: &Request, setting: Option<&str>, source: ActionSource) {
        let slot = self.active;
        if r.frame.is_some() || matches!(setting, Some("gap" | "working-range")) {
            self.remember_logged_source(slot, "frame", source);
        }
        if r.select.is_some() || setting == Some("select") {
            self.remember_logged_source(slot, "selection", source);
        }
        if r.range.is_some() || r.clear_range || setting == Some("gap") {
            self.remember_logged_source(slot, "range", source);
        }
        if r.view.is_some() || r.close { self.remember_logged_app_source("layout", source); }
        match setting {
            None => {}
            Some("playing") => self.action_log.mark_motion(slot, "playback", source),
            Some("speed") => self.remember_logged_source(slot, "speed", source),
            Some("working-range" | "reverse") => {
                self.remember_logged_source(slot, "playback_controls", source);
                if setting == Some("working-range") { self.action_log.mark_motion(slot, "working_range", source); }
            }
            Some("preset" | "orbit" | "pan" | "zoom" | "follow" | "fit") =>
                self.remember_logged_source(slot, "camera", source),
            Some("plate") => self.remember_logged_source(slot, "plate", source),
            Some("time") => self.action_log.mark_motion(slot, "graph_time", source),
            Some("values") => self.action_log.mark_motion(slot, "graph_value", source),
            Some("graph" | "shape" | "cell" | "enlarge" | "list" | "lock" | "joint") =>
                self.remember_logged_source(slot, "graph_cells", source),
            Some("panel" | "panels" | "float" | "close" | "tab" | "view" | "overlay" | "shown") => {
                self.remember_logged_app_source("layout", source);
                self.remember_logged_app_source("options", source);
            }
            Some("select" | "gap" | "move" | "rename" | "static" | "skeleton" | "pick" | "search" | "expand") => {}
            Some(_) => self.remember_logged_app_source("options", source),
        }
    }
}

#[cfg(test)]
mod tests;
