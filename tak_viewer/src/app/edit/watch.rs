//! Rebuild confirmed marker results on the recording reader thread. No save session.
use super::*;
use serde_json::Value;
use tak_core::edit::{EditDocument, EditSelection, label::LabelScope};

fn get<T: serde::de::DeserializeOwned>(v: &Value) -> Option<T> { T::deserialize(v).ok() }

fn label(v: &Value) -> Option<LabelKey> {
    Some(LabelKey { parent: get(&v["parent"])?, slot: get(&v["slot"])? })
}

// New tracks receive fresh IDs on every calculation. Only bind them after
// checking the entire patch, then resolve later command operands through it.
type Ids = std::collections::HashMap<String, tak_core::tak::Uid>;

fn command(r: &Value, ids: &Ids) -> Option<MarkerCommand> {
    let uid = |v: &Value| {
        let id = get::<tak_core::tak::Uid>(v)?;
        Some(ids.get(&tak_core::tak::uid_hex(&id)).copied().unwrap_or(id))
    };
    let list = |v: &Value| v.as_array()?.iter().map(uid).collect::<Option<Vec<_>>>();
    let s = &r["selection"];
    let selection = EditSelection {
        selected: list(&s["selected"])?.into_iter().collect(), order: list(&s["order"])?,
        primary: if s["primary"].is_null() { None } else { Some(uid(&s["primary"])?) }, armed_label: label(&s["armed_label"]),
    };
    let range = get(&r["range"])?;
    let t = &r["target"];
    let settings = &r["settings"];
    let scope = || Some(match r["scope"].as_str()? {
        "fragment_spike" => LabelScope::FragmentSpike {
            max_gap: get(&settings["max_gap"])?, max_spike_mm: get(&settings["max_spike_mm"])?,
            display_mm_per_unit: get(&settings["display_mm_per_unit"])?,
        },
        "selected_or_all" => LabelScope::SelectedOrAll { range },
        _ => return None,
    });
    let frame = || get(&settings["current_frame"]);
    Some(match r["method"].as_str()? {
        "add_additional" => MarkerCommand::Additional {
            new_set: get(&settings["new_set"])?,
            request: LabelRequest { selection, source: uid(&settings["source"])?, target: label(t)?,
                current_frame: frame()?, scope: scope()?, backward: get(&settings["backward"])?,
                forward: get(&settings["forward"])?, increment: false, visible_labels: Vec::new(),
            }, name: get(&settings["name"])?,
        },
        "label" => MarkerCommand::Label {
            request: LabelRequest { selection, source: uid(&settings["source"])?, target: label(t)?,
                current_frame: frame()?, scope: scope()?, backward: get(&settings["backward"])?,
                forward: get(&settings["forward"])?, increment: get(&settings["increment"])?,
                visible_labels: settings["increment_order"].as_array()?.iter().map(label).collect::<Option<_>>()?,
            }, keep_armed: get(&settings["keep_armed"])?,
        },
        "unlabel" => MarkerCommand::Unlabel(UnlabelRequest {
            selection, tracks: list(t)?, current_frame: frame()?, scope: scope()?,
            backward: get(&settings["backward"])?, forward: get(&settings["forward"])?,
        }),
        "merge" => MarkerCommand::Merge { selection, up: get(&settings["up"])?, upper: uid(&settings["upper"])?, range },
        "delete" if r["scope"] != "definition" => MarkerCommand::Delete(DeleteRequest { selection, range, current_frame: frame()? }),
        method @ ("rename" | "move" | "delete") => MarkerCommand::Definition { selection, key: label(t)?, action: match method {
            "rename" => DefinitionEdit::Rename(get(&settings["name"])?),
            "move" => DefinitionEdit::MoveTo(get(&settings["index"])?),
            _ => DefinitionEdit::Delete,
        }},
        "smooth" => MarkerCommand::Smooth { selection, range, cutoff: get(&settings["cutoff_hz"])?,
            rate: get(&settings["sample_rate_hz"])?, scope: match r["scope"].as_str()? {
                "Selection" => CoreSmoothScope::Selection, "Track" => CoreSmoothScope::Track,
                "AllInRange" => CoreSmoothScope::AllInRange, "AllTracks" => CoreSmoothScope::AllTracks,
                _ => return None,
            }},
        method => MarkerCommand::Fill { selection, range, max_gap: get(&settings["max_gap"])?,
            scope: match r["scope"].as_str()? {
                "Selected" => CoreFillScope::Selected, "All" => CoreFillScope::All,
                "Everything" => CoreFillScope::Everything, _ => return None,
            },
            method: match method {
                "Constant" => FillMethod::Constant, "Linear" => FillMethod::Linear,
                "Cubic" => FillMethod::Cubic, "PatternBased" => FillMethod::PatternBased,
                _ => return None,
            }},
    })
}

pub(in crate::app) fn digest(changes: &[tak_core::edit::TrackChange], snapshot: &tak_core::edit::DocumentSnapshot) -> String {
    use crate::model::action_replay::markers::{labels,result_digest};
    let tracks: Vec<_> = changes.iter().map(|c| c.after.as_deref().map(Track::new)).collect();
    result_digest(&tracks, &labels(snapshot))
}

pub(in crate::app) type Images = Vec<(u64, Arc<ViewData>)>;
pub(in crate::app) type Pictures = std::collections::BTreeMap<PathBuf, Images>;

pub(in crate::app) fn changes(row: &Value) -> impl Iterator<Item = &Value> {
    row["details"]["data"]["parts"].as_array().into_iter().flatten().map(|p| {
        let d = &p["data"];
        d.get("data").unwrap_or(d)
    }).filter(|d| d["change"].get("changes").is_some())
}

use crate::model::action_replay::markers::{Entry, GroupRow, GroupRows, Track};
use std::collections::{BTreeSet, HashMap};
use tak_core::tak::{Take, Trajectory};

// Recording-local document numbers follow Save As without storing another path.
fn events<'a>(name: &str, rows: &'a [(u64, Value)]) -> Option<Vec<Event<'a>>> {
    let mut doc =
        rows.iter().flat_map(|(_, r)| changes(r)).find(|p| p["file"] == name)?["marker_start"]["doc"].as_u64()?;
    let mut events = Vec::new();
    let mut reset = false;
    for (ms, row) in rows {
        if discard(row, name) { reset = true; }
        for part in changes(row) {
            if reset && part["file"] == name && part["marker_start"]["doc"] != doc {
                doc = part["marker_start"]["doc"].as_u64()?;
                if !part["marker_start"]["start"].is_array() { return None; }
            }
            if part["marker_start"]["doc"] == doc {
                let entry: Entry = get(&part["marker_start"])?;
                if entry.doc as u64 != doc || !reset && entry.start.is_some() != events.is_empty() {
                    return None;
                }
                reset = false;
                events.push((*ms, row, part, entry));
            } else if part["file"] == name {
                return None;
            }
        }
    }
    Some(events)
}

fn discard(row: &Value, name: &str) -> bool {
    row["kind"] == "marker_discard" && row["details"]["data"]["file"] == name
}

pub(in crate::app) fn uncertain_reopen(name: &str, rows: &[(u64, Value)]) -> Option<u64> {
    reopen_after_edits(name, rows, false)
}

pub(in crate::app) fn reopen_after_edits(name: &str, rows: &[(u64, Value)], verified: bool) -> Option<u64> {
    let mut dirty = false;
    let mut absent = false;
    let mut last_ids = Vec::new();
    for (ms, row) in rows {
        // A verified save establishes a clean baseline only for changes up to this save.
        if discard(row, name) || (verified && row["kind"] == "save_complete"
            && row["details"]["context"]["file"] == name) { dirty = false; }
        if changes(row).any(|p| p["file"] == name) { dirty = true; }
        let d = &row["details"];
        let state = d.get("state").unwrap_or(d);
        if let Some(views) = state["views"].as_array() {
            let hidden = state["hidden_views"].as_array().into_iter().flatten()
                .flat_map(|tab| tab["views"].as_array().into_iter().flatten());
            let files: Vec<_> = views.iter().chain(hidden)
                .flat_map(|v| std::iter::once(&v["file"]).chain(v["overlays"].as_array().into_iter().flatten()))
                .filter(|f| f["path"] == name).collect();
            if !files.is_empty() {
                let ids: Vec<_> = files.iter().filter_map(|f| f["file_id"].as_u64()).collect();
                let replaced = if ids.is_empty() || last_ids.is_empty() { absent }
                    else { !ids.iter().any(|id| last_ids.contains(id)) };
                if dirty && replaced {
                    return Some(*ms);
                }
                last_ids = ids;
                absent = false;
                dirty |= files.iter().any(|file| file["unsaved"] == true);
            } else if d["full"] == true || row["kind"] == "start" { absent = true; }
        }
        // Layout events describe one tab only. With IDs, the next complete
        // picture distinguishes a second view from a replacement.
        if !last_ids.is_empty() && !absent { continue; }
        for part in d["data"]["parts"].as_array().into_iter().flatten() {
            if !matches!(part["kind"].as_str(), Some("file_open"|"file_replace")) { continue; }
            let data = &part["data"];
            let layout = data.get("data").unwrap_or(data);
            let has = |key: &str| layout[key]["files"].as_array().is_some_and(|a| a.iter().any(|p| p == name));
            if dirty && !has("before") && has("after") { return Some(*ms); }
        }
    }
    None
}

type Event<'a> = (u64, &'a Value, &'a Value, Entry);

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "run each peak test in its own process"]
fn z3_large_peak() { measure_images(true); }

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "put the reference copy in tests/source.takm"]
fn z3_source_peak() { measure_images(false); }

#[cfg(all(test, target_os = "linux"))]
fn measure_images(large: bool) {
    use std::time::Instant;
    fn memory(key: &str) -> usize {
        std::fs::read_to_string("/proc/self/status").unwrap().lines()
            .find(|l| l.starts_with(key)).unwrap().split_whitespace().nth(1).unwrap().parse().unwrap()
    }
    let start = Instant::now();
    let take = if large {
        let dir = tak_core::test_support::TempDir::new("peak");
        let path = dir.join("test.takm");
        tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
            &tak_core::sample_tak::sample_tak_for_label_walk(), "synthetic.tak", "").unwrap();
        let mut take = tak_core::tak::read_take(&path).unwrap();
        take.start_frame = 0;
        take.end_frame = 19999;
        take.trajectories = (0u128..60).map(|i| {
            let mut t = take.trajectories[0].clone();
            t.uid = (i+1).to_le_bytes();
            t.name = format!("track{i}");
            t.frames = (0..20000).collect();
            t.xyz = (0..20000).map(|f| [i as f32, f as f32 * 0.001, 1.]).collect();
            t
        }).collect();
        take
    } else { tak_core::tak::read_take(Path::new("tests/source.takm")).unwrap() };
    let id = take.trajectories.iter().max_by_key(|t| t.frames.len()).unwrap().uid;
    let read_time = start.elapsed();
    let base = ViewData::build(take.clone());
    let opened = memory("VmRSS:");
    drop(base);
    let order: Vec<_> = take.trajectories.iter().map(Track::present).collect();
    let pos = order.iter().position(|t| t.uid == id).unwrap();
    let mut track = take.trajectories[pos].clone();
    let mut before = order[pos].clone();
    let mut rows = Vec::new();
    for n in 1..=200u64 {
        use serde_json::json;
        track.xyz[0][0] = n as f32;
        let after = Track::present(&track);
        let samples: Vec<_> = track.frames.iter().zip(track.xyz.iter())
            .map(|(&f,&p)| tak_core::edit::RawSample::new(f,p)).collect();
        let blocks = crate::model::action_replay::markers::pack(&samples).unwrap();
        let archive = json!({"doc":0, "start":(n==1).then_some(&order), "delta":[[before,after,pos]],
            "images":{(after.key.clone()):blocks}, "omitted":[]});
        let data = json!({"file":"test","marker_start":archive, "change":{"changes":[{
            "uid":tak_core::tak::uid_hex(&id), "before":before.name,"after":after.name
        }]}});
        rows.push((n,json!({"kind":"edit_request","seq":n})));
        rows.push((n,json!({"kind":"edit","source":{"cause":n},"details":{"data":{"parts":[{"data":data}]}}})));
        let hash = crate::model::action_replay::markers::result_digest(&[Some(after.clone())], &vec![]);
        rows.push((n,json!({"kind":"edit_result","source":{"cause":n},"details":{"accepted":true,"marker_sha256":hash}})));
        before = after;
    }
    let build = Instant::now();
    let (images, missing) = recorded_from(&take, "test", &rows).unwrap();
    assert!(missing.is_empty());
    assert_eq!(images.len(), 201);
    let elapsed = read_time + build.elapsed();
    let peak = memory("VmHWM:");
    let mut worst = std::time::Duration::ZERO;
    for n in (1..=200).map(|i| i*97%200+1) {
        let now = Instant::now();
        let data = images[images.partition_point(|(ms,_)| *ms <= n)-1].1.clone();
        assert_eq!(data.take.trajectories.iter().find(|t| t.uid == id).unwrap().xyz[0][0], n as f32);
        worst = worst.max(now.elapsed());
    }
    println!("Z3 large={large} tracks={} frames={} opened={opened} KiB peak={peak} KiB open={elapsed:?} images={:?} max_jump={worst:?}", take.trajectories.len(), take.frame_count(), build.elapsed());
    assert!(peak < opened*2 + 97_656);
    assert!(worst.as_millis() < 16);
}

struct Frames<'a> {
    present: &'a Take,
    groups: Option<&'a GroupRows>,
    order: Vec<Track>,
    blocks: HashMap<&'a str, &'a [String]>,
    cache: HashMap<tak_core::tak::Uid, Trajectory>,
    missing: BTreeSet<String>,
}
impl<'a> Frames<'a> {
    fn new(present: &'a Take, events: &'a [Event<'_>]) -> Option<Self> {
        let order = events.first()?.3.start.clone()?;
        let mut blocks = HashMap::new();
        let mut missing = BTreeSet::new();
        for (_, _, _, entry) in events {
            for (key, parts) in &entry.images {
                blocks.insert(key.as_str(), parts.as_slice());
            }
            missing.extend(entry.omitted.iter().cloned());
        }
        let mut cache = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for track in &order {
            if !seen.insert(track.uid) {
                return None;
            }
            if let Some(t) = track.resolve(present, &blocks) {
                cache.insert(track.uid, t);
            } else {
                missing.insert(track.name.clone());
            }
        }
        Some(Self {
            present,
            groups: events.first()?.3.start_groups.as_ref(),
            order,
            blocks,
            cache,
            missing,
        })
    }
    fn take(&self) -> Take {
        let mut take = self.present.clone();
        if let Some(groups) = self.groups {
            take.label_groups = groups.iter().filter_map(|GroupRow(uid, labels, colors, name)| {
                let name = name.as_ref().or_else(|| self.present.label_groups.iter().find(|g| g.uid == *uid).map(|g| &g.name))?;
                Some(tak_core::tak::LabelGroup {
                    uid: *uid, name: name.clone(), labels: labels.clone(),
                    member_rgb: colors.iter().map(|(slot, rgb)| (*slot, rgb.map(f32::from_bits))).collect(),
                })
            }).collect();
        }
        take.trajectories = self
            .order
            .iter()
            .filter_map(|t| self.cache.get(&t.uid).cloned())
            .collect();
        take
    }
    fn image(&self, previous: Option<&ViewData>) -> Arc<ViewData> {
        // Keep selection indices stable when a marker is unavailable. Empty
        // slots cannot draw a point or connect a stick to a different marker.
        let mut take = self.take();
        for (i, track) in self.order.iter().enumerate() {
            if !self.cache.contains_key(&track.uid) {
                take.trajectories.insert(i, Trajectory {
                    name: track.name.clone(), uid: track.uid, kind: tak_core::tak::MarkerKind::Unknown,
                    parent_uid: None, asset_uid: None, slot: None, slot_raw: None,
                    frames: Vec::new().into(), xyz: Vec::new().into(),
                    raw16_sha256: String::new(), lenient_membership: false,
                });
            }
        }
        let mut data = ViewData::build(take);
        if let Some(old) = previous.filter(|old| old.unit_scale == data.unit_scale) {
            // Keep fresh ordering, groups, bounds and stick indices. Only share
            // display samples when their exact sparse inputs are unchanged.
            let indices: HashMap<_,_> = old.markers.iter().map(|m| (m.uid, m)).collect();
            for m in &mut data.markers {
                let Some(prior) = indices.get(&m.uid).copied() else { continue };
                let a = &old.take.trajectories[prior.traj];
                let b = &data.take.trajectories[m.traj];
                if a.frames.shares_storage(&b.frames) && a.xyz.shares_storage(&b.xyz) {
                    let mut shared = prior.clone();
                    shared.traj = m.traj;
                    shared.group = m.group;
                    shared.color = m.color;
                    shared.name = std::mem::take(&mut m.name);
                    shared.parent = m.parent;
                    shared.kind = m.kind;
                    shared.slot = m.slot;
                    *m = shared;
                }
            }
            if data.occlusion == old.occlusion { data.occlusion = old.occlusion.clone(); }
            data.devices.clone_from(&old.devices);
            data.plates.clone_from(&old.plates);
        }
        Arc::new(data)
    }
    fn apply(
        &mut self,
        row: &Value,
        part: &Value,
        entry: &'a Entry,
        result: Option<&Value>,
        same_version: bool,
    ) -> Option<()> {
        if let Some(groups) = &entry.groups { self.groups = Some(groups); }
        let logged = part["change"]["changes"].as_array()?;
        if logged.len() != entry.delta.len() || logged.is_empty() {
            return None;
        }
        let undo = row["kind"] == "undo";
        let mut insert = Vec::new();
        for (change, (a, b, pos)) in logged.iter().zip(&entry.delta) {
            let id = a.as_ref().or(b.as_ref())?.uid;
            if change["uid"] != tak_core::tak::uid_hex(&id)
                || self.order.iter().find(|t| t.uid == id) != a.as_ref()
            {
                return None;
            }
            let names = |t: &Option<Track>| serde_json::json!(t.as_ref().map(|t| &t.name));
            if change["before"] != names(if undo { b } else { a })
                || change["after"] != names(if undo { a } else { b })
            {
                return None;
            }
            self.order.retain(|t| t.uid != id);
            let old = self.cache.remove(&id);
            if let Some(track) = b {
                if track.uid != id {
                    return None;
                }
                insert.push(((*pos)?, track.clone()));
                if let Some(mut t) = track.resolve(self.present, &self.blocks) {
                    if let Some(old) = old.filter(|o| o.frames == t.frames) {
                        t.frames = old.frames;
                    }
                    self.cache.insert(id, t);
                } else {
                    self.missing.insert(track.name.clone());
                }
            }
        }
        insert.sort_by_key(|(i, _)| *i);
        for (i, t) in insert {
            if i > self.order.len() {
                return None;
            }
            self.order.insert(i, t);
        }
        if !undo && row["kind"] != "redo" {
            let result = result?;
            if result["accepted"] != true || result["changed"] == false {
                return None;
            }
            if let Some(hash) = result.get("marker_sha256") {
                let after: Vec<_> = entry.delta.iter().map(|(_,t,_)| t.clone()).collect();
                if hash != &crate::model::action_replay::markers::result_digest(&after, &entry.labels) {
                    return None;
                }
            } else if !same_version {
                return None;
            }
        }
        Some(())
    }
}

/// Shared entry point for the embedded recording's file identity check.
#[allow(dead_code)]
pub(in crate::app) fn restore_start(
    present: &Take,
    name: &str,
    rows: &[(u64, Value)],
) -> Option<(Take, Vec<String>)> {
    let events = events(name, rows)?;
    let frames = Frames::new(present, &events)?;
    Some((frames.take(), frames.missing.into_iter().collect()))
}

pub(in crate::app) fn recorded(path: &Path, name: &str, rows: &[(u64, Value)]) -> Option<(Images, Vec<String>)> {
    let present = tak_core::tak::read_take(path).ok()?;
    recorded_from(&present, name, rows)
}

fn recorded_from(present: &Take, name: &str, rows: &[(u64, Value)]) -> Option<(Images, Vec<String>)> {
    let events = events(name, rows)?;
    let mut frames = Frames::new(present, &events)?;
    let mut images = vec![(0, frames.image(None))];
    let same = rows.first()?.1["details"]["version"] == crate::platform::version::VERSION;
    let mut results = HashMap::new();
    let mut requests = std::collections::HashSet::new();
    for (_, r) in rows {
        if r["kind"] == "edit_result" {
            if let Some(id) = r["source"]["cause"].as_u64() {
                if results.insert(id, &r["details"]).is_some() {
                    return None;
                }
            }
        } else if r["kind"] == "edit_request" {
            requests.insert(r["seq"].as_u64()?);
        }
    }
    let mut targets = HashMap::new();
    for (_, row) in rows.iter().filter(|(_, r)| discard(r, name)) {
        targets.insert(row["details"]["data"]["saved"].as_str()?, None);
    }
    if !targets.is_empty() {
        let disk: Vec<_> = present.trajectories.iter().map(Track::present).collect();
        for (order, groups) in [(&disk, None), (&frames.order, frames.groups)] {
            if let Some(saved) = targets.get_mut(Track::fingerprint(order).as_str()) {
                *saved = Some((order.clone(), groups));
            }
        }
    }
    let mut pending = events.iter().peekable();
    for (time, current) in rows {
        if discard(current, name) {
            (frames.order, frames.groups) = targets.get(current["details"]["data"]["saved"].as_str()?)?.clone()?;
            frames.cache.clear();
            for track in &frames.order {
                if let Some(t) = track.resolve(present, &frames.blocks) {
                    frames.cache.insert(track.uid, t);
                } else { frames.missing.insert(track.name.clone()); }
            }
            images.push((*time, frames.image(Some(&images.last()?.1))));
        }
        while pending.peek().is_some_and(|e| std::ptr::eq(e.1, current)) {
            let (ms, row, part, entry) = pending.next()?;
            if entry.start.as_ref().is_some_and(|order| order != &frames.order) { return None; }
            let result = row["source"]["cause"]
                .as_u64()
                .filter(|id| requests.remove(id))
                .and_then(|id| results.remove(&id));
            frames.apply(row, part, entry, result, same)?;
            if !targets.is_empty() {
                if let Some(saved) = targets.get_mut(Track::fingerprint(&frames.order).as_str()) {
                    *saved = Some((frames.order.clone(), frames.groups));
                }
            }
            images.push((*ms, frames.image(Some(&images.last()?.1))));
        }
    }
    Some((images, frames.missing.into_iter().collect()))
}

pub(in crate::app) fn pictures(path: &Path, name: &str, rows: &[(u64, Value)]) -> Option<Images> {
    let canonical = tak_core::takm::canonical_target(path).ok()?;
    let (input, _, rescue, _) = PreparedInput::read_local_edit_with_check(path, canonical, false).ok()?;
    let session = PreparedSession { current_version: None, creation: rescue.creation().clone(), rescue: None };
    let mut doc = EditDocument::unloaded(path.to_owned());
    doc.install_prepared(doc.revision(), input).ok()?;
    let base = Arc::new(ViewData::build(tak_core::tak::read_take(path).ok()?));
    if !doc.snapshot().is_loaded() { return None; }
    let mut stack = vec![base.clone()];
    let mut revisions = vec![doc.snapshot()];
    let mut at: usize = 0;
    let mut images = vec![(0, base)];
    let same_version = rows.first()?.1["details"]["version"] == crate::platform::version::VERSION;
    let mut requests = std::collections::HashMap::new();
    let mut results = std::collections::HashMap::new();
    for (_, row) in rows {
        match row["kind"].as_str() {
            Some("edit_request") => { requests.insert(row["seq"].as_u64()?, &row["details"]); }
            Some("edit_result") => if let Some(id) = row["source"]["cause"].as_u64() {
                if results.insert(id, &row["details"]).is_some() { return None; }
            },
            _ => {}
        }
    }
    let mut applied = Vec::new();
    let mut ids = Ids::new();
    let mut used = std::collections::HashSet::new();
    for (ms, row) in rows {
        for part in changes(row).filter(|part| part["file"] == name) {
            let change = &part["change"];
            if row["kind"] == "undo" {
                at = at.checked_sub(1)?;
                if *applied.get(at)? != change { return None; }
            } else if row["kind"] == "redo" {
                if *applied.get(at)? != change { return None; }
                at += 1;
            } else {
                let id = row["source"]["cause"].as_u64()?;
                if !used.insert(id) { return None; }
                let result = results.get(&id)?;
                if result["accepted"] != true || result["changed"] == false { return None; }
                let mut cmd = command(&requests.get(&id)?["request"], &ids)?;
                // The request predates allocation. Subsequent commands refer to this exact set.
                if let MarkerCommand::Additional { request, new_set: Some(name), .. } = &mut cmd {
                    let GroupRow(uid, _, _, recorded) = get::<GroupRows>(&part["marker_start"]["groups"])?.pop()?;
                    if recorded.as_deref()? != name.as_str() || uid == [0; 16] { return None; }
                    request.target.parent = uid;
                }
                let (patch, _, _) = run::run_marker_command(&revisions[at], &session, cmd, None, None).ok()?;
                let patch = patch?;
                if change["samples"] != patch.result.samples || change["skipped"] != patch.result.skipped ||
                    change["frames"] != serde_json::json!([patch.affected.first, patch.affected.last]) ||
                    change["changes"].as_array()?.len() != patch.changes.len() { return None; }
                // Generated UIDs differ on recalculation. Hash the verified samples and
                // labels with the recorded identities, just as the original writer did.
                let mut tracks = Vec::new();
                for (a,b) in change["changes"].as_array()?.iter().zip(patch.changes.iter()) {
                    let logged = a["uid"].as_str()?;
                    if b.before.is_none() {
                        if logged.len() != 32 || !logged.bytes().all(|c| c.is_ascii_hexdigit())
                            || ids.insert(logged.to_owned(), b.uid).is_some() { return None; }
                    } else if ids.get(logged).map_or_else(|| tak_core::tak::uid_hex(&b.uid) != logged, |u| *u != b.uid) {
                        return None;
                    }
                    if a["before"] != serde_json::json!(b.before.as_ref().map(|t| &t.name)) ||
                       a["after"] != serde_json::json!(b.after.as_ref().map(|t| &t.name)) { return None; }
                    let mut track = b.after.as_deref().map(Track::new);
                    if let Some(t) = &mut track {
                        t.uid = u128::from_str_radix(logged, 16).ok()?.to_be_bytes();
                    }
                    tracks.push(track);
                }
                use crate::model::action_replay::markers::{labels, result_digest};
                match result.get("marker_sha256") {
                    Some(value) if value.as_str()? == result_digest(&tracks, &labels(&patch.after_snapshot())) => {}
                    None if same_version => {}
                    _ => return None,
                }
                let data = stack[at].rebuild_marker_patch(&patch).ok()?;
                applied.truncate(at);
                applied.push(change);
                at += 1;
                revisions.truncate(at);
                revisions.push(patch.after_snapshot());
                stack.truncate(at);
                stack.push(Arc::new(data));
            }
            images.push((*ms, stack.get(at)?.clone()));
        }
    }
    for (id, req) in requests {
        if req["context"]["file"] == name && !used.contains(&id) {
            let result = results.get(&id)?;
            if result["accepted"] != false && result["changed"] != false { return None; }
        }
    }
    Some(images)
}

#[cfg(test)]
#[test]
fn additional_replays_new_uid_colour_range_and_undo() {
    replay_additional(false);
}

#[test]
fn additional_replays_new_set_before_and_after_save() {
    replay_additional(true);
}

#[cfg(test)]
fn replay_additional(new: bool) {
    use crate::model::action_replay::markers::Archive;
    use serde_json::json;
    let dir = tak_core::test_support::TempDir::new("additional_replay");
    let path = dir.join("take.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak_for_definitions(), "source.tak", "").unwrap();
    let (input, _) = PreparedInput::read_from_path(&path).unwrap();
    let session = PreparedSession { current_version: None, rescue: None,
        creation: Arc::new(CreationStreams::read_from_path(&path).unwrap()) };
    let mut doc = EditDocument::unloaded(path.clone());
    doc.install_prepared(doc.revision(), input).unwrap();
    let key = |slot| LabelKey { parent: [90; 16], slot };
    let release = MarkerCommand::Definition { key: key(1), action: DefinitionEdit::Delete, selection: EditSelection::default() };
    let target = if new { LabelKey { parent: [0; 16], slot: 0 } } else { key(2) };
    let add = MarkerCommand::Additional { name: "Extra".into(), new_set: new.then(|| "New set".into()), request: LabelRequest {
        source: [1; 16], target, current_frame: 6, backward: false, forward: true,
        scope: LabelScope::SelectedOrAll { range: Some((4, 8)) }, increment: false,
        visible_labels: vec![], selection: EditSelection::default(),
    }};
    let mut archive = Archive::default();
    let mut rows = Vec::new();
    let mut snapshot = doc.snapshot();
    for (seq, cmd) in [(1, release), (2, add)] {
        let request = super::record::payload(&cmd);
        let patch = run::run_marker_command(&snapshot, &session, cmd, None, None).unwrap().0.unwrap();
        snapshot = patch.after_snapshot();
        rows.push((seq, json!({"kind":"edit_request","seq":seq,"details":{"request":request}})));
        let change = json!({"samples":patch.result.samples,"skipped":patch.result.skipped,
            "frames":[patch.affected.first,patch.affected.last],
            "changes":patch.changes.iter().map(|c| json!({"uid":tak_core::tak::uid_hex(&c.uid),
                "before":c.before.as_ref().map(|t| &t.name),"after":c.after.as_ref().map(|t| &t.name)})).collect::<Vec<_>>()});
        for (ms, kind) in [(seq, "edit"), (3, "undo"), (4, "redo")] {
            let mut entry = archive.record(&patch, kind == "undo");
            if !new {
                // Reproduce an earlier recording with no group name field.
                for key in ["groups", "start_groups"] {
                    for group in entry[key].as_array_mut().into_iter().flatten() {
                        group.as_array_mut().unwrap().truncate(3);
                    }
                }
            }
            let part = json!({"file":"take","change":change,"marker_start":entry});
            rows.push((ms, json!({"kind":kind,"source":{"cause":seq},"details":{"data":{"parts":[{"data":part}]}}})));
            if kind == "edit" {
                rows.push((ms, json!({"kind":"edit_result","source":{"cause":seq},
                    "details":{"accepted":true,"marker_sha256":digest(&patch.changes, &snapshot)}})));
            }
            if seq == 1 { break; }
        }
    }
    let computed = pictures(&path, "take", &rows).unwrap();
    let (stored, missing) = recorded_from(&computed.last().unwrap().1.take, "take", &rows).unwrap();
    assert!(missing.is_empty());
    let (unsaved, missing) = recorded_from(&computed[0].1.take, "take", &rows).unwrap();
    assert!(missing.is_empty());
    let expected = snapshot.definition_groups().unwrap().pop().unwrap();
    for images in [computed, stored, unsaved] {
        assert_eq!(images.len(), 5);
        for (index, ((_, data), count)) in images.iter().zip([3, 2, 3, 2, 3]).enumerate() {
            let extra = usize::from(new && matches!(index, 2 | 4));
            assert_eq!(data.take.label_groups.len(), 1 + extra);
            let group = &data.take.label_groups[0];
            assert_eq!(group.labels.len(), count - extra);
            assert_eq!(group.member_rgb.len(), count - extra);
        }
        for i in [2, 4] {
            let data = &images[i].1;
            let group = data.take.label_groups.last().unwrap();
            assert_eq!(group.uid, expected.uid);
            assert_eq!(group.name, expected.name);
            assert_eq!(group.labels, expected.labels);
            assert_eq!(group.member_rgb, expected.member_rgb);
            let marker = data.markers.iter().find(|m| m.name == "Extra").unwrap();
            assert_eq!(marker.color, tak_core::view_data::ColorSource::File([101., 212., 239.].map(|v| v / 255.)));
            assert_eq!(&data.take.trajectories[marker.traj].frames[..], &[7, 8]);
        }
    }
}

#[cfg(test)]
pub(in crate::app) fn test_edit(app: &mut TakViewerApp, ctx: &egui::Context, method: &str) {
    match method {
        "linear" => app.fill_markers(ctx, 0, edit_tools::FillScope::Everything, FillMethod::Linear),
        "pattern" => app.fill_markers(ctx, 0, edit_tools::FillScope::Everything, FillMethod::PatternBased),
        "smooth" => app.smooth_markers(ctx, 0, edit_tools::SmoothScope::AllTracksAllFrames),
        "delete" => app.delete_selected(ctx, 0),
        "unlabel" => app.unlabel_selected(ctx, 0),
        "refuse" => app.fill_markers(ctx, 0, edit_tools::FillScope::SelectedRange, FillMethod::Linear),
        _ => unreachable!(),
    }
}
