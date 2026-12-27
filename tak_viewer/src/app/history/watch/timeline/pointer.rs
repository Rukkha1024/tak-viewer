//! Build once on the recording loader. Seek without walking the log.
use super::{Timeline, Value};
use std::borrow::Cow;
use eframe::egui::{pos2, vec2, CursorIcon, Pos2, Rect};

#[derive(Clone, Copy, Debug)]
pub(in crate::app::history::watch) struct Pointer {
    pub pos: Option<Pos2>,
    pub shape: CursorIcon,
    pub buttons: u8,
    pub estimated: bool,
}

struct Key {
    ms: u64,
    pointer: Pointer,
    linear: bool,
}

pub(super) struct Track(Vec<Key>);

fn field(d: &Value, name: &str) -> Option<f32> {
    let row = &d["samples"][0];
    let v = if row.is_array() {
        &row[d["fields"].as_array()?.iter().position(|k| k == name)?]
    } else { &row[name] };
    v.as_f64().map(|x| x as f32).filter(|x| x.is_finite())
}

impl Track {
    pub(super) fn new(rows: &[(u64, Value)]) -> Self {
        let mut keys = vec![];
        for (ms, row) in rows {
            let d = &row["details"];
            if row["kind"] != "path" || d["what"] != "pointer" { continue; }
            let pos = field(d, "x").zip(field(d, "y")).map(|(x,y)| pos2(x,y));
            let shape = field(d, "shape").and_then(|id| CursorIcon::ALL.get(id as usize)).copied().unwrap_or_default();
            let buttons = field(d, "buttons").unwrap_or_default() as u8;
            keys.push(Key { ms: *ms, pointer: Pointer { pos, shape, buttons, estimated: false }, linear: true });
        }
        if keys.is_empty() { keys = estimate(rows.iter().map(|(t,r)| (*t,Cow::Borrowed(r))), &Default::default(), &Default::default()); }
        Self(keys)
    }

    fn at(&self, ms: u64) -> Pointer {
        let i = self.0.partition_point(|k| k.ms <= ms);
        let Some(a) = i.checked_sub(1).map(|j| &self.0[j]) else {
            return Pointer { pos: None, shape: CursorIcon::Default, buttons: 0, estimated: false };
        };
        let mut p = a.pointer;
        let Some(b) = self.0.get(i) else { return p };
        let (Some(from), Some(to)) = (p.pos, b.pointer.pos) else { return p };
        let delta = to - from;
        let length = delta.length();
        let span = (b.ms - a.ms) as f32;
        let left = (b.ms - ms) as f32;
        let pos = if !p.estimated {
            // Preserve rests. Never change buttons or icon ahead of the stamp.
            from + delta * (1. - left / span.min(48.)).max(0.)
        } else if b.linear {
            from + delta * (1. - left / span)
        } else {
            let duration = (260. + length * 1.1).clamp(320., 900.).min(span);
            let t = (1. + (60. - left) / duration).clamp(0., 1.);
            let ease = t*t*t*(t*(6.*t - 15.) + 10.);
            let h = (std::f32::consts::PI * ease).sin() * 46_f32.min(length * 0.1);
            from + delta * ease + vec2(-delta.y, delta.x).normalized() * h
        };
        p.pos = Some(pos);
        p
    }
}

impl super::Film {
    pub(in crate::app::history::watch) fn project_old(&mut self, targets: &std::collections::BTreeMap<u64,Pos2>, scenes: &std::collections::BTreeMap<u64,Rect>) {
        if self.pointer.len()==1 && self.pointer[0].1.pointer.0.first().is_some_and(|k| k.pointer.estimated) {
            // Stream packed camera positions during old mouse drags.
            let mut drag=None;
            let rows=self.stamps.iter().filter_map(|s| {
                if s.schema==u32::MAX {
                    let row=&self.rows[s.offset as usize].1;
                    if row["kind"]=="camera_start" && row["source"]["by"]=="mouse" {
                        let d=&row["details"];
                        drag=Some((&d["context"]["view"],&d["gesture"]));
                    } else if row["kind"]=="camera_end" { drag=None; }
                    return Some((s.ms,Cow::Borrowed(row)));
                }
                let (view,gesture)=drag?;
                let d=&self.samples.schemas[s.schema as usize];
                if d["what"]!="camera" || &d["view"]!=view { return None; }
                let values=&self.samples.numbers[s.offset as usize..];
                let sample=Value::Object(d["fields"].as_array()?[2..].iter().zip(values)
                    .map(|(k,n)|(k.as_str().unwrap().to_owned(),Value::from(*n))).collect());
                Some((s.ms,Cow::Owned(serde_json::json!({"kind":"path",
                    "details":{"what":"camera","gesture":gesture,"samples":[sample]}}))))
            });
            self.pointer[0].1.pointer = Track(estimate(rows,targets,scenes));
        }
    }

    pub(in crate::app::history::watch) fn overlay(&self, ms:u64) -> Option<crate::ui::replay::Pointer> {
        let p = self.pointer_at(ms);
        let point = |p: Pos2| [p.x as f64,p.y as f64];
        let i = self.pointer.partition_point(|(t,_)| *t<=ms).saturating_sub(1);
        let keys = &self.pointer[i].1.pointer.0;
        let end = keys.partition_point(|k| k.ms <= ms);
        let start = keys.partition_point(|k| k.ms < ms.saturating_sub(480));
        let ring = |keys: &[Key], from: usize, to: usize, first: bool| (from..to).rev().find_map(|i| {
            if i==0 && !first { return None; }
            let k = &keys[i];
            let previous = if i==0 {0} else {keys[i-1].pointer.buttons};
            (k.pointer.buttons & !previous != 0).then_some((point(k.pointer.pos?), (ms-k.ms) as f64))
        });
        // The first key repeats the last one of the block before.
        let click = ring(keys,start,end,i==0).or_else(|| {
            let before = &self.pointer[i.checked_sub(1).filter(|_| start==0)?].1.pointer.0;
            ring(before,before.partition_point(|k| k.ms < ms.saturating_sub(480)),before.len(),i==1)
        });
        let idle_ms = keys[..end].last().filter(|k| k.pointer.pos==p.pos).map_or(0.,|k| (ms-k.ms) as f64);
        Some(crate::ui::replay::Pointer { at: point(p.pos?), shape:p.shape, pressed:p.buttons!=0, idle_ms, click })
    }
}
impl Timeline {
    pub(in crate::app::history::watch) fn pointer_at(&self, ms: u64) -> Pointer {
        self.pointer.at(ms)
    }
}

fn estimate<'a>(rows: impl Iterator<Item=(u64,Cow<'a,Value>)>, targets: &std::collections::BTreeMap<u64,Pos2>,
               scenes: &std::collections::BTreeMap<u64,Rect>) -> Vec<Key> {
    let mut keys = vec![];
    let mut at = pos2(620., 470.);
    let mut camera: Option<(Option<u64>, Pos2, [f32;5])> = None;
    let mut released = None;
    let mut scene: Option<Rect> = None;
    let key = |ms, pos, pressed: bool, linear| Key { ms, linear, pointer: Pointer {
        pos: Some(pos), shape: CursorIcon::Default, buttons: pressed as u8, estimated: true,
    }};
    for (ms, row) in rows {
        let row=row.as_ref();
        let d = &row["details"];
        let src = &row["source"];
        let kind = row["kind"].as_str().unwrap_or("");
        if super::super::actions::record_switch(row) { continue; }
        if (kind != "path" && src["by"] != "mouse") || matches!(kind, "state" | "notice" | "stop" | "start") { continue; }
        if kind == "path" {
            let Some((gesture, from, base)) = camera else { continue };
            if d["what"] != "camera" || d["gesture"].as_u64() != gesture { continue; }
            let offset = |name, zero| field(d, name).unwrap_or(zero) - zero;
            let [yaw, pitch, x, y, z] = base;
            let dx = -190.*offset("yaw", yaw) - 420.*offset("px", x) + 300.*offset("pz", z);
            let dy = 190.*offset("pitch", pitch) + 420.*offset("py", y);
            let point: Pos2 = from + vec2(dx, dy);
            at = scene.map_or(point, |r| r.shrink(12.).clamp(point));
            keys.push(key(ms, at, true, true));
            continue;
        }
        if let Some(end) = released.take() {
            if end < ms { keys.push(key(end, at, false, true)); }
        }
        if kind == "camera_start" {
            scene = scenes.get(&ms).copied().filter(|r| r.width()>24. && r.height()>24.);
            if let Some(r) = scene { at = r.shrink(12.).clamp(at); }
            let c = &d["before"];
            let n = |v: &Value| v.as_f64().unwrap_or_default() as f32;
            let p = &c["pivot"];
            camera = Some((d["gesture"].as_u64(), at, [n(&c["yaw"]), n(&c["pitch"]), n(&p[0]), n(&p[1]), n(&p[2])]));
        } else if kind == "camera_end" { camera = None; }
        if kind == "selection" { at = targets.get(&ms).copied().unwrap_or(at); }
        if let Some(rect) = src["rect"].as_array().filter(|a| a.len()==4) {
            if let (Some(l),Some(t),Some(r),Some(b)) = (rect[0].as_f64(),rect[1].as_f64(),rect[2].as_f64(),rect[3].as_f64()) {
                at = pos2((l+r) as f32 * 0.5, (t+b) as f32 * 0.5);
            }
        }
        if let Some(pos) = src["pos"].as_array().filter(|a| a.len() == 2) {
            if let (Some(x),Some(y)) = (pos[0].as_f64(),pos[1].as_f64()) { at = pos2(x as f32,y as f32); }
        }
        let end = kind.ends_with("_end");
        keys.push(key(ms, at, !end, end));
        if !end && !(kind.ends_with("_start") && d["gesture"].is_u64()) { released = Some(ms.saturating_add(180)); }
    }
    if let Some(end) = released { keys.push(key(end, at, false, true)); }
    let start = keys.first().map_or(pos2(620.,470.), |_| pos2(620.,520.));
    keys.insert(0, key(0, start, false, false));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_orbit_and_selection_are_estimates() {
        let track = Track::new(&[
            (100, json!({"kind":"camera_start","source":{"by":"mouse"},"details":{"gesture":1,"before":{"yaw":1}}})),
            (160, json!({"kind":"path","source":{"by":"mouse"},"details":{"what":"camera","gesture":1,
                "fields":["seq","ms","yaw"],"samples":[[2,160,0.5]]}})),
            (200, json!({"kind":"camera_end","source":{"by":"mouse"},"details":{"after":{
                "yaw":0,"pitch":0,"pivot":[1,1,0],"distance":3}}})),
            (1200, json!({"kind":"selection","source":{"by":"mouse"},"details":{"data":{"parts":[
                {"data":{"data":{"change":{"after":{"markers":["LASI","LWRA"]}}}}}]}}})),
        ]);
        let p = track.at(130);
        assert!(p.estimated && p.buttons != 0);
        assert_eq!(p.pos,Some(pos2(667.5,470.)));
        assert_eq!(track.at(1200).pos,track.at(200).pos);
        assert_eq!(track.at(1400).buttons,0);
    }

    #[test]
    fn interpolate_only_inside_and_step_buttons() {
        let row = |ms, x: Value, buttons| (ms, json!({"kind":"path","details":{
            "what":"pointer","fields":["seq","ms","x","y","shape","buttons"],
            "samples":[[1,ms,x,4,4,buttons]]}}));
        let track = Track::new(&[row(10,json!(2),0),row(30,json!(8),1),row(40,Value::Null,0),row(50,json!(3),0)]);
        assert!(track.at(9).pos.is_none());
        assert_eq!(track.at(20).pos, Some(pos2(5.,4.)));
        assert_eq!(track.at(20).shape, CursorIcon::PointingHand);
        assert_eq!(track.at(20).buttons, 0);
        assert_eq!(track.at(30).buttons, 1);
        assert!(track.at(45).pos.is_none());
        assert!(!track.at(50).estimated);
        assert!(Track::new(&[]).at(0).estimated);
    }
}
