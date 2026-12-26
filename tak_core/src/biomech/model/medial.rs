//! Static regional geometry. Extra-trajectory display names carry no identity.

use super::geometry::{conditioning, V};
use super::{leg, static_median, Joint, Side, StaticMarkers};
use crate::biomech::roles::Role;
use crate::tak::{MarkerKind, Take, Trajectory, Uid};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};
use Role::*;

// experiments/v3d_gait_com_20261115/w2_label/static_preparation.py:38-39
const MIN_CONDITIONING: f64 = 1e-3;
pub(super) const SEPARATION_MM: f64 = 3.;
// experiments/jointset_20261111/team/A/blind/code/static/finalize_static.py:41-54
const FRAGMENT_DISTANCE_M: f64 = 0.020;

#[derive(Clone, Copy, Debug)]
pub(super) struct MedialPoint {
    pub uid: Uid,
    pub xyz: V,
    pub width_mm: f64,
}

struct MedianGeometry<'a> {
    points: HashMap<Role, V>,
    regions: [[Vec<RegionalPoint<'a>>; 2]; 2],
}

struct RegionalPoint<'a> {
    track: &'a Trajectory,
    index: usize,
    sample_count: usize,
    xyz: V,
}

impl RegionalPoint<'_> {
    fn preference(&self) -> (Reverse<usize>, usize) {
        (Reverse(self.sample_count), self.index)
    }

    fn is_fragment_of(&self, other: &Self) -> bool {
        self.index != other.index
            && (self.xyz - other.xyz).norm() <= FRAGMENT_DISTANCE_M
            && !self
                .track
                .frames
                .iter()
                .any(|frame| other.track.frames.binary_search(frame).is_ok())
    }
}

pub(super) fn find_medial_points(
    static_take: &Take,
    markers: &StaticMarkers<'_>,
) -> [[Result<MedialPoint, String>; 2]; 2] {
    let mut geometry = MedianGeometry {
        points: HashMap::new(),
        regions: Default::default(),
    };
    geometry.points.extend(Role::ALL.iter().filter_map(|&role| {
        role.spec().default_display_name?;
        Some((role, point_median(markers.bound.get(role).track()?)?))
    }));
    let assigned_set_points: HashSet<_> = Role::ALL
        .iter()
        .copied()
        .filter_map(|role| {
            role.spec().default_display_name?;
            markers.designations.get(role)?;
            Some(markers.bound.get(role).track()?.uid)
        })
        .collect();
    // Editing_rule.md:19-25 defines extras by parent and slot. W1 drops very short
    // extras before regional nomination (static_geometry.py:41,57,69-80).
    let sample_count = |track: &Trajectory| track.xyz.iter().filter(|p| p[0].is_finite()).count();
    let longest = static_take
        .trajectories
        .iter()
        .map(sample_count)
        .max()
        .unwrap_or(0);
    let minimum_samples = (longest as f64 * 0.01).max(5.);
    for (index, track) in static_take.trajectories.iter().enumerate() {
        if !markers.bound.is_extra(track)
            || markers.bound.belongs_to_other_skeleton(track)
            || assigned_set_points.contains(&track.uid)
            || !matches!(
                track.kind,
                MarkerKind::SkeletonExtra | MarkerKind::OtherParent
            )
        {
            continue;
        }
        let count = sample_count(track);
        if (count as f64) < minimum_samples {
            continue;
        }
        if let Some(xyz) = point_median(track) {
            if let Some((side, joint)) = geometry.region(xyz) {
                geometry.regions[side as usize][joint as usize].push(RegionalPoint {
                    track,
                    index,
                    sample_count: count,
                    xyz,
                });
            }
        }
    }
    let mut selected = Side::ALL.map(|side| {
        Joint::ALL.map(|joint| {
            let role = Role::medial(side, joint);
            if markers.designations.get(role).is_some() {
                let track = markers.bound.get(role).track().ok_or_else(|| {
                    markers
                        .bound
                        .reason(role, markers.designations)
                        .expect("designation failed")
                })?;
                let xyz = point_median(track).ok_or_else(|| {
                    format!(
                        "No finite samples for designated role {} ({:?}) in {}.",
                        role.spec().id,
                        track.name,
                        static_take.path.display()
                    )
                })?;
                let lateral = joint.lateral_marker(side);
                let anchor = geometry.point(lateral).ok_or_else(|| {
                    markers.point(lateral).err().unwrap_or_else(|| {
                        format!("Missing lateral static marker {}.", lateral.spec().id)
                    })
                })?;
                return Ok(MedialPoint {
                    uid: track.uid,
                    xyz,
                    width_mm: (xyz - anchor).norm() * 1000.,
                });
            }
            geometry
                .select(side, joint)
                .map_err(|reason| format!("{side:?} {joint:?}: {reason}"))
        })
    });
    // W1 nominates each trajectory once (static_geometry.py:67-85).
    // Reject even across distinct input tracks if they reuse the same UID.
    let mut uses = HashMap::new();
    for side in Side::ALL {
        for joint in Joint::ALL {
            if markers
                .designations
                .get(Role::medial(side, joint))
                .is_none()
            {
                if let Ok(point) = selected[side as usize][joint as usize] {
                    *uses.entry(point.uid).or_insert(0) += 1;
                }
            }
        }
    }
    for side in Side::ALL {
        for joint in Joint::ALL {
            let point = &mut selected[side as usize][joint as usize];
            if markers
                .designations
                .get(Role::medial(side, joint))
                .is_none()
                && point.as_ref().is_ok_and(|p| uses[&p.uid] > 1)
            {
                *point = Err("A static trajectory qualifies for more than one medial role.".into());
            }
        }
    }
    selected
}

fn point_median(track: &Trajectory) -> Option<V> {
    // static_geometry.py:39-44 takes the median on the float32 sample grid.
    static_median(track).map(|median| V(median.0.map(|axis| f64::from(axis as f32))))
}

impl MedianGeometry<'_> {
    fn point(&self, role: Role) -> Option<V> {
        self.points.get(&role).copied()
    }

    fn paired_center(&self, left: Role, right: Role) -> Option<V> {
        Some((self.point(left)? + self.point(right)?) * 0.5)
    }

    fn region(&self, point: V) -> Option<(Side, Joint)> {
        // static_geometry.py:69-85 nominates by the nearest body template within
        // 500 mm. finalize_static.py:66-71 takes the side from that template.
        let (distance, _, nearest) = self
            .points
            .iter()
            .map(|(&role, &xyz)| ((point - xyz).norm(), role.spec().id, role))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)))?;
        if distance > 0.500 {
            return None;
        }
        nearest.static_region()
    }

    fn select(&self, side: Side, joint: Joint) -> Result<MedialPoint, &'static str> {
        let (own, other) = (leg(side), leg(side.other()));
        let (anchor_name, opposite_name) = match joint {
            Joint::Knee => (own.knee, other.knee),
            Joint::Ankle => (own.ankle, other.ankle),
        };
        let anchor = self
            .point(anchor_name)
            .ok_or("Missing lateral static template marker.")?;
        // static_preparation.py:376-394 uses the opposite joint or the mean of
        // available paired pelvis centers, projected onto the horizontal plane.
        let opposite = self.point(opposite_name);
        let anterior = self.paired_center(LASI, RASI);
        let posterior = self.paired_center(LPSI, RPSI);
        let target = opposite
            .or(match (anterior, posterior) {
                (Some(a), Some(p)) => Some((a + p) * 0.5),
                (a, p) => a.or(p),
            })
            .ok_or("Missing opposite joint and pelvis center for the medial direction.")?;
        let inward = horizontal_axis(target - anchor).ok_or("Degenerate medial direction.")?;
        // products/core.py:91-97 and motion_calibration.py:30,45 use shank
        // references for both MKN and MML. static_preparation.py:293-298,353-357
        // requires three finite references and area / squared spread > 0.001.
        let refs: Vec<_> = [own.knee, own.shank_marker, own.ankle]
            .iter()
            .filter_map(|&role| self.point(role))
            .collect();
        if refs.len() < 3 || conditioning(&refs) <= MIN_CONDITIONING {
            return Err("Insufficient or degenerate static geometry references.");
        }
        let ankle = if joint == Joint::Ankle {
            Some(
                self.foot(side, anchor)
                    .ok_or("Missing or degenerate static heel-to-toe geometry.")?,
            )
        } else {
            None
        };
        let candidates = &self.regions[side as usize][joint as usize];
        let height = |point: &RegionalPoint<'_>| (point.xyz.0[2] - anchor.0[2]).abs();
        // finalize_static.py:29-54 ranks the W1 canonical by height, distance,
        // count and index before letting a longer disjoint fragment represent it.
        let first = candidates
            .iter()
            .min_by(|a, b| {
                height(a)
                    .total_cmp(&height(b))
                    .then_with(|| (a.xyz - anchor).norm().total_cmp(&(b.xyz - anchor).norm()))
                    .then_with(|| a.preference().cmp(&b.preference()))
            })
            .ok_or("No static extra point meets the medial geometry.")?;
        let canonical = candidates
            .iter()
            .filter(|point| point.index == first.index || point.is_fragment_of(first))
            .min_by_key(|point| point.preference())
            .unwrap_or(first);
        // products/core.py:67,81-89 keeps the longest track per physical role.
        let physical = candidates
            .iter()
            .filter(|point| point.index == canonical.index || point.is_fragment_of(canonical))
            .min_by_key(|point| point.preference())
            .unwrap_or(canonical);
        // static_preparation.py:395-431 tests strictly inward points, applies
        // ankle geometry, then ranks distinct physical points by height and index.
        let mut ranked: Vec<_> = candidates
            .iter()
            .filter(|point| {
                point.index == physical.index
                    || (point.index != canonical.index && !point.is_fragment_of(canonical))
            })
            .filter(|point| {
                (point.xyz - anchor).dot(inward) > 0.
                    && ankle
                        .as_ref()
                        .is_none_or(|foot| foot.supports(point.xyz, anchor))
            })
            .collect();
        let height_mm = |point: &RegionalPoint<'_>| height(point) * 1000.;
        ranked.sort_by(|a, b| {
            height_mm(a)
                .total_cmp(&height_mm(b))
                .then(a.index.cmp(&b.index))
        });
        let point = ranked
            .first()
            .ok_or("No static extra point meets the medial geometry.")?;
        if ranked
            .get(1)
            .is_some_and(|second| height_mm(second) - height_mm(point) < SEPARATION_MM)
        {
            return Err("Conflicting static medial candidates within 3 mm of joint height.");
        }
        if point.index != canonical.index {
            return Err("Static medial geometry conflicts with the regional candidate.");
        }
        // experiments/v3d_gait_com_20261115/w4b_cohort/model_generate.py:133-146
        let width_mm = (point.xyz - anchor).norm() * 1000.;
        if !(20. ..=250.).contains(&width_mm) {
            return Err("Static medial width must be between 20 and 250 mm.");
        }
        Ok(MedialPoint {
            uid: point.track.uid,
            xyz: point.xyz,
            width_mm,
        })
    }

    // static_preparation.py:309-329 and assess_geometry.py:44-56 define foot axes.
    fn foot(&self, side: Side, anchor: V) -> Option<FootRegion> {
        let (own, other) = (leg(side), leg(side.other()));
        let (heel, toe) = (self.point(own.heel)?, self.point(own.toe)?);
        let forward = horizontal_axis(toe - heel)?;
        let mut lateral = V([forward.0[1], -forward.0[0], 0.]);
        if (anchor - heel).dot(lateral) < 0. {
            lateral = lateral * -1.;
        }
        Some(FootRegion {
            heel,
            toe,
            forward,
            lateral,
            other: self.point(other.heel).zip(self.point(other.toe)),
        })
    }
}

fn horizontal_axis(vector: V) -> Option<V> {
    let vector = vector.horizontal();
    (vector.norm() > 1e-6).then(|| vector.unit()).flatten()
}

// static_preparation.py:301-306 defines horizontal finite-segment distance.
fn foot_distance(point: V, heel: V, toe: V) -> Option<f64> {
    let along = (toe - heel).horizontal();
    let length_squared = along.dot(along);
    if length_squared <= 1e-12 {
        return None;
    }
    let delta = (point - heel).horizontal();
    let weight = (delta.dot(along) / length_squared).clamp(0., 1.);
    Some((delta - along * weight).norm())
}

struct FootRegion {
    heel: V,
    toe: V,
    forward: V,
    lateral: V,
    other: Option<(V, V)>,
}

impl FootRegion {
    // static_preparation.py:330-334 and assess_geometry.py:51-56 give the ankle gates.
    fn supports(&self, point: V, anchor: V) -> bool {
        let offset = point - anchor;
        let height = point.0[2];
        let across = -offset.dot(self.lateral);
        let forward = offset.dot(self.forward).abs();
        let other = self
            .other
            .and_then(|(heel, toe)| foot_distance(point, heel, toe));
        height <= 0.150
            && height - self.heel.0[2].max(self.toe.0[2]) >= 0.005
            && (point - self.heel).dot(self.lateral) < 0.
            && (0.060..=0.140).contains(&across)
            && forward <= 0.060
            && foot_distance(point, self.heel, self.toe)
                .is_some_and(|own| own <= 0.090 && other.is_none_or(|other| own < other))
    }
}
