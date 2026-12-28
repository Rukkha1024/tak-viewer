//! Share a recorded command with the writer. No allocation for unrecorded commands.
use super::*;
use tak_core::edit::label::LabelScope;
#[cfg(test)]
use {super::run::EditDone, tak_core::edit::EditSelection};
use crate::app::history::action_log::{ActionLog, Request};
#[cfg(test)]
use crate::model::action_source::{ActionSource, Via};
use serde_json::{json, Value};

pub(super) enum Dispatch {
    Direct(MarkerCommand),
    Recorded(Arc<MarkerCommand>),
}

impl Dispatch {
    pub(super) fn new(app: &TakViewerApp, slot: usize, command: MarkerCommand) -> (Self, Option<Request>) {
        let source = app.action_source();
        if !app.action_log.on() { return (Self::Direct(command), Some(Request::detached(source))); }
        let text = match command {
            MarkerCommand::Merge { up, .. } => if up { "Merge Up" } else { "Merge Down" },
            MarkerCommand::Label { .. } => "Assign label",
            MarkerCommand::Additional { .. } => "Add Additional",
            MarkerCommand::Unlabel(_) => "Unlabel",
            MarkerCommand::Delete(_) => "Remove Marker",
            MarkerCommand::Definition { .. } => "Edit Markerset",
            MarkerCommand::Fill { .. } => "Fill gaps",
            MarkerCommand::Smooth { .. } => "Smooth",
        };
        let command = Arc::new(command);
        let copy = command.clone();
        let ticket = app.log_edit_request(slot, source, text, move || payload(&copy));
        (Self::Recorded(command), ticket)
    }

    // Called only on a calculation worker. Clone only if the writer still needs the command.
    pub(super) fn into_command(self) -> MarkerCommand {
        match self {
            Self::Direct(command) => command,
            Self::Recorded(command) => Arc::unwrap_or_clone(command),
        }
    }
}

impl std::ops::Deref for Dispatch {
    type Target = MarkerCommand;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Direct(command) => command,
            Self::Recorded(command) => command,
        }
    }
}

impl TakViewerApp {
    pub(super) fn refused_edit(&self, slot: usize, text: &'static str, reason: &str, request: impl FnOnce() -> Value + Send + 'static) {
        let ticket = self.log_edit_request(slot, self.action_source(), text, request);
        self.action_log.edit_result(ticket, "refused", Some(reason));
    }

    pub(in crate::app) fn end_recorded_edits(&mut self) {
        if !self.action_log.on() { return; }
        for tab in self.hidden_marker_tabs() {
            if let Some(runtime) = self.layout_tabs.work_payload_mut(tab).and_then(|t| t.layout.as_mut()) {
                for ui in &mut runtime.marker_ui {
                    ui.fail_edit(&self.action_log, "window closed");
                }
            }
        }
        for ui in self.marker_ui.iter_mut().chain(self.overlay_marker_ui.values_mut()) {
            ui.fail_edit(&self.action_log, "window closed");
        }
    }
}

impl MarkerUi {
    pub(super) fn fail_edit(&mut self, log: &ActionLog, reason: &'static str) {
        log.edit_result(self.edit_ticket.take(), "failed", Some(reason));
    }
}

fn label(key: &LabelKey) -> Value {
    json!({"parent":key.parent, "slot":key.slot})
}

fn scope_values(scope: &LabelScope, frame: u32, backward: bool, forward: bool) -> Value {
    let mut value = json!({"scope":"selected_or_all", "range":null, "settings":{
        "current_frame":frame, "backward":backward, "forward":forward,
    }});
    match scope {
        LabelScope::SelectedOrAll { range } => value["range"] = json!(range),
        LabelScope::FragmentSpike { max_gap, max_spike_mm, display_mm_per_unit } => {
            value["scope"] = json!("fragment_spike");
            value["settings"]["max_gap"] = json!(max_gap);
            value["settings"]["max_spike_mm"] = json!(max_spike_mm);
            value["settings"]["display_mm_per_unit"] = json!(display_mm_per_unit);
        }
    }
    value
}

pub(super) fn payload(command: &MarkerCommand) -> Value {
    let selection = command.selection();
    let mut value = match command {
        MarkerCommand::Definition { key, action, .. } => {
            let (method, settings) = match action {
                DefinitionEdit::Rename(name) => ("rename", json!({"name":name})),
                DefinitionEdit::MoveTo(index) => ("move", json!({"index":index})),
                DefinitionEdit::Delete => ("delete", json!({})),
            };
            json!({"target":label(key), "scope":"definition", "range":null, "method":method, "settings":settings})
        }
        MarkerCommand::Merge { up, upper, range, .. } => json!({
            "target":selection.order, "scope":"selected_or_all", "range":range,
            "method":"merge", "settings":{"up":up, "upper":upper},
        }),
        MarkerCommand::Delete(r) => json!({
            "target":selection.selected, "scope":"selected_or_current", "range":r.range,
            "method":"delete", "settings":{"current_frame":r.current_frame},
        }),
        MarkerCommand::Additional { request:r, name, new_set } => {
            let mut v = scope_values(&r.scope, r.current_frame, r.backward, r.forward);
            v["target"] = label(&r.target);
            v["method"] = json!("add_additional");
            v["settings"]["source"] = json!(r.source);
            v["settings"]["name"] = json!(name);
            if let Some(set) = new_set { v["settings"]["new_set"] = json!(set); }
            v
        }
        MarkerCommand::Label { request:r, keep_armed } => {
            let mut v = scope_values(&r.scope, r.current_frame, r.backward, r.forward);
            v["target"] = label(&r.target);
            v["method"] = json!("label");
            v["settings"]["source"] = json!(r.source);
            v["settings"]["increment"] = json!(r.increment);
            v["settings"]["keep_armed"] = json!(keep_armed);
            v["settings"]["increment_order"] = Value::Array(r.visible_labels.iter().map(label).collect());
            v
        }
        MarkerCommand::Unlabel(r) => {
            let mut v = scope_values(&r.scope, r.current_frame, r.backward, r.forward);
            v["target"] = json!(r.tracks);
            v["method"] = json!("unlabel");
            v
        }
        MarkerCommand::Fill { method, scope, range, max_gap, .. } => json!({
            "target":if *scope == CoreFillScope::Everything { json!("all") } else { json!(selection.selected) },
            "scope":format!("{scope:?}"), "range":range,
            "method":format!("{method:?}"), "settings":{"max_gap":max_gap},
        }),
        MarkerCommand::Smooth { scope, range, cutoff, rate, .. } => json!({
            "target":if matches!(scope, CoreSmoothScope::AllTracks | CoreSmoothScope::AllInRange) {
                json!("all")
            } else { json!(selection.selected) },
            "scope":format!("{scope:?}"), "range":range, "method":"smooth",
            "settings":{"cutoff_hz":cutoff, "sample_rate_hz":rate},
        }),
    };
    value["selection"] = json!({"selected":selection.selected, "order":selection.order,
        "primary":selection.primary, "armed_label":selection.armed_label.as_ref().map(label)});
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_log_refused_request_keeps_scope_and_increment_order() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let temp = tak_core::test_support::TempDir::new("edit_request");
        app.start_test_action_log(&ctx, temp.join("record"));
        let key = |slot| LabelKey { parent: [9; 16], slot };
        let request = LabelRequest {
            source: [2; 16], target: key(4), current_frame: 15,
            scope: LabelScope::FragmentSpike { max_gap: 2, max_spike_mm: 10, display_mm_per_unit: 1000.0 },
            backward: false, forward: true, increment: true, visible_labels: vec![key(4), key(2)],
            selection: EditSelection::default(),
        };
        app.start_marker_command(&ctx, 0, MarkerCommand::Label { request, keep_armed: false });
        let path = app.finish_action_log().unwrap().unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        let asked = lines.iter().find(|v| v["kind"] == "edit_request").unwrap();
        let reply = lines.iter().find(|v| v["kind"] == "edit_result").unwrap();
        let details = &asked["details"];
        assert_eq!(details["data"]["view"], 1);
        assert!(details["keys"].is_array());
        assert_eq!(details["request"]["scope"], "fragment_spike");
        assert_eq!(details["request"]["target"]["slot"], 4);
        assert_eq!(details["request"]["settings"]["max_spike_mm"], 10);
        assert_eq!(details["request"]["settings"]["increment_order"][1]["slot"], 2);
        assert_eq!(reply["source"]["cause"], asked["seq"]);
        assert_eq!(reply["details"]["status"], "refused");
        assert_eq!(reply["details"]["reason"], app.takm_note.as_ref().unwrap().0);
    }

    #[test]
    fn action_log_unrecorded_edit_keeps_device_through_worker_transfer() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let temp = tak_core::test_support::TempDir::new("edit_transfer");
        let command = MarkerCommand::Fill { method:FillMethod::Cubic, scope:CoreFillScope::Selected,
            range:Some((5, 12)), max_gap:9, selection:EditSelection::default() };
        let (dispatch, ticket) = app.with_source(ActionSource::agent(), |app| Dispatch::new(app, 0, command));
        assert!(matches!(dispatch, Dispatch::Direct(_)));
        let mut from = MarkerUi::default();
        let mut to = MarkerUi::default();
        let (_, receiver) = mpsc::channel();
        let take = views::sample_take("edit.takm", &["M"]);
        app.views[0].show(ViewData::build(take), receiver, 1, 1.0, 0.0);
        let (_, rx) = mpsc::channel();
        from.job = Some(MarkerJob::Edit {
            document:app.views[0].document_id().unwrap(), selection:EditSelection::default(), rx,
        });
        from.edit_ticket = ticket;
        assert!(from.transfer_work_to(&mut to, 99));
        assert!(from.edit_ticket.is_none());
        app.start_test_action_log(&ctx, temp.join("record"));
        to.discard_work(&app.action_log);
        let path = app.finish_action_log().unwrap().unwrap();
        let reply = std::fs::read_to_string(path).unwrap().lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|v| v["kind"] == "edit_result").unwrap();
        assert_eq!(reply["source"]["actor"], "agent");
        assert!(reply["source"]["cause"].is_null());
        assert_eq!(reply["details"]["reason"], "discarded");
    }

    #[test]
    fn replay_worker_and_early_refusals() {
        for close in [false,true] {
            let ctx = egui::Context::default();
            let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
            let temp = tak_core::test_support::TempDir::new("early");
            let (_, receiver) = mpsc::channel();
            app.views[0].show(ViewData::build(views::sample_take("edit.takm", &["M"])), receiver, 1, 1.0, 0.0);
            app.refresh_marker_ui(0);
            app.start_test_action_log(&ctx, temp.join("record"));
            app.delete_selected(&ctx,0);
            app.unlabel_selected(&ctx,0);
            app.fill_markers(&ctx,0,edit_tools::FillScope::SelectedRange,FillMethod::Linear);
            app.smooth_markers(&ctx,0,edit_tools::SmoothScope::SelectedRange);
            let selection = app.views[0].edit_selection_state();
            let command = MarkerCommand::Fill {method:FillMethod::Cubic,scope:CoreFillScope::Selected,
                range:Some((5,12)),max_gap:9,selection:selection.clone()};
            let (_,ticket) = Dispatch::new(&app,0,command);
            app.marker_ui[0].edit_ticket = ticket;
            let document = app.views[0].document_id().unwrap();
            let (tx,rx) = mpsc::channel();
            app.marker_ui[0].job = Some(MarkerJob::Edit {document,selection,rx});
            if !close {
                tx.send(Err("REAL REASON".into())).ok().unwrap();
                app.poll_marker_jobs(&ctx);
            }
            let path = app.finish_action_log().unwrap().unwrap();
            let rows:Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
                .map(|s|serde_json::from_str::<Value>(s).unwrap())
                .filter(|v|v["kind"]=="edit_request" || v["kind"]=="edit_result").collect();
            assert_eq!(rows.len(),10);
            for pair in rows.chunks_exact(2) {
                assert_eq!(pair[1]["source"]["cause"],pair[0]["seq"]);
                assert!(pair[1]["details"]["reason"].is_string());
            }
            assert_eq!(rows[9]["details"]["reason"],if close {"window closed"} else {"REAL REASON"});
        }
    }

    #[test]
    fn action_log_delayed_edit_survives_another_refusal() {
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let temp = tak_core::test_support::TempDir::new("edit_delayed");
        let (_, receiver) = mpsc::channel();
        let take = views::sample_take("edit.takm", &["M"]);
        app.views[0].show(ViewData::build(take), receiver, 1, 1.0, 0.0);
        app.refresh_marker_ui(0);
        app.start_test_action_log(&ctx, temp.join("record"));
        let selection = app.views[0].edit_selection_state();
        let command = MarkerCommand::Fill { method:FillMethod::Cubic, scope:CoreFillScope::Selected,
            range:Some((5, 12)), max_gap:9, selection:selection.clone() };
        let mut at = egui::Pos2::ZERO;
        let mut mouse = None;
        for pressed in [None, Some(true), Some(false)] {
            let events = pressed.map(|pressed| vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ]).unwrap_or_default();
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let button = ui.button("Fill");
                    at = button.rect.center();
                    if button.clicked() {
                        mouse = Some(crate::ui::action_queue::widget_source(&button, Via::Button));
                    }
                });
            });
        }
        let mouse = mouse.expect("pointer press and release activated Fill");
        let (_, ticket) = app.with_source(mouse, |app| Dispatch::new(app, 0, command.clone()));
        app.marker_ui[0].edit_ticket = ticket;
        let document = app.views[0].document_id().unwrap();
        let (tx, rx) = mpsc::channel();
        app.marker_ui[0].job = Some(MarkerJob::Edit { document, selection, rx });
        app.no_persist = true;
        app.with_source(ActionSource::shortcut("C"), |app| app.start_marker_command(&ctx, 0, command));
        tx.send(Ok(EditDone {
            patch:None, view:None, message:"No gaps".into(), detail:String::new(),
            prepared:None, reuse_pattern:None, live:None,
            #[cfg(windows)]
            source_guard:None,
        })).ok().unwrap();
        let events = vec![egui::Event::Key {
            key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
        }];
        let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
            assert!(ctx.input(|i| i.key_down(egui::Key::Space)));
            app.with_source(ActionSource::shortcut("Space"), |app| app.poll_marker_jobs(ctx));
        });
        let path = app.finish_action_log().unwrap().unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|v| v["kind"] == "edit_request" || v["kind"] == "edit_result").collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["details"]["request"]["settings"]["max_gap"], 9);
        assert_eq!(lines[0]["details"]["request"]["range"], json!([5, 12]));
        assert_eq!(lines[2]["details"]["status"], "refused");
        assert_eq!(lines[2]["source"]["cause"], lines[1]["seq"]);
        assert_eq!(lines[2]["source"]["shortcut"], "C");
        assert_eq!(lines[3]["source"]["by"], "mouse");
        assert_eq!(lines[3]["source"]["via"], "button");
        assert_eq!(lines[3]["details"]["status"], "accepted");
        assert_eq!(lines[3]["details"]["changed"], false);
        assert_eq!(lines[3]["source"]["cause"], lines[0]["seq"]);
    }
}
