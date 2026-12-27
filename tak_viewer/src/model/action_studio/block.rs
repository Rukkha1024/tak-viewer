//! Store only the edit decisions. Recorded actions and undo history stay out.
use super::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Block {
    version: u32,
    length: f64,
    clips: Vec<Clip>,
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

impl Studio {
    pub const NEWER: &'static str = "편집을 불러오거나 저장할 수 없어요. 뷰어를 업데이트해 주세요.";
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&Block {
            version: 1, length: self.length, clips: self.clips().to_vec(),
            size: self.size, targets: self.targets.clone(),
            zooms: self.zooms().to_vec(), hidden: (*self.state.hidden).clone(),
            visibility: (self.shortcuts,self.mouse,self.singles), zoom: self.zoom_settings(),
            cursor: self.cursor, label: self.label_size,
        }).map_err(|e| e.to_string())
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
            if c.start < end || c.end <= c.start || !(0.5..=16.).contains(&c.speed) { return Err(BAD); }
            end = c.end;
        }
        if b.version != 1 || b.length != self.length || end > self.length || (self.length > 0. && b.clips.is_empty())
            || !level(b.zoom.2) || !(1. ..=256.).contains(&b.cursor.size)
            || !(1. ..=128.).contains(&b.label)
            || b.size.iter().any(|&n| n <= 0.)
            || b.targets.windows(2).any(|w| w[0].0 > w[1].0)
            || b.targets.iter().any(|&(t,p)| !(0. ..=self.length).contains(&t) || zoom::inside(p,b.size)!=p)
            || b.zooms.iter().any(|z| z.start < 0. || z.end <= z.start || z.end > self.length
                || z.level.is_some_and(|l| !level(l))
                || z.aim.is_some_and(|p| zoom::inside(p,b.size) != p)) { return Err(BAD); }
        for action in &mut self.actions {
            if let Some(p) = &mut action.target {
                for i in 0..2 { p[i] *= b.size[i] / self.size[i].max(1.); }
            }
        }
        self.size = b.size;
        self.targets = b.targets;
        (self.shortcuts,self.mouse,self.singles) = b.visibility;
        (self.enabled,self.motion,self.level) = b.zoom;
        self.cursor = b.cursor;
        self.label_size = b.label;
        let unchanged = b.clips == *self.state.clips && b.zooms == *self.state.zooms && b.hidden == *self.state.hidden;
        self.replace(State { clips: Arc::new(b.clips), zooms: Arc::new(b.zooms), hidden: Arc::new(b.hidden) });
        self.restored = !unchanged;
        self.past.clear();
        self.future.clear();
        self.drag = None;
        Ok(())
    }
}

#[test]
fn replay_edit_block() {
    let new = || Studio::new(vec![],60000.,[800.,600.]);
    let mut s = new();
    s.cut(40000.);
    s.remove_clip(1);
    s.add_zoom(2000.);
    s.cursor.show = false;
    let mut restored = new();
    restored.decode(&s.encode().unwrap()).unwrap();
    assert_eq!(restored.output_len(),40000.);
    assert_eq!(restored.encode().unwrap(),s.encode().unwrap());
    assert!(new().decode(br#"{"version":2}"#).unwrap_err().contains("업데이트"));
    assert_eq!(new().decode(b"{"),Err(BAD));
}
