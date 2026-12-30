//! Read-only observations from the selected Motive skeleton.
use super::{
    fit::{self, Sample, Subject},
    math::{self, V},
    Model,
};
use crate::{
    biomech::{
        self,
        inputs::VariableOwner,
        profile::{self, ProfileReport},
        static_find,
    },
    tak::{self, MarkerKind, Take},
    view_data::detect_unit_scale,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

const GAP_SECONDS: f64 = 0.5;
const STATIC_WINDOW: usize = 30;
const GRAVITY: f64 = 9.80665;
const STATIC_ROUND: f64 = 1_000_000.;
const ELBOW_WIDTH_RANGE: (f64, f64) = (0.045, 0.18);
const ELBOW_INWARD_MIN: f64 = 0.20;
const ELBOW_ALONG_MAX: f64 = 0.65;
const ELBOW_NEIGHBOUR_RATIO: f64 = 1.1;

fn round_static(p: f64) -> f64 {
    (p * STATIC_ROUND).round() / STATIC_ROUND
}
fn inner_elbow_score(outer: V, shoulder: V, wrist: V, left: V, sign: f64, point: V) -> Option<f64> {
    let d = point - outer;
    let width = d.norm();
    let inward = d.dot(left) * sign;
    let along = d.dot((outer - shoulder).unit()).abs();
    ((ELBOW_WIDTH_RANGE.0..=ELBOW_WIDTH_RANGE.1).contains(&width)
        && inward > ELBOW_INWARD_MIN * width
        && along < ELBOW_ALONG_MAX * width
        && (point - shoulder).norm() > ELBOW_NEIGHBOUR_RATIO * width
        && (point - wrist).norm() > ELBOW_NEIGHBOUR_RATIO * width)
        .then_some(width + 0.5 * along - 0.2 * inward)
}

pub struct Prepared {
    pub calibration: Arc<Calibration>,
    pub first: i64,
    pub frames: Vec<Sample>,
}

pub struct Calibration {
    pub subject: Subject,
    skeleton_choice: Option<String>,
    extras: Vec<(String, String, MarkerKind)>,
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|x| x.is_finite());
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n == 0 {
        None
    } else {
        Some((values[n / 2] + values[(n - 1) / 2]) * 0.5)
    }
}
fn normalize(take: &Take) -> Take {
    let mut official = take.clone();
    official.trajectories.retain(|t| t.kind == MarkerKind::Template);
    let scale = detect_unit_scale(&official);
    let mut take = take.clone();
    if scale != 1. {
        for t in &mut take.trajectories {
            t.xyz = t.xyz.iter().map(|v| v.map(|x| x * scale)).collect();
        }
    }
    take
}

fn selected_tracks(take: &Take, profile: &ProfileReport) -> Result<Vec<(String, usize)>, String> {
    let uid = profile
        .selected_asset_uid
        .as_ref()
        .ok_or("사용할 스켈레톤을 고를 수 없어요.")?;
    let set = profile.selected_set.ok_or("지원하는 마커 세트가 없어요.")?;
    let slots = biomech::profile::anatomy_slots(set).ok_or("지원하는 마커 세트가 없어요.")?;
    let asset = take
        .assets
        .iter()
        .find(|a| tak::uid_hex(&a.uid) == *uid)
        .ok_or("스켈레톤을 찾을 수 없어요.")?;
    let mut out = Vec::new();
    for (_, name) in slots {
        let mut candidates = take.trajectories.iter().enumerate().filter(|(_, t)| {
            t.kind == MarkerKind::Template && t.asset_uid == Some(asset.uid) && t.name == name
        });
        if let Some((i, _)) = candidates.next() {
            if candidates.next().is_none() {
                out.push((name.into(), i));
            }
        }
    }
    Ok(out)
}

/// The body is sized from the markers alone. A static whose Skeleton could not be read is refused all the same.
fn check_skeleton(take: &Take, profile: &ProfileReport) -> Result<(), String> {
    let uid = profile
        .selected_asset_uid
        .as_ref()
        .ok_or("정적 촬영의 스켈레톤을 찾을 수 없어요.")?;
    take.assets
        .iter()
        .find(|a| tak::uid_hex(&a.uid) == *uid)
        .and_then(|a| a.model.as_ref())
        .ok_or("정적 촬영의 스켈레톤 정보가 부족해요.")?;
    Ok(())
}

fn dense(take: &Take, tracks: &[(String, usize)]) -> Vec<Vec<Option<[f64; 3]>>> {
    tracks
        .iter()
        .map(|(_, i)| {
            let mut row = vec![None; take.frame_count()];
            let t = &take.trajectories[*i];
            for (&frame, &p) in t.frames.iter().zip(&t.xyz) {
                let i = frame as i64 - take.start_frame;
                if i >= 0 && (i as usize) < row.len() && p.iter().all(|x| x.is_finite()) {
                    row[i as usize] = Some(p.map(f64::from));
                }
            }
            row
        })
        .collect()
}

fn add_markers(
    sample: &mut Sample,
    tracks: &[(String, usize)],
    points: &[Vec<Option<[f64; 3]>>],
    i: usize,
) {
    for ((name, _), track) in tracks.iter().zip(points) {
        if let Some(p) = track.get(i).copied().flatten() {
            sample.markers.insert(name.clone(), p);
        }
    }
}
fn quiet(data: &[Vec<Option<[f64; 3]>>], count: usize) -> Option<Vec<usize>> {
    if count == 0 || data.is_empty() {
        return None;
    }
    // The reference samples each fifth complete observation, not every fifth
    // file frame. Missing leading and intervening frames change the scan phase.
    let complete: Vec<_> = (0..count)
        .filter(|&i| data.iter().all(|t| t[i].is_some()))
        .collect();
    let len = complete.len().min(STATIC_WINDOW);
    if len == 0 {
        return None;
    }
    let mut best = None;
    for window in complete.windows(len).step_by(5) {
        let mut spread = 0_f64;
        for t in data {
            let mean = math::mean(window.iter().map(|&i| V(t[i].unwrap())));
            for axis in 0..3 {
                spread = spread.max(
                    (window
                        .iter()
                        .map(|&i| (t[i].unwrap()[axis] - mean.0[axis]).powi(2))
                        .sum::<f64>()
                        / len as f64)
                        .sqrt(),
                );
            }
        }
        if spread.is_finite() && best.is_none_or(|(old, _)| spread < old) {
            best = Some((spread, window));
        }
    }
    best.map(|(_, window)| window.to_vec())
}
fn standing_sample(
    tracks: &[(String, usize)],
    points: &[Vec<Option<[f64; 3]>>],
    window: &[usize],
) -> Sample {
    let mut result = Sample::default();
    for ((name, _), t) in tracks.iter().zip(points) {
        let p = std::array::from_fn(|axis| {
            round_static(median(window.iter().map(|&i| t[i].unwrap()[axis]).collect()).unwrap())
        });
        result.markers.insert(name.clone(), p);
    }
    result
}

fn mass(take: &Take) -> Option<f64> {
    let (nodes, channels) = tak::fast_read::biomech_full_plate_streams(&take.path).ok()?;
    let results = biomech::cop::compute_from_streams(
        &nodes,
        &channels,
        biomech::cop::PointRange {
            rate_hz: take.frame_rate,
            first_frame: take.start_frame,
            last_frame: take.end_frame,
        },
        None,
    )
    .ok()?;
    let rows: Vec<_> = results
        .result
        .variables
        .iter()
        .filter(|v| v.spec.id == "plate.grf" && matches!(v.owner, VariableOwner::Plate(_)))
        .map(|v| {
            v.series
                .as_ref()
                .ok()
                .and_then(|s| s.tak.as_ref())
                .map(|s| &s.analog)
        })
        .collect::<Option<_>>()?;
    let count = rows.first()?.valid.len();
    if count == 0 || rows.iter().any(|r| r.valid.len() != count) {
        return None;
    }
    let values: Vec<f64> = (0..count)
        .filter_map(|i| {
            let mut force = 0.;
            for row in &rows {
                if !row.valid[i] {
                    return None;
                }
                force += f64::from(*row.sample(i)?.get(1)?);
            }
            Some(force)
        })
        .collect();
    let med = median(values.clone())?;
    let sd = (values.iter().map(|x| (x - med).powi(2)).sum::<f64>() / values.len() as f64).sqrt();
    (med > 15. * GRAVITY && med < 300. * GRAVITY && sd < 0.10 * med).then_some(med / GRAVITY)
}

/// Read the static only after anatomy was enabled. Keep all filled samples in a
/// private copy and use the verified Skeleton to bind the recorded names.
pub fn prepare(
    take: &Take,
    static_override: Option<&Path>,
    skeleton_choice: Option<&str>,
    reuse: Option<Arc<Calibration>>,
    cancelled: impl Fn() -> bool,
) -> Result<Prepared, String> {
    let manual = static_override.is_some();
    prepare_after_search(take, || {
        static_find::resolve_for_take(take, static_override, false).map_err(|e| e.to_string())
    }, manual, skeleton_choice, reuse, cancelled)
}

/// Prepare using the path selected by the shared viewer lookup. `manual` keeps a hand pick.
pub fn prepare_chosen(
    take: &Take,
    path: &Path,
    manual: bool,
    skeleton_choice: Option<&str>,
    reuse: Option<Arc<Calibration>>,
    cancelled: impl Fn() -> bool,
) -> Result<Prepared, String> {
    prepare_after_search(take, || Ok(path.to_path_buf()), manual,
        skeleton_choice, reuse, cancelled)
}

fn prepare_after_search(
    take: &Take,
    search: impl FnOnce() -> Result<PathBuf, String>,
    manual: bool,
    skeleton_choice: Option<&str>,
    reuse: Option<Arc<Calibration>>,
    cancelled: impl Fn() -> bool,
) -> Result<Prepared, String> {
    let calibration = match reuse {
        Some(saved) => saved,
        None => Arc::new(prepare_static(
            take,
            search,
            manual,
            skeleton_choice,
            &cancelled,
        )?),
    };
    let frames = prepare_frames(take, &calibration, &cancelled)?;
    Ok(Prepared {
        calibration,
        first: take.start_frame,
        frames,
    })
}

fn prepare_static(
    take: &Take,
    search: impl FnOnce() -> Result<PathBuf, String>,
    manual: bool,
    skeleton_choice: Option<&str>,
    cancelled: impl Fn() -> bool,
) -> Result<Calibration, String> {
    if skeleton_choice.is_none() && take.assets.len() > 1 {
        return Err("스켈레톤이 여러 개 있어 몸을 고를 수 없어요.".into());
    }
    let path = search()?;
    if cancelled() {
        return Err("취소했어요.".into());
    }
    let session = if manual {
        None
    } else {
        let (Some(session), Some(static_session)) =
            (static_find::session_key(&take.path), static_find::session_key(&path))
        else {
            return Err(static_find::StaticUnavailable::UnnamedTake.to_string());
        };
        Some((session, static_session))
    };
    let still = tak::read_take(&path).map_err(|_| "정적 촬영 파일을 읽을 수 없어요.")?;
    if let Some((session, static_session)) = session {
        static_find::validate_capture_days(take, &still).map_err(|e| e.to_string())?;
        if static_session != session {
            return Err("같은 사람의 같은 날 정적 촬영을 골라 주세요.".into());
        }
    }
    let body_mass = mass(&still);
    calibrate_anatomy(take, &still, body_mass, skeleton_choice, &cancelled)
}

fn calibrate_anatomy(
    take: &Take,
    still: &Take,
    body_mass: Option<f64>,
    skeleton_choice: Option<&str>,
    cancelled: &impl Fn() -> bool,
) -> Result<Calibration, String> {
    let still = normalize(still);
    let (walk_profile, still_profile) = profile::inspect_anatomy(take, &still, skeleton_choice)
        .ok_or("정적 촬영에서 스켈레톤을 고를 수 없어요.")?;
    let static_tracks = selected_tracks(&still, &still_profile)?;
    let lower = walk_profile.selected_set == Some(profile::LOWER_BODY_16);
    let points = dense(&still, &static_tracks);
    let window = quiet(&points, still.frame_count())
        .ok_or("정적 촬영에 마커가 모두 보이는 구간이 없어요.")?;
    let mut standing = standing_sample(&static_tracks, &points, &window);
    check_skeleton(&still, &still_profile)?;
    let mut extras = Vec::new();
    // Identify the inside elbow from distances in the static. Use its recorded identity
    // for a corresponding extra trajectory only after this static role is established.
    if !lower {
        let midpoint = |data: &Sample, n: &str| data.markers.get(n).copied().map(V);
        let left = midpoint(&standing, "LSHO")
            .zip(midpoint(&standing, "RSHO"))
            .map(|(l, r)| (l - r).unit());
        if let Some(left) = left {
            for (letter, sign) in [("R", 1.), ("L", -1.)] {
                let name = format!("{letter}ELB");
                let Some(outer) = standing.markers.get(&name).copied().map(V) else {
                    continue;
                };
                let Some(shoulder) = midpoint(&standing, &format!("{letter}SHO")) else {
                    continue;
                };
                let Some(wrist) = midpoint(&standing, &format!("{letter}WRA"))
                    .zip(midpoint(&standing, &format!("{letter}WRB")))
                    .map(|(a, b)| (a + b) * 0.5)
                else {
                    continue;
                };
                let mut candidates = Vec::new();
                for (i, t) in still.trajectories.iter().enumerate().filter(|(_, t)| {
                    matches!(t.kind, MarkerKind::SkeletonExtra | MarkerKind::OtherParent)
                }) {
                    let points: Vec<_> = t
                        .frames
                        .iter()
                        .zip(&t.xyz)
                        .filter(|(&f, p)| {
                            usize::try_from(i64::from(f) - still.start_frame)
                                .is_ok_and(|i| window.binary_search(&i).is_ok())
                                && p.iter().all(|v| v.is_finite())
                        })
                        .map(|(_, p)| V::from(*p))
                        .collect();
                    if points.len() < window.len().div_ceil(2) {
                        continue;
                    }
                    let point = V(std::array::from_fn(|axis| {
                        round_static(median(points.iter().map(|p| p.0[axis]).collect()).unwrap())
                    }));
                    if let Some(score) =
                        inner_elbow_score(outer, shoulder, wrist, left, sign, point)
                    {
                        candidates.push((i, point, score));
                    }
                }
                candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
                if let Some(&(i, p, _)) = candidates.first() {
                    let role = format!("{letter}UArm_3");
                    standing.markers.insert(role.clone(), p.0);
                    let t = &still.trajectories[i];
                    extras.push((role, t.name.clone(), t.kind));
                }
            }
        }
    }
    if cancelled() {
        return Err("취소했어요.".into());
    }
    let subject = Subject::new(Model::bundled()?, standing, body_mass, lower)?;
    Ok(Calibration {
        subject,
        skeleton_choice: skeleton_choice.map(str::to_owned),
        extras,
    })
}

fn prepare_frames(
    take: &Take,
    calibration: &Calibration,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<Sample>, String> {
    let walking = normalize(take);
    let profile = profile::inspect(&walking, calibration.skeleton_choice.as_deref());
    let mut walk_tracks = selected_tracks(&walking, &profile)?;
    for (role, name, kind) in &calibration.extras {
        let mut found = walking
            .trajectories
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == *kind && t.name == *name);
        if let Some((i, _)) = found.next() {
            if found.next().is_none() {
                walk_tracks.push((role.clone(), i));
            }
        }
    }
    let raw = dense(&walking, &walk_tracks);
    let points = fit::bridge(&raw, (walking.frame_rate * GAP_SECONDS).floor() as usize);
    let mut frames = Vec::with_capacity(walking.frame_count());
    for i in 0..walking.frame_count() {
        if cancelled() {
            return Err("취소했어요.".into());
        }
        let mut sample = Sample::default();
        add_markers(&mut sample, &walk_tracks, &points, i);
        frames.push(sample);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biomech::model;
    #[test]
    fn missing_session_prefix_explains_both_filenames() {
        let (_, mut walk) = model::tests::anatomy_lower_fixture();
        walk.path = "walk.takm".into();
        let automatic = prepare(&walk, None, None, None, || false).err().unwrap();
        assert!(automatic.contains("날짜_사람_"));
        walk.path = "261231_abc_walk.takm".into();
        let chosen = prepare_chosen(&walk, Path::new("static.takm"), false, None, None, || false);
        assert!(chosen.err().unwrap().contains("261231_abc_"));
    }

    #[test]
    fn manual_static_of_another_day_and_person_is_accepted() {
        let dir = crate::test_support::TempDir::new("anatomy_manual_static");
        let (_, walk) = model::tests::anatomy_lower_fixture();
        let still = dir.join("000002_tstb_static.tak");
        std::fs::write(&still, model::tests::command_lower_body(true)).unwrap();
        let refused = prepare_chosen(&walk, &still, false, None, None, || false).err().unwrap();
        assert!(refused.contains("같은 사람의 같은 날"));
        assert!(prepare(&walk, Some(still.as_path()), None, None, || false).is_ok());
        assert!(prepare_chosen(&walk, &still, true, None, None, || false).is_ok());
    }

    #[test]
    fn manual_static_with_another_marker_set_is_refused() {
        let dir = crate::test_support::TempDir::new("anatomy_manual_set");
        let (_, walk) = model::tests::anatomy_lower_fixture();
        let still = dir.join("000002_tstb_static.tak");
        std::fs::write(&still, crate::sample_tak::sample_full_body_static()).unwrap();
        let reason = prepare_chosen(&walk, &still, true, None, None, || false).err().unwrap();
        assert_eq!(reason, "정적 촬영에서 스켈레톤을 고를 수 없어요.");
    }

    #[test]
    fn inner_leg_markers_do_not_change_any_static_or_motion_matrix() {
        let (still, walk) = model::tests::anatomy_lower_fixture();
        let solve = |still: &Take, walk: &Take| {
            let c = calibrate_anatomy(walk, still, None, None, &|| false).unwrap();
            let frames = prepare_frames(walk, &c, || false).unwrap();
            let mut poses = vec![c.subject.standing_pose().pose.clone()];
            poses.extend(frames.iter().map(|f| c.subject.pose(f).pose));
            assert!(poses.iter().all(|pose| pose.visible.iter().filter(|&&v| v).count() > 10));
            poses
        };
        let base = solve(&still, &walk);
        for hide in [false, true] {
            let alter = |take: &Take| {
                let mut take = take.clone();
                if hide {
                    take.trajectories.retain(|t| t.kind == MarkerKind::Template);
                } else {
                    for t in take.trajectories.iter_mut().filter(|t| t.kind != MarkerKind::Template) {
                        t.xyz = t.xyz.iter().map(|p| [p[0] + 0.04, p[1] + 0.01, p[2]]).collect::<Vec<_>>().into();
                    }
                }
                take
            };
            for (a, b) in base.iter().zip(solve(&alter(&still), &alter(&walk))) {
                assert_eq!(a.visible, b.visible);
                assert_eq!(a.matrices, b.matrices);
            }
        }
    }

    #[test]
    fn a_static_without_a_skeleton_or_without_its_offsets_is_refused_in_words() {
        let (still, walk) = model::tests::anatomy_lower_fixture();
        let refusal = |still: &Take| calibrate_anatomy(&walk, still, None, None, &|| false).err().unwrap();
        // The slots are known, so every marker is found. Only the Skeleton itself could not be read.
        let mut slots_only = still.clone();
        slots_only.assets[0].slot_comparison_model = slots_only.assets[0].model.take();
        assert_eq!(refusal(&slots_only), "정적 촬영의 스켈레톤 정보가 부족해요.");
        let mut none = still;
        none.assets.clear();
        assert_eq!(refusal(&none), "정적 촬영에서 스켈레톤을 고를 수 없어요.");
    }

    #[test]
    fn a_name_exchange_follows_the_names_inside_the_verified_skeleton() {
        let (_, mut walk) = model::tests::anatomy_lower_fixture();
        for track in &mut walk.trajectories {
            track.name = match track.name.as_str() {
                "LHEE" => "LTOE".into(),
                "LTOE" => "LHEE".into(),
                _ => continue,
            };
        }
        let report = profile::inspect(&walk, None);
        let tracks = selected_tracks(&walk, &report).unwrap();
        let heel = tracks.iter().find(|(name, _)| name == "LHEE").unwrap().1;
        let toe = tracks.iter().find(|(name, _)| name == "LTOE").unwrap().1;
        assert_eq!(walk.trajectories[heel].name, "LHEE");
        assert_eq!(walk.trajectories[toe].name, "LTOE");
        assert_eq!(walk.trajectories[heel].slot, Some(31));
        assert_eq!(walk.trajectories[toe].slot, Some(32));
    }

    #[test]
    fn isolated_observed_heel_stays_in_anatomy_input() {
        let (still, mut walk) = model::tests::anatomy_lower_fixture();
        let calibration = calibrate_anatomy(&walk, &still, None, None, &|| false).unwrap();
        let index = walk.trajectories.iter().position(|track| track.name == "LHEE").unwrap();
        let heel = &mut walk.trajectories[index];
        let middle = heel.frames.len() / 2;
        let (frame, point) = (heel.frames[middle], heel.xyz[middle]);
        assert!(i64::from(frame) > walk.start_frame && i64::from(frame) < walk.end_frame);
        heel.frames = vec![frame].into();
        heel.xyz = vec![point].into();
        let prepared = prepare_frames(&walk, &calibration, || false).unwrap();
        let i = (i64::from(frame) - walk.start_frame) as usize;
        assert_eq!(prepared[i].markers["LHEE"], point.map(f64::from));
        assert!(!prepared[i - 1].markers.contains_key("LHEE"));
        assert!(!prepared[i + 1].markers.contains_key("LHEE"));
    }
    #[test]
    fn millimetre_copy_leaves_original_coordinates_untouched() {
        let trajectory = tak::Trajectory {
            uid: [1; 16],
            name: "LASI".into(),
            parent_uid: None,
            slot_raw: None,
            slot: None,
            kind: MarkerKind::Template,
            asset_uid: None,
            frames: vec![0, 1].into(),
            xyz: vec![[100., 1000., 200.], [200., 1200., 300.]].into(),
            raw16_sha256: String::new(),
            lenient_membership: false,
        };
        let take = Take {
            path: "synthetic.takm".into(),
            file_size: 0,
            metadata: vec![],
            frame_rate: 100.,
            start_frame: 0,
            end_frame: 1,
            trajectories: vec![trajectory],
            assets: vec![],
            label_groups: vec![],
            label_groups_unread: false,
            plates: vec![],
            analog: vec![],
            device_sampling: vec![],
            device_names: vec![],
            warnings: vec![],
        };
        let got = normalize(&take);
        assert_eq!(take.trajectories[0].xyz[0], [100., 1000., 200.]);
        for (a, b) in got.trajectories[0].xyz[0].iter().zip([0.1, 1., 0.2]) {
            assert!((*a - b).abs() < 1e-6);
        }
    }
    #[test]
    fn oblique_inner_elbow_can_be_below_outer_marker() {
        let (outer, shoulder, wrist) = (V([0., 1.2, 0.]), V([0., 1.3, -0.3]), V([0., 0.95, 0.2]));
        let left = V([1., 0., 0.]);
        assert!(
            inner_elbow_score(outer, shoulder, wrist, left, 1., V([0.05, 1.08, 0.02])).is_some()
        );
        assert!(
            inner_elbow_score(outer, shoulder, wrist, left, 1., V([-0.05, 1.08, 0.02])).is_none()
        );
        assert!(inner_elbow_score(outer, shoulder, wrist, left, 1., wrist).is_none());
    }
    #[test]
    fn quiet_window_stride_is_relative_to_complete_static_frames() {
        let mut track = vec![Some([0., 1., 0.]); 36];
        track[0] = None;
        // The only quiet thirty-frame span is 1..31. File-grid scanning would
        // skip it and choose the later moving interval.
        for i in 31..36 {
            track[i] = Some([i as f64, 1., 0.]);
        }
        assert_eq!(quiet(&[track], 36), Some((1..31).collect()));
    }
}
