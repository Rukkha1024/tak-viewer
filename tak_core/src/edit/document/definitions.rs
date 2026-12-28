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

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(DefinitionEdit) = |action| match action {
    DefinitionEdit::Rename { .. } | DefinitionEdit::MoveTo { .. } | DefinitionEdit::Delete { .. } => (),
};

impl DocumentSnapshot {
    pub(crate) fn definition_prefix(&self) -> Option<&[u8]> {
        self.state.definition_prefix.as_deref()
    }

    /// Worker only. Original input stays intact for creation proofs and undo.
    pub fn definition_groups(&self) -> Result<Vec<LabelGroup>, EditError> {
        let input = self.input().ok_or(EditError::NotLoaded)?;
        nodes::label_groups(self.definition_prefix().unwrap_or(&input.nodes_prefix))
            .map_err(|_| EditError::UnsupportedLayout)
    }

    pub fn edit_definition(
        &self,
        key: LabelKey,
        action: DefinitionEdit,
        selection: EditSelection,
    ) -> Result<EditPatch, EditError> {
        let input = self.input().ok_or(EditError::NotLoaded)?;
        let prefix = self.definition_prefix().unwrap_or(&input.nodes_prefix);
        let parent = key.parent;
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
        let mut rows = group.labels;
        let i = key.slot as usize;
        if i >= rows.len() {
            return Err(EditError::MissingDeclaration);
        }
        let mut slots = vec![None; rows.len()];
        let rename = matches!(action, DefinitionEdit::Rename(_));
        match action {
            DefinitionEdit::Rename(name) => {
                if name.trim().is_empty() || name.chars().any(char::is_control) {
                    return Err(EditError::Other("마커 이름을 확인하세요.".into()));
                }
                if rows[i].0 == name {
                    return Err(EditError::NoChange);
                }
                if rows.iter().any(|r| r.0 == name) {
                    return Err(EditError::DuplicateLabel);
                }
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
