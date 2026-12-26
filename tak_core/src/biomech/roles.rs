//! Body-model role definitions, asset-slot binding, and reported provenance.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::tak::{MarkerKind, Take, Trajectory, Uid};

use super::model::{Joint, Side};
use super::profile::{ProfileReport, Selected};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct RoleSpec {
    pub id: &'static str,
    pub default_display_name: Option<&'static str>,
    pub side: Option<Side>,
    pub used_by: &'static str,
}

macro_rules! marker_roles {
    ($($id:ident, $default:expr, $side:expr, $uses:literal;)+) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Role { $($id,)+ }

        pub static MARKER_ROLES: &[RoleSpec] = &[$(RoleSpec {
            id: stringify!($id),
            default_display_name: $default,
            side: $side,
            used_by: $uses,
        },)+];

        impl Role {
            pub const ALL: &[Self] = &[$(Self::$id,)+];

            pub fn spec(self) -> &'static RoleSpec {
                &MARKER_ROLES[self as usize]
            }
        }
    };
}

use Side::{Left, Right};

marker_roles! {
    LASI, Some("LASI"), Some(Left), "pelvis and hip geometry, pelvis tracking, joint angles, medial direction";
    RASI, Some("RASI"), Some(Right), "pelvis and hip geometry, pelvis tracking, joint angles, medial direction";
    LPSI, Some("LPSI"), Some(Left), "pelvis geometry and tracking, joint angles, medial direction";
    RPSI, Some("RPSI"), Some(Right), "pelvis geometry and tracking, joint angles, medial direction";
    LTHI, Some("LTHI"), Some(Left), "thigh geometry and tracking, static medial region";
    RTHI, Some("RTHI"), Some(Right), "thigh geometry and tracking, static medial region";
    LKNE, Some("LKNE"), Some(Left), "thigh geometry and tracking, medial geometry, joint angles";
    RKNE, Some("RKNE"), Some(Right), "thigh geometry and tracking, medial geometry, joint angles";
    LTIB, Some("LTIB"), Some(Left), "shank geometry and tracking, medial geometry";
    RTIB, Some("RTIB"), Some(Right), "shank geometry and tracking, medial geometry";
    LANK, Some("LANK"), Some(Left), "shank geometry and tracking, foot tracking, medial geometry, joint angles";
    RANK, Some("RANK"), Some(Right), "shank geometry and tracking, foot tracking, medial geometry, joint angles";
    LHEE, Some("LHEE"), Some(Left), "foot geometry and tracking, medial geometry, joint angles";
    RHEE, Some("RHEE"), Some(Right), "foot geometry and tracking, medial geometry, joint angles";
    LTOE, Some("LTOE"), Some(Left), "foot geometry and tracking, medial geometry, joint angles";
    RTOE, Some("RTOE"), Some(Right), "foot geometry and tracking, medial geometry, joint angles";
    LFHD, Some("LFHD"), Some(Left), "head geometry and tracking";
    RFHD, Some("RFHD"), Some(Right), "head geometry and tracking";
    LBHD, Some("LBHD"), Some(Left), "head geometry and tracking";
    RBHD, Some("RBHD"), Some(Right), "head geometry and tracking";
    C7, Some("C7"), None, "thorax geometry and tracking";
    CLAV, Some("CLAV"), None, "thorax geometry and tracking";
    STRN, Some("STRN"), None, "thorax geometry and tracking";
    T10, Some("T10"), None, "thorax geometry and tracking";
    LSHO, Some("LSHO"), Some(Left), "thorax width";
    RSHO, Some("RSHO"), Some(Right), "thorax width";
    LKNE_MED, None, Some(Left), "knee width, medial point";
    RKNE_MED, None, Some(Right), "knee width, medial point";
    LANK_MED, None, Some(Left), "ankle width, medial point";
    RANK_MED, None, Some(Right), "ankle width, medial point";
    RBAK, Some("RBAK"), Some(Right), "set reference, no segment output";
    LELB, Some("LELB"), Some(Left), "set reference, no segment output";
    LUPA, Some("LUPA"), Some(Left), "set reference, no segment output";
    LWRA, Some("LWRA"), Some(Left), "set reference, no segment output";
    LWRB, Some("LWRB"), Some(Left), "set reference, no segment output";
    LFRM, Some("LFRM"), Some(Left), "set reference, no segment output";
    LFIN, Some("LFIN"), Some(Left), "set reference, no segment output";
    RELB, Some("RELB"), Some(Right), "set reference, no segment output";
    RUPA, Some("RUPA"), Some(Right), "set reference, no segment output";
    RWRA, Some("RWRA"), Some(Right), "set reference, no segment output";
    RWRB, Some("RWRB"), Some(Right), "set reference, no segment output";
    RFRM, Some("RFRM"), Some(Right), "set reference, no segment output";
    RFIN, Some("RFIN"), Some(Right), "set reference, no segment output";
}

impl Role {
    pub fn medial(side: Side, joint: Joint) -> Self {
        match (side, joint) {
            (Left, Joint::Knee) => Self::LKNE_MED,
            (Right, Joint::Knee) => Self::RKNE_MED,
            (Left, Joint::Ankle) => Self::LANK_MED,
            (Right, Joint::Ankle) => Self::RANK_MED,
        }
    }

    pub(super) fn static_region(self) -> Option<(Side, Joint)> {
        use Role::*;
        let joint = match self {
            LKNE | RKNE | LTIB | RTIB | LTHI | RTHI => Joint::Knee,
            LANK | RANK | LHEE | RHEE | LTOE | RTOE => Joint::Ankle,
            _ => return None,
        };
        Some((self.spec().side?, joint))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Designations(BTreeMap<Role, String>);

pub(crate) fn role_error(why: &str) -> String {
    let ids: Vec<_> = MARKER_ROLES.iter().map(|row| row.id).collect();
    format!("{why} Valid role IDs: {}.", ids.join(", "))
}

impl Designations {
    /// Add one exact display name. Duplicate roles and blank names are refused.
    pub fn insert(&mut self, id: &str, name: &str) -> Result<(), String> {
        let role = Role::ALL
            .iter()
            .copied()
            .find(|role| role.spec().id == id)
            .ok_or_else(|| role_error(&format!("Unknown marker role {id:?}.")))?;
        if name.trim().is_empty() {
            return Err(role_error(&format!("Empty display name for {id}.")));
        }
        match self.0.entry(role) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(name.to_owned());
                Ok(())
            }
            _ => Err(role_error(&format!(
                "Marker role {id} was designated twice."
            ))),
        }
    }

    pub fn get(&self, role: Role) -> Option<&str> {
        self.0.get(&role).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerSource {
    Default,
    Designated,
    StaticGeometry,
    Virtual,
    TypedWidth,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MarkerBinding {
    pub designated_display_name: Option<String>,
    pub static_slot_default: Option<SlotDefault>,
    pub walking_slot_default: Option<SlotDefault>,
    /// Walking track or derived diagnostic source, including failed attempts.
    pub source: Option<MarkerSource>,
    pub static_source: Option<MarkerSource>,
    pub static_display_name: Option<String>,
    pub walking_display_name: Option<String>,
    pub static_uid: Option<String>,
    pub walking_uid: Option<String>,
    pub static_frames_present: usize,
    pub frames_present: usize,
    pub static_reason: Option<String>,
    pub walking_reason: Option<String>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SlotDefault {
    pub slot: i32,
    pub uid: Option<String>,
    pub display_name: Option<String>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MarkerReport {
    pub role_table: &'static [RoleSpec],
    pub bindings: BTreeMap<&'static str, MarkerBinding>,
    pub walking_profile: Option<ProfileReport>,
    pub static_profile: Option<ProfileReport>,
    pub static_match: Option<&'static str>,
    pub static_match_reason: Option<String>,
    pub static_extras: Vec<super::model::StaticExtra>,
    pub extras: Vec<super::model::WalkingExtra>,
    pub extra_assignment_issues: BTreeMap<String, String>,
}

impl Default for MarkerReport {
    fn default() -> Self {
        Self {
            role_table: MARKER_ROLES,
            bindings: Role::ALL
                .iter()
                .map(|role| (role.spec().id, MarkerBinding::default()))
                .collect(),
            walking_profile: None,
            static_profile: None,
            static_match: None,
            static_match_reason: None,
            static_extras: Vec::new(),
            extras: Vec::new(),
            extra_assignment_issues: BTreeMap::new(),
        }
    }
}

impl MarkerReport {
    pub(super) fn row(&mut self, role: Role) -> &mut MarkerBinding {
        self.bindings
            .get_mut(role.spec().id)
            .expect("registered role")
    }
}

#[derive(Clone, Copy)]
pub(super) enum Binding<'a> {
    Unassigned,
    Missing,
    Ambiguous,
    Track(&'a Trajectory),
}

impl<'a> Binding<'a> {
    pub(super) fn track(self) -> Option<&'a Trajectory> {
        match self {
            Self::Track(track) => Some(track),
            _ => None,
        }
    }
}

pub(super) struct BoundRoles<'a> {
    pub(super) take: &'a Take,
    pub(super) selected: Option<Selected<'a>>,
    pub(super) profile_report: ProfileReport,
    assets: HashSet<Uid>,
    slots: HashMap<i32, Binding<'a>>,
    roles: Vec<Binding<'a>>,
}

impl<'a> BoundRoles<'a> {
    pub(super) fn new(
        take: &'a Take,
        designations: &Designations,
        (selected, profile_report): (Option<Selected<'a>>, ProfileReport),
    ) -> Self {
        let mut bound = Self {
            take,
            selected,
            profile_report,
            assets: take.assets.iter().map(|asset| asset.uid).collect(),
            slots: HashMap::new(),
            roles: Vec::with_capacity(Role::ALL.len()),
        };
        let mut named = HashMap::new();
        for track in &take.trajectories {
            if is_named(track) && !bound.belongs_to_other_skeleton(track) {
                named
                    .entry(track.name.as_str())
                    .and_modify(|slot| *slot = Binding::Ambiguous)
                    .or_insert(Binding::Track(track));
            }
            if selected.is_some_and(|choice| track.parent_uid == Some(choice.asset.uid)) {
                if let Some(slot) = track.slot.filter(|&slot| slot > 0) {
                    bound
                        .slots
                        .entry(slot)
                        .and_modify(|slot| *slot = Binding::Ambiguous)
                        .or_insert(Binding::Track(track));
                }
            }
        }
        bound.roles = Role::ALL
            .iter()
            .map(|&role| {
                if selected.is_none() {
                    Binding::Missing
                } else if let Some(name) = designations.get(role) {
                    named.get(name).copied().unwrap_or(Binding::Missing)
                } else if let Some(slot) = bound.default_slot(role) {
                    bound.slot_binding(slot)
                } else {
                    Binding::Unassigned
                }
            })
            .collect();
        bound
    }

    fn default_slot(&self, role: Role) -> Option<i32> {
        self.selected?.profile.slot(role)
    }

    fn slot_binding(&self, slot: i32) -> Binding<'a> {
        self.slots.get(&slot).copied().unwrap_or(Binding::Missing)
    }

    pub(super) fn slot_default(&self, role: Role) -> Option<SlotDefault> {
        let slot = self.default_slot(role)?;
        let binding = self.slot_binding(slot);
        Some(SlotDefault {
            slot,
            uid: binding.track().map(|track| crate::tak::uid_hex(&track.uid)),
            display_name: binding.track().map(|track| track.name.clone()),
            reason: self.binding_reason(role, binding, &format!("Skeleton slot {slot}")),
        })
    }

    pub(super) fn is_template(&self, track: &Trajectory) -> bool {
        track
            .parent_uid
            .is_some_and(|uid| self.assets.contains(&uid))
            && track.slot.is_some_and(|n| n > 0)
    }

    pub(super) fn is_extra(&self, track: &Trajectory) -> bool {
        is_named(track) && !self.is_template(track)
    }

    pub(super) fn belongs_to_other_skeleton(&self, track: &Trajectory) -> bool {
        self.selected.is_some_and(|choice| {
            track
                .parent_uid
                .is_some_and(|uid| uid != choice.asset.uid && self.assets.contains(&uid))
        })
    }

    pub(super) fn get(&self, role: Role) -> Binding<'a> {
        self.roles[role as usize]
    }

    pub(super) fn reason(&self, role: Role, designations: &Designations) -> Option<String> {
        if let Some(name) = designations.get(role) {
            return self.binding_reason(
                role,
                self.get(role),
                &format!("designated display name {name:?}"),
            );
        }
        role.spec().default_display_name?;
        let Some(selected) = self.selected else {
            return self.profile_report.reason.clone();
        };
        let Some(slot) = self.default_slot(role) else {
            return Some(format!(
                "Role {} is absent from {}.",
                role.spec().id,
                selected.profile.name
            ));
        };
        self.binding_reason(role, self.get(role), &format!("Skeleton slot {slot}"))
    }

    fn binding_reason(&self, role: Role, binding: Binding<'_>, label: &str) -> Option<String> {
        let why = match binding {
            Binding::Ambiguous => "Multiple trajectories",
            Binding::Missing => "No trajectory",
            _ => return None,
        };
        Some(format!(
            "{why} for role {} ({label}) in {}.",
            role.spec().id,
            self.take.path.display()
        ))
    }
}

pub(super) fn is_named(track: &Trajectory) -> bool {
    track.kind != MarkerKind::Unlabeled && !track.name.is_empty()
}

pub(super) fn frames_present(track: &Trajectory) -> usize {
    track
        .xyz
        .iter()
        .filter(|point| point.iter().all(|v| v.is_finite()))
        .count()
}
