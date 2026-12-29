//! Store only the edit decisions. Recorded actions and undo history stay out.
//! Viewers from v0.134.0 read and write this same version 1. Keep every field they need.
use super::*;
use super::editing::marked;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct SavedClip {
    start: f64,
    end: f64,
    speed: f64,
    removed: bool,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Motion {
    Focused,
    Smooth,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Zoom {
    start: f64,
    end: f64,
    level: Option<f64>,
    aim: Option<Point>,
    disabled: bool,
}

/// Zooms and their settings as saved. This viewer neither shows nor changes them.
#[derive(Clone)]
pub(super) struct Zooms(Vec<Zoom>, (bool, Motion, f64));
impl Default for Zooms {
    fn default() -> Self {
        Self(vec![], (true, Motion::Focused, 2.))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Block {
    version: u32,
    length: f64,
    clips: Vec<SavedClip>,
    zooms: Vec<Zoom>,
    hidden: BTreeSet<u64>,
    size: Point,
    targets: Vec<(f64, Point)>,
    visibility: (bool,bool,bool),
    zoom: (bool,Motion,f64),
    cursor: Cursor,
    label: f32,
}

const BAD: &str = "저장한 편집이 손상됐어요. 원래 녹화에서 다시 편집해 주세요.";

/// What a save holds. Taking one shares the long lists, so any thread can write it later.
#[derive(Clone)]
pub struct Snapshot {
    length: f64,
    size: Point,
    targets: Arc<Vec<(f64, Point)>>,
    zooms: Arc<Zooms>,
    state: State,
    visibility: (bool, bool, bool),
    cursor: Cursor,
    label: f32,
}
/// Only what this window can change.
impl PartialEq for Snapshot {
    fn eq(&self, o: &Self) -> bool {
        self.state == o.state && self.visibility == o.visibility && self.cursor == o.cursor && self.label == o.label
    }
}
impl Snapshot {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let kept = &self.state.clips;
        let save = |c: &Clip, removed| SavedClip { start: c.start, end: c.end, speed: c.speed, removed };
        let mut clips = vec![];
        let mut at = 0.;
        for c in kept.iter() {
            clips.extend(marked(&self.state.dropped, at, c.start).map(|c| save(&c, true)));
            clips.push(save(c, false));
            at = c.end;
        }
        clips.extend(marked(&self.state.dropped, at, self.length).map(|c| save(&c, true)));
        serde_json::to_vec(&Block {
            version: 1, length: self.length, clips,
            size: self.size, targets: self.targets.to_vec(),
            zooms: self.zooms.0.clone(), hidden: (*self.state.hidden).clone(),
            visibility: self.visibility, zoom: self.zooms.1,
            cursor: self.cursor, label: self.label,
        }).map_err(|e| e.to_string())
    }
}

impl Studio {
    pub const NEWER: &'static str = "편집을 불러오거나 저장할 수 없어요. 뷰어를 업데이트해 주세요.";
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            length: self.length, size: self.size, targets: self.targets.clone(), zooms: self.zooms.clone(), state: self.state.clone(),
            visibility: (self.shortcuts, self.mouse, self.singles), cursor: self.cursor, label: self.label_size,
        }
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.snapshot().encode()
    }

    pub fn decode(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
        if v["version"].as_u64().is_some_and(|v| v > 1) {
            return Err(Self::NEWER);
        }
        let b: Block = serde_json::from_value(v).map_err(|_| BAD)?;
        let level = |v| (1.2..=4.).contains(&v);
        let mut end = 0.;
        for c in &b.clips {
            if c.start < end || c.end <= c.start || !SPEEDS.contains(&c.speed) { return Err(BAD); }
            end = c.end;
        }
        if b.version != 1 || b.length != self.length || end > self.length || (self.length > 0. && b.clips.is_empty())
            || !level(b.zoom.2) || !(1. ..=256.).contains(&b.cursor.size)
            || !(1. ..=128.).contains(&b.label)
            || b.size.iter().any(|&n| n <= 0.)
            || b.targets.windows(2).any(|w| w[0].0 > w[1].0)
            || b.targets.iter().any(|&(t,p)| !(0. ..=self.length).contains(&t) || inside(p,b.size)!=p)
            || b.zooms.iter().any(|z| z.start < 0. || z.end <= z.start || z.end > self.length
                || z.level.is_some_and(|l| !level(l))
                || z.aim.is_some_and(|p| inside(p,b.size) != p)) { return Err(BAD); }
        let [clips, dropped] = [false, true].map(|gone| b.clips.iter().filter(|c| c.removed == gone)
            .map(|c| Clip { start: c.start, end: c.end, speed: c.speed }).collect::<Vec<_>>());
        if clips.is_empty() && self.length > 0. { return Err(BAD); }
        for action in &mut self.actions {
            if let Some(p) = &mut action.target {
                for i in 0..2 { p[i] *= b.size[i] / self.size[i].max(1.); }
            }
        }
        self.size = b.size;
        self.targets = Arc::new(b.targets);
        (self.shortcuts,self.mouse,self.singles) = b.visibility;
        self.zooms = Arc::new(Zooms(b.zooms, b.zoom));
        self.cursor = b.cursor;
        self.label_size = b.label;
        let next = State { clips: Arc::new(clips), dropped: Arc::new(dropped), hidden: Arc::new(b.hidden) };
        let unchanged = next == self.state;
        self.replace(next);
        self.restored = !unchanged;
        self.past.clear();
        self.future.clear();
        self.drag = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const LENGTH: f64 = 60000.;
    fn new() -> Studio {
        Studio::new(vec![], LENGTH, [800., 600.])
    }
    fn saved(s: &Studio) -> Value {
        serde_json::from_slice(&s.encode().unwrap()).unwrap()
    }
    /// What v0.134.0 to v0.152.0 wrote: zooms made from clicks, one set by hand, own zoom settings.
    fn old() -> Value {
        json!({"version":1,"length":LENGTH,
            "clips":[{"start":0.0,"end":8000.0,"speed":2.0,"removed":false},{"start":11000.0,"end":LENGTH,"speed":1.0,"removed":false}],
            "zooms":[{"start":350.0,"end":2500.0,"level":null,"aim":null,"disabled":false},
                {"start":9000.0,"end":12345.678901234567,"level":3.3,"aim":[100.1,200.2],"disabled":true}],
            "hidden":[7],"size":[800.0,600.0],"targets":[[1000.0,[10.0,20.0]]],"visibility":[true,true,false],
            "zoom":[false,"Smooth",2.5],"cursor":{"show":true,"size":50.0,"idle":true,"effect":"Filled"},"label":30.0})
    }

    #[test]
    fn replay_edit_block() {
        let mut s = new();
        s.cut(40000.);
        s.remove_clip(1);
        s.cursor.show = false;
        let mut restored = new();
        restored.decode(&s.encode().unwrap()).unwrap();
        assert_eq!(restored.output_len(), 40000.);
        assert_eq!(restored.encode().unwrap(), s.encode().unwrap());
        assert!(new().decode(br#"{"version":2}"#).unwrap_err().contains("업데이트"));
        assert_eq!(new().decode(b"{"), Err(BAD));
    }

    #[test]
    fn saved_zooms_are_ignored_and_survive_a_new_save() {
        let old = old();
        let mut s = new();
        s.decode(old.to_string().as_bytes()).unwrap();
        // Cuts, speeds and display settings play as before.
        assert_eq!(s.output_len(), 4000. + 49000.);
        assert_eq!((s.recorded_at(4000.), s.label_size, s.singles), (11000., 30., false));
        assert!(s.edited());
        assert_eq!(saved(&s), old);
        // Another edit changes only what it is about.
        assert!(s.restore(1));
        let new = saved(&s);
        for key in ["zooms", "zoom", "targets", "hidden", "size", "cursor", "label", "visibility"] {
            assert_eq!(new[key], old[key], "{key}");
        }
        assert_eq!(new["clips"][0]["end"], 11000.);
    }

    #[test]
    fn only_zooms_saved_is_not_an_edit_here() {
        let mut only = old();
        let plain = saved(&new());
        for key in ["clips", "hidden", "visibility", "cursor", "label"] {
            only[key] = plain[key].clone();
        }
        let mut s = new();
        s.decode(only.to_string().as_bytes()).unwrap();
        assert!(!s.edited());
        assert_eq!(saved(&s)["zooms"], old()["zooms"]);
    }

    #[test]
    fn older_viewers_can_read_a_new_save() {
        let mut s = Studio::new(vec![Action { seq: 1, start: 5., length: 0., who: Who::Mouse,
            keys: String::new(), caption: String::new(), target: Some([3., 4.]) }], LENGTH, [800., 600.]);
        s.extract(1000., 2000.);
        // Every field that v0.152.0 asks for, with the types and limits it checks.
        assert_eq!(saved(&s), json!({"version":1,"length":LENGTH,
            "clips":[{"start":0.0,"end":1000.0,"speed":1.0,"removed":false},{"start":2000.0,"end":LENGTH,"speed":1.0,"removed":false}],
            "zooms":[],"hidden":[],"size":[800.0,600.0],"targets":[[5.0,[3.0,4.0]]],"visibility":[true,true,true],
            "zoom":[true,"Focused",2.0],"cursor":{"show":true,"size":38.0,"idle":false,"effect":"Ring"},"label":22.0}));
    }

    /// A part that the file marks as removed keeps its bounds and its speed through any other edit.
    #[test]
    fn a_part_saved_as_removed_is_not_lost() {
        let mut row = old();
        row["clips"] = json!([{"start":0.0,"end":1000.0,"speed":1.0,"removed":false},
            {"start":1000.0,"end":2000.0,"speed":4.0,"removed":true},{"start":2000.0,"end":LENGTH,"speed":1.0,"removed":false}]);
        let open = || { let mut s = new(); s.decode(row.to_string().as_bytes()).unwrap(); s };
        let mut s = open();
        assert_eq!((s.output_len(), s.kept(1500.)), (LENGTH - 1000., false));
        s.label_size = 40.;
        assert_eq!(saved(&s)["clips"], row["clips"]);
        assert!(s.cut(30000.) && s.set_speed(0, 2.));
        assert_eq!(saved(&s)["clips"][1], row["clips"][1]);
        // It comes back as it was.
        assert_eq!(s.restored_time(1), 250.);
        assert!(s.restore(1));
        assert_eq!(s.clips()[1], Clip { start: 1000., end: 2000., speed: 4. });
        assert!(saved(&s)["clips"].as_array().unwrap().iter().all(|c| c["removed"] == false));
        assert!(s.undo());
        assert_eq!(saved(&s)["clips"][1], row["clips"][1]);
        // More time removed around it: only what was marked keeps its own speed.
        let mut s = open();
        assert!(s.extract(600., 3000.));
        assert_eq!(saved(&s)["clips"], json!([{"start":0.0,"end":600.0,"speed":1.0,"removed":false},
            {"start":1000.0,"end":2000.0,"speed":4.0,"removed":true},{"start":3000.0,"end":LENGTH,"speed":1.0,"removed":false}]));
        assert!(s.restore(1));
        assert_eq!(s.clips(), [Clip { start: 0., end: 1000., speed: 1. }, Clip { start: 1000., end: 2000., speed: 4. },
            Clip { start: 2000., end: LENGTH, speed: 1. }]);
        // Two pieces of it are missing. One comes back, the other keeps its speed.
        let mut s = open();
        assert!(s.trim(0, 0., 1500.) && s.extract(1100., 1300.) && s.restore(1));
        assert_eq!(s.clips()[1], Clip { start: 1100., end: 1300., speed: 4. });
        assert_eq!(saved(&s)["clips"][3], json!({"start":1500.0,"end":2000.0,"speed":4.0,"removed":true}));
        // A trim over a piece of it leaves the rest marked.
        let mut s = open();
        assert!(s.trim(0, 0., 1400.));
        assert_eq!(saved(&s)["clips"][1], json!({"start":1400.0,"end":2000.0,"speed":4.0,"removed":true}));
        let bytes = s.encode().unwrap();
        let mut again = new();
        again.decode(&bytes).unwrap();
        assert_eq!(again.encode().unwrap(), bytes);
        // At both ends of the recording.
        row["clips"] = json!([{"start":0.0,"end":1000.0,"speed":4.0,"removed":true},
            {"start":1000.0,"end":2000.0,"speed":1.0,"removed":false},{"start":2000.0,"end":LENGTH,"speed":2.0,"removed":true}]);
        let mut s = new();
        s.decode(row.to_string().as_bytes()).unwrap();
        assert_eq!(saved(&s)["clips"], row["clips"]);
        assert!(s.restore(1) && s.restore(0));
        assert_eq!(s.clips().iter().map(|c| c.speed).collect::<Vec<_>>(), [4., 1., 2.]);
    }

    /// Files from other programs may hold parts shorter than any cut makes now. They open and play.
    #[test]
    fn short_parts_in_a_file_open_and_play() {
        let mut row = old();
        row["clips"] = json!([{"start":0.0,"end":1.0,"speed":1.0,"removed":false},{"start":1.0,"end":1.25,"speed":2.0,"removed":false},
            {"start":1.25,"end":LENGTH,"speed":1.0,"removed":false}]);
        let mut s = new();
        s.decode(row.to_string().as_bytes()).unwrap();
        assert_eq!(saved(&s)["clips"], row["clips"]);
        assert_eq!((s.output_at(1.25), s.recorded_at(1.125), s.advance(0., 2., 1.)), (1.125, 1.25, 2.125));
    }

    #[test]
    fn a_part_saved_as_removed_can_come_back() {
        let mut row = old();
        row["clips"] = json!([{"start":0.0,"end":8000.0,"speed":1.0,"removed":false},
            {"start":8000.0,"end":11000.0,"speed":1.0,"removed":true},{"start":11000.0,"end":LENGTH,"speed":1.0,"removed":false}]);
        let mut s = new();
        s.decode(row.to_string().as_bytes()).unwrap();
        assert_eq!(s.output_len(), LENGTH - 3000.);
        assert_eq!(s.joint(1), Joint::Removed(3000.));
        assert!(s.restore(1));
        assert_eq!(s.output_len(), LENGTH);
        for clip in row["clips"].as_array_mut().unwrap() { clip["removed"] = json!(true); }
        assert_eq!(new().decode(row.to_string().as_bytes()), Err(BAD));
    }
}
