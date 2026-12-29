use super::geometry::along;
use super::*;
use crate::biomech::profile::{Profile, PROFILES};
use crate::biomech::{com, registry::ComputeKey, registry::ModelProduct};
use crate::tak::{Constraint, MarkerKind, SkeletonAsset, SkeletonModel};

const ASSET: Uid = [232; 16];
const FIRST: u32 = 101;
const RATE: f64 = 16.;
const STATIC_COUNT: usize = 5;
// LAB positions in exact multiples of 1/64 m.
const TEMPLATE: &[(&str, [i32; 3])] = &[
    ("RFHD", [5, 8, 111]),
    ("LFHD", [-5, 8, 111]),
    ("RBHD", [5, -5, 111]),
    ("LBHD", [-5, -5, 111]),
    ("CLAV", [0, 7, 96]),
    ("C7", [0, -4, 95]),
    ("STRN", [0, 8, 82]),
    ("T10", [0, -8, 80]),
    ("RSHO", [12, 1, 95]),
    ("LSHO", [-12, 1, 95]),
    ("RASI", [9, 6, 65]),
    ("LASI", [-9, 6, 65]),
    ("RPSI", [7, -5, 62]),
    ("LPSI", [-7, -5, 62]),
    ("RKNE", [10, 2, 35]),
    ("LKNE", [-10, 2, 35]),
    ("RTHI", [13, 0, 49]),
    ("LTHI", [-13, 0, 49]),
    ("RANK", [10, 1, 7]),
    ("LANK", [-10, 1, 7]),
    ("RTIB", [11, -1, 20]),
    ("LTIB", [-11, -1, 20]),
    ("RHEE", [8, -4, 2]),
    ("LHEE", [-8, -4, 2]),
    ("RTOE", [8, 10, 2]),
    ("LTOE", [-8, 10, 2]),
];

const MEDIAL: &[(&str, [i32; 3])] = &[
    ("RFHD", [4, 2, 35]),
    ("unrelated name", [-4, 2, 35]),
    ("LKNE", [4, 1, 7]),
    ("other", [-4, 1, 7]),
];

fn lab(v: [i32; 3]) -> [f64; 3] {
    v.map(|x| f64::from(x) / 64.)
}

fn trajectory(
    i: usize,
    name: &str,
    points: impl IntoIterator<Item = [f64; 3]>,
    kind: MarkerKind,
) -> Trajectory {
    let xyz: Vec<_> = points.into_iter().map(lab_to_tak).collect();
    let (parent, slot) = match kind {
        MarkerKind::Template => {
            let role = Role::ALL
                .iter()
                .copied()
                .find(|role| role.spec().id == name)
                .unwrap_or(RBAK);
            (ASSET, PROFILES[0].slot(role).unwrap())
        }
        MarkerKind::SkeletonExtra => (ASSET, -(i as i32) - 1),
        MarkerKind::OtherParent => ([253; 16], i as i32 + 1),
        _ => ([0; 16], 0),
    };
    Trajectory {
        uid: [i as u8; 16],
        name: name.into(),
        parent_uid: Some(parent),
        slot_raw: Some(slot as u32),
        slot: Some(slot),
        kind,
        asset_uid: (parent == ASSET).then_some(ASSET),
        frames: (FIRST..FIRST + xyz.len() as u32).collect::<Vec<_>>().into(),
        xyz: xyz.into(),
        raw16_sha256: String::new(),
        lenient_membership: false,
    }
}

fn take(name: &str, count: u32, trajectories: Vec<Trajectory>) -> Take {
    Take {
        path: name.into(),
        file_size: 0,
        metadata: Vec::new(),
        frame_rate: RATE,
        start_frame: FIRST.into(),
        end_frame: (FIRST + count - 1).into(),
        trajectories,
        assets: vec![fixture_asset(&PROFILES[0])],
        label_groups: Vec::new(),
        label_groups_unread: false,
        plates: Vec::new(),
        analog: Vec::new(),
        device_sampling: Vec::new(),
        device_names: Vec::new(),
        warnings: Vec::new(),
    }
}

fn fixture_asset(profile: &Profile) -> SkeletonAsset {
    SkeletonAsset {
        uid: ASSET,
        name: "synthetic Skeleton".into(),
        markerset_name: Some(profile.name.into()),
        model: Some(SkeletonModel {
            serialization_version: 123,
            template_code: if profile.name == LOWER_BODY_16 {
                2016
            } else {
                2039
            },
            joints: Vec::new(),
            inventory: vec![],
            constraints: profile
                .slots
                .iter()
                .map(|&(slot, joint_id, role)| Constraint {
                    joint_id,
                    slot_raw: slot as u32,
                    slot,
                    name: role.spec().id.into(),
                    local: [0.; 3],
                    enabled: true,
                    primary: true,
                })
                .collect(),
        }),
        slot_comparison_model: None,
        sticks: Vec::new(),
        marker_colors: Vec::new(),
    }
}

fn static_take() -> Take {
    let mut trajectories: Vec<_> = TEMPLATE
        .iter()
        .enumerate()
        .map(|(i, &(name, value))| {
            let center = V(lab(value));
            let offset = V([1. / 256., -1. / 256., 0.]);
            trajectory(
                i,
                name,
                [
                    (center - offset).0,
                    [f64::NAN, 10., 10.],
                    (center + offset).0,
                    center.0,
                    center.0,
                ],
                MarkerKind::Template,
            )
        })
        .collect();
    for (name, value) in MEDIAL {
        let kind = if *name == "other" {
            MarkerKind::OtherParent
        } else {
            MarkerKind::SkeletonExtra
        };
        trajectories.push(trajectory(
            trajectories.len(),
            name,
            [lab(*value); STATIC_COUNT],
            kind,
        ));
    }
    take("000000_tsta_static.tak", STATIC_COUNT as u32, trajectories)
}

fn rotation([x, y, z]: [f64; 3]) -> [f64; 3] {
    [y, -x, z]
}

fn translate(i: u32) -> V {
    let t = f64::from(i) / RATE;
    V([t * t, 0.5 * t, 0.25 * t])
}

fn walking(count: u32) -> Take {
    let trajectories = TEMPLATE
        .iter()
        .enumerate()
        .map(|(i, &(name, value))| {
            let p = V(rotation(lab(value)));
            trajectory(
                i,
                name,
                (0..count).map(|frame| (p + translate(frame)).0),
                MarkerKind::Template,
            )
        })
        .collect();
    take("000000_tsta_walk.takm", count, trajectories)
}

fn add_walking_point(walk: &mut Take, name: &str, lab_xyz: [f64; 3], kind: MarkerKind) {
    walk.trajectories.push(trajectory(
        walk.trajectories.len(),
        name,
        (0..=(walk.end_frame - walk.start_frame) as u32)
            .map(|frame| (V(rotation(lab_xyz)) + translate(frame)).0),
        kind,
    ));
}

fn bind_walking<'a>(
    walk: &'a Take,
    inputs: &'a BiomechInputs,
    model: Option<&TrackedModel<'_>>,
) -> WalkingMarkers<'a> {
    let mut markers = WalkingMarkers::new(walk, inputs);
    markers.resolve(model.map(|m| m.calibration), model, None);
    markers
}

fn rename_lateral_role(take: &mut Take) {
    let track = take
        .trajectories
        .iter_mut()
        .find(|track| track.name == "LKNE" && track.kind == MarkerKind::Template)
        .unwrap();
    track.name = "Recorded slot 29".into();
    let mut extra = track.clone();
    extra.uid = [191; 16];
    extra.name = "Custom lateral".into();
    extra.kind = MarkerKind::OtherParent;
    extra.parent_uid = Some([253; 16]);
    take.trajectories.push(extra);
}

#[test]
fn designated_set_role_binds_renamed_extra_in_both_takes() {
    let mut still = static_take();
    let mut walk = walking(8);
    let baseline = calibrate(&still, &typed(), Default::default()).unwrap();
    let expected = track(&baseline, &walk).unwrap();
    rename_lateral_role(&mut still);
    rename_lateral_role(&mut walk);
    let mut inputs = typed();
    inputs.markers.insert("LKNE", "Custom lateral").unwrap();
    let calibration = calibrate(&still, &inputs, Default::default()).unwrap();
    let tracked = track(&calibration, &walk).unwrap();
    let resolved = bind_walking(&walk, &inputs, Some(&tracked));
    let row = &resolved.report.bindings["LKNE"];
    assert_eq!(
        row.designated_display_name.as_deref(),
        Some("Custom lateral")
    );
    assert_eq!(row.static_slot_default.as_ref().unwrap().slot, 29);
    assert_eq!(
        row.walking_slot_default
            .as_ref()
            .unwrap()
            .display_name
            .as_deref(),
        Some("Recorded slot 29")
    );
    assert_eq!(row.static_display_name.as_deref(), Some("Custom lateral"));
    assert_eq!(row.walking_display_name.as_deref(), Some("Custom lateral"));
    for frame in 0..8 {
        assert_eq!(
            tracked.centroid_lab(LeftThigh, frame),
            expected.centroid_lab(LeftThigh, frame)
        );
    }
}

#[test]
fn missing_and_duplicate_designations_name_the_correct_file() {
    let mut still = static_take();
    rename_lateral_role(&mut still);
    let walk = walking(8);
    let mut inputs = typed();
    inputs.markers.insert("LKNE", "Custom lateral").unwrap();
    let markers = bind_walking(&walk, &inputs, None);
    let missing = markers.report.bindings["LKNE"]
        .walking_reason
        .as_deref()
        .unwrap();
    assert!(missing.contains("No trajectory") && missing.contains("000000_tsta_walk.takm"));

    let mut duplicate = still
        .trajectories
        .iter()
        .find(|track| track.name == "Custom lateral")
        .unwrap()
        .clone();
    duplicate.uid = [192; 16];
    duplicate.kind = MarkerKind::SkeletonExtra;
    duplicate.parent_uid = Some(ASSET);
    duplicate.slot = Some(-1);
    still.trajectories.push(duplicate);
    let calibration = calibrate(&still, &inputs, Default::default()).unwrap();
    let reason = calibration.markers.bindings["LKNE"]
        .static_reason
        .as_deref()
        .unwrap();
    assert!(reason.contains("Multiple trajectories") && reason.contains("000000_tsta_static.tak"));
    assert!(calibration.segment_ready(LeftThigh).is_err());
    assert!(calibration.segment_ready(RightThigh).is_ok());
}

#[test]
fn designated_static_medial_keeps_typed_width_priority() {
    let mut still = static_take();
    let mut walk = walking(8);
    let position = lab([10, 2, 35]);
    still.trajectories.push(trajectory(
        181,
        "User knee point",
        [position; STATIC_COUNT],
        MarkerKind::OtherParent,
    ));
    add_walking_point(
        &mut walk,
        "User knee point",
        position,
        MarkerKind::OtherParent,
    );
    let mut inputs = typed();
    inputs.knee_width_mm[0] = Some(97.);
    inputs
        .markers
        .insert("LKNE_MED", "User knee point")
        .unwrap();
    let calibration = calibrate(&still, &inputs, Default::default()).unwrap();
    assert_eq!(calibration.measurements.knee_width_mm[0].value, Ok(97.));
    let model = track(&calibration, &walk).unwrap();
    let markers = bind_walking(&walk, &inputs, Some(&model));
    let row = &markers.report.bindings["LKNE_MED"];
    assert_eq!(row.static_display_name.as_deref(), Some("User knee point"));
    assert!(matches!(row.static_source, Some(MarkerSource::Designated)));
    assert!(row.walking_display_name.is_none());
    assert!(matches!(row.source, Some(MarkerSource::Virtual)));
    assert_eq!(row.frames_present, 8);
    assert!(row.warning.as_deref().unwrap().contains("312.50 mm"));
    inputs.knee_width_mm[0] = None;
    let calibration = calibrate(&still, &inputs, Default::default()).unwrap();
    assert_eq!(calibration.measurements.knee_width_mm[0].value, Ok(312.5));
}

/// Replay the model test data through the real command's read-only take loader.
pub(crate) fn command_take(static_trial: bool) -> Vec<u8> {
    encode_command_take(if static_trial {
        static_take()
    } else {
        walking(14)
    })
}

pub(crate) const PURE_KNEE_FLEXION: [f64; 4] = [55., 25., 75., 0.];

/// Knees that bend about the pelvis line, 7 cm inward of KNE. The static has no inner marker.
pub(crate) fn command_hinge_take(static_trial: bool) -> Vec<u8> {
    let mut still = static_take();
    let calibration = calibrate(&still, &BiomechInputs::default(), Default::default()).unwrap();
    let pelvis = calibration.segment(Pelvis).unwrap().geometry.pose;
    let hips = Side::ALL.map(|side| V(pelvis.transform(calibration.hip_local(side).unwrap())));
    still
        .trajectories
        .retain(|track| track.kind == MarkerKind::Template);
    let mut moving = walking(PURE_KNEE_FLEXION.len() as u32);

    for &(name, xyz) in TEMPLATE {
        let mut positions = (V(lab(xyz)), [V(lab(xyz)); PURE_KNEE_FLEXION.len()]);
        for (side, hip) in Side::ALL.into_iter().zip(hips) {
            let l = leg(side);
            let knee = hip + V([0., 0., -0.42]);
            let ankle = knee + V([0., 0., -0.40]);
            let s = side.sign();
            let fixed = [
                (l.knee, knee + V([s * 0.07, 0., 0.])),
                (l.thigh_marker, knee + V([s * 0.10, 0.18, 0.21])),
            ];
            let shank = [
                (l.ankle, ankle + V([s * 0.05, 0., 0.])),
                (l.shank_marker, knee + V([s * 0.06, -0.07, -0.19])),
                (l.heel, ankle + V([0., -0.08, -0.04])),
                (l.toe, ankle + V([0., 0.19, -0.04])),
            ];
            if let Some((_, position)) = fixed.into_iter().find(|(role, _)| role.spec().id == name)
            {
                positions = (position, [position; PURE_KNEE_FLEXION.len()]);
            }
            if let Some((_, position)) = shank.into_iter().find(|(role, _)| role.spec().id == name)
            {
                let V([x, y, z]) = position - knee;
                positions = (
                    position,
                    PURE_KNEE_FLEXION.map(|angle| {
                        let (sin, cos) = (-angle.to_radians()).sin_cos();
                        knee + V([x, y * cos - z * sin, y * sin + z * cos])
                    }),
                );
            }
        }
        let rest = still
            .trajectories
            .iter_mut()
            .find(|track| track.name == name)
            .unwrap();
        rest.xyz = vec![lab_to_tak(positions.0 .0); STATIC_COUNT].into();
        let motion = moving
            .trajectories
            .iter_mut()
            .find(|track| track.name == name)
            .unwrap();
        motion.xyz = positions.1.map(|point| lab_to_tak(point.0)).to_vec().into();
    }
    encode_command_take(if static_trial { still } else { moving })
}

pub(crate) const SECOND_ASSET: Uid = [233; 16];

pub(crate) fn command_skeleton_pick(
    static_trial: bool,
    primary_name: &str,
    second_name: Option<&str>,
) -> Vec<u8> {
    let mut take = if static_trial {
        static_take()
    } else {
        walking(14)
    };
    take.assets[0].name = primary_name.into();
    if let Some(name) = second_name {
        let mut asset = take.assets[0].clone();
        asset.uid = SECOND_ASSET;
        asset.name = name.into();
        take.assets.push(asset);
        let second_tracks = take
            .trajectories
            .iter()
            .filter(|track| track.parent_uid == Some(ASSET))
            .cloned()
            .map(|mut track| {
                track.uid = [track.uid[0] + 100; 16];
                track.parent_uid = Some(SECOND_ASSET);
                track.asset_uid = Some(SECOND_ASSET);
                if track.name == "LTOE" {
                    track.name = "other asset toe".into();
                }
                if !static_trial {
                    track.frames = track.frames[1..].to_vec().into();
                    track.xyz = track.xyz[1..].to_vec().into();
                }
                for point in track.xyz.iter_mut() {
                    point[0] += 1.;
                }
                track
            })
            .collect::<Vec<_>>();
        take.trajectories.extend(second_tracks);
    }
    encode_command_take(take)
}

#[test]
fn explicit_skeleton_refuses_unsupported_set_and_slot_mismatch() {
    let mut walk = walking(8);
    let mut other = fixture_asset(&PROFILES[0]);
    other.name = "Invalid choice".into();
    other.uid = SECOND_ASSET;
    walk.assets.push(other);
    walk.assets[1].markerset_name = Some("Custom set".into());
    let unsupported = profile::inspect(&walk, Some("Invalid choice"));
    assert!(unsupported.selected_asset_uid.is_none());
    assert!(unsupported
        .reason
        .unwrap()
        .contains("Unsupported marker set"));

    walk.assets[1].markerset_name = Some(PROFILES[0].name.into());
    walk.assets[1].model.as_mut().unwrap().constraints[0].joint_id += 1;
    let mismatch = profile::inspect(&walk, Some(&crate::tak::uid_hex(&SECOND_ASSET)));
    assert!(mismatch.selected_asset_uid.is_none());
    assert_eq!(mismatch.candidates().count(), 1);
    assert!(mismatch.reason.unwrap().contains("inventory mismatch"));
}

pub(crate) fn command_lower_body(static_trial: bool) -> Vec<u8> {
    encode_command_take(as_lower_body(if static_trial {
        static_take()
    } else {
        walking(14)
    }))
}

pub(crate) fn anatomy_lower_fixture() -> (Take, Take) {
    let mut still = as_lower_body(static_take());
    for track in &mut still.trajectories {
        track.xyz = vec![*track.xyz.last().unwrap(); STATIC_COUNT].into();
    }
    let mut walk = still.clone();
    walk.path = "000000_tsta_walk.takm".into();
    for track in &mut walk.trajectories {
        track.xyz = track.xyz.iter().enumerate().map(|(i, p)| {
            [p[0] + i as f32 * 0.001, p[1], p[2]]
        }).collect::<Vec<_>>().into();
    }
    (still, walk)
}

fn as_lower_body(mut take: Take) -> Take {
    take.assets[0] = fixture_asset(&PROFILES[1]);
    take.trajectories.retain_mut(|track| {
        if track.kind != MarkerKind::Template {
            return true;
        }
        let Some((slot, _, _)) = PROFILES[1]
            .slots
            .iter()
            .find(|(_, _, role)| role.spec().id == track.name)
        else {
            return false;
        };
        track.slot = Some(*slot);
        track.slot_raw = Some(*slot as u32);
        true
    });
    take
}

pub(crate) fn command_take_with_angle_gaps() -> Vec<u8> {
    let mut walk = walking(14);
    for (name, index) in [("LTOE", 1), ("LHEE", 1), ("LASI", 2), ("RASI", 2)] {
        let track = walk
            .trajectories
            .iter_mut()
            .find(|track| track.name == name)
            .unwrap();
        let mut frames = track.frames.to_vec();
        let mut xyz = track.xyz.to_vec();
        frames.remove(index);
        xyz.remove(index);
        track.frames = frames.into();
        track.xyz = xyz.into();
    }
    encode_command_take(walk)
}

fn encode_command_take(take: Take) -> Vec<u8> {
    use crate::sample_tak::{cfb, marker_node, skeleton_node};
    use crate::tak::channels::{CHANNELS_HEADER, TRANSLATION};
    use crate::tak::nodes::utf16;

    // Version byte and node count, as in a recorded take. An edit checks both.
    let mut nodes = vec![2];
    nodes.extend(((take.assets.len() + take.trajectories.len()) as u32).to_le_bytes());
    for asset in &take.assets {
        nodes.extend(skeleton_node(asset));
    }
    let mut channels = CHANNELS_HEADER.to_vec();
    channels.extend((take.trajectories.len() as u32).to_le_bytes());
    for track in take.trajectories {
        let mut node = marker_node(&track.name, track.uid[0]);
        let end = node.len();
        node[end - 20..end - 4].copy_from_slice(&track.parent_uid.unwrap());
        node[end - 4..].copy_from_slice(&track.slot_raw.unwrap().to_le_bytes());
        nodes.extend(node);

        channels.extend(TRANSLATION);
        channels.extend(track.uid);
        channels.extend([0; 12]);
        channels.extend((track.frames.len() as u32).to_le_bytes());
        for (&frame, xyz) in track.frames.iter().zip(track.xyz.iter()) {
            channels.extend(frame.to_le_bytes());
            channels.extend(xyz.iter().flat_map(|p| p.to_le_bytes()));
        }
    }
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>{}</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>\
         <property><name>FrameRate</name><value>{RATE}</value></property></properties>",
        take.start_frame, take.end_frame
    );
    let mut meta = vec![0; 6];
    meta.extend(utf16(&xml));
    cfb(&[
        ("Nodes.dat", nodes),
        ("Channels.dat", channels),
        ("MetaData.dat", meta),
    ])
}

fn default_static_markers(take: &Take) -> StaticMarkers<'_> {
    static DEFAULT: std::sync::LazyLock<Designations> =
        std::sync::LazyLock::new(Designations::default);
    StaticMarkers::new(
        BoundRoles::new(
            take,
            &DEFAULT,
            profile::select(take, Selection::Walking(None)),
        ),
        &DEFAULT,
    )
}

fn typed() -> BiomechInputs {
    BiomechInputs {
        knee_width_mm: [Some(93.75); 2],
        ankle_width_mm: [Some(93.75); 2],
        ..Default::default()
    }
}

fn close(actual: [f64; 3], expected: [f64; 3], tolerance: f64) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!(
            (a - b).abs() <= tolerance,
            "{actual:?} vs {expected:?}; tolerance {tolerance}"
        );
    }
}

fn series(vars: &[com::PointVariable], product: ModelProduct) -> &com::PointSeries {
    vars.iter()
        .find(|v| v.spec.compute == ComputeKey::Model(product))
        .unwrap()
        .series
        .as_ref()
        .unwrap()
}

#[test]
fn nine_segment_kabsch_centroids_and_model_derivatives_follow_the_point_clock() {
    let calibration = calibrate(
        &static_take(),
        &BiomechInputs::default(),
        StaticMeasurements::default(),
    )
    .unwrap();
    let tracked = track(&calibration, &walking(14)).unwrap();
    let vars = com::compute(&tracked, true).unwrap();
    assert_eq!(vars.len(), 16);
    assert_eq!(vars.iter().filter(|v| v.spec.is_visible()).count(), 12);
    assert!((PROFILE.iter().map(|s| s.mass_fraction).sum::<f64>() - 0.900).abs() < 1e-15);
    let pos = series(&vars, ModelProduct::Position);
    let vel = series(&vars, ModelProduct::Velocity);
    let acc = series(&vars, ModelProduct::Acceleration);
    assert_eq!(pos.tak.sample_position(13), Some((114, 0)));
    assert_eq!(pos.tak.clock.rate_hz, RATE);
    for (i, &point) in pos.reference_lab.iter().enumerate() {
        close(
            point,
            (V(pos.reference_lab[0]) + translate(i as u32)).0,
            1e-12,
        );
        assert_eq!(pos.tak.sample(i).unwrap(), lab_to_tak(point));
    }
    let valid = |row: &[f64; 3]| row.iter().all(|v| v.is_finite());
    for (i, (&v, &a)) in vel.reference_lab.iter().zip(&acc.reference_lab).enumerate() {
        assert_eq!(valid(&v), (2..13).contains(&i));
        assert_eq!(valid(&a), (3..12).contains(&i));
        if valid(&v) {
            close(v, [2. * i as f64 / RATE, 0.5, 0.25], 1e-13);
        }
        if valid(&a) {
            close(a, [2., 0., 0.], 1e-13);
        }
    }
    for spec in PROFILE {
        let g = &calibration.segment(spec.id).unwrap().geometry;
        let dynamic = tracked.pose(spec.id, 5).unwrap();
        let expected = rotation(g.pose.origin_lab);
        close(dynamic.origin_lab, (V(expected) + translate(5)).0, 1e-12);
        for (actual, static_axis) in dynamic.axes_lab.into_iter().zip(g.pose.axes_lab) {
            close(actual, rotation(static_axis), 1e-12);
        }
    }
    assert_eq!(
        calibration.measurements.body_mass_kg.source,
        InputSource::Missing
    );
    assert_eq!(
        calibration.measurements.height_m.source,
        InputSource::Missing
    );
}

#[test]
fn dropout_with_three_visible_tracks_and_com_mask_match_reference() {
    let calibration = calibrate(&static_take(), &typed(), StaticMeasurements::default()).unwrap();
    let mut gait = walking(14);
    let gap = |trajectory: &mut Trajectory, i: usize| {
        let mut frames = trajectory.frames.to_vec();
        frames.remove(i);
        trajectory.frames = frames.into();
        let mut xyz = trajectory.xyz.to_vec();
        xyz.remove(i);
        trajectory.xyz = xyz.into();
    };
    gap(&mut gait.trajectories[0], 8);
    gap(&mut gait.trajectories[1], 8);
    gap(&mut gait.trajectories[2], 5);
    let model = track(&calibration, &gait).unwrap();
    assert!(model.pose(Head, 5).is_some());
    assert!(model.pose(Head, 8).is_none());
    assert!(model.pose(Thorax, 8).is_some());
    let vars = com::compute(&model, false).unwrap();
    assert_eq!(vars.len(), 7);
    for (product, missing) in [
        (ModelProduct::Position, vec![8]),
        (ModelProduct::Velocity, vec![0, 1, 7, 8, 9, 13]),
        (
            ModelProduct::Acceleration,
            vec![0, 1, 2, 6, 7, 8, 9, 10, 12, 13],
        ),
    ] {
        let series = series(&vars, product);
        let gaps: Vec<_> = series
            .tak
            .valid
            .iter()
            .enumerate()
            .filter_map(|(i, ok)| (!ok).then_some(i))
            .collect();
        assert_eq!(gaps, missing);
        for i in missing {
            assert!(series.reference_lab[i].iter().all(|v| v.is_nan()));
        }
    }
}

#[test]
fn static_medial_geometry_ignores_names_and_rebuilds_in_the_tracking_cluster() {
    let static_trial = static_take();
    let calibration = calibrate(
        &static_trial,
        &BiomechInputs::default(),
        StaticMeasurements::default(),
    )
    .unwrap();
    let tracked = track(&calibration, &walking(6)).unwrap();
    for (m, (side, joint)) in [
        (Side::Right, Joint::Knee),
        (Side::Left, Joint::Knee),
        (Side::Right, Joint::Ankle),
        (Side::Left, Joint::Ankle),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            calibration.medial_source(side, joint),
            Ok(MedialSource::Static([(TEMPLATE.len() + m) as u8; 16]))
        );
        assert_eq!(
            calibration.width(side, joint).source,
            InputSource::FromStatic
        );
        assert_eq!(calibration.width(side, joint).value, Ok(93.75));
        for i in 0..6 {
            let p = V(rotation(lab(MEDIAL[m].1))) + translate(i);
            close(
                tracked.virtual_medial_lab(side, joint, i as usize).unwrap(),
                p.0,
                1e-12,
            );
        }
    }
}

#[test]
fn right_medial_knee_uses_synthetic_geometry_and_refuses_a_close_runner_up() {
    let templates = [
        ("LKNE", lab([-10, 2, 35])),
        ("RKNE", lab([10, 2, 35])),
        ("RTIB", lab([12, -2, 20])),
        ("RANK", lab([10, 1, 7])),
    ];
    let medial = lab([4, 2, 35]);
    let mut tracks: Vec<_> = templates
        .into_iter()
        .enumerate()
        .map(|(i, (name, point))| trajectory(i, name, [point; STATIC_COUNT], MarkerKind::Template))
        .collect();
    tracks.push(trajectory(
        99,
        "arbitrary extra name",
        [medial; STATIC_COUNT],
        MarkerKind::SkeletonExtra,
    ));
    let mut trial = take("000002_tstc_static.tak", STATIC_COUNT as u32, tracks);
    let select = |trial: &Take| {
        let [_, [right_knee, _]] =
            medial::find_medial_points(trial, &default_static_markers(trial));
        right_knee
    };
    let point = select(&trial).unwrap();
    assert_eq!(point.uid, [99; 16]);
    assert!((point.width_mm - 93.75).abs() < 0.001);

    let runner_up = [medial[0], medial[1], medial[2] - 0.002];
    trial.trajectories.push(trajectory(
        100,
        "concurrent extra",
        [runner_up; STATIC_COUNT],
        MarkerKind::SkeletonExtra,
    ));
    assert!(select(&trial).unwrap_err().contains("within 3 mm"));

    // The same geometry is a fragment when its frames do not overlap.
    let fragment = trial.trajectories.last_mut().unwrap();
    fragment.frames = (FIRST + STATIC_COUNT as u32..FIRST + 2 * STATIC_COUNT as u32)
        .collect::<Vec<_>>()
        .into();
    trial.end_frame = (FIRST + 2 * STATIC_COUNT as u32 - 1).into();
    assert_eq!(select(&trial).unwrap().uid, [99; 16]);
}

#[test]
fn static_medial_requires_regional_nomination_and_conditioned_shank_references() {
    let mut trial = static_take();
    // The right-knee extra is now nearest to a non-leg template.
    let trunk = trial
        .trajectories
        .iter_mut()
        .find(|t| t.name == "C7")
        .unwrap();
    trunk.xyz.fill(lab_to_tak(lab([4, 3, 35])));
    let selection = medial::find_medial_points(&trial, &default_static_markers(&trial));
    assert!(selection[Side::Right as usize][Joint::Knee as usize].is_err());
    assert!(selection[Side::Right as usize][Joint::Ankle as usize].is_ok());

    let mut trial = static_take();
    // Put the three right shank references on a line, with the foot intact.
    let tib = trial
        .trajectories
        .iter_mut()
        .find(|t| t.name == "RTIB")
        .unwrap();
    let midpoint = (V(lab([10, 2, 35])) + V(lab([10, 1, 7]))) * 0.5;
    tib.xyz.fill(lab_to_tak(midpoint.0));
    let selection = medial::find_medial_points(&trial, &default_static_markers(&trial));
    for joint in Joint::ALL {
        assert!(selection[Side::Right as usize][joint as usize]
            .as_ref()
            .unwrap_err()
            .contains("degenerate static geometry references"));
        assert!(selection[Side::Left as usize][joint as usize].is_ok());
    }
}

#[test]
fn a_trajectory_uid_selected_for_two_medial_joints_is_rejected_for_both() {
    let mut trial = static_take();
    trial.trajectories[TEMPLATE.len() + 2].uid = trial.trajectories[TEMPLATE.len()].uid;
    let model = calibrate(
        &trial,
        &BiomechInputs::default(),
        StaticMeasurements::default(),
    )
    .unwrap();
    for joint in Joint::ALL {
        assert!(model
            .width(Side::Right, joint)
            .value
            .as_ref()
            .unwrap_err()
            .contains("more than one medial role"));
        assert_eq!(model.width(Side::Left, joint).value, Ok(93.75));
    }
}

#[test]
fn conflicting_medial_points_refuse_static_width_and_typed_width_defines_virtual_point() {
    let mut static_trial = static_take();
    static_trial.trajectories.push(trajectory(
        100,
        "invented",
        [lab([3, 2, 35]); STATIC_COUNT],
        MarkerKind::SkeletonExtra,
    ));
    let model = calibrate(
        &static_trial,
        &BiomechInputs::default(),
        StaticMeasurements::default(),
    )
    .unwrap();
    assert!(model
        .width(Side::Right, Joint::Knee)
        .value
        .as_ref()
        .unwrap_err()
        .contains("Conflicting"));
    assert!(model.segment_ready(RightThigh).is_err());
    assert!(model.segment_ready(LeftThigh).is_ok());
    let missing = com::compute(&track(&model, &walking(6)).unwrap(), false).unwrap();
    assert!(missing
        .iter()
        .filter(|v| v.owner == com::PointOwner::Model)
        .all(|v| v.series.is_err()));

    let typed = BiomechInputs {
        body_mass_kg: Some(64.),
        knee_width_mm: [Some(80.), Some(112.)],
        ..typed()
    };
    let static_metrics = StaticMeasurements {
        body_mass_kg: Some(80.),
        height_m: Some(1.62),
    };
    let model = calibrate(&static_trial, &typed, static_metrics).unwrap();
    assert_eq!(model.measurements.body_mass_kg.value, Ok(64.));
    assert_eq!(model.measurements.body_mass_kg.source, InputSource::Typed);
    assert_eq!(model.measurements.height_m.value, Ok(1.62));
    assert_eq!(model.measurements.height_m.source, InputSource::FromStatic);
    assert_eq!(model.width(Side::Left, Joint::Knee).value, Ok(80.));
    assert!(matches!(
        model.medial_source(Side::Left, Joint::Knee),
        Ok(MedialSource::Static(_))
    ));
    assert_eq!(
        model.medial_source(Side::Right, Joint::Knee),
        Ok(MedialSource::TypedWidth)
    );
    let mut gait = walking(6);
    let knee = gait
        .trajectories
        .iter_mut()
        .find(|t| t.name == "RKNE")
        .unwrap();
    knee.xyz[3][0] += 0.03125;
    let lateral = V(tak_to_lab(knee.xyz[3]));
    let tracked = track(&model, &gait).unwrap();
    let fit = tracked.pose(RightThigh, 3).unwrap();
    let expected = lateral - V(fit.axes_lab[0]) * 0.112;
    close(
        tracked
            .virtual_medial_lab(Side::Right, Joint::Knee, 3)
            .unwrap(),
        expected.0,
        1e-12,
    );
}

#[test]
fn binding_rejects_duplicate_skeleton_roles_and_skips_takes_without_skeleton() {
    let mut static_trial = static_take();
    static_trial.trajectories.push(trajectory(
        120,
        "RASI",
        [lab([40, 0, 50]); 3],
        MarkerKind::Template,
    ));
    let model = calibrate(&static_trial, &typed(), StaticMeasurements::default()).unwrap();
    assert!(model
        .segment_ready(Pelvis)
        .unwrap_err()
        .contains("Multiple trajectories for role RASI (Skeleton slot 2)"));
    static_trial.assets.clear();
    assert!(
        calibrate(&static_trial, &typed(), StaticMeasurements::default())
            .err()
            .unwrap()
            .contains("no Skeleton")
    );
}

#[test]
fn set_slots_ignore_renamed_tracks_and_do_not_pool_assets() {
    let mut still = static_take();
    let mut walk = walking(8);
    let expected = calibrate(&still, &typed(), Default::default()).unwrap();
    let expected = track(&expected, &walk).unwrap();
    for take in [&mut still, &mut walk] {
        let mut decoy = take.assets[0].clone();
        decoy.uid = [245; 16];
        decoy.name = "unverified decoy".into();
        decoy.markerset_name = Some("custom set".into());
        take.assets.push(decoy);
        let mut foreign = take.trajectories[0].clone();
        foreign.parent_uid = Some([245; 16]);
        foreign.uid = [246; 16];
        foreign.xyz.fill([12.; 3]);
        take.trajectories.push(foreign);
        for point in take
            .trajectories
            .iter_mut()
            .filter(|t| t.parent_uid == Some(ASSET) && t.slot.unwrap() > 0)
        {
            point.name = "same renamed display label".into();
        }
    }
    let calibration = calibrate(&still, &typed(), Default::default()).unwrap();
    let actual = track(&calibration, &walk).unwrap();
    for spec in PROFILE {
        for frame in 0..actual.frame_count() {
            assert_eq!(
                actual.pose(spec.id, frame).unwrap().axes_lab,
                expected.pose(spec.id, frame).unwrap().axes_lab
            );
            assert_eq!(
                actual.centroid_lab(spec.id, frame),
                expected.centroid_lab(spec.id, frame)
            );
        }
    }
    let row = &calibration.markers.bindings["RFHD"];
    assert_eq!(
        row.static_display_name.as_deref(),
        Some("same renamed display label")
    );
    assert_eq!(row.static_slot_default.as_ref().unwrap().slot, 11);
}

#[test]
fn two_declared_matches_are_refused_even_for_a_sparse_asset() {
    let mut walk = walking(8);
    let mut second = walk.assets[0].clone();
    second.uid = [245; 16];
    second.name = "second body".into();
    walk.assets.push(second);
    let static_model = calibrate(&static_take(), &typed(), Default::default()).unwrap();
    let reason = track(&static_model, &walk).err().unwrap();
    assert!(
        reason.contains("found 2 of 2")
            && reason.contains("second body")
            && reason.contains("39 declared, 0 observed")
    );
    assert!(calibrate(&walk, &typed(), Default::default())
        .err()
        .unwrap()
        .contains("found 2 of 2"));
}

#[test]
fn unnamed_and_joint_inventory_mismatch_are_refused() {
    let mut take = static_take();
    let mut rejected = take.clone();
    rejected.assets[0].markerset_name = None;
    assert!(calibrate(&rejected, &typed(), Default::default())
        .err()
        .unwrap()
        .contains("marker-set name is missing"));
    rejected.assets[0] = take.assets[0].clone();
    rejected.assets[0].name.clear();
    assert!(calibrate(&rejected, &typed(), Default::default())
        .err()
        .unwrap()
        .contains("asset name is missing"));
    take.assets[0].model.as_mut().unwrap().constraints[0].joint_id = 3;
    let reason = calibrate(&take, &typed(), Default::default())
        .err()
        .unwrap();
    assert!(
        reason.contains("slot and joint-ID inventory mismatch") && reason.contains("39 declared")
    );
}

#[test]
fn static_filename_session_must_match_even_when_asset_names_match() {
    let trial = static_take();
    let calibration = calibrate(&trial, &typed(), Default::default()).unwrap();
    let mut walk = walking(8);
    walk.path = "000001_tsta_walk.tak".into();
    assert!(track(&calibration, &walk)
        .err()
        .unwrap()
        .contains("differs from static subject/day"));
    let walk = as_lower_body(walking(8));
    assert!(track(&calibration, &walk)
        .err()
        .unwrap()
        .contains("uses Conventional Lower Body (16)"));
}

#[test]
fn manual_static_skips_subject_and_day_but_not_the_marker_set() {
    let calibration = calibrate(&static_take(), &typed(), Default::default()).unwrap();
    let mut walk = walking(8);
    walk.path = "000001_tstb_walk.takm".into();
    let inputs = typed();
    let markers = WalkingMarkers::new(&walk, &inputs);
    assert_eq!(markers.match_static(&calibration, true), Ok("manual_static"));
    assert!(markers
        .match_static(&calibration, false)
        .err()
        .unwrap()
        .contains("differs from static subject/day"));
    let lower = as_lower_body(walking(8));
    let inputs = typed();
    let markers = WalkingMarkers::new(&lower, &inputs);
    assert!(markers
        .match_static(&calibration, true)
        .err()
        .unwrap()
        .contains("uses Conventional Lower Body (16)"));
}

#[test]
fn added_tracking_point_uses_static_offset_and_changes_only_its_chosen_fit() {
    let mut still = static_take();
    let mut walk = walking(8);
    let xyz = lab([9, 1, 46]);
    still.trajectories.push(trajectory(
        90,
        "static cluster point",
        [xyz; STATIC_COUNT],
        MarkerKind::SkeletonExtra,
    ));
    let moved = [xyz[0], xyz[1] + 0.02, xyz[2]];
    add_walking_point(
        &mut walk,
        "renamed walking point",
        moved,
        MarkerKind::OtherParent,
    );
    let calibration = calibrate(&still, &typed(), Default::default()).unwrap();
    let baseline = track(&calibration, &walk).unwrap();
    let extra = baseline.extra_report.rows.last().unwrap();
    assert_eq!(extra.static_name.as_deref(), Some("static cluster point"));
    assert_eq!(extra.suggestion.as_ref().unwrap().segment, RightThigh);
    assert!(extra.runner_up.is_some());
    assert_eq!(extra.frames_used, 0);

    for (choice, target) in [("right_thigh", RightThigh), ("right_shank", RightShank)] {
        let mut inputs = typed();
        inputs
            .extra_segments
            .insert("renamed walking point", choice)
            .unwrap();
        let model = calibrate(&still, &inputs, Default::default()).unwrap();
        let tracked = track(&model, &walk).unwrap();
        let extra = tracked.extra_report.rows.last().unwrap();
        assert_eq!(extra.suggestion.as_ref().unwrap().segment, RightThigh);
        assert_eq!(extra.chosen_segment, Some(target));
        assert_eq!(
            extra.local_offset_m,
            Some(model.segment(target).unwrap().geometry.pose.local(V(xyz)).0)
        );
        assert_eq!(extra.frames_used, 8);
        for id in std::iter::once(Pelvis).chain(LEGS) {
            for frame in 0..8 {
                let before = baseline.angle_pose(id, frame).unwrap();
                let after = tracked.angle_pose(id, frame).unwrap();
                assert_eq!(before.axes_lab, after.axes_lab, "{id:?}");
                assert_eq!(before.origin_lab, after.origin_lab, "{id:?}");
            }
        }
        for spec in PROFILE {
            for frame in 0..8 {
                let before = baseline.pose(spec.id, frame).unwrap();
                let after = tracked.pose(spec.id, frame).unwrap();
                assert_eq!(
                    before.axes_lab == after.axes_lab,
                    spec.id != target,
                    "{:?}",
                    spec.id
                );
                assert_eq!(
                    before.origin_lab == after.origin_lab,
                    spec.id != target,
                    "{:?}",
                    spec.id
                );
            }
        }
    }
}

#[test]
fn a_frame_along_a_leg_keeps_its_ends_and_is_right_handed() {
    let (proximal, distal) = (V([0.11, 0.03, 0.93]), V([0.14, 0.01, 0.51]));
    let pose = along(proximal, distal, V([0.97, 0.2, 0.1])).unwrap();
    let [x, y, z] = pose.axes_lab.map(V);
    close(pose.origin_lab, proximal.0, 0.);
    close(
        pose.local(distal).0,
        [0., 0., -(proximal - distal).norm()],
        1e-12,
    );
    close(x.cross(y).0, z.0, 1e-12);
    // The hint stays in the X-Z plane and points right.
    let hint = pose.local_direction(V([0.97, 0.2, 0.1]));
    assert!(hint.0[1].abs() < 1e-12 && hint.0[0] > 0.9);
    close(pose.direction(hint).0, [0.97, 0.2, 0.1], 1e-12);
    assert!(along(proximal, proximal, x).is_none() && along(proximal, distal, z).is_none());
}

const LEGS: [SegmentId; 6] = [
    RightThigh, LeftThigh, RightShank, LeftShank, RightFoot, LeftFoot,
];

/// Every angle pose and joint center of the leg meets its neighbor, and the COM keeps its own legs.
#[test]
fn angle_legs_join_at_the_joint_centers_and_leave_the_com_alone() {
    let calibration = calibrate(&static_take(), &typed(), Default::default()).unwrap();
    let mut walk = walking(8);
    let whole = track(&calibration, &walk).unwrap();
    for index in 0..8 {
        for side in Side::ALL {
            let l = leg(side);
            let origin = |id| whole.angle_pose(id, index).unwrap().origin_lab;
            let distal = |id| whole.angle_distal_lab(id, index).unwrap();
            close(
                origin(l.thigh),
                whole.hip_center_lab(side, index).unwrap(),
                0.,
            );
            close(distal(l.thigh), origin(l.shank), 0.);
            close(distal(l.shank), distal(angle_legs::foot(side)), 1e-6);
            for (marker, center, inward) in [
                (l.knee, distal(l.thigh), 0.070),
                (l.ankle, distal(l.shank), 0.050),
            ] {
                let track = walk
                    .trajectories
                    .iter()
                    .find(|t| t.name == marker.spec().id)
                    .unwrap();
                let span = sample_in_lab(track, index).unwrap() - V(center);
                assert!(
                    (span.norm() - inward).abs() < 1e-6,
                    "{marker:?}: {}",
                    span.norm()
                );
            }
        }
    }
    // Without THI and TIB the COM loses its legs, the angles lose nothing.
    walk.trajectories
        .retain(|track| !matches!(track.name.as_str(), "RTHI" | "LTHI" | "RTIB" | "LTIB"));
    let bare = track(&calibration, &walk).unwrap();
    for index in 0..8 {
        for id in LEGS {
            let (a, b) = (
                whole.angle_pose(id, index).unwrap(),
                bare.angle_pose(id, index).unwrap(),
            );
            assert_eq!(
                (a.origin_lab, a.axes_lab),
                (b.origin_lab, b.axes_lab),
                "{id:?}"
            );
        }
        assert!(bare.pose(LeftThigh, index).is_none() && whole.pose(LeftThigh, index).is_some());
    }
}

#[test]
fn a_hidden_marker_empties_the_poses_built_on_it() {
    let calibration = calibrate(&static_take(), &typed(), Default::default()).unwrap();
    let whole = walking(8);
    let intact = track(&calibration, &whole).unwrap();
    for (hidden, gone) in [
        (&["RKNE"][..], &[RightThigh, RightShank][..]),
        (&["RANK"], &[RightShank, RightFoot]),
        (&["RTOE"], &[RightFoot]),
        (&["LASI", "RPSI"], &[Pelvis, RightThigh, LeftThigh]),
        (&["LASI"], &[]),
    ] {
        let mut walk = whole.clone();
        for track in walk
            .trajectories
            .iter_mut()
            .filter(|t| hidden.contains(&t.name.as_str()))
        {
            let (mut frames, mut xyz) = (track.frames.to_vec(), track.xyz.to_vec());
            frames.remove(3);
            xyz.remove(3);
            (track.frames, track.xyz) = (frames.into(), xyz.into());
        }
        let gapped = track(&calibration, &walk).unwrap();
        for index in 0..8 {
            for id in LEGS.into_iter().chain([Pelvis]) {
                let pose = gapped.angle_pose(id, index);
                assert_eq!(
                    pose.is_none(),
                    index == 3 && gone.contains(&id),
                    "{hidden:?} {id:?} {index}"
                );
                if let Some(pose) = pose {
                    let expected = intact.angle_pose(id, index).unwrap();
                    for axis in 0..3 {
                        close(pose.axes_lab[axis], expected.axes_lab[axis], 1e-6);
                    }
                }
            }
        }
    }
}

#[test]
fn kabsch_uses_proper_rotation_under_reflection_and_refuses_collinear_points() {
    let local = [
        V([1., 0., 0.]),
        V([-1., 0., 0.]),
        V([0., 2., 0.]),
        V([0., -2., 0.]),
        V([0., 0., 3.]),
        V([0., 0., -3.]),
    ];
    let observed = local.map(|V([x, y, z])| V([-x + 4., y + 5., z + 6.]));
    let fit = fit(&local, &observed).unwrap();
    // Reflection is removed along the least-variance axis, leaving identity.
    close(fit.origin_lab, [4., 5., 6.], 1e-12);
    for (actual, expected) in
        fit.axes_lab
            .into_iter()
            .zip([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]])
    {
        close(actual, expected, 1e-12);
    }
    let line = [V([0., 0., 0.]), V([1., 1., 0.]), V([2., 2., 0.])];
    assert!(super::fit(&local[..3], &line).is_none());
}

#[test]
fn kabsch_noisy_four_point_fit_matches_reference_svd() {
    let local = [
        V([0.1, 0.2, 0.6]),
        V([-0.25, 0.1, 0.2]),
        V([0.1, -0.1, 0.8]),
        V([0.06, 0.055, 0.65]),
    ];
    let observed = [
        V([0.4, 0.21, -0.1]),
        V([-0.21, 0.1, -0.21]),
        V([0.11, -0.14, -0.15]),
        V([0.05, 0.4, 0.2]),
    ];
    let found = fit(&local, &observed).unwrap();
    close(
        found.origin_lab,
        [-0.179293517026462, 0.230935769885828, -0.556402987757860],
        1e-12,
    );
    for (actual, expected) in found.axes_lab.into_iter().zip([
        [0.882394427217520, 0.022216984449838, -0.469985617245274],
        [0.106424387556603, 0.963572527610643, 0.245360619837904],
        [0.458316402225218, -0.266522775079343, 0.847886599620101],
    ]) {
        close(actual, expected, 1e-12);
    }
    let thin = [V([0., 0., -1.]), V([0., 0., 1.]), V([1e-9, 0., 0.])];
    let turned = thin.map(|p| V(rotation(p.0)));
    let found = fit(&thin, &turned).unwrap();
    close(found.axes_lab[0], [0., -1., 0.], 1e-12);
    close(found.axes_lab[2], [0., 0., 1.], 1e-12);
}

#[test]
fn approved_hjr_profile_matches_reference_array_centroids_and_axes() {
    let cal = calibrate(&static_take(), &typed(), StaticMeasurements::default()).unwrap();
    let model = track(&cal, &walking(14)).unwrap();
    // CLI_anything 2342969 calibrate_model, 6DOF and native_precision=False,
    // HJR template, 0.09375 m widths, identical static and motion arrays.
    let expected = [
        [0.0234375, 0., 1.734375],
        [0.01171875, 0., 1.37890625],
        [0.112250442594758, 0., 0.947790043819222],
        [0.061378791547039, -0.107214266038051, 0.776402611181282],
        [0.061378791547039, 0.107214266038051, 0.776402611181282],
        [0.055490155001060, -0.123425083104633, 0.326554116078569],
        [0.055490155001060, 0.123425083104633, 0.326554116078569],
        [0.105357098704967, -0.127511743712801, 0.069824543102024],
        [0.105357098704967, 0.127511743712801, 0.069824543102024],
    ];
    let vars = com::compute(&model, false).unwrap();
    for i in 0..14 {
        for (spec, expected) in PROFILE.iter().zip(expected) {
            close(
                model.centroid_lab(spec.id, i).unwrap(),
                (V(expected) + translate(i as u32)).0,
                1e-12,
            );
        }
        let position = series(&vars, ModelProduct::Position);
        let whole = V([0.047210950206007, 0., 1.058063607504279]) + translate(i as u32);
        close(position.reference_lab[i], whole.0, 1e-12);
    }
    for (segment, axes) in [
        (Head, [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]]),
        (
            RightThigh,
            [
                [-0.539010401966643, -0.841030852615177, 0.046204886334097],
                [0.842038157866942, -0.539397436270690, 0.004706000494416],
                [0.020964905623565, 0.041442860591365, 0.998920898789389],
            ],
        ),
        (
            RightFoot,
            [
                [0., -0.997886799309628, -0.064976424675310],
                [0.796330813480159, 0.039301727022268, -0.603583142371534],
                [0.604861335763849, -0.051742729118722, 0.794648006655349],
            ],
        ),
    ] {
        for (actual, expected) in model
            .pose(segment, 0)
            .unwrap()
            .axes_lab
            .into_iter()
            .zip(axes)
        {
            close(actual, expected, 1e-12);
        }
    }
}

#[test]
fn gref2_four_frame_coda_pose_matches_native_with_finite_static_averaging() {
    // GREF_2S/mdl2_m_all static_landmarks, mdl_inputs, and mdl_pose.
    let samples = [
        (
            "RASI",
            [0.1500000060, 0.1580000073, 0.1500000060, 0.1659999937],
            0.1000000015,
            1.,
        ),
        (
            "LASI",
            [-0.1500000060, -0.1420000046, -0.1500000060, -0.1340000033],
            0.1000000015,
            1.,
        ),
        (
            "RPSI",
            [0.1199999973, 0.1280000061, 0.1199999973, 0.1360000074],
            -0.1000000015,
            0.9599999785,
        ),
        (
            "LPSI",
            [-0.1199999973, -0.1120000035, -0.1199999973, -0.1040000021],
            -0.1000000015,
            0.9599999785,
        ),
        (
            "RPLAT",
            [0.1599999964, 0.1679999977, 0.1640000045, f64::NAN],
            0.,
            0.1199999973,
        ),
    ];
    let make = |is_static| {
        samples
            .iter()
            .enumerate()
            .map(|(i, &(name, xs, y, z))| {
                let xs = if is_static { xs } else { [xs[0]; 4] };
                trajectory(i, name, xs.map(|x| [x, y, z]), MarkerKind::Template)
            })
            .collect()
    };
    let static_take = take("gref_static", 4, make(true));
    let expected_mean = samples[4].1[..3]
        .iter()
        .map(|&x| f64::from(x as f32))
        .sum::<f64>()
        / 3.;
    close(
        static_mean(&static_take.trajectories[4]).unwrap().0,
        [expected_mean, 0., 0.119999997317791],
        1e-12,
    );
    let cal = calibrate(
        &static_take,
        &BiomechInputs::default(),
        StaticMeasurements::default(),
    )
    .unwrap();
    let motion = take("gref_walk", 4, make(false));
    let model = track(&cal, &motion).unwrap();
    for i in 0..4 {
        let pose = model.pose(Pelvis, i).unwrap();
        close(pose.origin_lab, [0.0000000012, 0.1000000015, 1.], 4e-8);
        for (actual, expected) in pose.axes_lab.into_iter().zip([
            [1., 0.0000000065, 0.0000000013],
            [-0.0000000066, 0.9805806279, 0.1961162388],
            [0., -0.1961162388, 0.9805806279],
        ]) {
            close(actual, expected, 4e-8);
        }
    }
}

#[test]
fn gref1_authored_foot_centroid_matches_native_pose_projection() {
    // GREF_1/td_segment_feet: first, interior, and last exported frames.
    // The archived pose and offset are binary32. Stage the final sum once.
    let rows = [
        (
            [0.1200000122, 0.2800000012, 0.0999999940],
            [-3.24e-8, 0.9510340691, -0.3090860248],
            [0.1200000122, 0.3799999952, 0.0674999952],
        ),
        (
            [0.1200000122, 1.2799999714, 0.0999999866],
            [-3.24e-8, 0.9510341287, -0.3090859354],
            [0.1200000122, 1.3799999952, 0.0675000027],
        ),
        (
            [0.1200000122, 4.2800002098, 0.1000000015],
            [-3.24e-8, 0.9510339499, -0.3090864122],
            [0.1200000122, 4.3800001144, 0.0674999654],
        ),
        (
            [-0.1200000122, -0.2199999988, 0.0999999940],
            [3.24e-8, 0.9510340691, -0.3090860248],
            [-0.1200000122, -0.1199999899, 0.0674999952],
        ),
        (
            [-0.1200000122, 0.9828721285, 0.1552398205],
            [3.24e-8, 0.9510340691, -0.3090859950],
            [-0.1200000122, 1.0828721523, 0.1227398291],
        ),
        (
            [-0.1200000122, 3.7799999714, 0.0999999866],
            [3.24e-8, 0.9510341287, -0.3090859354],
            [-0.1200000122, 3.8799998760, 0.0675000027],
        ),
    ];
    for (origin, y, expected) in rows {
        let staged = |v: f64| f64::from(v as f32);
        // The offset projects only onto the captured local Y axis.
        let pose = Pose {
            origin_lab: origin.map(staged),
            axes_lab: [[0.; 3], y.map(staged), [0.; 3]],
        };
        let found = pose
            .transform([0., f64::from(0.105_148_71_f32), 0.])
            .map(staged);
        close(found, expected, 1.01e-10);
    }
}
