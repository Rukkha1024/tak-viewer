//! Apply absolute screen changes in sequence order, including cuts within interleaved paths.
use super::camera::Preset;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) mod markers;

/// Container saves can reorder even equally named tracks.
pub(crate) fn take_digest(take: &tak_core::tak::Take) -> String {
    let mut tracks: Vec<_> = take.trajectories.iter().collect();
    let bits = |p: &[f32; 3]| p.map(f32::to_bits);
    tracks.sort_unstable_by(|a,b| a.name.cmp(&b.name)
        .then_with(|| a.frames.iter().cmp(b.frames.iter()))
        .then_with(|| a.xyz.iter().map(bits).cmp(b.xyz.iter().map(bits))));
    marker_digest(tracks.into_iter().map(|t| Some((t.name.as_str(),
        t.frames.iter().copied().zip(t.xyz.iter().copied())))))
}

/// File order for a take, change order for a patch. None denotes a removed
/// track. Sparse frame indices encode presence. No container metadata or IDs.
pub(crate) fn marker_digest<'a, S>(tracks: impl IntoIterator<Item = Option<(&'a str, S)>>) -> String
where S: ExactSizeIterator<Item = (u32, [f32; 3])> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for track in tracks {
        let Some((name, samples)) = track else { hash.update([0]); continue };
        hash.update([1]);
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((samples.len() as u64).to_le_bytes());
        for (frame, xyz) in samples {
            hash.update(tak_core::edit::RawSample::new(frame, xyz).0);
        }
    }
    format!("{:x}", hash.finalize())
}

#[derive(Clone, Copy)]
pub(crate) enum Through {
    Millis(u64),
    #[cfg(test)]
    Sequence(u64),
}

#[derive(Clone, Default)]
pub(crate) struct Replay {
    pub state: Value,
    pub ms: u64,
    seq: u64,
    pending: BTreeMap<u64, (Value, Value)>,
}

impl Replay {
    fn advance(&mut self, stamp: &Value, clock: &str, through: Through) -> bool {
        let Some(seq) = stamp["seq"].as_u64() else {
            return false;
        };
        let ms = stamp[clock].as_u64().unwrap_or_default();
        let (before, include) = match through {
            Through::Millis(at) => (self.ms < at, ms <= at),
            #[cfg(test)]
            Through::Sequence(at) => (self.seq < at, seq <= at),
        };
        // One stamp past the cut can reveal a gap covering the query.
        if seq != self.seq.saturating_add(1) && (before || include) {
            self.state = Value::Null;
        }
        self.seq = seq;
        self.ms = ms;
        include
    }

    // Later path lines start at a higher sequence. Until then, only a
    // contiguous prefix can be applied safely. EOF also ends a path run.
    fn drain(&mut self, through: Through, before: u64) {
        while self.pending.first_key_value().is_some_and(|(&seq, _)| {
            seq < before || seq == self.seq.saturating_add(1)
        }) {
            let (_, (target, sample)) = self.pending.pop_first().unwrap();
            if self.advance(&sample, "ms", through) && self.state.is_object() {
                apply_sample(&mut self.state, &target, &sample);
            }
        }
    }

    pub(crate) fn finish(&mut self, through: Through) {
        self.drain(through, u64::MAX);
    }

    pub(crate) fn push(&mut self, line: &Value, through: Through) {
        let d = &line["details"];
        if line["kind"] == "path" {
            let mut target = json!({"what": d["what"], "view": d["view"]});
            if d.get("fields").is_some() {
                target["fields"] = Value::Bool(true);
            }
            self.drain(through, line["seq"].as_u64().unwrap_or_default());
            for row in d["samples"].as_array().into_iter().flatten() {
                let sample = if let Some(values) = row.as_array() {
                    let Some(fields) = d["fields"].as_array().filter(|f| {
                        f.len() == values.len()
                            && f.first().and_then(Value::as_str) == Some("seq")
                            && f.get(1).and_then(Value::as_str) == Some("ms")
                    }) else {
                        self.state = Value::Null;
                        return;
                    };
                    Value::Object(
                        fields
                            .iter()
                            .zip(values)
                            .filter_map(|(k, v)| Some((k.as_str()?.to_owned(), v.clone())))
                            .collect(),
                    )
                } else {
                    row.clone()
                };
                if let Some(seq) = sample["seq"].as_u64() {
                    self.pending.insert(seq, (target.clone(), sample));
                }
            }
            self.drain(through, 0);
            return;
        }
        self.finish(through);
        if !self.advance(line, "elapsed_ms", through) {
            return;
        }
        match line["kind"].as_str() {
            Some("start") => self.state = d["state"].clone(),
            Some("state") => {
                let mut patch = d.get("state").unwrap_or(d).clone();
                if let Some(fields) = patch.as_object_mut() {
                    fields.remove("full");
                }
                if d["full"] == true {
                    self.state = patch;
                } else if self.state.is_object() {
                    apply_delta(&mut self.state, &patch);
                }
            }
            _ => {}
        }
    }
}

fn apply_delta(state: &mut Value, patch: &Value) {
    let Some(fields) = patch.as_object() else { return };
    for (key, v) in fields {
        if key == "panels" {
            for (k, val) in v.as_object().into_iter().flatten() {
                state["panels"][k] = val.clone();
            }
            continue;
        }
        if key != "views" {
            state[key] = v.clone();
            continue;
        }
        for (slot, changes) in v.as_object().into_iter().flatten() {
            let Some(view) = slot.parse::<usize>().ok().and_then(|i| state["views"].get_mut(i)) else {
                continue;
            };
            for (k, val) in changes.as_object().into_iter().flatten() {
                view[k] = val.clone();
            }
        }
    }
}

fn update_array(target: &mut Value, s: &Value, keys: &[&str], single: bool) {
    for (i, key) in keys.iter().enumerate() {
        if let Some(value) = s.get(*key) {
            if !target.is_array() {
                *target = Value::Array(vec![Value::Null; keys.len()]);
            }
            if let Some(slot) = target.get_mut(i) {
                *slot = if single {
                    json!(value.as_f64().map(|v| v as f32))
                } else {
                    json!(value.as_f64())
                };
            }
        }
    }
}

fn apply_sample(state: &mut Value, d: &Value, s: &Value) {
    let what = d["what"].as_str().unwrap_or_default();
    if what == "pointer" { return; } // Consume sequence without adding screen fields.
    let number = |k: &str| s[k].as_f64().unwrap_or_default() as i64;
    let v = if let Some(id) = d["view"].as_u64().filter(|&id| id != 0 && state.get("views").is_some()) {
        let slot = match &mut state["views"] {
            Value::Array(views) => {
                let i = views
                    .iter()
                    .position(|v| v["view"] == id)
                    .or_else(|| usize::try_from(id.checked_sub(1)?).ok());
                i.and_then(|i| views.get_mut(i))
            }
            Value::Object(map) => map.get_mut(&id.to_string()),
            _ => None,
        };
        let Some(view) = slot else { return };
        view
    } else {
        &mut *state
    };
    match what {
        "camera" => {
            let cam = &mut v["camera"];
            if s.get("mode").is_some() {
                let mode = number("mode") as usize;
                if let Some(preset) = Preset::ALL.get(mode & 7) {
                    cam["preset"] = json!(preset.label());
                    cam["follow"] = json!(mode & 8 != 0);
                }
            }
            for key in ["yaw", "pitch", "distance", "fov_y", "scale"] {
                if let Some(value) = s.get(key) {
                    cam[key] = if d.get("fields").is_some() {
                        json!(value.as_f64().map(|v| v as f32))
                    } else {
                        value.clone()
                    };
                }
            }
            if ["px", "py", "pz"].iter().any(|k| s.get(*k).is_some()) {
                update_array(&mut cam["pivot"], s, &["px", "py", "pz"], true);
            }
            if ["cx", "cy", "cz"].iter().any(|k| s.get(*k).is_some()) {
                update_array(&mut cam["center"], s, &["cx", "cy", "cz"], true);
            }
            if ["left", "top", "right", "bottom"]
                .iter()
                .any(|k| s.get(*k).is_some())
            {
                update_array(&mut cam["rect"], s, &["left", "top", "right", "bottom"], true);
            }
            if s.get("left") == Some(&Value::Null) {
                cam["rect"] = Value::Null;
            }
        }
        "playback" | "scrub" | "step" => {
            for k in ["frame", "cursor"] {
                if s.get(k).is_some() {
                    v[k] = json!(number(k));
                }
            }
        }
        "range" | "working_range" => {
            if s.get("present").is_some() && number("present") == 0 {
                v[what] = Value::Null;
            } else {
                if !v[what].is_array() {
                    v[what] = json!([0, 0]);
                }
                for (i, k) in ["first", "last"].iter().enumerate() {
                    if s.get(*k).is_some() {
                        if let Some(slot) = v[what].get_mut(i) {
                            *slot = json!(number(k));
                        }
                    }
                }
            }
        }
        "graph_time" => {
            for (i, keys) in [["x0", "y0"], ["x1", "y1"], ["x2", "y2"], ["x3", "y3"]]
                .iter()
                .enumerate()
            {
                if let Some(pair) = v[what].get_mut(i) {
                    update_array(pair, s, keys, false);
                    if s.get(keys[0]) == Some(&Value::Null) {
                        *pair = Value::Null;
                    }
                }
            }
        }
        "graph_value" => {
            if let Some(cell) = v[what].get_mut(number("cell") as usize) {
                update_array(cell, s, &["a", "b", "c", "d", "e", "f"], false);
            }
        }
        "graph_scroll" => v[what] = json!(s["offset"].as_f64()),
        "scroll" if s.get("graph_list").is_some() => v["list_scroll"] = json!(s["graph_list"].as_f64().map(|v| v as f32)),
        "scroll" if s.get("tabs").is_some() => {
            if let Some(slot) = state["strip"].get_mut(2) {
                *slot = json!(s["tabs"].as_f64().map(|v| v as f32));
            }
        }
        "scroll" if s.get("anatomy").is_some() =>
            state["panels"]["anatomy_scroll"] = json!(s["anatomy"].as_f64().map(|v| v as f32)),
        "scroll" => update_array(
            &mut state["panels"]["scroll"],
            s,
            &[
                "labeling",
                "named",
                "unlabeled",
                "comments",
                "explorer",
                "editors",
                "hosts",
            ],
            true,
        ),
        "splitter" if s.get("label_split").is_some() => {
            state["label_split"] = json!(s["label_split"].as_f64().map(|v| v as f32))
        }
        "splitter" if s.get("plate").is_some() => {
            let field = if number("plate") == 0 {
                "graph_rect"
            } else {
                "plate_rect"
            };
            update_array(&mut v[field], s, &["left", "top", "right", "bottom"], true);
        }
        "splitter" => {
            if let Some(surface) = state["dock"].get_mut(number("surface") as usize) {
                if s.get("node").is_some() && s.get("fraction").is_none() {
                    if let Some(node) = surface["nodes"].get_mut(number("node") as usize) {
                        if let Some(leaf) = node.get_mut("Leaf") {
                            update_array(&mut leaf["rect"], s, &["left", "top", "right", "bottom"], true);
                        }
                    }
                } else if s.get("fraction").is_some() {
                    if let Some(node) = surface["nodes"].get_mut(number("node") as usize) {
                        for side in ["Horizontal", "Vertical"] {
                            if node.get(side).is_some() {
                                node[side] = json!(s["fraction"].as_f64().map(|v| v as f32));
                            }
                        }
                    }
                } else {
                    update_array(
                        &mut surface["window"],
                        s,
                        &["left", "top", "right", "bottom"],
                        true,
                    );
                }
            }
        }
        _ => {
            let target = if v[what].is_object() { &mut v[what] } else { v };
            for (key, value) in s.as_object().into_iter().flatten() {
                if key != "seq" && key != "ms" {
                    target[key] = value.clone();
                }
            }
        }
    }
}

impl Replay {
    /// Timeline has already sorted and checked sequence order.
    pub(crate) fn numeric(&mut self, seq: u64, ms: u64, d: &Value, values: &[f64], sample: &mut Value) {
        if seq != self.seq.saturating_add(1) { self.state = Value::Null; }
        self.seq = seq;
        self.ms = ms;
        if d["what"] == "pointer" || !self.state.is_object() { return; }
        let fields = d["fields"].as_array().unwrap();
        // Each schema owns a scratch object. Overwrite every field, including nulls.
        for (key, value) in fields[2..].iter().zip(values) {
            sample[key.as_str().unwrap()] = Value::from(*value);
        }
        apply_sample(&mut self.state, d, sample);
    }

    /// Parts of the state that did not change share the bytes of the checkpoint before.
    pub(crate) fn checkpoint(&self, last: Option<&Checkpoint>, paths_only: bool) -> Checkpoint {
        let parts = self.state.as_object().map(|fields| fields.iter().map(|(k, v)| {
            // Path samples only touch the active tab. A regular row can replace hidden views.
            if paths_only && k == "hidden_views" {
                if let Some(previous) = last.and_then(|l| l.parts.as_ref()?.iter().find(|(name,_)| name == k)) {
                    return previous.clone();
                }
            }
            let bytes = serde_json::to_vec(v).unwrap();
            let same = last.and_then(|l| l.parts.as_ref()?.iter().find(|(name, old)| name == k && **old == *bytes));
            (k.clone(), same.map_or_else(|| bytes.into(), |(_, old)| old.clone()))
        }).collect());
        Checkpoint { seq: self.seq, ms: self.ms, parts }
    }

    pub(crate) fn resume(at: &Checkpoint) -> Self {
        let state = at.parts.as_ref().map_or(Value::Null, |parts| Value::Object(parts.iter()
            .map(|(k, bytes)| (k.clone(), serde_json::from_slice(bytes).unwrap())).collect()));
        Self { seq: at.seq, ms: at.ms, state, ..Default::default() }
    }
}

pub(crate) struct Checkpoint {
    seq: u64,
    ms: u64,
    /// None in a gap.
    parts: Option<Vec<(String, std::sync::Arc<[u8]>)>>,
}
