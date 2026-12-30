use crate::app::*;
use egui_dock::{Node, NodeIndex, TabIndex, Tree};
use serde_json::Value;

fn read<T: serde::de::DeserializeOwned>(v: &Value) -> Option<T> {
    T::deserialize(v).ok()
}

fn step(v: &Value) -> Option<tak_core::signal::Step> {
    use tak_core::signal::Step;
    Some(match v["method"].as_str()? {
        "demean" => Step::Demean,
        "rectify" => Step::Rectify,
        "moving_rms" => Step::MovingRms { window_ms: read(&v["window_ms"])? },
        method => {
            let order = read(&v["order"])?;
            let zero_phase = read(&v["zero_phase"])?;
            match method {
                "low_pass" => Step::LowPass { cutoff_hz: read(&v["cutoff_hz"])?, order, zero_phase },
                "high_pass" => Step::HighPass { cutoff_hz: read(&v["cutoff_hz"])?, order, zero_phase },
                "band_pass" => Step::BandPass { low_hz: read(&v["low_hz"])?, high_hz: read(&v["high_hz"])?, order, zero_phase },
                "band_stop" => Step::BandStop { low_hz: read(&v["low_hz"])?, high_hz: read(&v["high_hz"])?, order, zero_phase },
                _ => return None,
            }
        }
    })
}

fn missing_filter(v: &Value) -> bool {
    v["enabled"] == true && v["steps"].as_array().is_none_or(|a| a.iter().any(|s| step(s).is_none()))
}

fn panels_from(app: &mut TakViewerApp, p: &Value) {
    if let Some((order, orders)) = read(&p["marker_order"]) {
        app.settings.marker_order = order;
        app.settings.marker_orders = orders;
    }
    if let Some(key) = comment_list::SortKey::ALL.into_iter().find(|k| p["comment_sort"] == k.name()) {
        app.comment_sort.key = key;
        app.comment_sort.desc = p["comment_descending"] == true;
    }
    let e = &p["explorer"];
    if let Some(entries) = read::<Vec<(PathBuf, Option<String>)>>(&e["roots"]) {
        // Preserve aliases for editor captions without giving Explorer live roots.
        let names = entries.into_iter().filter_map(|(path,n)| Some((path,n?))).collect();
        if !app.workspace.roots().is_empty() || app.workspace.name_map() != &names {
            app.workspace.restore(Vec::new(), names);
        }
        let collapsed = e["collapsed"] == true;
        if app.explorer.folds().1 != collapsed {
            app.explorer.set_folds(&mut app.workspace, Default::default(), collapsed);
        }
        app.explorer.scope = None;
        app.explorer.editors_collapsed = e["editors_collapsed"] == true;
        app.editor_selection.selected = e["editors"].as_array().into_iter().flatten().filter_map(|r| {
            let (tab_id, slot, file_slot, path) = read(r)?;
            Some(explorer::open_editors::EditorRowId { tab_id, slot, file_slot, path })
        }).collect();
    }
    for (view, row) in app.views.iter().zip(p["filters"].as_array().into_iter().flatten()) {
        let Some(devices) = row.as_object() else { continue };
        let mut filters = view.filters.lock().unwrap_or_else(|e| e.into_inner());
        filters.devices.retain(|id,_| devices.contains_key(&id.to_string()));
        for (id, f) in devices {
            let Ok(id) = id.parse::<usize>() else { continue };
            let device = filters.devices.entry(id).or_default();
            device.settings.enabled = f["enabled"] == true && !missing_filter(f);
            device.settings.show_raw = f["show_raw"] == true;
            device.settings.steps = f["steps"].as_array().into_iter().flatten().filter_map(step).collect();
        }
    }
}

/// Recorded parts of the screen that `restore` cannot set yet.
pub(super) fn missing(state: &serde_json::Value) -> Vec<&'static str> {
    let panels = &state["panels"];
    let on = |name: &str| panels["windows"][name] == true;
    let some = |v: &serde_json::Value| v.as_array().is_some_and(|a| !a.is_empty()) || v.as_object().is_some_and(|o| !o.is_empty());
    let mut out = Vec::new();
    if panels["filters"].as_array().into_iter().flatten().filter_map(|f| f.as_object()).flat_map(|f| f.values()).any(missing_filter) { out.push("device filter"); }
    if state["dock"].as_array().is_some_and(|d| d.len() > 1) { out.push("separate panels"); }
    if ["settings", "controls", "hotkey", "open_by_path", "unsaved", "read_warnings", "popup", "about", "updates",
        "captures_saved", "notice", "error", "scene_marker_menu", "explorer_menu", "capturing"].into_iter().any(on)
        || !panels["windows"]["c3d"].is_null() { out.push("open window or menu"); }
    let e = &panels["explorer"];
    if some(&e["roots"]) || some(&e["hosts"]) || e["root_count"].as_u64() > Some(0)
        || e["host_count"].as_u64() > Some(0) { out.push("folder contents"); }
    let other = |f: &Value| f["path"].is_null() && f["basename"].is_string();
    let views = state["views"].as_array().into_iter().flatten();
    if views.clone().any(|v| other(&v["file"]) || v["overlays"].as_array().into_iter().flatten().any(other)) {
        out.push("the other takes");
    }
    if views.clone().any(|v| v["omitted_cells"] == true) { out.push("graph cells of other takes"); }
    if read::<super::bar::Shown>(&panels["recordings"]).is_some_and(|s| s.has_other_names()) { out.push("other file names"); }
    if state["tabs"].as_array().is_some_and(|t| t.len() > 1) { out.push("inactive tab editors"); }
    out
}

pub(super) fn pictures(timeline: &mut super::Timeline, files: &BTreeMap<String, PathBuf>,
                       changed: &std::collections::HashSet<String>, warning: &mut String) -> edit::watch::Pictures {
    let mut edits = edit::watch::Pictures::new();
    let mut rows = timeline.rows.as_slice();
    if let Some((ms,seq)) = timeline.dropped {
        rows = &rows[..rows.partition_point(|(_,r)| r["seq"].as_u64().is_some_and(|s| s < seq))];
        timeline.first_edit = Some(ms);
    }
    if timeline.first_edit.is_none() {
        if files.keys().any(|name| edit::watch::uncertain_reopen(name, &timeline.rows).is_some()) {
            warning.push_str(" Reopened file. Unsaved marker edits may differ.");
        }
        return edits;
    }
    let mut verified = std::collections::HashSet::new();
    let mut omitted = std::collections::BTreeSet::new();
    let mut reopen = None;
    let mut verified_saves = std::collections::HashSet::new();
    for (name, take) in files {
        if !rows.iter().any(|(_,r)| edit::watch::changes(r)
            .any(|p| p["file"] == name.as_str()) || r["kind"] == "edit_request"
            && r["details"]["context"]["file"] == name.as_str()) { continue; }
        let Ok(before) = tak_core::file_stamp::at(take) else { continue };
        let archived = rows.iter().flat_map(|(_,r)| edit::watch::changes(r))
            .any(|p| p["file"] == name.as_str() && p.get("marker_start").is_some());
        let (images, missing) = if archived {
            if name == "this file" {
                let Ok(present) = tak_core::tak::read_take(take) else { continue };
                let Some((start, absent)) = edit::watch::restore_start(&present, name, rows) else { continue };
                let expected = &timeline.rows[0].1["details"]["marker_digest"];
                if absent.is_empty() && *expected != crate::model::action_replay::take_digest(&start) { continue; }
            }
            let Some(found) = edit::watch::recorded(take, name, rows) else { continue };
            found
        } else {
            if changed.contains(name) { continue; }
            let Some(images) = edit::watch::pictures(take, name, rows) else { continue };
            (images, Vec::new())
        };
        if Some(before) != tak_core::file_stamp::at(take).ok() { continue; }
        verified.insert(name.as_str());
        if archived && missing.is_empty() && images.len() > 1 &&
            rows.iter().filter(|(_,r)| r["kind"] == "edit_result" && r["details"]["changed"] == true)
                .all(|(_,r)|r["details"]["marker_sha256"].is_string()) {
            verified_saves.insert(name.as_str());
        }
        omitted.extend(missing);
        if images.len() > 1 { edits.insert(take.clone(), images); }
    }
    if !timeline.cut && !changed.is_empty() && changed.iter().all(|name| verified.contains(name.as_str())) {
        warning.clear();
    }
    if !omitted.is_empty() {
        warning.push_str(&format!(" Markers not shown: {}", omitted.into_iter().collect::<Vec<_>>().join(", ")));
    }
    let proven = |file: &Value| file.as_str().is_some_and(|path| verified.contains(path));
    let failed: std::collections::BTreeSet<_> = rows.iter().flat_map(|(_,r)| edit::watch::changes(r))
        .filter(|part| !proven(&part["file"])).filter_map(|part| part["file"].as_str())
        .map(|name| Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or(name)).collect();
    if !failed.is_empty() {
        warning.push_str(&format!(" Unverified marker edits: {}", failed.into_iter().collect::<Vec<_>>().join(", ")));
    }
    let unchanged: std::collections::HashSet<_> = rows.iter().filter(|(_,r)| r["kind"] == "edit_result"
        && (r["details"]["accepted"] == false || r["details"]["changed"] == false))
        .filter_map(|(_,r)| r["source"]["cause"].as_u64()).collect();
    let mut missing = std::collections::BTreeSet::new();
    for (ms,r) in rows {
        if r["kind"] == "edit_request" && !r["seq"].as_u64().is_some_and(|s| unchanged.contains(&s))
            && !proven(&r["details"]["context"]["file"])
            || edit::watch::changes(r).any(|part| !proven(&part["file"])) {
            missing.insert(*ms);
        }
    }
    if let Some((ms,_)) = timeline.dropped {
        missing.insert(ms);
        warning.push_str(" Missing recording rows. Marker edits not shown from the first gap.");
    }
    timeline.first_edit = missing.first().copied();
    for name in files.keys() {
        if let Some(ms) = edit::watch::reopen_after_edits(name, rows, verified_saves.contains(name.as_str())) {
            reopen = Some(reopen.map_or(ms, |t: u64| t.min(ms)));
        }
    }
    if let Some(ms) = reopen {
        warning.push_str(" Reopened file. Unsaved marker edits may differ.");
        timeline.first_edit = Some(timeline.first_edit.map_or(ms, |t| t.min(ms)));
    }
    for cue in &mut timeline.cues {
        if timeline.dropped.is_none_or(|(ms,_)| cue.ms < ms) && !missing.contains(&cue.ms) {
            cue.text = cue.text.replace(" · Edit not shown", "");
        }
    }
    edits
}

fn tree_from(tree: &mut Tree<Pane>, at: NodeIndex, nodes: &[Value], i: usize) -> Option<()> {
    let node = nodes.get(i)?;
    if let Some(leaf) = node.get("Leaf") {
        let mut panes: Vec<Pane> = read(&leaf["tabs"])?;
        panes.retain(|p| !matches!(p, Pane::View(k) if *k as usize >= MAX_VIEWS));
        if panes.is_empty() { return None; }
        if let Node::Leaf { tabs, active, .. } = &mut tree[at] {
            *active = TabIndex(read::<usize>(&leaf["active"]).unwrap_or(0).min(panes.len()-1));
            *tabs = panes;
        }
        return Some(());
    }
    let [a,b] = if let Some(f) = read::<f32>(&node["Horizontal"]) {
        tree.split_right(at, f.clamp(0.001,0.999), vec![Pane::Empty])
    } else {
        let f: f32 = read(&node["Vertical"])?;
        tree.split_below(at, f.clamp(0.001,0.999), vec![Pane::Empty])
    };
    tree_from(tree, a, nodes, 2*i+1)?;
    tree_from(tree, b, nodes, 2*i+2)
}

pub(super) fn apply(ctx: &egui::Context, app: &mut TakViewerApp, state: &Value, previous: &mut Value,
                    edits: &edit::watch::Pictures, ms: u64) {
    let show = |data: &mut std::sync::Arc<tak_core::view_data::ViewData>| {
        let Some(images) = edits.get(&data.take.path) else { return };
        let i = images.partition_point(|(t,_)| *t <= ms);
        let image = &images[i.saturating_sub(1)].1;
        if !std::sync::Arc::ptr_eq(data, image) {
            drop_later(Some(std::mem::replace(data, image.clone())));
        }
    };
    for v in &mut app.views {
        if let Some(data) = &mut v.data { show(data); }
        for overlay in v.overlays.iter_mut().flatten() { show(&mut overlay.data); }
    }
    let active = read::<usize>(&state["active_view"]).unwrap_or(1).saturating_sub(1);
    if active < MAX_VIEWS { app.active = active; }
    if *previous != state["dock"] {
        let mut dock = DockState::new(vec![Pane::Empty]);
        if let Some(nodes) = state["dock"][0]["nodes"].as_array() {
            if tree_from(dock.main_surface_mut(), NodeIndex::root(), nodes, 0).is_some() {
                app.dock = dock;
            }
        }
        *previous = state["dock"].clone();
    }
    if let Some(tabs) = state["tabs"].as_array().filter(|t| !t.is_empty()) {
        let model = &mut app.layout_tabs;
        while model.tabs().len() < tabs.len() { model.add(None); }
        while model.tabs().len() > tabs.len() {
            let id = model.tabs().last().unwrap().id;
            model.take_tab(id);
        }
        for (t, row) in model.tabs_mut().iter_mut().zip(tabs) {
            if let Some(name) = row[1].as_str() { name.clone_into(&mut t.name); }
            if let Some(id) = row[0].as_u64() { t.id = id; }
        }
        if let Some(id) = state["layout_tab"].as_u64() { model.activate(id); }
    }
    let panels = &state["panels"];
    panels_from(app, panels);
    // Recordings made before this was kept show neither item, as the bar looked then.
    app.action_log.recordings.replay = Some(read(&panels["recordings"]).unwrap_or_default());
    let list = read(&panels["anatomy_scroll"]).unwrap_or_default();
    if let Some([a, b, c, d, e, f, g]) = read::<[f32; 7]>(&panels["scroll"]) {
        crate::model::action_source::Scroll::replay(ctx, [a, b, c, d, e, f, g, list]);
    }
    use crate::ui::labeling::LabelingMode;
    use tak_core::edit::fill::FillMethod;
    app.labeling_mode = if panels["quick_label"] == true { LabelingMode::QuickLabel } else { LabelingMode::Select };
    app.labeling_reorder = panels["reorder"] == true;
    for (ui, tools) in app.marker_ui.iter_mut().zip(panels["tools"].as_array().into_iter().flatten()) {
        let label = &mut ui.labeling;
        label.backward = tools["backward"] == true;
        label.forward = tools["forward"] == true;
        label.fragment = tools["fragment"] == true;
        label.asset_filter = read(&tools["asset"]);
        label.unlabeled_sort = read(&tools["unlabeled_sort"]);
        label.definition_order = tools["definition_order"] == true;
        if let Some(v) = read(&tools["column_sort"]) { label.coverage_sort = v; }
        if let Some(v) = read(&tools["spike_limit"]) { label.spike_limit = v; }
        if let Some(v) = read(&tools["gap_limit"]) { label.gap_limit = v; }
        if let Some(n) = tools["max_gap"].as_u64() { ui.tools.max_gap = n.to_string(); }
        if let Some(n) = tools["max_frequency"].as_f64() { ui.tools.max_frequency = n.to_string(); }
        ui.tools.interpolation = match tools["method"].as_str() {
            Some("constant") => FillMethod::Constant, Some("linear") => FillMethod::Linear,
            Some("cubic") => FillMethod::Cubic, _ => FillMethod::PatternBased,
        };
    }
    let s = &mut app.settings;
    s.labeling_link = panels["link_to_3d"] == true;
    if let Some(v) = read(&panels["increment"]) { s.labeling_increment = v; }
    if let Some(split) = read(&state["label_split"]) { s.label_split = split; }
    macro_rules! setting {
        ($($field:ident),*) => { $(if let Some(v) = read(&panels[stringify!($field)]) { s.$field = v; })* };
    }
    setting!(scene);
    let display = &mut s.scene.anatomy_display;
    // Seeking back to a pending Auto frame must hide the bars again.
    use crate::anatomy::panel::JOINT_SCALES;
    if !JOINT_SCALES.contains(&display.joint_scale) || panels["scene"].is_null() {
        display.joint_scale = 800;
    }
    display.replay_step = (display.joint_scale == 0).then(||
        read::<u16>(&panels["joint_auto_step"]).filter(|n| JOINT_SCALES.contains(n)).unwrap_or(0));
    if let Some(ids) = read::<Vec<usize>>(&panels["anatomy_hidden"]) {
        if ids.len() != display.hidden.len() || ids.iter().any(|i| !display.hidden.contains(i)) {
            display.hidden = std::sync::Arc::new(ids.into_iter().collect());
        }
    }
    display.stretch = panels["anatomy_stretch"] == true;
    let picks = read(&panels["anatomy_picks"]).map(anatomy::Picks::Parts)
        .or_else(|| read(&panels["anatomy_pick"]).map(|(row, side)| anatomy::Picks::Row(row, side)))
        .unwrap_or(anatomy::Picks::Parts(Vec::new()));
    app.anatomy.recorded = Some(anatomy::Recorded { picks, list: read(&panels["anatomy_list"]) });
    setting!(graph_float, graph_opacity, com_auto_dir);
    // Not in older recordings.
    let ticked = read::<Vec<Vec<usize>>>(&panels["combined_plates"]).unwrap_or_default();
    s.combined_plates = app.views.iter().zip(ticked).filter_map(|(view, devices)| Some((view.data.as_ref()?, devices)))
        .flat_map(|(data, devices)| devices.into_iter().filter_map(|di| Some(data.devices.get(di)?.title.clone())).collect::<Vec<_>>()).collect();
    // The player owns a separate read-only app. Rebuild on seeks too, including empty and legacy states.
    s.channel_names = read(&panels["channel_names"]).unwrap_or_default();
    s.emg_bindings = Default::default();
    if s.scene.anatomy_display.emg_colors {
        if let Some(data) = &app.views[app.active].data {
            for device in read::<Vec<crate::model::activity::RecordedDevice>>(&panels["emg_map"][app.active]).unwrap_or_default() {
                device.restore(data, &mut s.emg_bindings, &mut s.channel_names);
            }
        }
    }
    for key in ["graph_boxes", "plate_boxes", "plate_channels"] {
        if panels[key].as_array().is_some_and(|rows| rows.len() == MAX_VIEWS) {
            match key {
                "graph_boxes" => setting!(graph_boxes),
                "plate_boxes" => setting!(plate_boxes),
                _ => setting!(plate_channels),
            }
        }
    }
    for (v, row) in app.views.iter_mut().zip(state["views"].as_array().into_iter().flatten()) {
        let Some(data) = &v.data else { continue };
        let c = &row["camera"];
        v.fit_pending = false;
        v.watch_aspect = read::<[f32;4]>(&c["rect"]).and_then(|[x,y,r,b]| {
            (r > x && b > y).then_some((r-x)/(b-y))
        });
        let cam = &mut v.cam;
        if let Some([x,y,z]) = read::<[f32;3]>(&c["center"]).or_else(|| read(&c["pivot"])) {
            cam.pivot = tak_core::geom::v3(x,y,z);
        }
        cam.follow = false;
        if let Some(p) = c["preset"].as_str().and_then(crate::model::camera::Preset::parse) { cam.preset = p; }
        cam.yaw = read(&c["yaw"]).unwrap_or(cam.yaw);
        cam.pitch = read(&c["pitch"]).unwrap_or(cam.pitch);
        cam.distance = read(&c["distance"]).unwrap_or(cam.distance);
        cam.fov_y = read(&c["fov_y"]).unwrap_or(cam.fov_y);
        v.pb.pause();
        if let Some([a,b]) = read::<[i64;2]>(&row["working_range"]) { v.pb.set_working_range(a,b,0.); }
        if let Some(f) = row["frame"].as_i64() { v.pb.frame = v.pb.clamp(f); }
        v.pb.looping = row["looping"] == true;
        v.pb.set_reverse(row["reverse"] == true, 0.);
        if let Some(speed) = read(&row["speed"]) { v.pb.speed = speed; }
        v.range = read(&row["range"]);
        let valid = |i: &usize| *i < data.markers.len();
        v.primary = read(&row["primary"]).filter(valid);
        v.selected = read(&row["selected"]).unwrap_or_default();
        v.selected.retain(valid);
        v.selection_order = read(&row["order"]).unwrap_or_default();
        v.selection_order.retain(valid);
        v.picked = read(&row["comment"]);
        if let Some(ids) = read::<Vec<u64>>(&row["comments"]) { v.comment_selection.all(&ids); }
        v.graph_view.lock = read(&row["lock"]);
        v.armed_label = read::<([u8;16],i32)>(&row["armed"]).map(|(parent,slot)| tak_core::edit::LabelKey {parent,slot});
        v.plate = read(&row["plate"]);
        graph::restore_extent(ctx, graph::tracks::graph_id(v.file_id), read(&row["graph_time"][0]));
        if let Some(plate) = v.plate {
            graph::restore_extent(ctx, egui::Id::new(("plate_graph",v.file_id,plate)), read(&row["graph_time"][3]));
        }
        v.tracks.watch_scroll = read(&row["graph_scroll"]);
        if let Some(shown) = read(&row["shown"]) { v.shown = shown; }
        v.graph.layout = read(&row["graph"]);
        v.graph.enlarged = read(&row["enlarged"]);
        v.graph.list_open = row["list_open"] == true;
        v.graph.list_scroll = read(&row["list_scroll"]).unwrap_or_default();
        v.graph.expanded = read(&row["expanded"]).unwrap_or_default();
        if let Some(groups) = read(&row["closed_groups"]) { v.graph.closed_groups = groups; }
        v.labels.collapsed = read(&row["group_folds"]).unwrap_or_default();
        if let Some([asset, track]) = read::<[Option<[u8;16]>;2]>(&row["linked"]) {
            v.labels.linked_pick.asset = asset;
            v.labels.linked_pick.track = track;
        }
        for (i, scales) in row["graph_value"].as_array().into_iter().flatten().enumerate() {
            if let Some(zoom) = v.graph.zoom_mut(i) {
                if let Some(values) = read(scales) { zoom.restore(values); }
            }
        }
    }
}
