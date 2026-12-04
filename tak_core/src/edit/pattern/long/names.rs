//! The two frozen name tables agree on membership, with different bone names
//! and joint iteration orders. No asset geometry is consulted.
use super::{Kind, Packet};
use std::collections::BTreeMap;

pub const DECLARATION: &str = "Conventional Full Body (39)";

// (marker, Astra bone, Sol bone). Sorted by marker for Sol's group order.
pub const MARKERS: [(&str, &str, &str); 39] = [
    ("C7", "thorax", "thorax"),
    ("CLAV", "thorax", "thorax"),
    ("LASI", "pelvis", "pelvis"),
    ("LANK", "L_shank", "shank_L"),
    ("LBHD", "head", "head"),
    ("LELB", "L_upper_arm", "humerus_L"),
    ("LFHD", "head", "head"),
    ("LFIN", "L_hand", "hand_L"),
    ("LFRM", "L_forearm", "forearm_L"),
    ("LHEE", "L_foot", "foot_L"),
    ("LKNE", "L_thigh", "femur_L"),
    ("LPSI", "pelvis", "pelvis"),
    ("LSHO", "thorax", "thorax"),
    ("LTHI", "L_thigh", "femur_L"),
    ("LTIB", "L_shank", "shank_L"),
    ("LTOE", "L_foot", "foot_L"),
    ("LUPA", "L_upper_arm", "humerus_L"),
    ("LWRA", "L_forearm", "forearm_L"),
    ("LWRB", "L_forearm", "forearm_L"),
    ("RANK", "R_shank", "shank_R"),
    ("RASI", "pelvis", "pelvis"),
    ("RBAK", "thorax", "thorax"),
    ("RBHD", "head", "head"),
    ("RELB", "R_upper_arm", "humerus_R"),
    ("RFHD", "head", "head"),
    ("RFIN", "R_hand", "hand_R"),
    ("RFRM", "R_forearm", "forearm_R"),
    ("RHEE", "R_foot", "foot_R"),
    ("RKNE", "R_thigh", "femur_R"),
    ("RPSI", "pelvis", "pelvis"),
    ("RSHO", "thorax", "thorax"),
    ("RTHI", "R_thigh", "femur_R"),
    ("RTIB", "R_shank", "shank_R"),
    ("RTOE", "R_foot", "foot_R"),
    ("RUPA", "R_upper_arm", "humerus_R"),
    ("RWRA", "R_forearm", "forearm_R"),
    ("RWRB", "R_forearm", "forearm_R"),
    ("STRN", "thorax", "thorax"),
    ("T10", "thorax", "thorax"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JointKind {
    Ball,
    Hinge,
    Other,
}
use JointKind::{Ball, Hinge, Other};

pub(super) const ASTRA_LINKS: [(&str, &str, JointKind); 14] = [
    ("pelvis", "L_thigh", Ball),
    ("pelvis", "R_thigh", Ball),
    ("L_thigh", "L_shank", Hinge),
    ("R_thigh", "R_shank", Hinge),
    ("L_shank", "L_foot", Hinge),
    ("R_shank", "R_foot", Hinge),
    ("thorax", "L_upper_arm", Ball),
    ("thorax", "R_upper_arm", Ball),
    ("L_upper_arm", "L_forearm", Hinge),
    ("R_upper_arm", "R_forearm", Hinge),
    ("L_forearm", "L_hand", Other),
    ("R_forearm", "R_hand", Other),
    ("pelvis", "thorax", Other),
    ("thorax", "head", Other),
];

pub(super) type SolLink = (
    &'static str,
    &'static str,
    JointKind,
    &'static [&'static str],
);
pub(super) const SOL_LINKS: [SolLink; 14] = [
    ("thorax", "head", Other, &[]),
    ("pelvis", "thorax", Other, &[]),
    ("thorax", "humerus_L", Ball, &["LSHO"]),
    ("thorax", "humerus_R", Ball, &["RSHO"]),
    ("humerus_L", "forearm_L", Hinge, &["LELB"]),
    ("humerus_R", "forearm_R", Hinge, &["RELB"]),
    ("forearm_L", "hand_L", Other, &["LWRA", "LWRB"]),
    ("forearm_R", "hand_R", Other, &["RWRA", "RWRB"]),
    ("pelvis", "femur_L", Ball, &[]),
    ("pelvis", "femur_R", Ball, &[]),
    ("femur_L", "shank_L", Hinge, &["LKNE"]),
    ("femur_R", "shank_R", Hinge, &["RKNE"]),
    ("shank_L", "foot_L", Hinge, &["LANK"]),
    ("shank_R", "foot_R", Hinge, &["RANK"]),
];

pub(super) struct Names {
    pub(super) tracks: [usize; 39],
    by_track: Vec<Option<usize>>,
}

impl Names {
    pub(super) fn index_bytes(&self) -> usize {
        self.by_track.capacity() * std::mem::size_of::<Option<usize>>()
    }

    pub(super) fn index(&self, column: usize) -> usize {
        self.by_track[column].expect("structural set column")
    }

    // Coordinate-only callers supply structural names and a declaration.
    // This signature is derived here and cannot contradict those inputs.
    pub(super) fn new(
        packet: &Packet,
        declaration: Option<&str>,
        names: &[Option<&str>],
    ) -> Option<Self> {
        if declaration != Some(DECLARATION) || names.len() != packet.tracks() {
            return None;
        }
        let mut tracks = [usize::MAX; 39];
        let mut by_track = vec![None; names.len()];
        for (column, (kind, name)) in packet.kinds.iter().zip(names).enumerate() {
            if *kind != Kind::Set {
                continue;
            }
            let token = (*name)?.rsplit([':', '/', '|']).next()?;
            // Python strip also accepts the four ASCII information separators.
            let label = token.trim_matches(|c: char| {
                c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
            }).to_uppercase();
            let index = MARKERS.iter().position(|marker| marker.0 == label)?;
            if tracks[index] != usize::MAX {
                return None;
            }
            tracks[index] = column;
            by_track[column] = Some(index);
        }
        tracks
            .iter()
            .all(|&column| column != usize::MAX)
            .then_some(Self { tracks, by_track })
    }

    pub(super) fn astra(&self, column: usize) -> &'static str {
        MARKERS[self.by_track[column].expect("structural set column")].1
    }

    pub(super) fn sol(&self, column: usize) -> &'static str {
        MARKERS[self.by_track[column].expect("structural set column")].2
    }

    pub(super) fn name(&self, column: usize) -> &'static str {
        MARKERS[self.by_track[column].expect("structural set column")].0
    }

    pub(super) fn column(&self, name: &str) -> usize {
        self.tracks[MARKERS.iter().position(|marker| marker.0 == name).unwrap()]
    }

    pub(super) fn groups(&self) -> BTreeMap<&'static str, Vec<usize>> {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for &column in &self.tracks {
            groups.entry(self.sol(column)).or_default().push(column);
        }
        groups
    }
}

pub(super) fn astra_neighbours(tag: &str) -> BTreeMap<&'static str, JointKind> {
    ASTRA_LINKS
        .iter()
        .filter_map(|&(a, b, kind)| {
            if a == tag {
                Some((b, kind))
            } else if b == tag {
                Some((a, kind))
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn sol_neighbours(tag: &str, groups: &BTreeMap<&str, Vec<usize>>) -> Vec<usize> {
    SOL_LINKS
        .iter()
        .filter_map(|&(a, b, _, _)| {
            if a == tag {
                Some(b)
            } else if b == tag {
                Some(a)
            } else {
                None
            }
        })
        .flat_map(|peer| groups[peer].iter().copied())
        .collect()
}

pub(super) fn region(bone: &str) -> &str {
    bone.strip_prefix("L_")
        .or_else(|| bone.strip_prefix("R_"))
        .unwrap_or(bone)
}
