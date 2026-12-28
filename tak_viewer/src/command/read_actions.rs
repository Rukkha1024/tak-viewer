//! Read the action log in file order. Never dispatch recorded commands.
use crate::storage::workspace;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use std::io::{self, BufRead, BufReader, Write};
use tak_core::cli_args::{
    self,
    CommandError::{Argument, Failure},
    ValuePolicy,
};
use tak_core::cli_json::PRODUCER;

pub(crate) const USAGE: &str =
    "tak_viewer --read-actions LOG_OR_TAKM [--recording N] [--all | --counts | --at MS] [--json]";

#[derive(Default)]
struct Options {
    recording: Option<String>,
    all: bool,
    counts: bool,
    at: Option<u64>,
    json: bool,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<(&str, Options), String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let path = cli_args::next_value(&mut args, "--read-actions", ValuePolicy::NonEmpty)?;
    let mut opt = Options::default();
    while let Some(arg) = args.next() {
        match arg {
            "--recording" if opt.recording.is_none() => {
                let n = cli_args::next_value(&mut args, arg, ValuePolicy::NonEmpty)?;
                if n.parse::<usize>().unwrap_or(0) == 0 { return Err("녹화 번호는 1부터 시작해요.".into()); }
                opt.recording = Some(n.into());
            }
            "--json" if !opt.json => opt.json = true,
            "--counts" if !opt.all && !opt.counts && opt.at.is_none() => opt.counts = true,
            "--all" if !opt.all && !opt.counts && opt.at.is_none() => opt.all = true,
            "--at" if !opt.all && !opt.counts && opt.at.is_none() => {
                let ms = cli_args::next_value(&mut args, arg, ValuePolicy::NonEmpty)?;
                opt.at = Some(ms.parse().map_err(|_| {
                    format!("--at 뒤에 0 이상의 정수로 밀리초를 써 주세요. 입력값 {ms}")
                })?);
            }
            _ => return Err(format!("이 자리에 {arg} 옵션을 쓸 수 없어요.")),
        }
    }
    Ok((path, opt))
}

pub(crate) fn run(args: &[String]) -> i32 {
    run_to(args, io::stdout().lock())
}

pub(crate) fn run_to(args: &[String], writer: impl Write) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let (path, opt) = parse(args).map_err(Argument)?;
        let file = crate::storage::recordings::input(&workspace::resolve_path(path), opt.recording.as_deref())
            .map_err(|e| Failure(format!("{path} 파일을 열 수 없어요. {e}")))?;
        let mut out = io::BufWriter::new(writer);
        let cut = read_log(BufReader::new(file), &opt, &mut out)
            .and_then(|cut| out.flush().map(|_| cut))
            .map_err(|e| Failure(format!("{path} 기록을 표시할 수 없어요. {e}")))?;
        if let Some(n) = cut {
            eprintln!("마지막 {n}번째 줄이 끊겨서 그 줄을 건너뛰었어요.");
        }
        Ok(0)
    })
}

fn scan(
    mut input: impl BufRead,
    mut visit: impl FnMut(Value, &str) -> io::Result<()>,
) -> io::Result<Option<usize>> {
    let mut buf = Vec::new();
    let mut line = 0;
    let mut stopped = false;
    let mut join = crate::model::action_replay::markers::Join::default();
    let finish = |join: &crate::model::action_replay::markers::Join| {
        if join.missing() > 0 { eprintln!("편집 기록 {}건이 끊겨서 건너뛰었어요.", join.missing()); }
    };
    loop {
        buf.clear();
        const MAX_LINE: u64 = 16 * 1024 * 1024;
        let n = std::io::Read::take(&mut input, MAX_LINE + 1).read_until(b'\n', &mut buf)?;
        if n as u64 > MAX_LINE { return Err(io::Error::new(io::ErrorKind::InvalidData, "녹화 한 줄이 너무 커요.")); }
        if n == 0 {
            finish(&join);
            if !stopped { eprintln!("Warning: No stop line. The recording may be incomplete."); }
            return Ok(None);
        }
        line += 1;
        let row: Value = match serde_json::from_slice(&buf) {
            Ok(row) => row,
            Err(e) if !buf.ends_with(b"\n") || (e.is_eof() && input.fill_buf()?.is_empty()) => {
                if !stopped { eprintln!("Warning: No stop line. The recording may be incomplete."); }
                finish(&join);
                return Ok(Some(line))
            }
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{line}번째 줄을 읽을 수 없어요. {e}"),
                ))
            }
        };
        if !row.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{line}번째 줄에 행동 기록이 없어요."),
            ));
        }
        let Some(mut row) = join.push(row) else { continue };
        let kind = row["kind"].as_str().unwrap_or("unknown").to_owned();
        if row["source"].is_null() {
            row["source"] = json!({"actor":"unknown","by":"unknown"});
        }
        stopped = kind == "stop";
        visit(row, &kind)?;
    }
}

const METHODS: [&str; 6] = [
    "shortcut", "mouse", "keyboard", "agent", "program", "unknown",
];

fn method(source: &Value) -> usize {
    match source["actor"].as_str() {
        Some("agent") => 3,
        Some("program") => 4,
        Some("user") => match source["by"].as_str() {
            Some("keyboard") if source["via"] == "shortcut"
                || source["shortcut"].as_str().is_some_and(|s| !s.is_empty()) => 0,
            Some("mouse") => 1,
            Some("keyboard") => 2,
            _ => 5,
        },
        _ => 5,
    }
}

fn description<'a>(row: &'a Value, kind: &'a str) -> &'a str {
    let text = row["text"].as_str().unwrap_or(kind);
    if row["source"]["actor"] == "unknown" && row["seq"].is_null() {
        return text;
    }
    match text.rsplit_once(" [") {
        Some((body, tag))
            if tag.ends_with(']')
                && matches!(
                    tag.trim_end_matches(']').split_whitespace().next(),
                    Some("key" | "mouse" | "agent" | "program" | "unknown")
                ) =>
        {
            body
        }
        _ => text,
    }
}

fn label(row: &Value, kind: &str) -> String {
    let text = description(row, kind);
    let d = &row["details"];
    let key = row["source"]["shortcut"].as_str().unwrap_or("");
    match kind {
        "agent" => {
            let data = &d["data"];
            match data["command"].as_str() {
                Some("undo") => "Undo",
                Some("redo") => "Redo",
                Some("save") => "Save changes",
                Some("save_as") => "Save as",
                Some("edit") => "Edit markers",
                Some("open") => "Open a file",
                Some("close") => "Close a file",
                Some("exit") => "Exit the viewer",
                Some("next") => "Open the next file",
                Some("previous") => "Open the previous file",
                Some("set") => {
                    let key = data["setting"].as_str().unwrap_or("setting");
                    return format!("Set {}", key.replace(['\n', '\r', '\t'], " "));
                }
                Some("view") if data["frame"].is_number() => "Go to a frame",
                Some("view") if data["selection"] == true => "Change selection",
                Some("view") if data["clear_range"] == true || data["range"].is_array() => "Change frame range",
                Some("view") if data["tab"].is_number() || data["tab_id"].is_number() => "Switch tabs",
                Some("view") => "Change view",
                _ => text,
            }
        }
        "edit_request" => match d["request"]["method"].as_str() {
            Some("delete") if d["request"]["scope"] == "definition" => "Delete a marker name",
            Some("rename") => "Rename a marker",
            Some("add_additional") => "Add an additional marker",
            Some("move") => "Move a marker name",
            Some("delete") => "Delete markers",
            Some("unlabel") => "Remove marker labels",
            Some("label") => "Assign marker labels",
            Some("smooth") => "Smooth marker motion",
            Some("Cubic") => "Fill gaps using a curve",
            Some("PatternBased") => "Fill gaps using other markers",
            Some("ModelBased") => "Fill gaps using a model",
            _ => text,
        },
        "dirty_pending" => "Asked about unsaved changes",
        "playback_wrap" => "Playback jumped back to the start of the range",
        "playback_start" => "Start playback",
        "playback_pause" => "Pause playback",
        "playback_stop" => "Playback reached the end",
        "playback_end" => match d["reason"].as_str() {
            Some("control") => "Stopped playback",
            Some("end") => "Playback reached the end",
            Some("edit") => "An edit stopped playback",
            Some("file") => "Changing files ended playback",
            Some("recording") => "Recording ended during playback",
            _ => "Playback ended (reason unknown)",
        },
        "range" | "playback_controls" => match key {
            "V" => "Set range start",
            "B" => "Set range end",
            "Shift+V" => "Select all frames",
            "Shift+B" => "Clear frame range",
            "OpenBracket" | "[" => "Set playback range start",
            "CloseBracket" | "]" => "Set playback range end",
            "Shift+OpenBracket" | "Shift+CloseBracket" | "Shift+[" | "Shift+]" => "Reset playback range",
            "Z" | "Shift+Z" => "Find a gap",
            _ if kind == "range" => "Change frame range",
            _ => "Change playback range or direction",
        },
        "progress_read" => "Set Progress",
        "menu" => d["data"]["item"].as_str().or_else(|| d["item"].as_str()).unwrap_or(text),
        "camera" | "camera_end" => "Move the camera",
        "comment_add" => "Add a comment",
        "comment_delete" => "Delete comments",
        "comment_edit" => "Edit a comment",
        "comment_edit_start" => "Start editing a comment",
        "comment_sort" => "Sort comments",
        "comments" => "Show comments",
        "escape" => "Cancel",
        "fill" => "Fill gaps",
        "fit_request" | "fit_view" => "Fit markers in view",
        "frame" if matches!(key, "Z" | "Shift+Z") => "Find a gap",
        "frame" => "Go to a frame",
        "graph_cells" => "Arrange graphs",
        "graph_follow" => "Follow the current frame",
        "graph_lock" => "Lock or unlock graph selection",
        "graph_time" | "graph_time_end" => "Change graph time scale",
        "graph_value_end" => "Change graph height scale",
        "graph_scroll_end" => "Scroll graphs",
        "label_divider" => "Resize marker lists",
        "marker_delete" => "Delete markers",
        "marker_edit" => "Edit markers",
        "marker_sort" => "Sort markers",
        "open_cancelled" => "Cancel opening a file or folder",
        "open_path_dialog" => "Open a file by path",
        "panel_layout" => "Change panel layout",
        "plate" => "Choose a force plate",
        "range_end" => "Change frame range",
        "redo" => "Redo",
        "scene_marker_menu" => "Open marker menu",
        "scrub_end" => "Drag through frames",
        "selection" => "Change selection",
        "smooth" => "Smooth marker motion",
        "ssh" => "Use a remote computer",
        "step_end" => "Step through frames",
        "tab_lifecycle" => if text.starts_with("Closed") { "Close a tab" } else { "Open a tab" },
        "tab_rename_start" => "Start renaming a tab",
        "tab_rename" => "Save a new tab name",
        "tab_switch" => "Switch tabs",
        "tool_setting" => "Change tool settings",
        "undo" => "Undo",
        "unlabel" => "Remove marker labels",
        "view_options" => "Change display settings",
        "workspace_folders" => "Change workspace folders",
        "window_exit" => "Closed the viewer",
        "save" if text.starts_with("Save As") => "Save as",
        "save" => "Save changes",
        "overlay_visibility" => "Show or hide a file",
        "working_range_end" => "Change playback range",
        "path" => match d["what"].as_str() {
            Some("camera") => "Camera movement",
            Some("pointer") => "Mouse pointer",
            Some("graph_time" | "graph_value" | "graph_scroll") => "Graph movement",
            Some("playback") => "Playback frames",
            Some("range" | "working_range") => "Range movement",
            Some("scrub" | "step") => "Frame movement",
            Some("splitter") => "Panel resize",
            _ => "Scrolling",
        },
        _ if text == kind => "Other action",
        _ => text,
    }.replace(['\n', '\r', '\t'], " ")
}

fn readable(row: &Value, kind: &str) -> String {
    let name = label(row, kind);
    let d = &row["details"];
    if matches!(kind, "range" | "playback_controls") {
        if name.starts_with("Set ") {
            if let Some(frame) = d["context"]["frame"].as_i64() {
                return format!("{name} to frame {frame}");
            }
        }
        if name == "Find a gap" {
            if d["data"]["no_gap"] == true { return "No gap found".into(); }
            if let Some(bounds) = d.pointer("/data/parts/0/data/data/after").and_then(Value::as_array) {
                if let [a, b] = bounds.as_slice() { return format!("Selected gap from frame {a} to {b}"); }
            }
        }
        return name;
    }
    if kind == "edit_result" {
        return match d["changed"].as_bool() {
            Some(true) => "Edit changed marker data",
            Some(false) => "Edit left marker data unchanged",
            None if d["status"] == "refused" => "Could not apply the edit",
            None => "Edit did not finish",
        }.into();
    }
    if kind == "agent_result" && d["ok"] == false { return "Window command was refused or failed".into(); }
    let text = description(row, kind);
    if text == kind || matches!(kind, "agent" | "dirty_pending" | "playback_wrap" | "playback_end" | "path" | "edit_request" | "ssh") {
        name
    } else {
        text.to_owned()
    }
}

#[derive(Default)]
struct Count {
    routes: [u64; 6],
    changed: Option<u64>,
}

#[derive(Default)]
struct Totals {
    actions: BTreeMap<String, Count>,
    edits: BTreeMap<u64, String>,
    menu: Option<(String, Value, String)>,
    history: Option<Value>,
}

impl Totals {
    fn flush_menu(&mut self) {
        if let Some((name, source, _)) = self.menu.take() {
            self.actions.entry(name).or_default().routes[method(&source)] += 1;
        }
    }

    fn add(&mut self, row: &Value, kind: &str) {
        // One menu dispatch can log both the widget and the concrete request.
        let source = &row["source"];
        if let Some((_, origin, command)) = &self.menu {
            let matches_request = match command.as_str() {
                "Save" | "Save As…" | "Save As" => kind == "save",
                "Save as .takm" | "Convert" | "ConvertFolder" => matches!(kind,"convert_request"|"convert_batch"),
                "Save Captures" => kind == "capture_request",
                "Fit View (Shift+F)" => kind == "fit_request",
                "Label Marker" | "Unlabel Marker(s)" => kind == "edit_request",
                "Open File…" | "Open Beside…" | "Open" | "Beside" | "NewTab" => matches!(kind,"load_request"|"ssh_open"),
                "Delete" | "Paste" => kind == "file_request",
                "Copy" | "Cut" => kind == "file_clipboard",
                "Close" | "CloseOthers" | "RemoveAllOverlays" => kind == "editor_batch_request",
                item if item.starts_with("Progress(") => kind == "progress_read",
                _ => false,
            };
            if matches_request && origin == source { self.menu = None; }
            else { self.flush_menu(); }
        }
        if self.history.take().as_ref() == Some(source) &&
            matches!(kind,"progress_request"|"progress_batch"|"file_request"|"comment_types_request") { return; }
        if matches!(kind,"menu"|"explorer_menu"|"ssh_menu") && source["cause"].is_null() {
            let name = label(row,kind);
            let command = row["details"]["data"]["command"].as_str().unwrap_or(&name).to_owned();
            self.menu = Some((name,source.clone(),command));
            return;
        }
        if matches!(kind,"undo"|"redo") { self.history = Some(source.clone()); }
        let d = &row["details"];
        let cause = row["source"]["cause"].as_u64();
        if kind == "edit_result" {
            if let Some(name) = cause.and_then(|seq| self.edits.remove(&seq)) {
                if d["changed"] == true {
                    *self.actions.get_mut(&name).unwrap().changed.as_mut().unwrap() += 1;
                }
            }
            return;
        }
        // A command can also produce a history part, a view update and a reply.
        if cause.is_some() || matches!(kind, "fit_view" | "save_complete" | "save_failed" | "agent_result" | "playback_end"
            | "marker_edit" | "marker_delete" | "label_assign" | "unlabel" | "smooth" | "fill")
            && row["seq"].is_number() {
            return;
        }
        if kind == "frame" && matches!(row["source"]["shortcut"].as_str(), Some("Z" | "Shift+Z")) {
            return;
        }
        if kind == "playback_pause" && !d["pause_requested"].as_bool().unwrap_or_else(||
            row["source"]["via"] == "button" || row["source"]["shortcut"] == "Space") { return; }
        let name = label(row, kind);
        let count = self.actions.entry(name.clone()).or_default();
        if kind == "edit_request" || (kind == "agent" && d["data"]["command"] == "edit") {
            count.changed.get_or_insert(0);
            if let Some(seq) = row["seq"].as_u64() { self.edits.insert(seq, name); }
        }
        let route = if matches!(kind, "dirty_pending" | "playback_stop" | "playback_wrap") {
            4
        } else { method(&row["source"]) };
        count.routes[route] += 1;
    }

    fn print(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(out, "Requested actions (Changed counts edits that changed marker data)")?;
        writeln!(out, "{:<38}  Total  Shortcut  Mouse  Keyboard  Agent  Unknown  Changed", "Action")?;
        for (name, count) in &self.actions {
            let [key, mouse, keyboard, agent, _, unknown] = count.routes;
            let total = key + mouse + keyboard + agent + unknown;
            if total == 0 { continue; }
            let changed = count.changed.map_or_else(|| "-".into(), |n| n.to_string());
            writeln!(out, "{name:<38}  {total:>5}  {key:>8}  {mouse:>5}  {keyboard:>8}  {agent:>5}  {unknown:>7}  {changed:>7}")?;
        }
        writeln!(out, "\nWhat the viewer did automatically")?;
        for (name, count) in &self.actions {
            if count.routes[4] > 0 { writeln!(out, "{:>5}  {name}", count.routes[4])?; }
        }
        Ok(())
    }
}

fn plain(out: &mut impl Write, row: &Value, kind: &str) -> io::Result<()> {
    let automatic = json!({"actor":"program"});
    let source = match kind {
        "playback_end" => &row["details"]["stopper"],
        "dirty_pending" => &automatic,
        _ => &row["source"],
    };
    let who = source["actor"].as_str().unwrap_or("unknown");
    let how = match method(source) {
        0 => match source["shortcut"].as_str().filter(|s| !s.is_empty()) {
            Some(key) => format!("shortcut {}", key.replace("OpenBracket", "[").replace("CloseBracket", "]")),
            None => "shortcut".into(),
        },
        i @ (1 | 2) => match source["via"].as_str() {
            Some(place) => format!("{} · {}", METHODS[i], place.replace('_', " ")),
            None => METHODS[i].into(),
        },
        3 | 4 => source["via"].as_str().unwrap_or("–").into(),
        _ => "unknown".into(),
    };
    let t = row["elapsed_ms"]
        .as_u64()
        .unwrap_or_default()
        .saturating_add(50)
        / 100;
    let what = readable(row, kind).replace(['\r', '\n', '\t'], " ");
    writeln!(
        out,
        "{:02}:{:02}.{}  {who}  {how}  {what}",
        t / 600,
        t / 10 % 60,
        t % 10
    )
}

use crate::model::action_replay::{Replay, Through};

fn show_state(out: &mut impl Write, key: &str, state: &Value, indent: usize) -> io::Result<()> {
    let label = key.replace('_', " ");
    match state {
        Value::Object(fields) if !fields.is_empty() => {
            if indent > 0 {
                writeln!(out, "{:indent$}{label}", "")?;
            }
            for (name, value) in fields {
                show_state(out, name, value, indent + 2)?;
            }
        }
        Value::Array(list) if list.iter().any(Value::is_object) => {
            for (i, value) in list.iter().enumerate() {
                show_state(out, &format!("{label} {}", i + 1), value, indent)?;
            }
        }
        _ => writeln!(out, "{:indent$}{label}  {state}", "")?,
    }
    Ok(())
}

fn at_time(
    input: impl BufRead,
    at: u64,
    json: bool,
    out: &mut impl Write,
) -> io::Result<Option<usize>> {
    let mut screen = Replay::default();
    let mut format_two = false;
    let mut stopped = false;
    let cut = scan(input, |row, kind| {
        if kind == "start" { format_two = row["details"]["format"] == 2; }
        stopped = kind == "stop";
        screen.push(&row, Through::Millis(at));
        Ok(())
    })?;
    screen.finish(Through::Millis(at));
    if !format_two {
        return Err(io::Error::new(io::ErrorKind::InvalidData,
            "형식 1에는 화면 변화 기록이 없어 --at으로 화면을 볼 수 없어요. 형식 2 기록이 필요해요."));
    }
    if (!stopped || cut.is_some()) && screen.ms < at {
        screen.state = Value::Null;
    }
    let known = !screen.state.is_null();
    if json {
        serde_json::to_writer(
            &mut *out,
            &json!({"producer":PRODUCER,"schema":1,"at_ms":at,
            "known":known,"state":screen.state,"cut_line":cut}),
        )?;
        writeln!(out)?;
    } else if known {
        writeln!(out, "Screen at {at} ms")?;
        show_state(out, "", &screen.state, 0)?;
    } else {
        writeln!(out, "Screen at {at} ms  unknown")?;
    }
    Ok(cut)
}

fn read_log(input: impl BufRead, opt: &Options, out: &mut impl Write) -> io::Result<Option<usize>> {
    if let Some(ms) = opt.at {
        return at_time(input, ms, opt.json, out);
    }
    let mut counts = Totals::default();
    if opt.json {
        write!(
            out,
            "{{\"producer\":{},\"schema\":1,\"items\":[",
            json!(PRODUCER)
        )?;
    }
    let mut first = true;
    let cut = scan(input, |row, kind| {
        let hidden = kind.ends_with("_start") || matches!(kind, "start" | "stop" | "state" | "path" | "notice");
        if opt.counts {
            if !hidden || matches!(kind, "playback_start" | "tab_rename_start" | "comment_edit_start") {
                counts.add(&row, kind);
            }
        } else if !opt.all && ((hidden && (opt.json || kind != "playback_start"))
            || (!opt.json && matches!(kind, "playback_pause" | "playback_stop"))) {
            return Ok(());
        } else if opt.json {
            if !first {
                out.write_all(b",")?;
            }
            first = false;
            serde_json::to_writer(&mut *out, &row)?;
        } else {
            plain(out, &row, kind)?;
        }
        Ok(())
    })?;
    if opt.counts {
        counts.flush_menu();
        if opt.json {
            for (i, (name, count)) in counts.actions.into_iter().enumerate() {
                if i > 0 { out.write_all(b",")?; }
                let mut item = json!({"function":name, "changed":count.changed});
                for (key, value) in METHODS.iter().zip(count.routes) { item[*key] = value.into(); }
                serde_json::to_writer(&mut *out, &item)?;
            }
        } else {
            counts.print(out)?;
        }
    }
    if opt.json {
        writeln!(out, "],\"cut_line\":{}}}", json!(cut))?;
    }
    Ok(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_is_only_in_raw_rows() {
        let old = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"x":10}}}
{"seq":2,"elapsed_ms":100,"kind":"stop","details":{}}"#;
        let new = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"x":10}}}
{"seq":2,"kind":"path","elapsed_ms":5,"details":{"view":0,"what":"pointer","fields":["seq","ms","x","y","shape","buttons"],"samples":[[2,5,99,88,1,0],[3,10,null,null,0,0]]}}
{"seq":4,"elapsed_ms":100,"kind":"stop","details":{}}"#;
        for flags in [&[][..], &["--counts"], &["--at","6"], &["--at","100"]] {
            assert_eq!(report(old,flags),report(new,flags));
        }
        assert_eq!(report(new,&["--all"])["items"][1]["details"]["what"], "pointer");
    }

    #[test]
    fn folds_each_drawn_sample_and_recovers_only_at_full_state() {
        let log = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"views":[{"camera":{"yaw":0,"pitch":2}},{"camera":{"yaw":9}}],"tab":1}}}
{"seq":2,"elapsed_ms":10,"kind":"path","details":{"what":"camera","view":1,"samples":[{"seq":2,"ms":10,"yaw":1},{"seq":3,"ms":20,"yaw":2}]}}
{"seq":4,"elapsed_ms":20,"kind":"state","details":{"full":false,"state":{"tab":2}}}
{"seq":6,"elapsed_ms":40,"kind":"future","details":{}}
{"seq":7,"elapsed_ms":50,"kind":"state","details":{"full":false,"tab":3}}
{"seq":8,"elapsed_ms":60,"kind":"state","details":{"full":true,"state":{"frame":77}}}
{"seq":9,"elapsed_ms":60,"kind":"path","details":{"what":"step","samples":[{"seq":9,"ms":60,"frame":78}]}}"#;
        let at = |ms| report(log, &["--at", ms])["state"].take();
        for (ms, yaw, tab) in [("0", 0, 1), ("10", 1, 1), ("19", 1, 1), ("20", 2, 2)] {
            assert_eq!(
                at(ms),
                json!({"views":[{"camera":{"yaw":yaw,"pitch":2}},{"camera":{"yaw":9}}],"tab":tab})
            );
        }
        for ms in ["21", "40", "50", "59"] {
            assert!(at(ms).is_null());
        }
        assert_eq!(at("60"), json!({"frame":78}));
    }

    #[test]
    fn interleaved_views_share_a_clock_and_reveal_gaps_at_eof() {
        let log = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"views":[{"frame":0},{"frame":0}]}}}
{"seq":2,"elapsed_ms":1,"kind":"path","details":{"view":1,"what":"step","fields":["seq","ms","frame"],"samples":[[2,1,1],[4,3,2],[6,5,3]]}}
{"seq":3,"elapsed_ms":2,"kind":"path","details":{"view":2,"what":"step","fields":["seq","ms","frame"],"samples":[[3,2,4],[5,3,5],[8,7,6]]}}"#;
        for (ms, a, b) in [("1", 1, 0), ("2", 1, 4), ("3", 2, 5), ("4", 2, 5), ("5", 3, 5)] {
            assert_eq!(report(log, &["--at", ms])["state"], json!({"views":[{"frame":a},{"frame":b}]}));
        }
        for ms in ["6", "7"] {
            assert_eq!(report(log, &["--at", ms])["known"], false);
        }
    }

    #[test]
    fn sparse_group_keeps_other_camera_fields_and_zero_based_deltas() {
        let log = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"views":[{"camera":{"yaw":0,"pitch":2}},{"camera":{"yaw":9}}]}}}
{"seq":2,"elapsed_ms":3,"kind":"state","details":{"full":false,"state":{"views":{"0":{"frame":8}}}}}
{"seq":3,"elapsed_ms":4,"kind":"path","details":{"view":1,"what":"camera","fields":["seq","ms","yaw"],"samples":[[3,4,0.25],[4,5,0.5],[5,5,0.75]]}}
{"seq":7,"elapsed_ms":7,"kind":"state","details":{"full":false,"state":{"views":{"0":{"frame":9}}}}}"#;
        for (ms, yaw) in [("4", 0.25), ("5", 0.75)] {
            let state = report(log, &["--at", ms])["state"].take();
            assert_eq!(state, json!({"views":[{"camera":{"yaw":yaw,"pitch":2},"frame":8},{"camera":{"yaw":9}}]}));
        }
        assert!(report(log, &["--at", "6"])["state"].is_null());
    }

    #[test]
    fn refuses_legacy_state_and_bad_times() {
        let legacy = br#"{"kind":"start","elapsed_ms":0,"details":{"frame":0}}"#;
        let err = at_time(&legacy[..], 0, false, &mut Vec::new()).unwrap_err();
        assert!(err.to_string().contains("형식 1"));
        for bad in ["-1", "1.5", "--all"] {
            assert!(parse(&["log".into(), "--at".into(), bad.into()]).is_err());
        }
    }

    fn report(data: &[u8], flags: &[&str]) -> Value {
        let args: Vec<_> = ["log", "--json"]
            .into_iter()
            .chain(flags.iter().copied())
            .map(String::from)
            .collect();
        let mut out = Vec::new();
        read_log(data, &parse(&args).unwrap().1, &mut out).unwrap();
        serde_json::from_slice(&out).unwrap()
    }

    #[test]
    fn action_join_recovers_after_one_incomplete_edit() {
        use crate::model::action_replay::markers::{Join, split_row};
        let edit = |seq| json!({"kind":"edit_request","seq":seq,"elapsed_ms":7,
            "source":{"actor":"user","by":"mouse"},"text":"Smooth All Tracks","details":{"markers":["A".repeat(150000)]}});
        for damage in ["payload","missing","index","time"] {
            let mut rows = split_row(edit(2));
            assert!(rows.len() >= 3);
            match damage {
                "payload" => rows[1]["data"] = json!("broken"),
                "index" => rows[1]["index"] = json!(0),
                "time" => rows[1]["elapsed_ms"] = json!(9),
                _ => { rows.pop(); }
            }
            rows.extend(split_row(edit(3)));
            rows.push(json!({"seq":4,"kind":"stop","elapsed_ms":8}));
            let mut join = Join::default();
            let logical = rows.iter().cloned().filter_map(|row|join.push(row)).collect::<Vec<_>>();
            assert_eq!(join.missing(),1);
            assert_eq!(logical.len(),2);
            let bytes = rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
            let shown = report(bytes.as_bytes(), &[]);
            assert_eq!(shown["items"],json!([edit(3)]));
            assert_eq!(report(bytes.as_bytes(), &["--counts"])["items"].as_array().unwrap().len(),1);
        }
    }

    #[test]
    fn shortcut_without_a_named_key_is_not_a_keyboard_button() {
        let row = json!({"kind":"step_end","text":"Step [key · shortcut]",
            "source":{"actor":"user","by":"keyboard","via":"shortcut","shortcut":null}});
        let counts = report(row.to_string().as_bytes(), &["--counts"]);
        assert_eq!(counts["items"][0]["shortcut"], 1);
        assert_eq!(counts["items"][0]["keyboard"], 0);
        let mut out = Vec::new();
        plain(&mut out, &row, "step_end").unwrap();
        assert_eq!(out, b"00:00.0  user  shortcut  Step\n");
    }

    #[test]
    fn action_menu_pairs_and_history_workers() {
        for (item,kind) in [
            ("Save","save"),("Save As…","save"),("Save as .takm","convert_request"),
            ("Save Captures","capture_request"),("Fit View (Shift+F)","fit_request"),
            ("Label Marker","edit_request"),("Unlabel Marker(s)","edit_request"),
            ("Open File…","load_request"),("Open Beside…","load_request"),
            ("undo","progress_request"),("redo","progress_batch"),
            ("undo","comment_types_request"),("redo","file_request"),
        ] {
            let mut rows=Vec::new();
            let first = if matches!(item,"undo"|"redo") {item} else {"menu"};
            for (i,k) in [first,kind].into_iter().enumerate() {
                rows.push(json!({"kind":k,"seq":i+1,"source":{"actor":"user","by":"mouse","via":"menu"},
                    "text":item,"details":{"data":{"item":item}}}).to_string());
            }
            let counts=report(rows.join("\n").as_bytes(),&["--counts"]);
            let items=counts["items"].as_array().unwrap();
            assert_eq!(items.len(),1,"{item} {kind}");
            assert_eq!(items[0]["mouse"],1,"{item} {kind}");
        }
        let legacy=br#"{"kind":"menu","text":"Save","source":{"actor":"user","by":"mouse"}}
{"kind":"save","text":"Save","source":{"actor":"user","by":"keyboard","shortcut":"Ctrl+S"}}
{"kind":"save","text":"Save","source":{"actor":"user","by":"keyboard","shortcut":"Ctrl+S"}}"#;
        let counts=report(legacy,&["--counts"]);
        assert_eq!(counts["items"][0]["mouse"],1);
        assert_eq!(counts["items"][1]["shortcut"],2);
    }

    #[test]
    fn same_action_by_six_routes() {
        let data = [
            json!({"actor":"user","by":"keyboard","shortcut":"C"}),
            json!({"actor":"user","by":"mouse","via":"button"}),
            json!({"actor":"user","by":"keyboard","via":"button"}),
            json!({"actor":"agent"}),
            json!({"actor":"program"}),
            Value::Null,
        ]
        .map(|source| json!({"kind":"fill","source":source,"details":{"keys":["C"]}}).to_string())
        .join("\n");
        let counts = report(data.as_bytes(), &["--counts"]);
        assert_eq!(counts["producer"]["name"], "tak_viewer");
        assert_eq!(counts["schema"], 1);
        for key in METHODS {
            assert_eq!(counts["items"][0][key], 1);
        }
    }

    #[test]
    fn filters_and_cut_tail() {
        let mut log = String::new();
        for kind in [
            "start",
            "step_start",
            "path",
            "step_end",
            "state",
            "notice",
            "future",
            "stop",
        ] {
            log.push_str(&format!("{}\n", json!({"kind":kind,"extra":3})));
        }
        log.push_str("{\"kind\":\"");
        let rows = report(log.as_bytes(), &[]);
        assert_eq!(rows["cut_line"], 9);
        assert_eq!(rows["items"].as_array().unwrap().len(), 2);
        assert_eq!(rows["items"][1]["extra"], 3);
        assert_eq!(rows["items"][0]["source"]["actor"], "unknown");
        assert_eq!(
            report(log.as_bytes(), &["--all"])["items"]
                .as_array()
                .unwrap()
                .len(),
            8
        );
        assert!(read_log(&b"{\n{}\n"[..], &Options::default(), &mut Vec::new()).is_err());
    }

    #[test]
    fn missing_stop_after_complete_sample_limits_replay() {
        let data = br#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"frame":1}}}
{"seq":2,"elapsed_ms":2,"kind":"path","details":{"what":"step","samples":[{"seq":2,"ms":2,"frame":2},{"seq":3,"ms":8,"frame":3}]}}
"#;
        assert_eq!(report(data, &["--at", "8"])["known"], true);
        assert_eq!(report(data, &["--at", "9"])["known"], false);
    }

    #[test]
    fn count_live_commands_once_including_delayed_changes() {
        let data = br#"{"seq":1,"kind":"agent","source":{"actor":"agent"},"details":{"data":{"command":"edit"}}}
{"seq":2,"kind":"agent","source":{"actor":"agent"},"details":{"data":{"command":"undo"}}}
{"seq":3,"kind":"undo","source":{"actor":"agent","cause":2}}
{"seq":4,"kind":"edit_result","source":{"actor":"agent","cause":1},"details":{"changed":true}}
{"seq":5,"kind":"agent_result","source":{"actor":"agent","cause":null}}
{"seq":6,"kind":"stop"}"#;
        let counts = report(data, &["--counts"]);
        let rows = counts["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["function"], "Edit markers");
        assert_eq!(rows[0]["changed"], 1);
        assert_eq!(rows[1]["function"], "Undo");
        assert!(rows.iter().all(|row| row["agent"] == 1));
    }

    #[test]
    fn separate_requests_changes_and_automatic_actions() {
        let data = br#"{"seq":1,"kind":"edit_request","source":{"actor":"agent"},"details":{"request":{"method":"delete"}}}
{"seq":2,"kind":"marker_delete","source":{"actor":"agent"}}
{"seq":3,"kind":"edit_result","source":{"actor":"agent","cause":1},"details":{"changed":true}}
{"seq":4,"kind":"edit_request","source":{"actor":"agent"},"details":{"request":{"method":"delete"}}}
{"seq":5,"kind":"edit_result","source":{"actor":"agent","cause":4},"details":{"changed":false}}
{"seq":6,"kind":"dirty_pending","source":{"actor":"agent"}}
{"seq":7,"kind":"stop"}"#;
        let counts = report(data, &["--counts"]);
        let items = counts["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["program"], 1);
        assert_eq!(items[1]["agent"], 2);
        assert_eq!(items[1]["changed"], 1);
    }

    #[test]
    fn playback_and_ranges_show_the_control_that_ran() {
        let data = br#"{"kind":"playback_start","text":"Playback started","source":{"actor":"user","by":"keyboard","shortcut":"Space"}}
{"kind":"playback_pause","source":{"actor":"user","by":"keyboard","shortcut":"Right"}}
{"kind":"playback_end","source":{"actor":"user","by":"keyboard","shortcut":"Space"},"details":{"reason":"control","stopper":{"actor":"user","by":"keyboard","shortcut":"Right"}}}
{"kind":"playback_controls","source":{"actor":"user","by":"keyboard","shortcut":"CloseBracket"},"details":{"context":{"frame":42}}}
{"kind":"stop"}"#;
        let mut out = Vec::new();
        read_log(&data[..], &Options::default(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("shortcut Space  Playback started"));
        assert!(text.contains("shortcut Right  Stopped playback"));
        assert!(text.contains("shortcut ]  Set playback range end to frame 42"));
    }

    #[test]
    fn readable_time_and_stroke() {
        let mut out = Vec::new();
        plain(&mut out,&json!({"elapsed_ms":61230,"text":"Fill [key C]","source":{"actor":"user","by":"keyboard","shortcut":"C"}}),"fill").unwrap();
        assert_eq!(out, b"01:01.2  user  shortcut C  Fill\n");
        assert!(parse(&["log".into(), "--out".into()]).is_err());
    }
}
