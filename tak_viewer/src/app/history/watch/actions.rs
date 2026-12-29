//! Build on the reader thread. Never substitute a generic body for a missing marker.
use super::*;
use crate::model::{action_studio::{Action, Who, Point}, camera::{Camera, Preset}};
use serde_json::Value;
use tak_core::view_data::ViewData;

fn logged(src: &Value) -> Option<Point> {
    if let Ok([x,y,r,b]) = serde_json::from_value::<[f64;4]>(src["rect"].clone()) {
        return Some([(x+r)/2.,(y+b)/2.]);
    }
    serde_json::from_value(src["pos"].clone()).ok()
}

pub(super) fn record_switch(row:&Value) -> bool {
    row["kind"]=="menu" && title(row)==action_log_writer::LABEL
}

fn title(row:&Value) -> &str {
    row["text"].as_str().unwrap_or("Action").split(" [").next().unwrap_or("Action")
}

fn change(d:&Value) -> Option<&Value> {
    d["data"]["parts"].as_array()?.iter().find_map(|p| {
        let data=&p["data"];
        data.get("data").unwrap_or(data).get("change")
    })
}

fn camera(d:&Value) -> &'static str {
    let (a,b)=(&d["before"],&d["after"]);
    if a["yaw"]!=b["yaw"] || a["pitch"]!=b["pitch"] { return "Turned the view"; }
    if let Some((x,y))=a["distance"].as_f64().zip(b["distance"].as_f64()) {
        if y<x { return "Zoomed in"; }
        if y>x { return "Zoomed out"; }
    }
    "Moved the view"
}

fn caption(kind:&str,row:&Value) -> String {
    let d=&row["details"];
    let text=title(row);
    match kind {
        "selection" => {
            let a = change(d).map(|c| &c["after"]).unwrap_or(&Value::Null);
            let Some(names)=a["markers"].as_array() else {
                return if d["context"]["file"] == "this file" || text == "selection" {
                    "Picked a marker".into()
                } else { text.into() };
            };
            match names.len() {
                0 if !a["comment"].is_null() || a["comments"].as_array().is_some_and(|v|!v.is_empty()) => "Picked a Comment".into(),
                0 => "Cleared the selection".into(),
                1 if !names[0].is_string() => "Picked a marker".into(),
                n if names.iter().any(|s| !s.is_string()) => format!("Picked {n} markers"),
                1..=4 => format!("Picked {}",names.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
                n => format!("Picked {n} markers"),
            }
        }
        "camera_start" if text.contains("orbit") => "Turned the view".into(),
        "camera_start" if text.contains("zoom") => "Zoomed the view".into(),
        "camera_start" => "Moved the view".into(),
        "camera" => camera(change(d).unwrap_or(d)).into(),
        "playback_start" => "Play".into(),
        "playback_pause" => "Pause".into(),
        "graph_opacity" if text=="Graph Background" => "Changed the graph background".into(),
        "scrub_start" => "Moved through frames".into(),
        "step_start" => "Stepped through frames".into(),
        "range_start" => "Changed the frame range".into(),
        "working_range_start" => "Changed the working range".into(),
        "graph_time_start" => "Moved along the graph".into(),
        "graph_value_start" => "Zoomed the graph".into(),
        "graph_scroll_start" => "Scrolled the graph tracks".into(),
        "frame" => text.replacen("Go to frame","Went to frame",1),
        "undo" => "Undo".into(),
        "redo" => "Redo".into(),
        "agent" => match d["data"]["command"].as_str() {
            Some("undo")=>"Undo", Some("redo")=>"Redo", Some("edit")=>"Edit markers",
            Some("save_as")=>"Save as", Some("save")=>"Save", Some("open")=>"Open a take",
            Some("next")=>"Next take", Some("previous")=>"Previous take", Some("close")=>"Close the take",
            Some("exit")=>"Exit", Some("set")=>"Change a setting", Some("view")=>"Change the view", _=>text,
        }.into(),
        _ => match text {
            "Fill gaps" => "Fill the gap", "Assign label" => "Assign a label",
            "Remove Marker" => "Remove the marker", "Edit Markerset" => "Edit the marker set",
            "Unlabel" => "Remove the label", "Smooth" => "Smooth the track", _=>text,
        }.into(),
    }
}

fn project(d:&Value, state:&Value, data:&ViewData) -> Option<Point> {
    let k = d["context"]["view"].as_u64().or_else(||state["active_view"].as_u64())?.checked_sub(1)? as usize;
    let v = &state["views"][k];
    let c = &v["camera"];
    let [l,t,r,b]:[f32;4] = serde_json::from_value(c["rect"].clone()).ok()?;
    let rect = egui::Rect::from_min_max(egui::pos2(l,t),egui::pos2(r,b));
    let [x,y,z]:[f32;3] = serde_json::from_value(c.get("center").filter(|p|p.is_array()).unwrap_or(&c["pivot"]).clone()).ok()?;
    let cam = Camera { pivot:tak_core::geom::v3(x,y,z), yaw:c["yaw"].as_f64()? as f32,
        pitch:c["pitch"].as_f64()? as f32, distance:c["distance"].as_f64()? as f32,
        fov_y:c["fov_y"].as_f64()? as f32, preset:Preset::parse(c["preset"].as_str()?)?, follow:false };
    let view = cam.view(rect);
    let frame = d["context"]["frame"].as_i64().or_else(||v["frame"].as_i64())?;
    let after = d["data"]["parts"].as_array()?.iter().find_map(|p|
        p["data"]["data"]["change"].get("after").filter(|a| a["markers"].is_array()))?;
    let names = after["markers"].as_array()?;
    let mut sum = egui::Vec2::ZERO;
    for (i,name) in names.iter().enumerate() {
        let name = name.as_str()?;
        let marker = after["indices"][i].as_u64().and_then(|n|data.markers.get(n as usize))
            .filter(|m|m.name==name).or_else(||data.markers.iter().find(|m|m.name==name))?;
        let (p,_) = view.project(marker.position(frame)?)?;
        if !rect.contains(p) { return None; }
        sum += p.to_vec2();
    }
    if names.is_empty() { return None; }
    let p = sum / names.len() as f32;
    Some([p.x as f64,p.y as f64])
}

pub(super) fn build(film:&mut Timeline, files:&BTreeMap<String,PathBuf>, edits:&edit::watch::Pictures) -> Studio {
    let mut size = [1200.,760.];
    let mut actions:Vec<Action> = vec![];
    let mut active = BTreeMap::new();
    let mut spans = Vec::new();
    let mut playing = BTreeMap::new();
    let mut targets = BTreeMap::new();
    let mut scenes = BTreeMap::new();
    let mut cache = BTreeMap::new();
    let mut replay = crate::model::action_replay::Replay::default();
    let mut cursor=0;
    for index in 0..film.rows.len() {
        film.apply_through(&mut cursor,&mut replay,film.rows[index].1["seq"].as_u64().unwrap_or_default());
        let (ms,row) = &film.rows[index];
        let state = &replay.state;
        if let Some([w,h]) = state["inner"][2].as_f64().zip(state["inner"][3].as_f64()).map(|(w,h)|[w,h]) {
            if w>0. && h>0. && actions.is_empty() { size=[w,h]; }
        }
        let src = &row["source"];
        let d = &row["details"];
        let kind = row["kind"].as_str().unwrap_or("");
        let stamp = *ms as f64;
        let gesture = d["gesture"].as_u64().unwrap_or(0);
        // Playing time is no idle time, whoever started it.
        match kind {
            "playback_start" => { playing.insert(gesture,stamp); }
            "playback_end" => if let Some(from)=playing.remove(&gesture) { spans.push((from,stamp)); },
            _ => {}
        }
        if let Some(base) = kind.strip_suffix("_end") {
            if let Some(i) = active.remove(&(base.to_owned(),gesture)) {
                let a:&mut Action = &mut actions[i];
                // The key press of a playback is over at once.
                if base!="playback" { a.length = stamp-a.start; }
                if base=="camera" { a.caption=camera(d).into(); }
            }
            continue;
        }
        if record_switch(row) || matches!(kind,"state"|"path"|"notice"|"start"|"stop"|"playback_wrap") ||
            kind.ends_with("_result") || src["actor"]=="program" { continue; }
        let keys = src["shortcut"].as_str().unwrap_or(if src["by"]=="keyboard" && src["actor"]=="user" {"Keyboard"} else {""});
        let who = if src["actor"]=="agent" {Who::Agent} else if !keys.is_empty() {Who::Shortcut}
            else if src["by"]=="mouse" {Who::Mouse} else {Who::Other};
        let mut target = logged(src);
        let label = caption(kind,row);
        if kind=="selection" {
            let k = d["context"]["view"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
            if let Some(path) = state["views"][k]["file"]["path"].as_str().and_then(|n|files.get(n)) {
                let images = edits.get(path).map(Vec::as_slice).unwrap_or_default();
                let j = images.partition_point(|(t,_)|t<=ms);
                let data = if j>0 { Some(images[j-1].1.as_ref()) } else {
                    cache.entry(path).or_insert_with(||tak_core::tak::read_take(path).ok().map(ViewData::build)).as_ref()
                };
                if let Some(data) = data {
                    if target.is_none() { target = project(d,state,data); }
                }
                if let Some([x,y])=target { targets.insert(*ms,egui::pos2(x as f32,y as f32)); }
            }
        }
        if let Some(p)=&mut target {
            for (i,n) in [2,3].into_iter().map(|k|state["inner"][k].as_f64()).enumerate() {
                if let Some(n)=n.filter(|n|*n>0.) { p[i]*=size[i]/n; }
            }
        }
        if kind=="camera_start" {
            let k = d["context"]["view"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
            if let Ok([l,t,r,b])=serde_json::from_value::<[f32;4]>(state["views"][k]["camera"]["rect"].clone()) {
                scenes.insert(*ms,egui::Rect::from_min_max(egui::pos2(l,t),egui::pos2(r,b)));
            }
        }
        let caption = label;
        if let Some(base)=kind.strip_suffix("_start").filter(|_|d["gesture"].is_u64()) {
            active.insert((base.to_owned(),gesture),actions.len());
        }
        actions.push(Action { seq:row["seq"].as_u64().unwrap_or_default(),start:stamp,length:0.,who,keys:keys.into(),caption,target });
    }
    for ((base,_),i) in active {
        let a = &mut actions[i];
        if base!="playback" { a.length = film.duration as f64-a.start; }
    }
    spans.extend(playing.into_values().map(|from| (from,film.duration as f64)));
    film.project_old(&targets,&scenes);
    Studio::with_playback(actions,film.duration as f64,size,spans)
}

#[test]
fn replay_titles() {
    use serde_json::json;
    for (names,label) in [
        (vec![], "Cleared the selection"),
        (vec!["RASI"], "Picked RASI"),
        (vec!["LASI","LWRA","LWRB"], "Picked LASI, LWRA, LWRB"),
        (vec!["A","B","C","D"], "Picked A, B, C, D"),
        (vec!["M";12], "Picked 12 markers"),
    ] {
        let row=json!({"details":{"data":{"parts":[{"data":{"data":{"change":{"after":{"markers":names}}}}}]}}});
        assert_eq!(caption("selection",&row),label);
    }
    for (after,label) in [(1,"Zoomed in"),(2,"Moved the view"),(3,"Zoomed out")] {
        assert_eq!(camera(&json!({"before":{"distance":2},"after":{"distance":after}})),label);
    }
    assert!(record_switch(&json!({"kind":"menu","text":"Record my actions [mouse · menu]"})));
    assert_eq!(caption("edit_request",&json!({"text":"Fill gaps [C]"})),"Fill the gap");
}
