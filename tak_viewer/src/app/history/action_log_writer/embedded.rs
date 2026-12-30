//! Only the background writer sees the journal or the unfiltered screen snapshot.
use super::*;
use tak_core::takm::actions::Recording;

const LENGTH: &str = "녹화가 길어져 멈췄어요. 이어서 녹화하려면 다시 눌러 주세요.";
const SPACE: &str = "파일의 녹화 공간이 꽉 차서 멈췄어요. 다른 파일에 녹화해 주세요.";

pub(super) struct Journal<'a> {
    recording: Recording,
    owner: String,
    state: &'a WriteState,
    ctx: &'a egui::Context,
    part: u64,
    elapsed: u64,
    requests: std::collections::HashSet<u64>,
    owner_slots: Vec<Option<bool>>,
    names: Names,
    limit: usize,
    written: usize,
    lines: u64,
    next_seq: u64,
    committed: (u64, u64),
}

impl<'a> Journal<'a> {
    pub(super) fn open(path: &Path, state: &'a WriteState, ctx: &'a egui::Context) -> Result<Self, String> {
        if tak_core::takm::in_input(path) { return Err("원본 폴더에는 녹화할 수 없어요.".into()); }
        if path.metadata().is_ok_and(|m| m.permissions().readonly()) {
            return Err("읽기 전용 파일에는 녹화할 수 없어요.".into());
        }
        if std::fs::File::open(path).and_then(|f| tak_core::file_stamp::link_count(&f)).is_ok_and(|n| n > 1) {
            return Err("같은 파일이 여러 이름으로 연결돼 있어 녹화할 수 없어요.".into());
        }
        let recording = Recording::open(path).map_err(|e| recording_reason(path, &e.to_string()))?;
        state.id.set(recording.id().to_owned()).ok();
        state.resolved.set(recording.path().to_owned()).ok();
        Ok(Self { recording, owner: path.to_string_lossy().into_owned(), state, ctx, part: 0, elapsed: 0,
            requests: Default::default(), owner_slots: Vec::new(), names: Names::default(),
            limit: tak_core::takm::actions::TOTAL, written: 0, lines: 0, next_seq: 1, committed: (0,1) })
    }

    pub(super) fn save(&mut self, raw: &[u8], ms: u64, end: bool) -> Result<(), String> {
        #[cfg(test)]
        if let n @ 1.. = self.state.test_limit.load(Ordering::Acquire) { self.limit = n.min(self.limit); }
        let mut part = Vec::new();
        for line in raw.split_inclusive(|b| *b == b'\n') {
            let mut row: Value = serde_json::from_slice(line).map_err(|_| INCOMPLETE)?;
            if self.recording.path() != Path::new(&self.owner) {
                normalize_owner(&mut row, &self.owner, self.recording.path());
            }
            let mut hash = None;
            if row["kind"] == "edit_request" && row["details"]["context"]["file"] == self.owner {
                if let Some(seq) = row["seq"].as_u64() { self.requests.insert(seq); }
            } else if row["kind"] == "edit_result" && row["source"]["cause"].as_u64()
                .is_some_and(|id| self.requests.remove(&id)) {
                hash = row["details"]["marker_sha256"].as_str()
                    .filter(|s| s.len()==64 && s.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_owned);
            }
            screen_privacy(&mut row, &self.owner, &mut self.owner_slots);
            self.names.project(&mut row, &self.owner);
            if let Some(hash) = hash { row["details"]["marker_sha256"] = hash.into(); }
            let last = row["details"]["samples"].as_array().into_iter().flatten()
                .filter_map(|s|s.get(0)?.as_u64()).max().or_else(|| row["seq"].as_u64());
            let next_seq = self.next_seq.max(last.unwrap_or(self.next_seq).saturating_add(1));
            let pieces = crate::model::action_replay::markers::split_row(row).into_iter().map(|piece| {
                let mut bytes = serde_json::to_vec(&piece).map_err(|_| INCOMPLETE)?;
                bytes.push(b'\n');
                Ok::<_, String>(bytes)
            }).collect::<Result<Vec<_>, _>>()?;
            let size = pieces.iter().map(Vec::len).sum::<usize>();
            if !part.is_empty() && (pieces.len() > 1 || part.len() + size > 80 * 1024 || self.written + part.len() + size + 512 > self.limit) {
                self.write(&part, ms, false)?;
                part.clear();
            }
            if self.written + part.len() + size + 512 > self.limit {
                return self.end_at_limit(ms, LENGTH);
            }
            if pieces.len() > 1 {
                self.elapsed = self.elapsed.max(ms);
                if let Err(e) = self.recording.append_split(self.elapsed, &pieces) {
                    if e.to_string() == tak_core::takm::actions::FULL { return self.end_at_limit(ms, SPACE); }
                    return Err(recording_reason(self.recording.path(), &e.to_string()));
                }
                self.part += pieces.len() as u64;
                self.written += size;
            } else { part.extend_from_slice(&pieces[0]); }
            self.next_seq = next_seq;
            self.lines += 1;
            if part.is_empty() { self.committed = (self.lines, self.next_seq); }
        }
        if end || !part.is_empty() { self.write(&part, ms, end)?; }
        Ok(())
    }

    fn end_at_limit(&mut self, ms: u64, why: &'static str) -> Result<(), String> {
        if self.part == 0 { return Err(why.into()); }
        let mut stop = Vec::new();
        let (_, offset) = capture::local_clock();
        write_line(&mut stop, Line {
            stamp: Stamp { seq: self.committed.1, elapsed_ms: ms.into(), time: SystemTime::now() },
            source: ActionSource::program(), kind: "stop", text: "Stopped recording".into(),
            details: Details::Ready(json!({"line_count":self.committed.0+1,"dropped":0})),
        }, offset.unwrap_or(0)).map_err(|e|io_reason(&e))?;
        self.recording.finish_limit(ms, &stop).map_err(|_| why.to_owned())?;
        self.state.limit.set(why).ok();
        Err(why.into())
    }

    fn write(&mut self, bytes: &[u8], ms: u64, end: bool) -> Result<(), String> {
        self.elapsed = self.elapsed.max(ms);
        let mut result = if end { self.recording.finish(self.part, self.elapsed, bytes) }
            else { self.recording.append(self.part, self.elapsed, bytes) };
        let mut stopped = None;
        while let Err(e) = result {
            if e.to_string() == tak_core::takm::actions::FULL {
                return self.end_at_limit(ms, SPACE);
            }
            let reason = recording_reason(self.recording.path(), &e.to_string());
            if self.recording.failure().is_none() || self.state.timed_out.load(Ordering::Acquire)
                || (self.state.stop.get().is_some()
                    && stopped.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(5)) {
                return Err(reason);
            }
            *self.state.trouble.lock().unwrap() = Some(format!("{reason} 다시 시도 중이에요."));
            self.ctx.request_repaint();
            thread::sleep(Duration::from_millis(500));
            result = self.recording.retry();
        }
        if self.state.trouble.lock().unwrap().take().is_some() { self.ctx.request_repaint(); }
        if let (Some(stamp),Some((path,before,after))) = (self.state.stamp.get(),self.recording.last_append()) {
            if let Ok(mut guard) = stamp.lock() {
                if let Some((source,size,time)) = guard.as_mut() {
                    if source.as_path()==path && (*size,*time)==before { (*size,*time)=after; }
                }
            }
        }
        self.committed = (self.lines, self.next_seq);
        self.written += bytes.len();
        self.part += 1;
        Ok(())
    }
}

// One mapping per recording. Keep path identity until the normal projection removes paths.
#[derive(Default)]
struct Names(Vec<(String, String)>);

impl Names {
    fn project(&mut self, row: &mut Value, owner: &str) {
        self.references(&mut row["details"], "", owner);
        project(row, owner);
        if !self.0.is_empty() { self.titles(row); }
    }

    fn references(&mut self, value: &mut Value, key: &str, owner: &str) {
        match value {
            Value::Object(map) => for (k,v) in map { self.references(v, k, owner); },
            Value::Array(a) => for v in a { self.references(v, key, owner); },
            Value::String(s) if s != owner &&
                matches!(key, "path"|"file"|"files"|"open_files"|"overlays"|"overlay_targets"|"static"|"target"|"chosen_static"|"basename") &&
                (s.contains(['/', '\\']) || ["tak","takm","c3d"].iter().any(|ext|
                    s.rsplit_once('.').is_some_and(|(_,e)| e.eq_ignore_ascii_case(ext)))) => {
                let path = s.strip_prefix(r"\\?\").unwrap_or(s).to_owned();
                let name = path.rsplit(['/', '\\', ':']).next().unwrap_or_default();
                let n = self.0.iter().position(|(p,b)| p == &path || (name == path && b == name))
                    .unwrap_or_else(|| { self.0.push((path.clone(),name.into())); self.0.len()-1 });
                *s = format!("other file {}", n+1);
            }
            _ => (),
        }
    }

    fn titles(&self, value: &mut Value) {
        match value {
            Value::Object(map) => for (key,v) in map {
                if matches!(key.as_str(), "text"|"item"|"title"|"name"|"basename"|"file") || v.is_object() || v.is_array() {
                    self.titles(v);
                }
            },
            Value::Array(a) => for v in a { self.titles(v); },
            Value::String(s) => for (i, (path,name)) in self.0.iter().enumerate() {
                if !name.is_empty() && s.contains(name) {
                    let label = format!("other file {}", i+1);
                    *s = s.replace(path, &label).replace(name, &label);
                }
            },
            _ => (),
        }
    }
}

fn recording_reason(path: &Path, message: &str) -> String {
    if let Err(error) = std::fs::File::open(path) {
        return io_reason(&error).into();
    }
    // TakError retains only the display string. Match the host's own localized IO messages.
    for code in [2, 3, 5, 13, 28, 30, 39, 112] {
        let error = io::Error::from_raw_os_error(code);
        if message == error.to_string() { return io_reason(&error).into(); }
    }
    io_reason(&io::Error::other("")).into()
}

fn normalize_owner(value: &mut Value, owner: &str, resolved: &Path) {
    match value {
        Value::String(s) if same_take(Path::new(owner), Some(resolved), Path::new(s.as_str())) => *s = owner.into(),
        Value::Array(items) => for v in items { normalize_owner(v, owner, resolved); },
        Value::Object(map) => for v in map.values_mut() { normalize_owner(v, owner, resolved); },
        _ => (),
    }
}

// File identity is present in full screens but absent from most graph deltas.
// Track it across flushes. Keep the grid and all cells without file-specific names.
fn anonymous_grid(grid: &mut Value) -> bool {
    let mut removed = false;
    for cell in grid.get_mut("cells").and_then(Value::as_array_mut).into_iter().flatten() {
        if ["Marker","Channel","ChannelIndex","Plate"].iter().any(|k| cell.get(*k).is_some()) || cell["Cop"]["device"].is_string() {
            *cell = Value::Null;
            removed = true;
        }
    }
    removed
}

fn screen_privacy(row: &mut Value, owner: &str, slots: &mut Vec<Option<bool>>) {
    if !matches!(row["kind"].as_str(), Some("start" | "state" | "screen")) { return; }
    let d = &mut row["details"];
    let state = if d.get("state").is_some() { &mut d["state"] } else { &mut *d };
    let inspect = |view: &mut Value, own: &mut Option<bool>| {
        if let Some(file) = view.get("file") { *own = file["path"].as_str().map(|p|p == owner); }
        if *own == Some(false) {
            for field in ["selected", "order", "primary"] {
                if let Some(v) = view.get_mut(field) {
                    if let Some(indices) = v.as_array_mut() { indices.clear(); } else { *v = Value::Null; }
                }
            }
        }
        if let Some(grid) = view.get_mut("graph") {
            let missing = *own != Some(true) && anonymous_grid(grid);
            if missing || (*own == Some(false) && view.get("file").is_none()) { view["omitted_cells"] = missing.into(); }
        }
    };
    match state.get_mut("views") {
        Some(Value::Array(views)) => {
            slots.clear();
            slots.resize(views.len(), None);
            for (v,own) in views.iter_mut().zip(slots.iter_mut()) { inspect(v,own); }
        }
        Some(Value::Object(views)) => for (slot,v) in views {
            let mut unknown = None;
            inspect(v, slot.parse::<usize>().ok().and_then(|i|slots.get_mut(i)).unwrap_or(&mut unknown));
        },
        _ => (),
    }
    for tab in state.get_mut("hidden_views").and_then(Value::as_array_mut).into_iter().flatten() {
        for view in tab.get_mut("views").and_then(Value::as_array_mut).into_iter().flatten() {
            inspect(view, &mut None);
        }
    }
    // A panel delta can arrive without views. Use the owner slots of the last full screen.
    if let Some(maps) = state.pointer_mut("/panels/emg_map").and_then(Value::as_array_mut) {
        for (slot, map) in maps.iter_mut().enumerate() {
            if slots.get(slot) != Some(&Some(true)) { *map = json!([]); }
        }
    }
    // Saved presets are shared by all takes. View-specific layouts above are
    // authoritative for drawing, including the owner's marker and device names.
    for grid in state.pointer_mut("/panels/graph_layouts").and_then(Value::as_array_mut).into_iter().flatten() {
        anonymous_grid(grid);
    }
    let active = state["active_view"].as_u64().and_then(|i|i.checked_sub(1));
    if active.and_then(|i|slots.get(i as usize)) == Some(&Some(false)) {
        if let Some(selection) = d.get_mut("selection") { count_only(selection); }
    }
}

fn count_only(pick: &mut Value) {
    if let Some(names) = pick.get_mut("markers").and_then(Value::as_array_mut) {
        let count = names.len();
        *pick = json!({"markers":vec![Value::Null;count]});
    }
}

// Program actions with a reviewed title source. Dynamic menu and notice payloads
// are handled separately below. New producers must also enter the parity session.
const ACTIONS: &[&str] = &[
    "label_assign", "unlabel", "marker_delete", "fill", "smooth", "marker_edit",
    "active_view", "agent", "agent_result", "anatomy_expand", "anatomy_pick",
    "anatomy_search", "c3d_cancel", "c3d_folder", "c3d_name", "c3d_names",
    "c3d_new_folder", "c3d_option", "c3d_search", "c3d_sort", "camera",
    "camera_end", "camera_start", "capture", "capture_open_folder", "capture_request",
    "comment_add", "comment_delete", "comment_edit", "comment_edit_cancel", "comment_edit_start",
    "comment_reload", "comment_retry_ids", "comment_sort", "comment_types", "comment_types_failed",
    "comment_types_refused", "comment_types_reload", "comment_types_request", "comment_types_saved", "comment_update",
    "comments", "convert", "convert_batch", "convert_batch_result", "convert_request",
    "convert_result", "copy_credit", "copy_path", "device_filter", "dirty_continue",
    "dirty_pending", "edit", "edit_request", "edit_result", "editor_batch",
    "editor_batch_request", "editor_selection", "escape", "explorer_file",
    "explorer_menu", "export_c3d", "export_c3d_done", "file_clipboard", "file_close",
    "file_open", "file_replace", "file_request", "file_result", "fit_request",
    "fit_view", "folder_find", "folder_found", "folder_scope", "frame",
    "graph_auto_dir", "graph_cells", "graph_combine", "graph_filter", "graph_fold", "graph_follow",
    "graph_joint", "graph_lock", "graph_opacity", "graph_scroll", "graph_scroll_end",
    "graph_scroll_start", "graph_time", "graph_time_end", "graph_time_start", "graph_value",
    "graph_value_end", "graph_value_start", "hotkey_back", "hotkey_edit", "hotkey_record",
    "hotkey_search", "hotkey_settings", "hotkey_sort", "label_divider", "label_reorder",
    "load_request", "load_result", "marker_discard", "marker_fold", "marker_sort",
    "menu", "notice", "open_cancelled", "open_path_dialog", "overlay",
    "overlay_request", "overlay_result", "overlay_visibility", "panel_layout", "path",
    "path_submit", "plate", "playback", "playback_controls", "playback_end",
    "playback_pause", "playback_start", "playback_stop", "playback_wrap", "pointer",
    "progress", "progress_batch", "progress_batch_complete", "progress_complete", "progress_failed",
    "progress_read", "progress_read_result", "progress_request", "range", "range_end",
    "range_start", "recordings", "redo", "reopen", "save", "save_complete",
    "save_failed", "scene_marker_menu", "screen", "scrub", "scrub_end",
    "scrub_start", "search", "selection", "speed", "ssh",
    "ssh_host_fold", "ssh_menu", "ssh_open", "ssh_read", "ssh_read_result",
    "ssh_save", "ssh_save_result", "start", "startup_view", "state",
    "static_auto", "static_pick", "step", "step_end", "step_start", "stop",
    "tab_lifecycle", "tab_move", "tab_rename", "tab_rename_start", "tab_switch",
    "tool_setting", "ui_zoom", "undo", "update", "view_options", "view_tag_pick",
    "view_transfer", "warnings", "window_close", "window_exit", "window_geometry",
    "working_range", "working_range_end", "working_range_start", "workspace_folders", "workspace_refresh",
    "workspace_rename", "workspace_selection",
];

// Exceptions to row equality. File references retain only the local lookup token
// or recording-local number. Free-form diagnostics can include paths and login information.
#[cfg(test)]
const PRIVATE: &[(&[&str], &str)] = &[
    (&["folder", "root", "roots", "scope", "editors", "moves", "row", "done"], "folder or editor paths"),
    (&["host", "hosts", "alias"], "SSH host"),
    (&["query", "search"], "search text"),
    (&["destination", "outputs", "name"], "export or custom name"),
    (&["path", "file", "files", "target", "static", "chosen_static", "overlay_targets"], "file location"),
    (&["messages", "error", "notice", "outcome", "reason"], "free text in diagnostics"),
    (&["channel_names", "comment_types", "types", "meaning", "text", "layout_name", "tabs"], "typed outside this take"),
    (&["before", "after"], "folder selections, custom tab names or Comment type definitions"),
    (&["marker_sha256", "marker_start", "request", "uid"], "other take's marker data"),
    (&["markers", "indices", "primary", "order", "selected", "cells"], "other take's selections and graph bindings"),
];

fn file_label(title: &str, tagged: bool) -> String {
    let (body, tag) = title.rfind(" [").filter(|_| tagged).map_or((title,""), |at| title.split_at(at));
    for (prefix, replacement) in [("New folder ", "[hidden]"), ("Removed folder ", "[hidden]"),
        ("Renamed ", "[hidden] to [hidden]")] {
        if let Some((control,_)) = body.split_once(prefix) {
            return format!("{control}{prefix}{replacement}{tag}");
        }
    }
    title.to_owned()
}

fn edit_prompt(s: &str) -> bool {
    matches!(s, "마커 줄을 선택해 주세요." | "마커를 선택해 주세요." | "프레임 범위를 선택해 주세요."
        | "편집할 수 있는 마커 줄이 없어요." | "파일의 프레임 속도를 확인할 수 없어요."
        | "프레임 속도를 확인하려면 파일을 먼저 열어 주세요." | "Max. Gap Size에 1 이상의 정수를 써 주세요."
        | "Pattern Based에서는 Fill Everything을 쓸 수 없어요."
        | "Max. Freq는 0보다 크고 프레임 속도의 절반보다 작아야 해요.")
}

fn project(row: &mut Value, owner: &str) {
    let kind = row["kind"].as_str().unwrap_or_default().to_owned();
    let data = &row["details"]["data"];
    let recent = data["menu"].as_str().is_some_and(|s| s.contains("Recent"));
    let title = row["text"].as_str().unwrap_or_default();
    let safe = match kind.as_str() {
        "explorer_file" => Some(file_label(title, true)),
        "notice" if data["channel"] == "ssh" => data["host"].as_str()
            .and_then(|host| title.strip_prefix(host)).map(|s| format!("[hidden]{s}")),
        "notice" if data["notice"].as_str().is_some_and(edit_prompt) => Some(title.to_owned()),
        "notice" if data.get("notice").is_some() => Some(title.replacen(
            data["notice"].as_str().unwrap_or(title), "[hidden]", 1)),
        "menu" if recent => data["item"].as_str().and_then(|item| title.strip_prefix(item))
            .map(|s| format!("[hidden]{s}")),
        _ if ACTIONS.contains(&kind.as_str()) && !title.contains(owner)
            && !title.contains('\\') && !title.starts_with('/') => Some(title.to_owned()),
        _ => None,
    };
    row["text"] = safe.unwrap_or_else(|| kind.replace('_', " ")).into();
    if recent { row["details"]["data"]["item"] = Value::Null; }
    let details = &mut row["details"];
    if kind == "marker_discard" {
        let data = &details["data"];
        *details = if data["file"] == owner {
            let saved = data["saved"].as_str().filter(|s|s.len()==64 && s.bytes().all(|b|b.is_ascii_hexdigit()));
            json!({"data":{"file":"this file","saved":saved}})
        } else { json!({}) };
        return;
    }
    if kind == "path" { return; } // generated from PathSample's static field names and numbers
    let digest = details.get_mut("marker_digest").filter(|_| kind == "start").map(Value::take);
    // Edit refusals come from the marker tools and document checks. Do not apply
    // this rule to load, export or connection errors, which can quote a path.
    let refusal = (kind == "edit_result").then(|| details["reason"].as_str()
        .filter(|s| edit_prompt(s) || (!s.contains(['/', '\\', '@', ':', '\n']) && !s.contains(owner)
            && !s.contains(".tak") && !s.contains(".c3d"))).map(str::to_owned)).flatten();
    // Marker commands have a typed payload. Keep only the edit settings consumed
    // by the player, never general command arguments or destination names.
    let request = if kind == "edit_request" {
        let own = details["context"]["file"] == owner;
        if !own {
            if let Some(pick) = details.pointer_mut("/data/selection") { count_only(pick); }
        }
        details.get_mut("request").map(Value::take).filter(|_| own)
    } else { None };
    let mut keep = Vec::new();
    let mut settings = Vec::new();
    let mut private_pick = false;
    if let Some(parts) = details.pointer_mut("/data/parts").and_then(Value::as_array_mut) {
        for (i,p) in parts.iter_mut().enumerate() {
            if p["kind"] == "explorer_file" {
                if let Some(Value::String(s)) = p.get_mut("text") { *s = file_label(s, false); }
            }
            let setting = matches!(p["kind"].as_str(), Some("tool_setting" | "comment_sort"));
            let selection = p["kind"] == "selection" || (kind == "selection" && p.get("kind").is_none());
            let data = &mut p["data"];
            let d = if data.get("data").is_some() { &mut data["data"] } else { data };
            if d["file"] != owner {
                for side in ["before","after"] {
                    if let Some(delta) = d.get_mut("change").and_then(|c|c.get_mut(side)) {
                        if selection { count_only(delta); }
                        if let Some(grid) = delta.get_mut("layout") { anonymous_grid(grid); }
                    }
                }
                if selection {
                    p["text"] = json!("Selection");
                    private_pick |= kind == "selection";
                    continue;
                }
            }
            for side in ["before","after"] {
                if let Some(layouts) = d.get_mut(side).and_then(|v|v.get_mut("graph_layouts")).and_then(Value::as_array_mut) {
                    for grid in layouts { anonymous_grid(grid); }
                }
            }
            if setting {
                let delta = if d.get("change").is_some() { &mut d["change"] } else { d };
                for key in ["before", "after"] {
                    if let Some(s) = delta[key].as_str() {
                        // Numeric text controls can contain unfinished typing.
                        if !s.contains(['/', '\\']) && (!s.contains('"') ||
                            s.split('"').nth(1).is_some_and(|n| n.parse::<f64>().is_ok())) {
                            settings.push((i,key,s.to_owned()));
                        }
                    }
                }
                continue;
            }
            if d["file"] != owner {
                if d.get("marker_start").is_some() { d["change"] = Value::Null; }
                continue;
            }
            if let Some(start) = d.get_mut("marker_start") {
                if let Ok(entry) = serde_json::from_value::<crate::model::action_replay::markers::Entry>(start.take()) {
                    let ids = d["change"]["changes"].as_array().into_iter().flatten()
                        .map(|c| c["uid"].as_str().filter(|s|s.len()==32 && s.bytes().all(|b|b.is_ascii_hexdigit())).map(str::to_owned))
                        .collect::<Vec<_>>();
                    keep.push((i,entry,ids));
                }
            }
        }
    }
    filter(details, "", owner);
    if let Some(reason) = refusal { details["reason"] = reason.into(); }
    for (i,key,s) in settings {
        let data = &mut details["data"]["parts"][i]["data"];
        let d = if data.get("data").is_some() { &mut data["data"] } else { data };
        let delta = if d.get("change").is_some() { &mut d["change"] } else { d };
        delta[key] = s.into();
    }
    for (i,entry,ids) in keep {
        let data = &mut details["data"]["parts"][i]["data"];
        let d = if data.get("data").is_some() { &mut data["data"] } else { data };
        d["marker_start"] = json!(entry);
        for (j,id) in ids.into_iter().enumerate() { d["change"]["changes"][j]["uid"] = json!(id); }
    }
    if let Some(mut request) = request {
        let scope = request.get_mut("scope").map(Value::take);
        let name = request.pointer_mut("/settings/name").map(Value::take);
        let set = request.pointer_mut("/settings/new_set").map(Value::take);
        filter(&mut request, "", owner);
        if request.is_object() {
            if let Some(scope) = scope { request["scope"] = scope; }
            if matches!(request["method"].as_str(), Some("rename" | "add_additional")) {
                if let Some(name) = name { request["settings"]["name"] = name; }
            }
            if request["method"] == "add_additional" {
                if let Some(Value::String(set)) = set { request["settings"]["new_set"] = set.into(); }
            }
        }
        details["request"] = request;
    }
    if let Some(hash) = digest { details["marker_digest"] = hash; }
    if private_pick { row["text"] = json!("Selection"); }
}

fn typed<T: serde::de::DeserializeOwned + serde::Serialize>(v: &mut Value) {
    if serde_json::from_value::<T>(v.clone()).ok().and_then(|t| serde_json::to_value(t).ok()).as_ref() != Some(v) {
        *v = Value::Null;
    }
}

fn filter(value: &mut Value, key: &str, owner: &str) {
    use crate::{model::graph_cells::Layout, ui::dock};
    if value.is_null() { return; }
    match key {
        "graph" | "layout" => {
            typed::<Layout>(value);
            // Saved preset names come from a text box. Cells carry the actual bindings.
            if let Some(name) = value.get_mut("name") { *name = json!(""); }
            return;
        }
        "graph_layouts" => {
            typed::<Vec<Layout>>(value);
            for layout in value.as_array_mut().into_iter().flatten() { layout["name"] = json!(""); }
            return;
        }
        "scene" => return typed::<crate::ui::scene::SceneOptions>(value),
        // Numbers and switches only, no name.
        "recordings" if value.is_object() => return typed::<crate::app::history::watch::bar::Shown>(value),
        "anatomy_list" => return typed::<crate::anatomy::panel::Listed>(value),
        "emg_map" => return typed::<Vec<Vec<crate::model::activity::RecordedDevice>>>(value),
        "hidden" => return typed::<dock::Hidden>(value),
        "places" => return typed::<dock::Places>(value),
        "marker_order" if value.as_array().is_some_and(|a| a.iter().all(Value::is_string)) => return,
        "marker_order" => return typed::<(Vec<String>, std::collections::BTreeMap<String,Vec<String>>)>(value),
        "marker_orders" => return typed::<std::collections::BTreeMap<String,Vec<String>>>(value),
        "c3d" | "options" => return typed::<tak_core::c3d::Options>(value),
        _ => (),
    }
    match value {
        Value::Object(_) if key == "change" && value.get("changes").is_some() => {
            let changes = value["changes"].as_array().map(|changes| changes.iter().map(|c|
                json!({"before":c["before"].as_str(),"after":c["after"].as_str()})).collect::<Vec<_>>());
            if let Some(changes) = changes {
                *value = json!({"samples":value["samples"].as_u64(), "skipped":value["skipped"].as_u64(),
                    "frames":value["frames"].as_array().map(|a| a.iter().map(Value::as_i64).collect::<Vec<_>>()),
                    "changes":changes});
            } else { *value = Value::Null; }
        }
        Value::Object(map) if matches!(key, "file" | "overlays") => {
            if let Some(Value::String(path)) = map.get_mut("path") {
                if path != owner {
                    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
                    let name = name.rsplit(':').next().unwrap_or_default().to_owned();
                    map.insert("basename".into(), Value::String(name));
                }
            }
            map.retain(|k,_| matches!(k.as_str(), "file_id" | "path" | "basename" | "progress" | "unsaved" |
                "loading" | "size" | "modified" | "target" | "preview" | "analog_pending"));
            for field in ["path","target"] {
                if let Some(path) = map.get_mut(field) { filter(path, "path", owner); }
            }
        }
        Value::Object(map) => {
            map.retain(|k,_| safe_key(k));
            if key == "explorer" {
                map.retain(|k,_| matches!(k.as_str(), "root_count" | "host_count" | "roots" | "hosts" |
                    "collapsed" | "editors_collapsed" | "ssh_collapsed" | "editors"));
                for field in ["roots", "hosts"] {
                    if let Some(rows) = map.get_mut(field).and_then(Value::as_array_mut) {
                        rows.fill(if field == "roots" { json!(["",null]) } else { Value::Null });
                    }
                }
                if let Some(rows) = map.get_mut("editors").and_then(Value::as_array_mut) {
                    for row in rows {
                        if let Some(path) = row.get_mut(3) { filter(path, "path", owner); }
                    }
                }
                return;
            }
            if key == "parts" && map.get("kind").is_some_and(|v| v == "comment_types" || v == "tab_rename"
                || v == "editor_selection" || v == "workspace_selection") {
                for field in ["before", "after"] {
                    if let Some(v) = map.get_mut("data").and_then(|d| d.get_mut(field)) { *v = Value::Null; }
                }
            }
            if key != "parts" { map.remove("text"); }
            for (k,v) in map { filter(v, k, owner); }
        }
        Value::Array(values) if key == "tabs" && values.first().is_some_and(Value::is_u64) => {
            if let Some(name) = values.get_mut(1) {
                if !name.as_str().and_then(|s|s.strip_prefix("tab")).is_some_and(|n| n.parse::<u64>().is_ok()) {
                    *name = json!("[hidden]");
                }
            }
            if let Some(layout) = values.get_mut(2) { typed::<Option<dock::EditorLayout>>(layout); }
        }
        Value::Array(values) => for v in values { filter(v, key, owner); },
        Value::String(s) if matches!(key,"path"|"file"|"files"|"overlays"|"overlay_targets"|"static"|"target") && s == owner => *s = "this file".into(),
        Value::String(s) if key == "file" => *s = s.rsplit(['/', '\\', ':']).next().unwrap_or_default().to_owned(),
        Value::String(s) if key == "tabs" && serde_json::from_value::<dock::Pane>(json!(s)).is_ok() => (),
        Value::String(s) if key == "nodes" && s == "Empty" => (),
        Value::String(s) if key == "notice" && edit_prompt(s) => (),
        Value::String(s) if key == "target" && s == "selection" => (),
        Value::String(s) if matches!(key, "steps" | "option" | "keys" | "key" | "actor" | "by" | "via" | "shortcut" | "control" |
            "menu" | "item" | "action" | "channel" | "window" | "field" | "comment_sort" | "comment_edit" |
            "increment" | "labeling_increment" | "anatomy_joint" | "marker" | "markers" | "primary" | "text" | "command" | "setting" |
            "column" | "panel" | "type" | "stage" | "device" | "side" | "group" | "folded" | "opened")
            && !s.contains(['/', '\\']) && !s.contains(owner) => (),
        Value::String(s) if key == "reason" && matches!(s.as_str(), "end" | "recording" | "control" | "edit" | "file" | "unknown"
            | "서버의 원본이 바뀌었어요." | "서버에 압축 패키지가 없어요." | "접근 권한이 없어요." | "서버에서 경로를 찾지 못했어요."
            | "서버 응답이 늦어 연결을 마쳤어요." | "서버에 연결할 수 없어요." | "서버에서 작업을 마치지 못했어요.") => (),
        Value::String(s) if matches!(key, "preset" | "method" | "status" | "kind" | "what" | "axis" | "mode" | "version")
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) => (),
        Value::String(_) => *value = Value::Null,
        _ => (),
    }
}

fn safe_key(k: &str) -> bool {
    matches!(k,
        "open" | "option" | "picked" | "surface" | "node" | "position" | "labeling_increment" | "labeling_link" |
        "open_files" | "overlay" | "graph" | "graph_layouts" | "layout" | "filters" | "omitted_cells" |
        "scene" | "joint_auto_step" | "emg_map" | "anatomy_stretch" | "anatomy_hidden" | "anatomy_pick" | "anatomy_picks" | "anatomy_list" | "anatomy_scroll" | "anatomy_joint" | "marker_order" |
        "marker_orders" | "hidden" | "places" | "enlarged" | "tag_pick" | "total" |
        "preview" | "analog_pending" | "size" | "modified" | "secs_since_epoch" | "nanos_since_epoch" |
        "overlay_targets" | "comment_sort" | "chosen_static" | "explorer" | "root_count" | "host_count" |
        "collapsed" | "editors_collapsed" | "ssh_collapsed" | "hosts" | "roots" | "editors" |
        "menu" | "c3d" | "options" | "pos" | "enabled" | "show_raw" |
        "steps" | "window_ms" | "zero_phase" | "low_hz" | "high_hz" | "keys" |
        "key" | "reason" | "stopper" | "actor" | "by" | "via" |
        "shortcut" | "cause" | "wraps" | "control" | "command" | "item" |
        "channel" | "action" | "count" | "failed" | "device" | "focused" |
        "extent" | "split" | "folder_count" | "stage" | "beside" | "stopped" |
        "unread" | "missing" | "recordings" | "pick" | "group" | "devices" |
        "row" | "side" | "dry_run" | "field" | "column" | "opacity" |
        "redo" | "tab" | "tab_id" | "setting" | "clear_range" | "opened" |
        "down" | "folded" | "record" | "precedence" | "cleared" | "text" |
        "pictures" | "batch" | "name_count" | "expanded_count" | "workspace_folded" | "editors_folded" |
        "samples" | "skipped" | "changes" | "frames" | "id" | "cut" |
        "type" | "cleared_range" | "panel" | "place" | "shape" | "close_after" |
        "saved" | "x" | "y" | "file_slot" | "graph_start" | "input" |
        "held" | "fields" |
        "ok" | "pause_requested" | "no_gap" | "tools" | "quick_label" | "link_to_3d" |
        "reorder" | "comment_descending" | "comment_edit" | "type_strip" | "held_comment" |
        "fragment" | "spike_limit" | "gap_limit" | "asset" | "max_frequency" | "column_sort" |
        "unlabeled_sort" | "definition_order" | "parts" | "change" | "settings" | "target" | "source" | "slot" | "parent" |
        "armed_label" | "max_gap" | "max_spike_mm" | "display_mm_per_unit" | "current_frame" |
        "backward" | "forward" | "increment" | "increment_order" | "keep_armed" | "up" | "upper" |
        "cutoff_hz" | "sample_rate_hz" | "order" | "rate" | "plate" | "armed" | "linked" | "anchors" |
        "looping" | "list_open" | "closed_groups" | "expanded" | "group_folds" | "boxes" | "lock" |
        "dock" | "nodes" | "Horizontal" | "Vertical" | "Leaf" | "View" | "tabs" | "label_split" |
        "strip" | "minimized" | "maximized" | "outer" | "inner" | "pixels_per_point" |
        "open_by_path" | "updates" | "read_warnings" | "captures_saved" | "notice" | "error" |
        "scene_marker_menu" | "explorer_menu" | "popup" | "capturing" | "graph_float" | "graph_opacity" |
        "graph_boxes" | "plate_boxes" | "plate_channels" | "com_auto_dir" | "combined_plates" | "state" | "format" | "version" | "active_view" | "active" | "layout_tab" | "frame" |
        "camera" | "selection" | "indices" | "comment" | "comments" | "views" | "hidden_views" |
        "file" | "path" | "file_id" | "progress" | "unsaved" | "loading" | "shown" | "overlays" |
        "cursor" | "range" | "working_range" | "playing" | "reverse" | "speed" | "preset" | "follow" |
        "pivot" | "center" | "yaw" | "pitch" | "distance" | "fov_y" | "scale" | "rect" |
        "graph_rect" | "plate_rect" | "graph_time" | "graph_value" | "graph_scroll" | "list_scroll" |
        "tracks" | "channels" | "floating_marker" | "floating_plate" | "cells" | "cell" | "scales" |
        "panels" | "windows" | "controls" | "hotkey" | "about" | "scroll" | "window" |
        "width" | "height" | "zoom" | "full" | "delta" | "line_count" | "dropped" | "gesture" |
        "view" | "what" | "before" | "after" | "checked" | "context" | "data" | "request" |
        "status" | "accepted" | "changed" | "kind" | "method" | "axis" | "mode" | "start" | "end" |
        "from" | "to" | "value" | "index" | "marker" | "markers" | "primary" | "selected" | "visible")
        || k.parse::<usize>().is_ok()
}

#[test]
fn action_producers_have_inventory_rows() {
    // Inspect literal producer arguments, including calls split across lines and
    // source arguments with nested widget_source(...) calls. Motion names and
    // history variants are selected before the emit call.
    fn visit(dir: &Path, missing: &mut std::collections::BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("tests") && !path.ends_with("proof") { visit(&path, missing); }
                continue;
            }
            if !path.extension().is_some_and(|e| e == "rs") || path.ends_with("embedded.rs")
                || path.ends_with("widget_routes.rs") || path.ends_with("recovery.rs") { continue; }
            let src = std::fs::read_to_string(&path).unwrap();
            let src = src.split("mod tests {").next().unwrap();
            for (call,index) in [(".log_action(",0),(".log_action_from(",1),(".log_deferred_action(",1),
                (".action_request(",0),("ui_action_from(",2),("ui_action(",1),(".action_log.emit(",1),
                (".action_log.result(",1),("writer.emit_deferred(",1),("writer.request_deferred(",1),
                ("action_log::ui_action(",2), ("pair(",0)] {
                if call == "pair(" && !path.ends_with("records.rs") { continue; }
                for body in src.split(call).skip(1) {
                    let mut depth = 0;
                    let mut args = body.split(|c| match c {
                        '(' | '[' | '{' => { depth += 1; false }
                        ')' | ']' | '}' => { depth -= 1; depth < 0 }
                        ',' => depth == 0,
                        _ => false,
                    });
                    let Some(arg) = args.nth(index) else { continue };
                    let Some(k) = arg.trim().strip_prefix('"').and_then(|s|s.strip_suffix('"')) else { continue };
                    if matches!(k,"off"|"human"|"stall") || k.starts_with("test_") { continue; }
                    if !ACTIONS.contains(&k) { missing.insert(format!("kind {k}")); }
                    let call = body.split(';').next().unwrap();
                    let mut fields = call.split('"').skip(1);
                    while let (Some(field),Some(rest)) = (fields.next(),fields.next()) {
                        if rest.trim_start().starts_with(':') && !safe_key(field)
                            && !PRIVATE.iter().any(|(keys,_)|keys.contains(&field)) {
                            missing.insert(format!("{k}.{field}"));
                        }
                    }
                }
            }
        }
    }
    let mut missing = std::collections::BTreeSet::new();
    let motion = include_str!("../action_log.rs").split("fn kinds(self)").nth(1).unwrap()
        .split("\n}").next().unwrap();
    for name in motion.split('"').skip(1).step_by(2) {
        if !ACTIONS.contains(&name) { missing.insert(format!("motion {name}")); }
    }
    visit(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut missing);
    assert!(missing.is_empty(), "unreviewed action fields or kinds {missing:?}");
}

#[test]
fn action_writer_inventory() {
    use std::io::Read;
    let temp = tak_core::test_support::TempDir::new("action_inventory");
    let path = temp.join("owner.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak_for_label_walk(), "synthetic.tak", "").unwrap();
    let mut writer = Writer::test_start_with_snapshot(temp.join("legacy"), ||
        json!({"state":{"views":[{"frame":0}],"panels":{"windows":{"controls":true}}}}));
    for &kind in ACTIONS {
        let details = match kind {
            "start" | "stop" => continue,
            "marker_discard" => json!({"data":{"file":path,"saved":"a".repeat(64)}}),
            "path" => {
                writer.sample(ActionSource::program(), PathSample { gesture:1, view:1, what:"step",
                    fields:&["frame"], values:[1.;16], changed:1 });
                continue;
            }
            "playback_end" => json!({"reason":"control","stopper":ActionSource::shortcut("Space")}),
            "edit_request" => json!({"context":{"file":path},"request":{"method":"smooth","scope":{"markers":["A".repeat(150_000)]},"settings":{"order":2}}}),
            "menu" => json!({"data":{"menu":"View","item":"Float Graph"}}),
            "update" => json!({"data":{"version":"0.132.0"}}),
            "edit_result" => json!({"status":"refused","reason":"마커 줄을 선택해 주세요.","accepted":false}),
            "device_filter" => json!({"data":{"after":{"enabled":true,"steps":"[Demean, Rectify]"}}}),
            "state" | "screen" => json!({"state":{"views":[{"frame":9,"order":[1,0]}]}}),
            _ => json!({"context":{"view":1,"frame":2},"keys":[],"data":{"checked":true}}),
        };
        assert!(writer.emit(ActionSource::program(),kind,format!("Recorded {kind}"),details).is_some());
    }
    let ResultMessage::Saved(log) = writer.finish(Instant::now()+CLOSE_WAIT) else { panic!("legacy log"); };
    let old = std::fs::read_to_string(&log).unwrap();
    embed_test_session(&path, old.as_bytes());
    let mut new = String::new();
    crate::storage::recordings::input(&path,None).unwrap().read_to_string(&mut new).unwrap();
    let expected = old.replace(&json!(path).to_string(), "\"this file\"");
    assert_eq!(expected.lines().count(), ACTIONS.len());
    assert!(new.matches("marker_part").count() >= 3);
    let mut join = crate::model::action_replay::markers::Join::default();
    let logical: Vec<_> = new.lines().filter_map(|s| join.push(serde_json::from_str(s).unwrap())).collect();
    assert!(!join.incomplete());
    assert_eq!(logical.len(), ACTIONS.len());
    for (a,b) in expected.lines().zip(logical) {
        assert_eq!(serde_json::from_str::<Value>(a).unwrap(),b);
    }
    for flags in ["","--all","--counts","--at 0","--json","--all --json","--counts --json","--at 0 --json"] {
        let render = |file: &Path| {
            let mut args = vec![file.display().to_string()];
            args.extend(flags.split_whitespace().map(str::to_owned));
            let mut out = Vec::new();
            assert_eq!(crate::command::read_actions::run_to(&args, &mut out), 0);
            String::from_utf8(out).unwrap().replace(&json!(path).to_string(), "\"this file\"")
        };
        assert_eq!(render(&log),render(&path),"{flags}");
    }
}

#[test]
fn recording_discard_privacy() {
    let owner = "/private/owner.takm";
    let checksum = "a".repeat(64);
    for file in [owner,"/private/other.takm"] {
        let mut row=json!({"kind":"marker_discard","text":file,"details":{
            "data":{"file":file,"saved":checksum,"comment":owner},"path":owner}});
        project(&mut row,owner);
        assert!(!row.to_string().contains("private"));
        if file==owner {
            assert_eq!(row["details"],json!({"data":{"file":"this file","saved":checksum}}));
        } else { assert_eq!(row["details"],json!({})); }
    }
}

#[test]
fn joint_scale_survives_embedded_recording_and_pending_delta() {
    let mut scene = crate::ui::scene::SceneOptions::default();
    scene.anatomy_display.joint_scale = 0;
    for step in [Some(400), None] {
        let mut row = json!({"kind":"screen","details":{"state":{"panels":{"scene":scene,"joint_auto_step":step}}}});
        project(&mut row, "owner");
        let panels = &row["details"]["state"]["panels"];
        assert_eq!(panels["scene"]["anatomy_display"]["joint_scale"], 0);
        assert_eq!(panels.get("joint_auto_step"), Some(&json!(step)));
    }
}

#[test]
fn last3_recorded_channels_only_belong_to_the_recording_file() {
    let mut slots = Vec::new();
    let views = json!([{"file":{"path":"owner"}},{"file":{"path":"other"}}]);
    let device = json!({"signature":{"name":"Box","channels":[
        {"name":"Input","kind":"Analog","dim":1,"slots":1,"rate_millihz":1000000}]},
        "rows":[[{"channel":0,"structure_id":"soleus_r"},"SOL"]]});
    let mut private = device.clone();
    private["rows"][0][1] = json!("other alias");
    for kind in ["start", "screen"] {
        let mut row = json!({"kind":kind,"details":{"state":{"panels":{"emg_map":[[device],[private]]}}}});
        if kind == "start" { row["details"]["state"]["views"] = views.clone(); }
        screen_privacy(&mut row, "owner", &mut slots);
        project(&mut row, "owner");
        assert_eq!(row["details"]["state"]["panels"]["emg_map"], json!([[device],[]]));
    }
}

#[test]
fn flow_private_graph_deltas_and_picks() {
    let mut slots = vec![];
    let mut start = json!({"kind":"start","details":{"state":{"active_view":2,"views":[
        {"file":{"path":"owner"}},{"file":{"path":"other"}}]},
        "selection":{"primary":"secret","markers":["secret"],"indices":[42]}}});
    screen_privacy(&mut start,"owner",&mut slots);
    assert_eq!(start["details"]["selection"],json!({"markers":[null]}));
    let grid = json!({"rows":1,"cols":4,"name":"","cells":[
        {"Marker":{"name":"secret","group":"g","axes":1}},{"ChannelIndex":{"device":"sensor","index":0}},
        {"Cop":{"device":"plate","view":"Time"}},{"Cop":{"device":null,"view":"Floor"}}]});
    let mut delta = json!({"kind":"state","details":{"state":{"views":{"0":{"graph":grid},"1":{"graph":grid}}}}});
    screen_privacy(&mut delta,"owner",&mut slots);
    let views = &delta["details"]["state"]["views"];
    assert_eq!(views["0"]["graph"],grid);
    assert_eq!(views["1"]["graph"]["cells"],json!([null,null,null,{"Cop":{"device":null,"view":"Floor"}}]));
    assert_eq!(views["1"]["omitted_cells"],true);
    let mut pick = json!({"kind":"selection","text":"Selection: secret","details":{"data":{"parts":[
        {"kind":"selection","text":"Selection: secret","data":{"file":"other","change":{
            "before":{"markers":["secret"],"indices":[99]},"after":{"markers":["secret","secret2"],"indices":[99,100]}}}}]}}});
    project(&mut pick,"owner");
    assert!(!pick.to_string().contains("secret"));
    assert_eq!(pick["details"]["data"]["parts"][0]["data"]["change"]["after"],json!({"markers":[null,null]}));
}

#[test]
fn additional_name_belongs_only_to_its_recording() {
    for owner in ["take", "other"] {
        let mut row = json!({"kind":"edit_request","details":{"context":{"file":"take"},
            "request":{"method":"add_additional","settings":{"name":"새점","new_set":"새세트"}}}});
        project(&mut row, owner);
        assert_eq!(row.to_string().contains("새점"), owner == "take");
        assert_eq!(row.to_string().contains("새세트"), owner == "take");
    }
}

#[test]
fn action_private_payloads() {
    let mut graph = crate::model::graph_cells::Layout::default();
    graph.name = "private_preset".into();
    let mut row = json!({"kind":"state","text":"Screen state","details":{
        "state":{"panels":{"graph_layouts":[graph]},"views":[{"graph":graph}]}}});
    project(&mut row,"owner.takm");
    assert!(!row.to_string().contains("private_preset"));
    assert_eq!(row["details"]["state"]["views"][0]["graph"]["cells"], json!(graph.cells));
    for (kind, title, data) in [
        ("notice", "private_host · Save · failed", json!({"channel":"ssh","host":"private_host","action":"Save"})),
        ("menu", "private_recent", json!({"menu":"File → Recent Files","item":"private_recent"})),
        ("search", "Committed file search", json!({"query":"private_query","folder":"private_folder"})),
        ("explorer_file", "Renamed private_old to private_new", json!({"parts":[{"kind":"explorer_file",
            "text":"Renamed private_old to private_new","data":{"moves":[["private_old","private_new"]]}}]})),
        ("export_c3d", "Export to C3D", json!({"outputs":["private_destination"],"files":["private_file"]})),
        ("comment_edit", "Edited Comment", json!({"parts":[{"kind":"comment_edit","text":"Edited Comment",
            "data":{"change":{"before":{"text":"private_body"},"after":{"text":"private_update"}}}}]})),
    ] {
        let mut row = json!({"kind":kind,"text":format!("{title} [mouse]"),"details":{"data":data}});
        project(&mut row,"owner.takm");
        assert!(!row.to_string().contains("private_"), "{row}");
        assert!(row["text"].as_str().unwrap().ends_with(" [mouse]"));
    }
}

#[test]
fn action_alias_inventory() {
    let mut names = Names::default();
    for &kind in ACTIONS {
        let mut row = json!({"kind":kind, "text":"Open PLANTED.takm",
            "details":{"context":{"file":"/secret/PLANTED.takm"},
            "state":{"views":[{"file":{"path":"/secret/PLANTED.takm"},
                "overlays":[{"path":"/second/PRIVATE.c3d"}]}]},
            "data":{"parts":[{"kind":"explorer_file","text":"Opened PRIVATE.c3d","data":{}}]}}});
        names.project(&mut row,"owner.takm");
        let raw = row.to_string();
        assert!(!raw.contains("PLANTED") && !raw.contains("PRIVATE"), "{kind} {raw}");
    }
    assert_eq!(names.0.len(),2);
}

#[test]
fn action_private_windows() {
    let owner = r"C:\Users\user\private_folder\owner.takm";
    let mut row = json!({"kind":"start","text":owner,"details":{
        "state":{"views":[{"file":{"path":owner,"file_id":42,"target":owner}},
            {"file":{"path":"/home/user/other.takm","file_id":43}}],
            "panels":{"windows":{"settings":true,"controls":true,"hotkey":true,"open_by_path":true,
                "about":true,"updates":true,"read_warnings":true,"captures_saved":true,"unsaved":true,
                "notice":true,"error":true,"scene_marker_menu":true,"explorer_menu":true,"popup":true,
                "c3d":{"destination":owner},"messages":{"error":owner}},
                "explorer":{"roots":[owner],"hosts":["private_host"],"scope":owner},
                "chosen_static":[owner],"channel_names":{"private_user":"private_search"}},
            "tabs":[[1,"private_user",null]]},
        "search":"private_search","unknown":{"private_user":owner},"open_files":[owner]
    }});
    Names::default().project(&mut row, owner);
    for list in ["roots","hosts"] {
        assert_eq!(row["details"]["state"]["panels"]["explorer"][list].as_array().unwrap().len(),1);
    }
    let serialized = row.to_string();
    for secret in ["private_", "C:", "Users", "/home", "owner.takm"] {
        assert!(!serialized.contains(secret), "{serialized}");
    }
    assert!(!serialized.contains("other.takm") && serialized.contains("other file 1") && serialized.contains("this file"));
}
