use crate::model::action_replay::{Checkpoint, Replay, Through};
use serde_json::Value;
use std::{io::{BufRead, BufReader}, path::Path};

const STEP: usize = 512;
mod pointer;

const DAMAGED: &str = "녹화 내용을 읽을 수 없어요. 다른 녹화 파일을 골라 주세요.";

// The writer ends a complete log with a short stop row. Don't fold every
// recording in Downloads just to open the chooser.
pub(super) fn length(path: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(4096);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let last = tail.rsplit(|b| *b == b'\n').find(|line| !line.is_empty())?;
    let row: Value = serde_json::from_slice(last).ok()?;
    row["elapsed_ms"].as_u64()
}

pub(super) struct Cue {
    pub ms: u64,
    pub text: String,
    pub key: bool,
    program: bool,
}

// Keep the existing interpolation and legacy estimator. Adjacent blocks
// share their boundary key, so interpolation across a block stays exact.
struct Timeline { pointer: pointer::Track }

#[derive(Default)]
struct PointerBlocks {
    blocks: Vec<(u64, Timeline)>,
    pending: Vec<(u64, Value)>,
}

impl PointerBlocks {
    fn add(&mut self, ms: u64, row: Value) {
        self.pending.push((ms, row));
        if self.pending.len() == 1025 {
            self.flush();
            let last = self.pending.pop().unwrap();
            self.pending.clear();
            self.pending.push(last);
        }
    }
    fn flush(&mut self) {
        self.blocks.push((self.pending[0].0, Timeline { pointer: pointer::Track::new(&self.pending) }));
    }
}

#[derive(Clone, Copy)]
struct Stamp {
    seq: u64,
    ms: u64,
    schema: u32,
    offset: u32,
}

#[derive(Default)]
struct Samples {
    schemas: Vec<Value>,
    scratch: Vec<Value>,
    known: std::collections::HashMap<String, usize>,
    numbers: Vec<f64>,
}

impl Samples {
    /// One lookup per line of the log, not per sample.
    fn schema(&mut self, d: &Value, keys: &Value) -> usize {
        *self.known.entry(format!("{} {} {keys}", d["view"], d["what"])).or_insert_with(|| {
            self.scratch.push(serde_json::json!({}));
            self.schemas.push(serde_json::json!({"what":d["what"],"view":d["view"],"fields":keys}));
            self.schemas.len()-1
        })
    }

    fn add(&mut self, d: &Value, sample: &Value, line: &mut Option<usize>, stamps: &mut Vec<Stamp>) -> Result<(), String> {
        let seq = sample.get(0).unwrap_or_else(|| &sample["seq"]).as_u64().ok_or(DAMAGED)?;
        let ms = sample.get(1).unwrap_or_else(|| &sample["ms"]).as_u64().ok_or(DAMAGED)?;
        let fields;
        let keys = if let Some(map) = sample.as_object() {
            fields = Value::Array(["seq","ms"].into_iter().map(Value::from)
                .chain(map.keys().filter(|k| !matches!(k.as_str(), "seq"|"ms")).cloned().map(Value::from)).collect());
            &fields
        } else { &d["fields"] };
        let names = keys.as_array().ok_or(DAMAGED)?;
        if (line.is_none() || !sample.is_array())
            && (keys[0] != "seq" || keys[1] != "ms" || names.iter().any(|k| !k.is_string()))
            || sample.as_array().is_some_and(|a| a.len() != names.len()) { return Err(DAMAGED.into()); }
        let index = match *line {
            Some(i) if sample.is_array() => i,
            _ if sample.is_array() => *line.insert(self.schema(d, keys)),
            _ => self.schema(d, keys),
        };
        stamps.push(Stamp { seq, ms, schema: index as u32, offset: self.numbers.len().try_into().map_err(|_| "녹화가 너무 커요. 짧은 녹화를 골라 주세요.")? });
        for (i,k) in names.iter().enumerate().skip(2) {
            let n = sample.get(i).unwrap_or_else(|| &sample[k.as_str().unwrap()]);
            self.numbers.push(if n.is_null() { f64::NAN } else { n.as_f64().ok_or(DAMAGED)? });
        }
        Ok(())
    }

    fn apply(&mut self, at: Stamp, rows: &[(u64, Value)], replay: &mut Replay) {
        if at.schema == u32::MAX {
            replay.push(&rows[at.offset as usize].1, Through::Millis(u64::MAX));
        } else {
            let d = &self.schemas[at.schema as usize];
            replay.numeric(at.seq, at.ms, d, &self.numbers[at.offset as usize..], &mut self.scratch[at.schema as usize]);
        }
    }
}

pub(super) struct Film {
    pointer: Vec<(u64, Timeline)>,
    stamps: Vec<Stamp>,
    samples: Samples,
    activity: Vec<u64>,
    pub rows: Vec<(u64, Value)>,
    checkpoints: Vec<Checkpoint>,
    cursor: usize,
    replay: Replay,
    pub cues: Vec<Cue>,
    pub duration: u64,
    pub first_edit: Option<u64>,
    /// Rows between a lost line and the next full state.
    pub(super) gaps: Vec<(usize, usize)>,
    pub(super) dropped: Option<(u64,u64)>,
    pub known: bool,
    pub cut: bool,
    pub incomplete_edits: usize,
}

fn caption(row: &Value, ms: u64) -> Option<Cue> {
    let kind = row["kind"].as_str()?;
    if matches!(kind, "state" | "path" | "edit_result") { return None; }
    let source = &row["source"];
    let shortcut = source["shortcut"].as_str();
    let key = shortcut.is_some() || source["by"] == "keyboard";
    let who = match source["actor"].as_str() {
        Some("user") if key => shortcut.map_or("Keyboard".into(), |s| format!("Key {s}")),
        Some("user") if source["by"] == "mouse" => "Mouse".into(),
        Some("agent") => "Agent · Command".into(),
        Some("program") => "Viewer".into(),
        Some("user") => "User".into(),
        _ => "Unknown".into(),
    };
    let what = match kind {
        "playback_start" => "Playback started",
        "playback_end" => "Playback stopped",
        _ => row["text"].as_str()?.split(" [").next()?,
    };
    let warning = if edit(row) { " · Edit not shown" } else { "" };
    Some(Cue { ms, text: format!("{who} · {what}{warning}"), key, program: source["actor"] == "program" })
}

fn edit(row: &Value) -> bool {
    row["kind"] == "edit_request" || crate::app::edit::watch::changes(row).next().is_some()
}

impl Film {
    #[allow(dead_code)]
    pub(in crate::app::history::watch) fn pointer_at(&self, ms: u64) -> pointer::Pointer {
        let i = self.pointer.partition_point(|(t,_)| *t <= ms);
        self.pointer[i.saturating_sub(1)].1.pointer_at(ms)
    }
    #[cfg(test)]
    pub fn count(&self) -> usize { self.stamps.len() }

    #[cfg(test)]
    pub fn time_of(&self, seq: u64) -> u64 {
        self.stamps.iter().find(|r| r.seq == seq).unwrap().ms
    }

    #[cfg(test)]
    pub fn read(path: &Path) -> Result<Self, String> {
        Self::load(crate::storage::recordings::input(path, None)?)
    }

    pub fn load(input: impl std::io::Read) -> Result<Self, String> {
        let mut rows = Vec::new();
        let mut samples = Samples::default();
        let mut stamps = Vec::new();
        let mut cut = false;
        let mut join = crate::model::action_replay::markers::Join::default();
        let mut lines = BufReader::new(input).split(b'\n').peekable();
        while let Some(line) = lines.next() {
            let line = line.map_err(|_| DAMAGED)?;
            let row: Value = match serde_json::from_slice(&line) {
                Ok(row) => row,
                // The viewer was closed while writing.
                Err(_) if !rows.is_empty() && lines.peek().is_none() => { cut = !line.is_empty(); break; }
                Err(_) => return Err(DAMAGED.into()),
            };
            let Some(row) = join.push(row) else { continue };
            if row["kind"] == "path" {
                let d = &row["details"];
                let mut schema = None;
                for s in d["samples"].as_array().ok_or(DAMAGED)? {
                    samples.add(d, s, &mut schema, &mut stamps)?;
                }
            } else {
                let ms = row["elapsed_ms"].as_u64().ok_or(DAMAGED)?;
                let seq = row["seq"].as_u64().ok_or(DAMAGED)?;
                stamps.push(Stamp { ms, seq, schema: u32::MAX, offset: rows.len() as u32 });
                rows.push((ms, row));
            }
        }
        cut |= rows.last().is_none_or(|(_,r)| r["kind"] != "stop");
        stamps.sort_unstable_by_key(|s| s.seq);
        // A full state immediately after a lost row can repair the screen
        // without revealing whether the missing action changed a marker.
        let lost_seq = stamps.iter().enumerate().position(|(i, s)| s.seq != i as u64 + 1);
        if rows.first().is_some_and(|(_, row)| row["details"]["format"].as_u64() > Some(2)) {
            return Err("새 버전에서 녹화했어요. 뷰어를 업데이트해 주세요.".into());
        }
        if rows.first().is_none_or(|(_, row)| row["details"]["format"] != 2) {
            return Err("이전 형식은 재생할 수 없어요. 0.129.0 이상에서 만든 녹화를 골라 주세요.".into());
        }
        let mut checkpoints = Vec::new();
        let mut replay = Replay::default();
        let mut cues = Vec::new();
        let mut duration = 0;
        let mut first_edit = None;
        let mut gaps: Vec<(usize, usize)> = Vec::new();
        let mut inside = false;
        let mut pointer = PointerBlocks::default();
        let mut activity = Vec::new();
        let mut paths_only = false;
        for (i, stamp) in stamps.iter_mut().enumerate() {
            if i % STEP == 0 {
                checkpoints.push(replay.checkpoint(checkpoints.last(), paths_only));
                paths_only = true;
            }
            paths_only &= stamp.schema != u32::MAX;
            duration = duration.max(stamp.ms);
            stamp.ms = duration;
            samples.apply(*stamp, &rows, &mut replay);
            let lost = !replay.state.is_object();
            if lost && !inside { gaps.push((i, usize::MAX)); }
            if !lost && inside { gaps.last_mut().unwrap().1 = i; }
            inside = lost;
            if stamp.schema != u32::MAX {
                let d = &samples.schemas[stamp.schema as usize];
                if d["what"] == "pointer" {
                    let values = &samples.numbers[stamp.offset as usize..];
                    let obj = Value::Object(d["fields"].as_array().unwrap()[2..].iter().zip(values)
                        .map(|(k,n)| (k.as_str().unwrap().to_owned(), Value::from(*n))).collect());
                    pointer.add(duration, serde_json::json!({"kind":"path","details":{"what":"pointer","samples":[obj]}}));
                } else { activity.push(duration); }
                continue;
            }
            activity.push(duration);
            let (ms, row) = &mut rows[stamp.offset as usize];
            *ms = duration;
            if edit(row) { first_edit.get_or_insert(duration); }
            if row["kind"] == "playback_wrap" { continue; }
            if let Some(cue) = caption(row, *ms) {
                // The viewer's own message must not hide who did it.
                match cues.last_mut().filter(|c: &&mut Cue| cue.program && !c.program && cue.ms - c.ms < 1500) {
                    Some(c) => {
                        let what = cue.text.trim_start_matches("Viewer · ");
                        if !c.text.contains(what) { c.text = format!("{}\n{what}", c.text); }
                    }
                    None => cues.push(cue),
                }
            }
        }
        if pointer.pending.is_empty() {
            pointer.blocks.push((0, Timeline { pointer: pointer::Track::new(&rows) }));
        } else { pointer.flush(); }
        let dropped = lost_seq.into_iter().chain(gaps.first().map(|g| g.0)).min()
            .map(|i| (stamps[i].ms, stamps[i].seq));
        Ok(Self { pointer: pointer.blocks, stamps, samples, activity, rows, checkpoints, cursor: 0, replay: Replay::default(), cues, duration, first_edit, gaps, dropped, known: true, cut, incomplete_edits: join.missing() })
    }

    // Fold numeric frame and camera samples too. Omitting them creates false gaps
    // and projects old marker picks with the wrong camera.
    pub(super) fn apply_through(&mut self, cursor:&mut usize, replay:&mut Replay, seq:u64) {
        while let Some(stamp)=self.stamps.get(*cursor).filter(|s|s.seq<=seq) {
            self.samples.apply(*stamp,&self.rows,replay);
            *cursor+=1;
        }
    }

    pub fn seek(&mut self, ms: u64) -> &Value {
        let mut end = self.stamps.partition_point(|s| s.ms <= ms);
        self.known = true;
        if let Some(&(from, to)) = self.gaps.iter().find(|(from, to)| *from < end && end <= *to) {
            let _ = to;
            end = from;
            self.known = false;
        }
        if self.cursor > end || end - self.cursor > STEP {
            let block = end.saturating_sub(1) / STEP;
            self.replay = Replay::resume(&self.checkpoints[block]);
            self.cursor = block * STEP;
        }
        for stamp in &self.stamps[self.cursor..end] {
            self.samples.apply(*stamp, &self.rows, &mut self.replay);
        }
        self.cursor = end;
        &self.replay.state
    }

    pub fn advance(&self, from: f64, delta: f64, skip: bool) -> f64 {
        let mut to = from + delta;
        if skip {
            let i = self.activity.partition_point(|ms| *ms <= from as u64);
            if let Some(next) = self.activity.get(i) {
                let limit = self.activity[i.saturating_sub(1)] as f64 + 2000.;
                if to >= limit && (*next as f64) > limit { to = *next as f64; }
            }
        }
        to.min(self.duration as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_drag_uses_packed_camera_samples() {
        let dir=tak_core::test_support::TempDir::new("old_drag");
        let path=dir.join("actions.jsonl");
        let rows=[
            json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}),
            json!({"kind":"camera_start","seq":2,"elapsed_ms":100,"source":{"by":"mouse"},
                "details":{"gesture":1,"context":{"view":1},"before":{"yaw":1}}}),
            json!({"kind":"path","seq":3,"details":{"view":1,"what":"camera","gesture":1,
                "fields":["seq","ms","yaw"],"samples":[[3,160,0.5]]}}),
            json!({"kind":"camera_end","seq":4,"elapsed_ms":200,"source":{"by":"mouse"},
                "details":{"gesture":1,"before":{"yaw":1},"after":{"yaw":0.5}}}),
        ];
        std::fs::write(&path,rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let mut film=Film::read(&path).unwrap();
        let studio=super::super::actions::build(&mut film,&Default::default(),&Default::default());
        assert_eq!(studio.actions()[0].caption,"Turned the view");
        assert_eq!(film.pointer_at(130).pos.unwrap().x,667.5);
    }

    #[test]
    fn z3_mixed_columns_jump_like_plain_replay() {
        let dir = tak_core::test_support::TempDir::new("columns");
        let log = dir.join("actions.jsonl");
        let mut rows = vec![json!({"seq":1,"elapsed_ms":0,"kind":"start",
            "details":{"format":2,"state":{"views":[{"camera":{}}],"hidden_views":[{"layout_tab":2}]}}})];
        for i in 0..600 {
            let mut seq = 2 + i*3;
            if i == 300 {
                rows.push(json!({"kind":"state","seq":seq,"elapsed_ms":seq,
                    "details":{"full":true,"state":{"views":[{"camera":{}}],"hidden_views":[{"layout_tab":3}]}}}));
            }
            if i >= 300 { seq += 1; }
            let key = if i%2 == 0 { "pitch" } else { "yaw" };
            rows.push(json!({"kind":"path","seq":seq,"details":{"what":"camera","view":1,
                "fields":["seq","ms",key],"samples":[[seq,seq,i],
                {"seq":seq+1,"ms":seq+1,"distance":i+1},[seq+2,seq+2,null]]}}));
        }
        std::fs::write(&log, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let mut film = Film::read(&log).unwrap();
        for ms in [1799, 3, 1030, 517, 512, 2, 1801] {
            let mut plain = Replay::default();
            for row in &rows { plain.push(row, Through::Millis(ms)); }
            plain.finish(Through::Millis(ms));
            assert_eq!(film.seek(ms), &plain.state);
        }
    }

    #[test]
    fn seek_both_ways_inside_interleaved_paths_and_across_checkpoints() {
        let dir = tak_core::test_support::TempDir::new("watch");
        let log = dir.join("actions.jsonl");
        let rows = [
            json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,
                "state":{"views":[{"frame":0,"camera":{"yaw":0}}]}}}),
            json!({"kind":"path","seq":2,"details":{"view":1,"what":"playback","fields":["seq","ms","frame"],
                "samples":(1..=150).map(|i| [i*2,i*10,i]).collect::<Vec<_>>()}}),
            json!({"kind":"path","seq":3,"details":{"view":1,"what":"camera","fields":["seq","ms","yaw"],
                "samples":(1..=150).map(|i| [i*2+1,i*10+2,i]).collect::<Vec<_>>()}}),
            json!({"kind":"path","seq":302,"details":{"view":0,"what":"pointer",
                "fields":["seq","ms","x","y","shape","buttons"],"samples":[[302,3450,42,56,0,1]]}}),
            json!({"kind":"playback_start","text":"play","source":{"actor":"user","shortcut":"Space"},
                "seq":303,"elapsed_ms":8000}),
        ];
        std::fs::write(&log, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let mut film = Film::read(&log).unwrap();
        for i in [149, 1, 85, 86, 3, 150] {
            let v = &film.seek(i*10)["views"][0];
            assert_eq!(v["frame"], i);
            assert_eq!(v["camera"]["yaw"].as_f64(), Some((i-1) as f64));
        }
        assert_eq!(film.advance(3500., 16., true), 8000.);
        assert_eq!(film.pointer_at(3500).buttons, 1);
        assert!(film.pointer_at(100).pos.is_none());
        let mut replay=Replay::default();
        film.apply_through(&mut 0,&mut replay,303);
        assert_eq!(replay.state["views"][0]["frame"],150);
        assert_eq!(film.cues.len(), 1);
        assert_eq!(film.advance(3500., 16., false), 3516.);
        assert_eq!(film.cues[0].text, "Key Space · Playback started");
    }
}
