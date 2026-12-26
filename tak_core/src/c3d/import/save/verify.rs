//! Independent invariants for native saves. No encoder output, lists of changed
//! cells or computed offsets from the writer are trusted here.
use super::*;
use crate::c3d::numbered;
use std::collections::HashSet;

fn mismatch() -> TakError {
    TakError("편집 내용과 다른 값이 있어 C3D를 저장하지 않았어요.".into())
}

fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(mismatch()) }
}

impl Opened {
    pub(super) fn verify_bytes(&self, saved: &Opened, doc: &DocumentSnapshot) -> Result<()> {
        let original = &self.take().trajectories;
        let ids: HashSet<_> = original.iter().map(|t| t.uid).collect();
        let columns: HashMap<_, _> = original.iter().enumerate().map(|(i, t)| (t.uid, i)).collect();
        let mut names: HashSet<_> = doc.tracks().map(|t| t.name.clone()).collect();
        let mut free = (1usize..).map(|n| format!("Unlabeled_{n}")).filter(|n| names.insert(n.clone()));
        let mut extra = Vec::new();
        for uid in doc.track_order() {
            if ids.contains(uid) { continue; }
            let track = doc.track(uid).ok_or_else(mismatch)?.as_ref();
            if track.samples.is_empty() { continue; }
            let name = if track.label.is_some() { track.name.clone() } else { free.next().ok_or_else(mismatch)? };
            extra.push(Extra { track, name });
        }
        self.check_columns(saved.take(), doc, &extra)?;
        let mut tracks = Vec::new();
        let mut replacements = Vec::new();
        for old in original {
            let track = doc.track(&old.uid).ok_or_else(mismatch)?.as_ref();
            tracks.push(track);
            let label = if old.kind != MarkerKind::Unlabeled && track.label.is_none() {
                ""
            } else {
                track.name.as_str()
            };
            replacements.push((label != old.name).then_some(label.as_bytes()));
        }
        for e in &extra {
            tracks.push(e.track);
            replacements.push(Some(e.name.as_bytes()));
        }
        self.verify_header(saved, &replacements)?;
        let old_width = original.len() * 16;
        let width = tracks.len() * 16;
        let stride = width + (self.stride - old_width);
        require(saved.stride == stride && saved.original.len() - saved.start == stride * self.take().frame_count())?;
        if stride == 0 { return Ok(()); }
        let mut cursors = vec![0usize; tracks.len()];
        for (k, row) in saved.original[saved.start..].chunks_exact(stride).enumerate() {
            let start = self.start + k * self.stride;
            let source = &self.original[start..start + self.stride];
            require(source[old_width..] == row[width..])?;
            let frame = self.take().start_frame as u32 + k as u32;
            for (i, cell) in row[..width].chunks_exact(16).enumerate() {
                let at = &mut cursors[i];
                let sample = tracks[i].samples.get(*at).filter(|s| s.frame() == frame);
                if sample.is_some() { *at += 1; }
                let desired = sample.map(|s| s.xyz().map(f32::to_bits));
                let old = source[..old_width].get(i * 16..i * 16 + 16);
                let origin = doc.point_origin(tracks[i].uid, frame);
                if let Some(raw) = old.filter(|_| origin == tracks[i].uid) {
                    if self.coordinates(raw) == desired {
                        require(cell == raw)?;
                        continue;
                    }
                }
                match desired {
                    None => require(cell[..12] == [0; 12] && cell[12..] == (-1f32).to_le_bytes())?,
                    Some(bits) => {
                        // Resolve the recorded donor independently of the writer's search.
                        let donor = columns.get(&origin).map(|&j| &source[16*j..16*j+16]);
                        if let Some(raw) = donor.filter(|v| self.coordinates(v) == Some(bits)) {
                            require(cell == raw)?;
                        } else {
                            let mut expected = [0u8; 16];
                            for (j, axis) in self.axes.iter().enumerate() {
                                let value = f32::from_bits(bits[axis.from]) * self.units.per_meter();
                                let value = if axis.negative { -value } else { value };
                                expected[4*j..4*j+4].copy_from_slice(&value.to_le_bytes());
                            }
                            require(cell == expected)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn coordinates(&self, cell: &[u8]) -> Option<[u32; 3]> {
        (float(&cell[12..]) >= 0.).then(|| position(cell, self.axes, self.units.per_meter()).map(f32::to_bits))
    }

    fn verify_header(&self, saved: &Opened, replacements: &[Option<&[u8]>]) -> Result<()> {
        let before = &self.original[..self.start];
        let after = &saved.original[..saved.start];
        if replacements.iter().all(Option::is_none) { return require(before == after); }
        let old = Params::parse(before)?;
        let new = Params::parse(after)?;
        let mut checked = after.to_vec();
        // The reader already matched both copies of each count and data pointer.
        require(word(after, 2)? == replacements.len())?;
        for at in [2, 16] { checked[at..at + 2].copy_from_slice(&before[at..at + 2]); }
        checked[514] = before[514];
        for key in ["POINT.USED", "POINT.DATA_START"] {
            let (a, b) = (old.field(key)?.at, new.field(key)?.at);
            checked[b..b + 2].copy_from_slice(&before[a..a + 2]);
        }

        // Compare all spans between label arrays, including descriptions, signed
        // name lengths, group IDs, ranks, skipped bytes and the parameter trailer.
        let mut left = 0;
        let mut right = 0;
        let mut index = 0;
        let first = old.field("POINT.LABELS")?;
        let group = before[first.record.start + 1];
        for k in 0.. {
            let key = numbered("POINT.LABELS", k);
            let prior = old.field(&key).ok();
            if prior.is_none() && index == replacements.len() { break; }
            let field = new.field(&key)?;
            let width = field.dims[0] as usize;
            let count = field.dims[1] as usize;
            let last = old.field(&numbered("POINT.LABELS", k + 1)).is_err();
            let old_width = prior.unwrap_or(first).dims[0] as usize;
            let old_count = prior.map_or(0, |f| f.dims[1] as usize);
            let n = if last { (replacements.len() - index).min(255) } else { old_count };
            require(count == n && n >= old_count && index + n <= replacements.len())?;
            let entries = &replacements[index..index + n];
            let needed = entries.iter().flatten().map(|v| v.len()).max().unwrap_or(0);
            require(width == needed.max(old_width))?;
            let offset = field.at - 6;
            let size = word(after, offset)?;
            if let Some(f) = prior {
                require(before.get(left..f.at - 6) == checked.get(right..offset) && left <= f.at - 6 && right <= offset)?;
                require(size + f.len == word(before, f.at - 6)? + field.len)?;
                require(before[f.at-4..f.at-2] == after[field.at-4..field.at-2])?;
                left = f.at + f.len;
                right = field.at + field.len;
                if last {
                    let desc = f.record.end - left;
                    require(after.get(right..right + desc) == Some(&before[left..f.record.end]))?;
                    left += desc;
                    right += desc;
                }
            } else {
                let name = format!("LABELS{}", k + 1);
                require(field.record.start == right && after[right] == name.len() as u8 && after[right + 1] == group)?;
                require(size == field.len + 7 + b"Marker labels".len())?;
                require(&after[field.at + field.len..field.record.end] == b"\x0dMarker labels")?;
                right = field.record.end;
            }
            for (j, value) in entries.iter().enumerate() {
                let slot = field.at + j * width;
                let actual = &after[slot..slot + width];
                let expected = match value {
                    Some(s) => *s,
                    None if j < old_count => {
                        let pos = prior.ok_or_else(mismatch)?.at + j * old_width;
                        &before[pos..pos + old_width]
                    }
                    None => &[],
                };
                require(actual.starts_with(expected) && actual[expected.len()..].iter().all(|&v| v == b' '))?;
            }
            index += n;
        }
        let end = right + before.len() - left;
        require(after.len() == end.div_ceil(512) * 512 && checked.get(right..end) == Some(&before[left..])
            && after[end..].iter().all(|&b| b == 0))
    }
}
