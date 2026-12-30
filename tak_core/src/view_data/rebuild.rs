//! Marker rebuilds from an immutable document snapshot.
use super::*;

impl ViewData {
    /// Rebuild marker-derived display data from an immutable document snapshot. Run on a worker
    /// with an owned Take whose analog stage is complete. Publication must check the revision.
    /// The initial fast open does not call this and does not copy an editable document.
    pub fn rebuild_edited(take: Take, snapshot: &DocumentSnapshot) -> Result<ViewData, EditError> {
        Self::rebuild_edited_with_layout(take, snapshot, None, None, None, None)
    }

    /// Run on a worker: retain currently loaded analog stages during marker edit / undo / save.
    pub fn rebuild_markers(&self, snapshot: &DocumentSnapshot) -> Result<ViewData, EditError> {
        self.rebuild_markers_from(snapshot, None, None)
    }

    pub fn rebuild_marker_patch(&self, patch: &EditPatch) -> Result<ViewData, EditError> {
        let before = patch.before_snapshot();
        self.rebuild_markers_from(&patch.after_snapshot(), Some(&before), None)
    }

    /// The caller verified every shown sample against the patch's input before any benchmark hides.
    pub fn rebuild_verified_marker_patch(&self, patch: &EditPatch, hides: &[(Uid, u32, u32)]) -> Result<ViewData, EditError> {
        let before = patch.before_snapshot();
        self.rebuild_markers_from(&patch.after_snapshot(), Some(&before), Some(hides))
    }

    fn rebuild_markers_from(&self, snapshot: &DocumentSnapshot, before: Option<&DocumentSnapshot>,
        verified_hides: Option<&[(Uid, u32, u32)]>,
    ) -> Result<ViewData, EditError> {
        let mut view = Self::rebuild_edited_with_layout(
            self.take.clone(), snapshot, self.plate_devices.clone(), Some(self), before, verified_hides,
        )?;
        view.c3d = self.c3d.clone();
        view.analog_pending = self.analog_pending;
        view.emg_pending = self.emg_pending;
        view.analog_generation = self.analog_generation;
        Ok(view)
    }

    fn rebuild_edited_with_layout(mut take: Take, snapshot: &DocumentSnapshot, plate_devices: Option<Vec<usize>>,
        previous: Option<&Self>, before: Option<&DocumentSnapshot>, verified_hides: Option<&[(Uid, u32, u32)]>,
    ) -> Result<ViewData, EditError> {
        snapshot.input().ok_or(EditError::NotLoaded)?;
        // Empty declarations have no TrackChange. Undo may return to the original prefix.
        if !take.label_groups.is_empty() || snapshot.definition_prefix().is_some() {
            take.label_groups = snapshot.definition_groups()?;
        }
        let mut existing = HashMap::new();
        for track in std::mem::take(&mut take.trajectories) {
            if existing.insert(track.uid, track).is_some() { return Err(EditError::DuplicateUid); }
        }
        let order = snapshot.track_order();
        let original: std::collections::HashSet<Uid> = snapshot.base_tracks().iter().map(|t| t.uid).collect();
        let allow_missing = previous.is_some() && snapshot.has_replaced_base();
        let mut tracks = Vec::with_capacity(order.len());
        for &uid in order {
            let Some(raw) = snapshot.track(&uid) else { continue };
            let mut trajectory = match existing.remove(&uid) {
                Some(t) => t,
                None if original.contains(&uid) && !allow_missing => return Err(EditError::UnsupportedLayout),
                None => {
                    let (parent_uid, slot, kind, asset_uid) = match raw.label {
                        None => (Some([0; 16]), Some(0), MarkerKind::Unlabeled, None),
                        Some(label) => {
                            let asset = take.assets.iter().any(|a| a.uid == label.parent);
                            let kind = if asset && label.slot > 0 { MarkerKind::Template } else if asset { MarkerKind::SkeletonExtra } else { MarkerKind::OtherParent };
                            (Some(label.parent), Some(label.slot), kind, asset.then_some(label.parent))
                        }
                    };
                    Trajectory { uid, name: raw.name.clone(), parent_uid, slot_raw: slot.map(|s| s as u32), slot, kind, asset_uid, frames: Vec::new().into(), xyz: Vec::new().into(), raw16_sha256: String::new(), lenient_membership: false }
                }
            };
            let in_group = |parent| take.label_groups.iter().any(|g| g.uid == parent);
            let (want_parent, want_slot, want_kind, want_asset) = match raw.label {
                None => (Some([0; 16]), Some(0), MarkerKind::Unlabeled, None),
                Some(label) => {
                    let asset = take.assets.iter().any(|a| a.uid == label.parent);
                    let kind = if asset && label.slot > 0 { MarkerKind::Template } else if asset { MarkerKind::SkeletonExtra } else { MarkerKind::OtherParent };
                    (Some(label.parent), Some(label.slot), kind, asset.then_some(label.parent))
                }
            };
            let group_refresh = trajectory.parent_uid.is_some_and(in_group) || raw.label.is_some_and(|k| in_group(k.parent));
            let changed = trajectory.name != raw.name || trajectory.parent_uid != want_parent
                || trajectory.slot != want_slot || trajectory.kind != want_kind || trajectory.asset_uid != want_asset;
            if group_refresh || (raw.records.serialization_verified && changed) {
                trajectory.name.clone_from(&raw.name);
                trajectory.parent_uid = want_parent;
                trajectory.slot_raw = want_slot.map(|s| s as u32);
                trajectory.slot = want_slot;
                trajectory.kind = want_kind;
                trajectory.asset_uid = want_asset;
                if raw.records.serialization_verified { trajectory.lenient_membership = false; }
            }
            let known_unchanged = before.is_some_and(|before| {
                let verified_read = verified_hides.is_some_and(|hides| !hides.iter().any(|hide| hide.0 == uid));
                (verified_read || previous.is_some_and(|view| view.edit_revision == Some(before.revision())))
                    && before.track(&uid).is_some_and(|old| Arc::ptr_eq(old, raw))
            });
            let same_samples = known_unchanged || (previous.is_some()
                && trajectory.frames.len() == raw.samples.len()
                && trajectory.xyz.len() == raw.samples.len()
                && raw.samples.iter().zip(trajectory.frames.iter().zip(&trajectory.xyz))
                    .all(|(sample, (&frame, xyz))| sample.frame() == frame
                        && sample.xyz().map(f32::to_bits) == xyz.map(f32::to_bits)));
            if !same_samples {
                let mut same_frames = previous.is_some() && trajectory.frames.len() == raw.samples.len();
                trajectory.xyz = raw.samples.iter().enumerate().map(|(i, sample)| {
                    same_frames = same_frames && trajectory.frames[i] == sample.frame();
                    sample.xyz()
                }).collect();
                if !same_frames {
                    trajectory.frames = raw.samples.iter().map(|s| s.frame()).collect();
                }
            }
            trajectory.raw16_sha256.clear();
            tracks.push(trajectory);
        }
        take.trajectories = tracks;
        let mut view = ViewData::build_with_previous_markers(take, plate_devices, previous, None, None);
        view.edit_revision = Some(snapshot.revision());
        view.first_points = snapshot.first_points();
        Ok(view)
    }
}
