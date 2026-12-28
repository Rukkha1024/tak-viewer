use super::*;
use crate::edit::label::renamed_node;
use crate::tak::{nodes, LabelGroup};

#[derive(Clone, Debug)]
pub enum DefinitionEdit {
    Rename(String),
    /// Final zero-based position within the same LabelGroup.
    MoveTo(usize),
    Delete,
}

pub fn validate_additional_name(group: &LabelGroup, name: &str) -> Result<(), EditError> {
    validate_new_marker_name(name)?;
    validate_name_rows(&group.labels, name)
}

/// For names that get a new record. The name stands inside a property text with a two-byte length.
pub fn validate_new_marker_name(name: &str) -> Result<(), EditError> {
    validate_name(name)?;
    if serde_json::to_string(name).map_or(true, |text| text.encode_utf16().count() > 60_000) {
        return Err(EditError::Other("마커 이름을 확인하세요.".into()));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), EditError> {
    if name.trim().is_empty() || name.chars().any(char::is_control) || name.encode_utf16().count() > u16::MAX as usize {
        return Err(EditError::Other("마커 이름을 확인하세요.".into()));
    }
    Ok(())
}

pub fn validate_additional_set_name(groups: &[LabelGroup], name: &str) -> Result<(), EditError> {
    validate_new_marker_name(name).map_err(|_| EditError::Other("세트 이름을 확인하세요.".into()))?;
    if groups.iter().any(|g| g.name == name) {
        return Err(EditError::DuplicateLabel);
    }
    Ok(())
}

fn validate_name_rows(rows: &[(String, u32)], name: &str) -> Result<(), EditError> {
    validate_name(name)?;
    if rows.iter().any(|r| r.0 == name) {
        return Err(EditError::DuplicateLabel);
    }
    Ok(())
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(DefinitionEdit) = |action| match action {
    DefinitionEdit::Rename { .. } | DefinitionEdit::MoveTo { .. } | DefinitionEdit::Delete { .. } => (),
};

impl DocumentSnapshot {
    pub(crate) fn created_group(&self, uid: Uid) -> Option<Arc<[u8]>> {
        self.state.created_groups.lock().ok()?.get(&uid).cloned()
    }

    pub(crate) fn remember_group(&self, uid: Uid, header: Arc<[u8]>) -> Result<(), EditError> {
        let mut groups = self.state.created_groups.lock().map_err(|_| EditError::UnsupportedLayout)?;
        if groups.get(&uid).is_some_and(|saved| saved != &header) {
            return Err(EditError::DuplicateUid);
        }
        groups.insert(uid, header);
        Ok(())
    }

    /// Stage an empty group at the prefix boundary. Append its first row through the
    /// same table writer as existing groups. Serialization owns both stream counts.
    pub(crate) fn with_empty_group(&self, uid: Uid, name: &str) -> Result<(Self, Arc<[u8]>), EditError> {
        validate_additional_set_name(&self.definition_groups()?, name)?;
        let input = self.input().ok_or(EditError::NotLoaded)?;
        let prefix = self.definition_prefix().unwrap_or(&input.nodes_prefix);
        let mut bytes = prefix.to_vec();
        bytes.extend(b"\x0a\x00LabelGroup");
        let properties = serde_json::json!({"properties":[{"name":"NodeName","value":name}]}).to_string();
        let text = |out: &mut Vec<u8>, value: &str| -> Result<(), EditError> {
            let len = u16::try_from(value.encode_utf16().count()).map_err(|_| EditError::UnsupportedLayout)?;
            out.extend(len.to_le_bytes());
            out.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
            Ok(())
        };
        text(&mut bytes, &properties)?;
        bytes.extend([0; 16]);
        bytes.push(8);
        bytes.extend(uid);
        bytes.extend([0; 4]);
        text(&mut bytes, name)?;
        let header = Arc::from(&bytes[prefix.len()..]);
        bytes.extend([0; 4]);
        bytes.extend([1, 0, 0, 0, 0]);
        bytes.extend([0; 4]);
        let mut state = (*self.state).clone();
        state.definition_prefix = Some(bytes.into());
        Ok((Self { id: self.id, state: Arc::new(state) }, header))
    }

    pub(crate) fn definition_prefix(&self) -> Option<&[u8]> {
        self.state.definition_prefix.as_deref()
    }

    /// Worker only. Original input stays intact for creation proofs and undo.
    pub fn definition_groups(&self) -> Result<Vec<LabelGroup>, EditError> {
        let input = self.input().ok_or(EditError::NotLoaded)?;
        nodes::label_groups(self.definition_prefix().unwrap_or(&input.nodes_prefix))
            .map_err(|_| EditError::UnsupportedLayout)
    }

    fn definition_table(&self, parent: Uid) -> Result<(&[u8], LabelGroup, std::ops::Range<usize>), EditError> {
        let input = self.input().ok_or(EditError::NotLoaded)?;
        let prefix = self.definition_prefix().unwrap_or(&input.nodes_prefix);
        let invalid = EditError::UnsupportedLayout;
        if nodes::skeleton_asset_set(prefix)
            .map_err(|_| invalid.clone())?
            .contains(&parent)
        {
            return Err(invalid);
        }
        let groups = nodes::collect_groups(prefix, |g, r| (g, r)).map_err(|_| invalid.clone())?;
        let mut matched = groups.into_iter().filter(|(g, _)| g.uid == parent);
        let (group, range) = matched.next().ok_or(EditError::MissingDeclaration)?;
        if matched.next().is_some() {
            return Err(EditError::AmbiguousLabel);
        }
        Ok((prefix, group, range))
    }

    /// Private staging state. Only the patch that also moves samples may be applied.
    pub(crate) fn with_additional(&self, key: LabelKey, name: &str) -> Result<Self, EditError> {
        let (prefix, group, range) = self.definition_table(key.parent)?;
        validate_additional_name(&group, name)?;
        if key.slot as usize != group.labels.len() || self.label(&key).is_some()
            || !self.track_uids_for_label(&key).is_empty()
        {
            return Err(EditError::AmbiguousLabel);
        }
        // Preserve every old name and RGB byte. Display header = five bytes + count.
        let display = range.end - group.member_rgb.len() * 32 - 9;
        let count = (key.slot as u32 + 1).to_le_bytes();
        let len = u16::try_from(name.encode_utf16().count()).map_err(|_| EditError::UnsupportedLayout)?;
        let mut bytes = prefix[..range.start].to_vec();
        bytes.extend(count);
        bytes.extend_from_slice(&prefix[range.start + 4..display]);
        bytes.extend(len.to_le_bytes());
        bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        bytes.extend(key.slot.to_le_bytes());
        bytes.extend_from_slice(&prefix[display..display + 5]);
        bytes.extend(count);
        bytes.extend_from_slice(&prefix[display + 9..range.end]);
        bytes.extend(key.parent);
        bytes.extend(key.slot.to_le_bytes());
        // Store the initial cyan in the ordinary member display table.
        for value in [101.0_f32, 212.0, 239.0].map(|v| v / 255.0) {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend_from_slice(&prefix[range.end..]);
        let mut state = (*self.state).clone();
        state.definition_prefix = Some(bytes.into());
        state.labels.insert(key, DeclaredLabel { key, name: name.into() });
        Ok(Self { id: self.id, state: Arc::new(state) })
    }

    pub fn edit_definition(
        &self,
        key: LabelKey,
        action: DefinitionEdit,
        selection: EditSelection,
    ) -> Result<EditPatch, EditError> {
        let input = self.input().ok_or(EditError::NotLoaded)?;
        let parent = key.parent;
        let invalid = EditError::UnsupportedLayout;
        let (prefix, group, range) = self.definition_table(parent)?;
        let mut rows = group.labels;
        let i = key.slot as usize;
        if i >= rows.len() {
            return Err(EditError::MissingDeclaration);
        }
        let mut slots = vec![None; rows.len()];
        let rename = matches!(action, DefinitionEdit::Rename(_));
        match action {
            DefinitionEdit::Rename(name) => {
                if rows[i].0 == name {
                    return Err(EditError::NoChange);
                }
                validate_name_rows(&rows, &name)?;
                rows[i].0 = name;
            }
            DefinitionEdit::MoveTo(to) => {
                if to >= rows.len() {
                    return Err(EditError::InvalidRange);
                }
                if i == to {
                    return Err(EditError::NoChange);
                }
                let row = rows.remove(i);
                rows.insert(to, row);
            }
            DefinitionEdit::Delete => {
                rows.remove(i);
            }
        }

        let mut after = (*self.state).clone();
        after.labels.retain(|k, _| k.parent != parent);
        let count = (rows.len() as u32).to_le_bytes();
        let mut table = count.to_vec();
        let mut display = vec![1, 0, 0, 0, 0];
        display.extend(count);
        for (slot, (name, old)) in rows.into_iter().enumerate() {
            let k = LabelKey {
                parent,
                slot: slot as i32,
            };
            slots[old as usize] = Some(k);
            let len = u16::try_from(name.encode_utf16().count()).map_err(|_| invalid.clone())?;
            table.extend(len.to_le_bytes());
            table.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            table.extend(k.slot.to_le_bytes());
            display.extend(parent);
            display.extend(k.slot.to_le_bytes());
            for v in group.member_rgb[old as usize].1 {
                display.extend(v.to_le_bytes());
            }
            after.labels.insert(k, DeclaredLabel { key: k, name });
        }
        let mut bytes = prefix.to_vec();
        bytes.splice(range, table.into_iter().chain(display));
        after.definition_prefix = Some(bytes.into());
        let remap = |k: LabelKey| -> Result<Option<LabelKey>, EditError> {
            if k.parent != parent {
                return Ok(Some(k));
            }
            slots
                .get(k.slot as usize)
                .copied()
                .ok_or(EditError::MissingDeclaration)
        };
        let mut changes = Vec::new();
        for uid in self.track_order() {
            let before = &self.state.tracks[uid];
            let Some(old) = before.label.filter(|k| k.parent == parent) else {
                continue;
            };
            let label = remap(old)?;
            let mut track = (**before).clone();
            if let Some(k) = label.filter(|_| rename && old == key) {
                track.name = after.labels[&k].name.clone();
            }
            if label == Some(old) && track.name == before.name {
                continue;
            }
            let (owner, slot) = label.map_or(([0; 16], 0), |k| (k.parent, k.slot));
            track.records.node = renamed_node(before, &track.name, *uid, owner, slot)?;
            track.label = label;
            let track = Arc::new(track);
            after.tracks.insert(*uid, track.clone());
            changes.push(TrackChange {
                uid: *uid,
                before: Some(before.clone()),
                after: Some(track),
            });
        }
        after.label_tracks = index_label_tracks(&after.tracks);
        after.revision = next_revision();
        let mut selected = selection.clone();
        selected.armed_label = selection.armed_label.map(remap).transpose()?.flatten();
        Ok(EditPatch {
            id: self.id,
            before: self.state.clone(),
            after: Arc::new(after),
            result: EditResult {
                tracks: changes.len(),
                message: "Markerset".into(),
                ..Default::default()
            },
            changes: changes.into(),
            selection_before: selection,
            selection_after: selected,
            affected: AffectedFrames {
                first: input.first_frame,
                last: input.last_frame,
            },
        })
    }
}

#[cfg(test)]
mod name_length_tests {
    use super::*;

    fn marker_refused() -> EditError {
        EditError::Other("마커 이름을 확인하세요.".into())
    }

    fn set_refused() -> EditError {
        EditError::Other("세트 이름을 확인하세요.".into())
    }

    #[test]
    fn name_length_marker_name_limits_follow_json_encoding() {
        let hangul_long = "가".repeat(65_535);
        let hangul_short = "가".repeat(59_000);
        let quote_long = "\"".repeat(31_000);
        let quote_short = "\"".repeat(29_000);
        assert_eq!(validate_new_marker_name(&hangul_long), Err(marker_refused()));
        assert_eq!(validate_new_marker_name(&hangul_short), Ok(()));
        assert_eq!(validate_new_marker_name(&quote_long), Err(marker_refused()));
        assert_eq!(validate_new_marker_name(&quote_short), Ok(()));
    }

    #[test]
    fn name_length_additional_set_name_limits_follow_json_encoding() {
        let hangul_long = "가".repeat(65_535);
        let hangul_short = "가".repeat(59_000);
        let quote_long = "\"".repeat(31_000);
        let quote_short = "\"".repeat(29_000);
        assert_eq!(validate_additional_set_name(&[], &hangul_long), Err(set_refused()));
        assert_eq!(validate_additional_set_name(&[], &hangul_short), Ok(()));
        assert_eq!(validate_additional_set_name(&[], &quote_long), Err(set_refused()));
        assert_eq!(validate_additional_set_name(&[], &quote_short), Ok(()));
    }
}
