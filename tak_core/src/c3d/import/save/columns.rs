//! Extend the point section without re-exporting devices or metadata.
use super::*;
use crate::c3d::{numbered, Parameters, BLOCK, SECTION};
use std::collections::HashSet;

pub(super) struct Extra<'a> {
    pub(super) track: &'a RawTrack,
    pub(super) name: String,
}
fn limit() -> TakError {
    TakError("C3D에 마커 이름을 모두 담을 공간이 없어요.".into())
}

pub(super) fn new_tracks(doc: &DocumentSnapshot) -> Result<Vec<Extra<'_>>> {
    let input = doc.input().ok_or_else(bad)?;
    let original: HashSet<_> = input.tracks.iter().map(|t| t.uid).collect();
    let mut taken: HashSet<_> = doc.tracks().map(|t| t.name.clone()).collect();
    let mut extra = Vec::new();
    let mut number = 0;
    for uid in doc.track_order().iter().filter(|id| !original.contains(*id)) {
        let track = doc.track(uid).ok_or_else(bad)?.as_ref();
        if track.samples.is_empty() {
            continue;
        }
        let name = if track.label.is_none() {
            loop {
                number += 1;
                let name = format!("Unlabeled_{number}");
                if taken.insert(name.clone()) {
                    break name;
                }
            }
        } else {
            track.name.clone()
        };
        if name.len() > 255 {
            return err("마커 이름이 너무 길어요.");
        }
        extra.push(Extra { track, name });
    }
    if original.len() + extra.len() > 65535 {
        return err("C3D에는 마커를 65,535개까지만 저장할 수 있어요.");
    }
    Ok(extra)
}

pub(super) fn header(bytes: &[u8], names: &[Option<String>], extra: &[Extra]) -> Result<Vec<u8>> {
    let p = Params::parse(bytes)?;
    let first = p.field("POINT.LABELS")?;
    let mut values: Vec<&[u8]> = Vec::new();
    let mut lists = Vec::new();
    for k in 0.. {
        let Ok(f) = p.field(&numbered("POINT.LABELS", k)) else { break };
        lists.push(f);
        values.extend(bytes[f.at..f.at + f.len].chunks_exact(f.dims[0] as usize));
    }
    values.resize(names.len(), &[]);
    for (value, name) in values.iter_mut().zip(names) {
        if let Some(s) = name { *value = s.as_bytes(); }
    }
    values.extend(extra.iter().map(|t| t.name.as_bytes()));
    let mut out = bytes.to_vec();
    let mut index = 0;
    let mut edits = Vec::new();
    for (k, f) in lists.iter().enumerate() {
        let n = if k + 1 == lists.len() { (values.len() - index).min(255) } else { f.dims[1] as usize };
        let part = &values[index..index + n];
        let width = part.iter().map(|v| v.len()).max().unwrap_or(0).max(f.dims[0] as usize);
        if width > 255 { return Err(limit()); }
        let mut data = vec![b' '; n * width];
        for (dst, value) in data.chunks_exact_mut(width).zip(part) {
            dst[..value.len()].copy_from_slice(value);
        }
        let offset = f.at - 6;
        let size = u16::try_from(word(bytes, offset)? + data.len() - f.len).map_err(|_| limit())?;
        out[offset..offset + 2].copy_from_slice(&size.to_le_bytes());
        out[f.at - 2] = width as u8;
        out[f.at - 1] = n as u8;
        edits.push((f.at..f.at + f.len, data));
        index += n;
    }
    let mut added = Parameters { group: bytes[first.record.start + 1] as i8, ..Default::default() };
    for (i, part) in values[index..].chunks(255).enumerate() {
        let width = part.iter().map(|v| v.len()).max().unwrap().max(first.dims[0] as usize);
        if width > 255 || added.bytes.len() + width * part.len() > SECTION * BLOCK { return Err(limit()); }
        let mut data = vec![b' '; width * part.len()];
        for (dst, value) in data.chunks_exact_mut(width).zip(part) {
            dst[..value.len()].copy_from_slice(value);
        }
        added.put(&numbered("LABELS", lists.len() + i), -1, &[width, part.len()], &data, "Marker labels");
    }
    let end = lists.last().ok_or_else(bad)?.record.end;
    out.splice(end..end, added.bytes);
    for (range, data) in edits.into_iter().rev() { out.splice(range, data); }
    let parsed = Params::parse(&out)?;
    let used = parsed.field("POINT.USED")?.at;
    let start = parsed.field("POINT.DATA_START")?.at;
    let blocks = out.len().div_ceil(BLOCK);
    if blocks > SECTION + 2 { return Err(limit()); }
    out.resize(blocks * BLOCK, 0);
    out[514] = (blocks - 2) as u8;
    for at in [2, used] {
        out[at..at + 2].copy_from_slice(&(values.len() as u16).to_le_bytes());
    }
    for at in [16, start] {
        out[at..at + 2].copy_from_slice(&((blocks + 1) as u16).to_le_bytes());
    }
    Ok(out)
}

impl Opened {
    pub(super) fn append_columns(
        &self,
        bytes: &[u8],
        names: &[Option<String>],
        extra: &[Extra],
        snapshot: &DocumentSnapshot,
    ) -> Result<Vec<u8>> {
        let mut out = header(&bytes[..self.start], names, extra)?;
        let width = 16 * names.len();
        let stride = self.stride + 16 * extra.len();
        let too_big = || TakError("저장할 C3D 파일이 너무 커요.".into());
        out.try_reserve_exact(stride.checked_mul(self.take().frame_count()).ok_or_else(too_big)?)
            .map_err(|_| too_big())?;
        let mut cursors: Vec<_> = extra.iter().map(|e| e.track.samples.iter().peekable()).collect();
        for (i, row) in bytes[self.start..].chunks_exact(self.stride).enumerate() {
            out.extend_from_slice(&row[..width]);
            let frame = self.take().start_frame as u32 + i as u32;
            for (cursor, column) in cursors.iter_mut().zip(extra) {
                let mut point = [0; 16];
                if let Some(sample) = cursor.next_if(|s| s.frame() == frame) {
                    self.point(*sample, snapshot.point_origin(column.track.uid, frame), &mut point)?
                } else {
                    point[12..].copy_from_slice(&(-1f32).to_le_bytes())
                }
                out.extend(point);
            }
            out.extend_from_slice(&row[width..]);
        }
        Ok(out)
    }

    pub(super) fn check_columns(&self, take: &Take, doc: &DocumentSnapshot, extra: &[Extra]) -> Result<()> {
        let mismatch = || TakError("다시 연 C3D의 마커가 편집 내용과 달라요.".into());
        let original = &self.take().trajectories;
        let groups = doc.definition_groups().map_err(|_| mismatch())?;
        let input = doc.input().ok_or_else(mismatch)?;
        if take.start_frame != i64::from(input.first_frame) || take.end_frame != i64::from(input.last_frame)
            || take.frame_rate != self.take().frame_rate
            || groups.len() != take.label_groups.len()
            || groups.iter().zip(&take.label_groups).any(|(a,b)|
                a.uid != b.uid || a.name != b.name || a.labels != b.labels || a.member_rgb != b.member_rgb)
            || take.trajectories.len() != original.len() + extra.len() {
            return Err(mismatch());
        }
        for (i, t) in take.trajectories.iter().enumerate() {
            let (track, name) = if let Some(old) = original.get(i) {
                let track = doc.track(&old.uid).ok_or_else(mismatch)?.as_ref();
                (track, &track.name)
            } else {
                let e = &extra[i - original.len()];
                (e.track, &e.name)
            };
            // Deleting a definition blanks its label. The reader gives that column a display name.
            let cleared = original.get(i).is_some_and(|old| old.kind != MarkerKind::Unlabeled)
                && track.label.is_none();
            let same_name = if cleared { t.name == format!("Unlabeled {}", i + 1) } else { name == &t.name };
            if !same_name || (track.label.is_none() != (t.kind == MarkerKind::Unlabeled))
                || track.label.is_some_and(|key| Some(key.slot) != t.slot || Some(key.parent) != t.parent_uid)
                || track.samples.len() != t.frames.len()
            {
                return Err(mismatch());
            }
            // Coordinates are checked in file units, bit for bit, in verify.rs.
            if !track.samples.iter().map(|s| s.frame()).eq(t.frames.iter().copied()) {
                return Err(mismatch());
            }
        }
        Ok(())
    }
}
