//! Supported Motive Skeleton declarations, independent of trajectory display names.

use std::collections::HashSet;

use serde::Serialize;

use crate::marker_sets::FULL_BODY_39;
use crate::tak::{uid_hex, SkeletonAsset, Take, Trajectory};

use super::roles::Role::{self, *};

pub(crate) struct Profile {
    pub(crate) name: &'static str,
    pub(crate) slots: &'static [(i32, u32, Role)],
}

pub(crate) const UPPER_BODY_MISSING: &str = "upper body markers not in this marker set";
pub(crate) const LOWER_BODY_16: &str = "Conventional Lower Body (16)";

fn profile(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|profile| profile.name == name)
}

impl Profile {
    pub(super) fn slot(&self, role: Role) -> Option<i32> {
        self.slots
            .iter()
            .find_map(|&(slot, _, id)| (id == role).then_some(slot))
    }
}

// Positive primary constraints from r9_markerset_model_check/slot_evidence.csv.
// Tuple order: (signed slot, joint ID, model role).
pub(crate) const PROFILES: &[Profile] = &[
    Profile {
        name: FULL_BODY_39,
        slots: &[
            (1, 1, LASI),
            (2, 1, RASI),
            (3, 1, LPSI),
            (4, 1, RPSI),
            (5, 3, C7),
            (6, 3, T10),
            (7, 3, RBAK),
            (8, 3, CLAV),
            (9, 3, STRN),
            (10, 5, LFHD),
            (11, 5, RFHD),
            (12, 5, LBHD),
            (13, 5, RBHD),
            (14, 6, LSHO),
            (15, 7, LELB),
            (16, 7, LUPA),
            (17, 9, LWRA),
            (18, 9, LWRB),
            (19, 8, LFRM),
            (20, 9, LFIN),
            (21, 10, RSHO),
            (22, 11, RELB),
            (23, 11, RUPA),
            (24, 13, RWRA),
            (25, 13, RWRB),
            (26, 12, RFRM),
            (27, 13, RFIN),
            (28, 14, LTHI),
            (29, 14, LKNE),
            (30, 15, LANK),
            (31, 15, LTIB),
            (32, 16, LTOE),
            (33, 16, LHEE),
            (34, 18, RTHI),
            (35, 18, RKNE),
            (36, 19, RANK),
            (37, 19, RTIB),
            (38, 20, RTOE),
            (39, 20, RHEE),
        ],
    },
    Profile {
        name: LOWER_BODY_16,
        slots: &[
            (1, 1, LASI),
            (2, 1, RASI),
            (3, 1, LPSI),
            (4, 1, RPSI),
            (27, 14, LTHI),
            (28, 14, LKNE),
            (29, 15, LANK),
            (30, 15, LTIB),
            (31, 16, LTOE),
            (32, 16, LHEE),
            (33, 18, RTHI),
            (34, 18, RKNE),
            (35, 19, RANK),
            (36, 19, RTIB),
            (37, 20, RTOE),
            (38, 20, RHEE),
        ],
    },
];

#[derive(Clone, Debug, Serialize)]
pub struct AssetCheck {
    pub asset_uid: String,
    pub asset_name: String,
    pub set_name: Option<String>,
    pub declared_positive_slots: Option<usize>,
    pub observed_positive_slots: usize,
    pub observed_positive_tracks: usize,
    pub frames_with_any_set_track: usize,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkeletonSource {
    User,
    OnlyMatch,
    SameName,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProfileReport {
    pub assets: Vec<AssetCheck>,
    pub selected_asset_uid: Option<String>,
    pub selected_set: Option<&'static str>,
    pub selection_source: Option<SkeletonSource>,
    pub reason: Option<String>,
    #[serde(skip)]
    required_set: Option<&'static str>,
}

impl ProfileReport {
    pub fn candidates(&self) -> impl Iterator<Item = &AssetCheck> {
        self.assets.iter().filter(|check| {
            check.reason.is_none()
                && self
                    .required_set
                    .is_none_or(|set| check.set_name.as_deref() == Some(set))
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Selected<'a> {
    pub asset: &'a SkeletonAsset,
    pub profile: &'static Profile,
}

pub(super) enum Selection<'a> {
    Walking(Option<&'a str>),
    Static(Selected<'a>),
}

/// Inspect walking candidates on a worker before presenting an asset picker.
pub fn inspect(take: &Take, requested: Option<&str>) -> ProfileReport {
    select(take, Selection::Walking(requested)).1
}

pub(crate) fn inspect_anatomy(
    walking: &Take,
    standing: &Take,
    requested: Option<&str>,
) -> Option<(ProfileReport, ProfileReport)> {
    let (selected, walking) = select(walking, Selection::Walking(requested));
    let (_, standing) = select(standing, Selection::Static(selected?));
    standing.selected_asset_uid.as_ref()?;
    Some((walking, standing))
}

/// Canonical positive-slot roles for a verified profile, independent of displayed names.
pub(crate) fn anatomy_slots(name: &str) -> Option<Vec<(i32, &'static str)>> {
    Some(profile(name)?.slots.iter().map(|&(slot, _, role)| (slot, role.spec().id)).collect())
}

pub(super) fn select<'a>(
    take: &'a Take,
    selection: Selection<'_>,
) -> (Option<Selected<'a>>, ProfileReport) {
    let (assets, matches): (Vec<_>, Vec<_>) =
        take.assets.iter().map(|asset| check(take, asset)).unzip();
    let required_set = match selection {
        Selection::Static(walking) => Some(walking.profile.name),
        Selection::Walking(_) => None,
    };
    let candidates: Vec<_> = matches
        .iter()
        .flatten()
        .copied()
        .filter(|choice| required_set.is_none_or(|set| choice.profile.name == set))
        .collect();
    let (selected, selection_source, reason) = match selection {
        Selection::Walking(Some(requested)) => match explicit(requested, &assets, &matches) {
            Ok(choice) => (Some(choice), Some(SkeletonSource::User), None),
            Err(reason) => (None, Some(SkeletonSource::User), Some(reason)),
        },
        Selection::Walking(None) => match candidates.as_slice() {
            [choice] => (Some(*choice), Some(SkeletonSource::OnlyMatch), None),
            _ => (None, None, Some(default_refusal(&assets, candidates.len()))),
        },
        Selection::Static(walking) => match pair_static(walking, &candidates) {
            Ok((choice, source)) => (Some(choice), Some(source), None),
            Err(reason) => (None, None, Some(reason)),
        },
    };
    let report = ProfileReport {
        assets,
        selected_asset_uid: selected.map(|choice| uid_hex(&choice.asset.uid)),
        selected_set: selected.map(|choice| choice.profile.name),
        selection_source,
        reason,
        required_set,
    };
    (selected, report)
}

fn check<'a>(take: &Take, asset: &'a SkeletonAsset) -> (AssetCheck, Option<Selected<'a>>) {
    let tracks: Vec<&Trajectory> = take
        .trajectories
        .iter()
        .filter(|track| track.parent_uid == Some(asset.uid) && track.slot.is_some_and(|n| n > 0))
        .collect();
    let observed: HashSet<_> = tracks.iter().filter_map(|track| track.slot).collect();
    let frames: HashSet<_> = tracks
        .iter()
        .flat_map(|track| track.frames.iter().zip(track.xyz.iter()))
        .filter_map(|(&frame, xyz)| xyz.iter().all(|v| v.is_finite()).then_some(frame))
        .collect();
    let declaration = asset
        .model
        .as_ref()
        .or(asset.slot_comparison_model.as_ref())
        .map(|model| {
            let mut slots: Vec<_> = model
                .constraints
                .iter()
                .filter(|point| point.primary && point.slot > 0)
                .map(|point| (point.slot, point.joint_id))
                .collect();
            slots.sort_unstable();
            slots
        });
    let matched = match_profile(asset, declaration.as_deref(), &observed);
    let selected = matched
        .as_ref()
        .ok()
        .map(|profile| Selected { asset, profile });
    (
        AssetCheck {
            asset_uid: uid_hex(&asset.uid),
            asset_name: asset.name.clone(),
            set_name: asset.markerset_name.clone(),
            declared_positive_slots: declaration.as_ref().map(Vec::len),
            observed_positive_slots: observed.len(),
            observed_positive_tracks: tracks.len(),
            frames_with_any_set_track: frames.len(),
            reason: matched.err(),
        },
        selected,
    )
}

fn match_profile(
    asset: &SkeletonAsset,
    declaration: Option<&[(i32, u32)]>,
    observed: &HashSet<i32>,
) -> Result<&'static Profile, String> {
    if asset.name.trim().is_empty() {
        return Err("Skeleton asset name is missing.".into());
    }
    let name = asset
        .markerset_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .ok_or("Skeleton marker-set name is missing.")?;
    let profile = profile(name).ok_or_else(|| format!("Unsupported marker set {name:?}."))?;
    let declared = declaration.ok_or("Positive-slot and joint-ID declaration is unavailable.")?;
    let expected = profile.slots.iter().map(|&(slot, joint, _)| (slot, joint));
    if !declared.iter().copied().eq(expected.clone()) {
        return Err(format!(
            "Positive-slot and joint-ID inventory mismatch: expected {} slots, declared {}. Expected {expected:?}, found {declared:?}.",
            profile.slots.len(),
            declared.len(),
            expected = expected.collect::<Vec<_>>(),
        ));
    }
    if let Some(slot) = observed
        .iter()
        .filter(|slot| !declared.iter().any(|&(known, _)| known == **slot))
        .min()
    {
        return Err(format!(
            "Observed positive slot {slot} is outside the profile."
        ));
    }
    Ok(profile)
}

fn explicit<'a>(
    requested: &str,
    assets: &[AssetCheck],
    matches: &[Option<Selected<'a>>],
) -> Result<Selected<'a>, String> {
    let by_uid = assets
        .iter()
        .position(|asset| asset.asset_uid.eq_ignore_ascii_case(requested));
    let index = match by_uid {
        Some(index) => index,
        None => {
            let mut names = assets
                .iter()
                .enumerate()
                .filter(|(_, asset)| asset.asset_name == requested);
            let (index, _) = names
                .next()
                .ok_or_else(|| format!("Skeleton asset {requested:?} was not found."))?;
            if names.next().is_some() {
                return Err(format!(
                    "Skeleton asset name {requested:?} is shared by multiple assets. Pick a UID."
                ));
            }
            index
        }
    };
    matches[index].ok_or_else(|| {
        let asset = &assets[index];
        let reason = asset.reason.as_deref().expect("asset refused");
        format!(
            "Skeleton asset {:?} ({}): {reason}",
            asset.asset_name, asset.asset_uid
        )
    })
}

fn pair_static<'a>(
    walking: Selected<'_>,
    candidates: &[Selected<'a>],
) -> Result<(Selected<'a>, SkeletonSource), String> {
    let name = &walking.asset.name;
    let set = walking.profile.name;
    let mut same_name = candidates
        .iter()
        .filter(|choice| choice.asset.name == *name);
    if let Some(choice) = same_name.next() {
        return if same_name.next().is_none() {
            Ok((*choice, SkeletonSource::SameName))
        } else {
            Err(format!(
                "Multiple static Skeleton assets named {name:?} match {set}."
            ))
        };
    }
    match candidates {
        [choice] => Ok((*choice, SkeletonSource::OnlyMatch)),
        [] => Err(format!(
            "No static Skeleton asset matches {set} for walking asset {name:?}."
        )),
        _ => Err(format!(
            "Multiple static Skeleton assets match {set}, and none is named {name:?}."
        )),
    }
}

fn default_refusal(assets: &[AssetCheck], matches: usize) -> String {
    if assets.is_empty() {
        return "Take has no Skeleton asset (0 found).".into();
    }
    let details = assets
        .iter()
        .map(|asset| {
            format!(
                "{:?} ({}, set {:?}, {} declared, {} observed, {} tracks): {}",
                asset.asset_name,
                asset.asset_uid,
                asset.set_name,
                asset
                    .declared_positive_slots
                    .map_or_else(|| "unknown".into(), |n| n.to_string()),
                asset.observed_positive_slots,
                asset.observed_positive_tracks,
                asset.reason.as_deref().unwrap_or("matches")
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    format!(
        "Need exactly one matching Skeleton asset, found {matches} of {}. {details}",
        assets.len()
    )
}
