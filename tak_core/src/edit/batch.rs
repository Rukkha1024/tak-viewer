//! Ordered marker edits. Publish the staged document only after every row succeeds.
use super::*;
use crate::tak::{Take, Uid, uid_hex};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod labels;
mod rows;
mod samples;

pub fn unit_scale(take: &Take) -> f32 {
    crate::view_data::detect_unit_scale(take)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum TrackRef {
    Name(String),
    Id { uid: String },
}

fn range(s: &DocumentSnapshot, requested: Option<[u32; 2]>) -> Result<AffectedFrames, String> {
    let input = s.input().ok_or("아직 편집할 자료를 읽지 않았어요.")?;
    let [first, last] = requested.unwrap_or([input.first_frame, input.last_frame]);
    if first > last || first < input.first_frame || last > input.last_frame {
        return Err(format!("프레임 범위 [{first},{last}]를 확인해 주세요. 이 파일은 {}–{}예요.", input.first_frame, input.last_frame));
    }
    Ok(AffectedFrames { first, last })
}

#[derive(Default)]
struct Report {
    frame: Option<u32>,
    definition: Option<Value>,
    tracks: BTreeSet<Uid>,
    skipped: Vec<Value>,
}

impl Report {
    fn include(&mut self, uid: Uid) {
        self.tracks.insert(uid);
    }

    fn resolve(&mut self, s: &DocumentSnapshot, reference: &TrackRef) -> Result<Uid, String> {
        let uid = match reference {
            TrackRef::Name(name) => {
                let mut matches = s.tracks().filter(|t| &t.name == name);
                let track = matches.next().ok_or_else(|| format!("마커를 찾을 수 없어요. {name} (--dump FILE OUT.json)"))?;
                if matches.next().is_some() {
                    return Err(format!("같은 이름이 여러 개예요. 고유번호로 지정해 주세요. {name}"));
                }
                track.uid
            }
            TrackRef::Id { uid } => {
                if uid.len() != 32 || !uid.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("마커 고유번호는 16진수 32자리예요. {uid}"));
                }
                let mut id = [0; 16];
                for (i, byte) in id.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&uid[2*i..2*i+2], 16).expect("validated hex");
                }
                if s.track(&id).is_none() { return Err(format!("마커를 찾을 수 없어요. {uid} (--dump FILE OUT.json)")); }
                id
            }
        };
        self.include(uid);
        Ok(uid)
    }

    fn skip(&mut self, uid: Uid, first: u32, last: u32, reason: impl ToString) {
        self.include(uid);
        self.skipped.push(json!({"uid":uid_hex(&uid),"range":[first,last],"reason":reason.to_string()}));
    }

    fn receipt(mut self, row: usize, op: &str, s: &DocumentSnapshot, patch: Option<&EditPatch>) -> Value {
        let after = patch.map(EditPatch::after_snapshot);
        if let Some(p) = patch {
            self.tracks.extend(p.changes.iter().map(|c| c.uid));
        }
        let mut frames = BTreeSet::new();
        let tracks: Vec<_> = self.tracks.iter().map(|uid| {
            let old = s.track(uid);
            let new = after.as_ref().unwrap_or(s).track(uid);
            let changed = differences(old.map_or(&[], |t| &t.samples), new.map_or(&[], |t| &t.samples));
            frames.extend(changed.iter().copied());
            json!({"uid":uid_hex(uid),"before":old.map(|t| &t.name),"after":new.map(|t| &t.name),
                "changed_frames":runs(changed)})
        }).collect();
        let mut receipt = json!({"row":row,"op":op,"changed":patch.is_some(),"tracks":tracks,
            "changed_frames":runs(frames),"skipped":self.skipped,
            "message":patch.map_or("No change", |p| p.result.message.as_str())});
        if let Some(frame) = self.frame { receipt["frame"] = frame.into(); }
        if let Some(definition) = self.definition { receipt["definition"] = definition; }
        receipt
    }
}

// Merge sorted observations. Compare all 16 bytes, including NaN payloads and signed zeros.
fn differences(mut a: &[RawSample], mut b: &[RawSample]) -> Vec<u32> {
    if std::ptr::eq(a, b) { return vec![]; }
    let mut frames = Vec::new();
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        if x != y { frames.push(x.frame().min(y.frame())); }
        if x.frame() <= y.frame() { a = &a[1..]; }
        if y.frame() <= x.frame() { b = &b[1..]; }
    }
    frames.extend(a.iter().chain(b).map(|s| s.frame()));
    frames
}

fn runs(frames: impl IntoIterator<Item = u32>) -> Vec<[u32; 2]> {
    let mut ranges: Vec<[u32; 2]> = Vec::new();
    for frame in frames {
        match ranges.last_mut() {
            Some([_, end]) if end.checked_add(1) == Some(frame) => *end = frame,
            _ => ranges.push([frame, frame]),
        }
    }
    ranges
}

/// Apply an array to a private copy. File policy and publication belong to the caller.
pub fn apply_rows(doc: &mut EditDocument, bytes: &[u8], streams: &label::CreationStreams,
                  unit_scale: f32) -> Result<Vec<Value>, String> {
    stage_rows(doc, bytes, streams, unit_scale, false, |_| {})
}

/// One history item for the window. Retain the two endpoints, never every intermediate state.
pub fn prepare_rows(doc: &EditDocument, bytes: &[u8], streams: &label::CreationStreams,
                    unit_scale: f32, selection: EditSelection) -> Result<(Option<EditPatch>, Vec<Value>), String> {
    let mut staged = doc.clone();
    let mut last: Option<EditPatch> = None;
    let mut touched = BTreeSet::new();
    let receipts = stage_rows(&mut staged, bytes, streams, unit_scale, true, |p| {
        touched.extend(p.changes.iter().map(|c| c.uid));
        let mut next = p.clone();
        if let Some(previous) = last.take() {
            next.affected.first = next.affected.first.min(previous.affected.first);
            next.affected.last = next.affected.last.max(previous.affected.last);
            next.result.samples += previous.result.samples;
            next.result.gaps += previous.result.gaps;
            next.result.skipped += previous.result.skipped;
        }
        last = Some(next);
    })?;
    if let Some(patch) = &mut last {
        patch.start_at(&doc.snapshot(), selection, touched);
    }
    Ok((last, receipts))
}

fn live_reference(reference: &mut Value) {
    if let Some(text) = reference.as_str() {
        if let Some(uid) = text.strip_prefix("uid:") {
            *reference = json!({"uid":uid});
        } else if let Some(name) = text.strip_prefix("name:") {
            *reference = Value::String(name.into());
        }
    }
}

fn stage_rows(doc: &mut EditDocument, bytes: &[u8], streams: &label::CreationStreams,
              unit_scale: f32, live: bool, mut applied: impl FnMut(&EditPatch)) -> Result<Vec<Value>, String> {
    let rows::Rows(rows) = serde_json::from_slice(bytes).map_err(|e| format!("편집 목록을 읽을 수 없어요. {e}"))?;
    if rows.is_empty() { return Err("편집 목록이 비었어요.".into()); }
    let mut staged = doc.clone();
    let mut receipts = Vec::with_capacity(rows.len());
    for (index, mut row) in rows.into_iter().enumerate() {
        if live {
            for reference in row.get_mut("tracks").and_then(Value::as_array_mut).into_iter().flatten() {
                live_reference(reference);
            }
            for key in ["source", "target"] {
                if let Some(reference) = row.get_mut(key) { live_reference(reference); }
            }
        }
        let number = index + 1;
        let s = staged.snapshot();
        let mut report = Report::default();
        let op = row["op"].as_str().ok_or_else(|| format!("{number}행에 작업 이름(op)을 입력해 주세요."))?.to_owned();
        if staged.c3d.is_some() || crate::c3d::command::is_c3d(staged.source_path()) {
            let action = match op.as_str() {
                "move" => Some(crate::edit::DefinitionEdit::MoveTo(0)),
                "rename" => row["name"].as_str().map(|name| crate::edit::DefinitionEdit::Rename(name.into())),
                _ => None,
            };
            if let Some(reason) = action.as_ref().and_then(crate::c3d::definition_error) {
                return Err(format!("{number}행({op})을 적용할 수 없어요. {reason}"));
            }
        }
        let patch = match op.as_str() {
            "delete" | "fill" | "smooth" => samples::prepare(&s, row, &mut report),
            _ => labels::prepare(&s, row, &mut report, streams, unit_scale),
        }.map_err(|e| format!("{number}행({op})을 적용할 수 없어요. {e}"))?;
        if let Some(p) = &patch {
            staged.apply(p, true).map_err(|e| format!("{number}행({op})을 적용할 수 없어요. {e}"))?;
            applied(p);
        }
        receipts.push(report.receipt(number, &op, &s, patch.as_ref()));
    }
    *doc = staged;
    Ok(receipts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reject_second(row: &str) {
        let dir = crate::test_support::TempDir::new("strict_edits");
        let path = dir.join("fixture.takm");
        crate::takm::write(&mut std::fs::File::create(&path).unwrap(),
            &crate::sample_tak::sample_tak_for_definitions(), "sample.tak", "").unwrap();
        let (input, _) = PreparedInput::read_from_path(&path).unwrap();
        let streams = label::CreationStreams::read_from_path(&path).unwrap();
        let mut doc = EditDocument::unloaded(path);
        doc.install_prepared(doc.revision(), input).unwrap();
        let revision = doc.revision();
        let bytes = format!(r#"[{{"op":"delete","tracks":["A"],"range":[1,1]}},{row}]"#);
        let error = apply_rows(&mut doc, bytes.as_bytes(), &streams, 1.0).unwrap_err();
        assert!(error.contains("2행"), "{row}: {error}");
        assert_eq!(revision, doc.revision());
    }

    #[test]
    fn null_is_never_an_omitted_option() {
        for row in [
            r#"{"op":"exchange","tracks":["A","B"],"range":null}"#,
            r#"{"op":"smooth","tracks":["A"],"cutoff_hz":null}"#,
            r#"{"op":"fill","tracks":["A"],"method":null}"#,
            r#"{"op":"fill","tracks":["A"],"max_gap":null}"#,
            r#"{"op":"assign","source":"A","target":"B","frame":null}"#,
            r#"{"op":"unlabel","tracks":["A"],"fragment":null}"#,
            r#"{"op":"unlabel","tracks":["A"],"forward":null}"#,
            r#"{"op":"unlabel","tracks":["A"],"backward":null}"#,
            r#"{"op":"unlabel","tracks":["A"],"max_spike_mm":null}"#,
            r#"{"op":"fill","tracks":["A"],"method":{"linear":null}}"#,
            r#"{"op":"exchange","tracks":["A","B"],"range":[1]}"#,
            r#"{"op":"exchange","tracks":["A","B"],"range":[0,"1"]}"#,
        ] { reject_second(row); }
    }

    #[test]
    fn duplicate_keys_including_escaped_and_nested_keys_fail() {
        for row in [
            r#"{"op":"delete","tracks":["A"],"tracks":["B"],"range":[2,2]}"#,
            r#"{"op":"delete","tracks":["A"],"\u0074racks":["B"],"range":[2,2]}"#,
            r#"{"op":"delete","tracks":[{"uid":"0","uid":"01010101010101010101010101010101"}],"range":[2,2]}"#,
        ] { reject_second(row); }
    }

    #[test]
    fn exact_differences_include_insertions_deletions_and_bit_changes() {
        let point = |f| RawSample::new(f, [0.; 3]);
        let old = [point(1), point(2), point(4), point(6)];
        let new = [point(1), point(3), RawSample::new(4, [-0.; 3]), point(6), point(7)];
        assert_eq!(runs(differences(&old, &new)), [[2,4], [7,7]]);
    }
}
