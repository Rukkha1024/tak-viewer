use super::*;
use crate::sample_tak::{sample_full_body_static, sample_full_body_tak, sample_full_body_tak_with_inner, standing_marker};
use crate::test_support::TempDir;

const FRAMES: u32 = 40;
const KNEE: [f32; 2] = [0.50, 0.01];

/// Up to 58.5 degrees, and never zero, so a leg that is not followed cannot pass.
fn bend(frame: u32) -> f32 {
    frame as f32 * 1.5 + 1.0
}

/// The left shank and foot turned back about the line through both knee markers.
fn bending(name: &str, frame: u32) -> [f32; 3] {
    bent(name, standing_marker(name, 0.0), frame)
}

fn bent(name: &str, at: [f32; 3], frame: u32) -> [f32; 3] {
    if !matches!(name, "LTIB" | "LANK" | "LANK inner" | "LHEE" | "LTOE") {
        return at;
    }
    let (sin, cos) = bend(frame).to_radians().sin_cos();
    let [up, front] = [at[1] - KNEE[0], at[2] - KNEE[1]];
    [at[0], KNEE[0] + up * cos - front * sin, KNEE[1] + front * cos + up * sin]
}

fn read(dir: &TempDir, name: &str, bytes: Vec<u8>) -> Take {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    crate::tak::read_take(&path).unwrap()
}

fn walk(dir: &TempDir, at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Take {
    read(dir, "000001_tsta_walk.tak", sample_full_body_tak(FRAMES, at))
}

/// Turned about the file's vertical through a point on the floor.
fn turned(at: [f32; 3], [x, z]: [f32; 2], degrees: f32) -> [f32; 3] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (dx, dz) = (at[0] - x, at[2] - z);
    [x + dx * cos + dz * sin, at[1], z + dz * cos - dx * sin]
}

/// Nobody stands straight: the pelvis looks 6 degrees to one side and the feet point out by 14 and 9.
fn crooked(name: &str) -> [f32; 3] {
    let at = standing_marker(name, 0.0);
    match name {
        "LASI" | "RASI" | "LPSI" | "RPSI" => turned(at, [0.0, 0.0], 6.0),
        "LHEE" | "LTOE" => turned(at, [0.13, 0.0], 14.0),
        "RHEE" | "RTOE" => turned(at, [-0.13, 0.0], -9.0),
        "LKNE" => [at[0], at[1], at[2] + 0.02],
        _ => at,
    }
}

/// The left leg bends while the pelvis turns over the feet, up to 19.5 degrees.
fn turning(name: &str, frame: u32) -> [f32; 3] {
    let at = crooked(name);
    match name {
        "LASI" | "RASI" | "LPSI" | "RPSI" => turned(at, [0.0, 0.0], frame as f32 * 0.5),
        _ => bent(name, at, frame),
    }
}

fn walk_with_inner(dir: &TempDir, at: impl Fn(&str, u32) -> Option<[f32; 3]>) -> Take {
    read(dir, "000001_tsta_walk.tak", sample_full_body_tak_with_inner(FRAMES, at))
}

const JOINTS: [(usize, usize); 6] = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)];

/// Every number of the six joints, bit for bit.
fn bits(found: &DisplayAngles) -> Vec<(Vec<u32>, Vec<bool>)> {
    JOINTS.map(|(side, joint)| {
        let series = found.joints[side][joint].as_ref().unwrap();
        (series.values.iter().map(|value| value.to_bits()).collect(), series.valid.clone())
    }).into()
}

fn still(dir: &TempDir) -> Take {
    read(dir, "000001_tsta_static.tak", sample_full_body_static())
}

fn crooked_still(dir: &TempDir) -> Take {
    read(dir, "000001_tsta_static.tak", sample_full_body_tak(20, |name, _| Some(crooked(name))))
}

fn angles(walk: &Take, still: &Take) -> DisplayAngles {
    let calibration = calibrate(walk, None, 1.0, still, false).unwrap_or_else(|reason| panic!("static: {reason:?}"));
    display_angles(walk, None, 1.0, &calibration, &|| false).unwrap().unwrap_or_else(|reason| panic!("walk: {reason:?}"))
}

fn row(series: &Result<Series, Unavailable>, frame: u32) -> [f32; 3] {
    series.as_ref().unwrap().sample(frame as usize).unwrap().try_into().unwrap()
}

#[test]
fn a_bending_left_knee_reads_as_x_and_moves_no_other_joint() {
    let dir = TempDir::new("display_angles_bend");
    let (walk, still) = (walk(&dir, |name, frame| Some(bending(name, frame))), still(&dir));
    let found = angles(&walk, &still);
    let rest = row(&found.joints[1][1], 0);
    for frame in 0..FRAMES {
        let [x, y, z] = row(&found.joints[0][1], frame);
        // Bending counts up, as the registry's signs say. The thigh leans about 2 degrees from the
        // line it bends about, so a trace of the bend is not X.
        assert!((x - rest[0] - bend(frame)).abs() < 0.1, "frame {frame}: {x} from {}", rest[0]);
        assert!((y - rest[1]).abs() < 2.5 && (z - rest[2]).abs() < 2.5, "frame {frame}: {y} {z}, standing {rest:?}");
        for (side, joint) in [(0, 0), (0, 2), (1, 0), (1, 1), (1, 2)] {
            let (now, first) = (row(&found.joints[side][joint], frame), row(&found.joints[side][joint], 0));
            assert!(now.iter().zip(first).all(|(a, b)| (a - b).abs() < 0.01), "{side} {joint} {frame}: {now:?} {first:?}");
        }
    }
    let clock = found.joints[0][1].as_ref().unwrap().clock;
    assert_eq!((clock.first_frame, clock.rate_hz), (0, 100.0));
}

/// `--biomech` tracks everything. The viewer leaves out what no angle uses.
#[test]
fn angles_are_the_same_numbers_as_the_full_calculation_gives() {
    let dir = TempDir::new("display_angles_same");
    let gap = |name: &str, frame: u32| match name { "LKNE" => frame % 7 == 3, "LTOE" => frame > 20, "RHEE" => frame < 9, "RASI" | "RPSI" => frame == 25, _ => false };
    let walk = walk(&dir, |name, frame| (!gap(name, frame)).then(|| turning(name, frame)));
    let inputs = inputs(&walk, None).unwrap();
    let markers = WalkingMarkers::new(&walk, &inputs);
    let calibration = markers.calibrate_static(&still(&dir), Default::default()).unwrap_or_else(|report| panic!("{:?}", report.reason));
    let model = markers.track(&calibration).unwrap();
    let curves = markers.track_angles(&calibration, false, false, &|| false).unwrap();
    let bars = markers.track_angles(&calibration, true, false, &|| false).unwrap();
    use crate::biomech::model::SegmentId::{Head, Thorax};
    for segment in [Head, Thorax] {
        assert!(curves.pose(segment, 0).is_none());
        assert!(bars.pose(segment, 0).is_some());
    }
    let full = angles::compute_with_geometry(&model, &[]).angles;
    let found = display_angles(&walk, None, 1.0, &calibrate(&walk, None, 1.0, &still(&dir), false).unwrap_or_else(|reason| panic!("{reason:?}")), &|| false).unwrap().unwrap_or_else(|reason| panic!("{reason:?}"));
    assert_eq!(full.len(), 6);
    for variable in full {
        let ComputeKey::Angle(side, joint) = variable.spec.compute else { panic!("an angle") };
        let (full, shown) = (variable.series.unwrap().public, found.joints[side as usize][joint as usize].as_ref().unwrap());
        assert_eq!(full.valid, shown.valid);
        let bits = |series: &Series| series.values.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&full), bits(shown), "{side:?} {joint:?}");
    }
}

#[test]
fn stored_millimetres_give_the_same_angles() {
    let dir = TempDir::new("display_angles_units");
    let (walk, still) = (walk(&dir, |name, frame| Some(bending(name, frame))), still(&dir));
    let expected = row(&angles(&walk, &still).joints[0][1], 20);
    let mut large = walk.clone();
    for track in &mut large.trajectories {
        track.xyz = track.xyz.iter().map(|xyz| xyz.map(|v| v * 1000.0)).collect::<Vec<_>>().into();
    }
    let calibration = calibrate(&large, None, 0.001, &still, false).ok().unwrap();
    let found = display_angles(&large, None, 0.001, &calibration, &|| false).unwrap().ok().unwrap();
    assert!(row(&found.joints[0][1], 20).iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.01));
}

#[test]
fn a_hidden_marker_leaves_a_gap_only_in_the_joints_that_need_it() {
    let dir = TempDir::new("display_angles_gap");
    let hidden = |frame: u32| (10..15).contains(&frame);
    // Hip, knee and ankle of the left leg, then of the right leg.
    for (gone, lost) in [
        (&["LKNE"][..], [[true, true, true], [false; 3]]),
        (&["LANK"], [[false, true, true], [false; 3]]),
        (&["LHEE"], [[false, false, true], [false; 3]]),
        (&["LTOE"], [[false, false, true], [false; 3]]),
        (&["LASI"], [[false; 3]; 2]),
        (&["LASI", "LPSI"], [[true, true, false]; 2]),
        (&["LTHI", "LTIB", "RTHI", "RTIB"], [[false; 3]; 2]),
    ] {
        let walk = walk(&dir, |name, frame| (!gone.contains(&name) || !hidden(frame)).then(|| bending(name, frame)));
        let found = angles(&walk, &still(&dir));
        for frame in 0..FRAMES {
            for (side, joint) in JOINTS {
                let seen = found.joints[side][joint].as_ref().unwrap().valid[frame as usize];
                assert_eq!(seen, !(hidden(frame) && lost[side][joint]), "{gone:?} hidden, {side} {joint}, frame {frame}");
            }
        }
    }
}

/// Names on each frame of a joint, from the frames where they change.
#[test]
fn a_frame_without_an_angle_names_the_markers_it_lacks() {
    let dir = TempDir::new("display_angles_names");
    let hidden = |frame: u32| (10..15).contains(&frame);
    let none: [&[&str]; 3] = [&[]; 3];
    // Hip, knee and ankle of the left leg, then of the right leg.
    for (gone, lost) in [
        (&["LKNE"][..], [[&["LKNE"][..]; 3], none]),
        (&["LANK"], [[&[], &["LANK"], &["LANK"]], none]),
        (&["LHEE", "LTOE"], [[&[], &[], &["LHEE", "LTOE"]], none]),
        // Three pelvis markers are enough.
        (&["LASI"], [none; 2]),
        (&["LASI", "RPSI"], [[&["LASI", "RPSI"], &["LASI", "RPSI"], &[]]; 2]),
        // The pelvis carries hip and knee, the foot the ankle. Each joint names its own.
        (&["LASI", "RPSI", "LKNE", "LTOE"], [
            [&["LASI", "RPSI", "LKNE"], &["LASI", "RPSI", "LKNE"], &["LKNE", "LTOE"]],
            [&["LASI", "RPSI"], &["LASI", "RPSI"], &[]],
        ]),
        (&["LTHI", "LTIB", "LFHD"], [none; 2]),
    ] {
        let walk = walk(&dir, |name, frame| (!gone.contains(&name) || !hidden(frame)).then(|| bending(name, frame)));
        let found = angles(&walk, &still(&dir));
        for (side, joint) in JOINTS {
            let (missing, valid) = (&found.missing[side][joint], &found.joints[side][joint].as_ref().unwrap().valid);
            for frame in 0..FRAMES {
                let expected = if hidden(frame) { lost[side][joint] } else { &[] };
                assert_eq!(missing.at(frame.into()), expected, "{gone:?} hidden, {side} {joint}, frame {frame}");
                assert_eq!(missing.at(frame.into()).is_empty(), valid[frame as usize], "{gone:?} hidden, {side} {joint}, frame {frame}");
            }
            assert!(missing.at(-1).is_empty() && missing.stretches.len() <= 2, "one entry for each change");
        }
    }
    // Never an angle: the joint says why itself.
    let toeless = walk(&dir, |name, frame| (name != "LTOE").then(|| bending(name, frame)));
    let found = angles(&toeless, &still(&dir));
    assert!(found.joints[0][2].is_err() && found.missing[0][2].stretches.is_empty());
}

/// Two markers change at different frames, and a renamed track keeps its new name.
#[test]
fn missing_markers_follow_each_frame_and_the_names_of_the_tracks() {
    let dir = TempDir::new("display_angles_name_changes");
    let gone = |name: &str, frame: u32| matches!((name, frame), ("LHEE", 5..=9) | ("LTOE", 8..=39));
    let mut walk = walk(&dir, |name, frame| (!gone(name, frame)).then(|| bending(name, frame)));
    walk.trajectories.iter_mut().find(|track| track.name == "LHEE").unwrap().name = "heel".into();
    let ankle = &angles(&walk, &still(&dir)).missing[0][2];
    let name = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(ankle.stretches, [(5, name(&["heel"])), (8, name(&["heel", "LTOE"])), (10, name(&["LTOE"]))]);
}

#[test]
fn head_and_trunk_markers_do_not_decide_whether_there_are_angles() {
    let dir = TempDir::new("display_angles_no_head");
    let upper = ["C7", "T10", "CLAV", "STRN", "LFHD", "RFHD", "LBHD", "RBHD"];
    let mut walk = walk(&dir, |name, frame| (!upper.contains(&name)).then(|| bending(name, frame)));
    // Two tracks under one head label stop the COM model.
    let twin = walk.trajectories.iter().find(|track| track.name == "LFHD").unwrap().clone();
    walk.trajectories.push(twin);
    assert!(angles(&walk, &still(&dir)).joints.iter().flatten().all(Result::is_ok));
}

#[test]
fn every_refusal_says_what_is_missing() {
    let dir = TempDir::new("display_angles_refusals");
    let person = walk(&dir, |name, frame| Some(bending(name, frame)));
    let good = still(&dir);
    let refused = |walk: &Take, still: &Take| calibrate(walk, None, 1.0, still, false).err();

    let mut other_day = good.clone();
    other_day.path = dir.join("000002_tsta_static.tak");
    assert_eq!(refused(&person, &other_day), Some(Unavailable::StaticMismatch));
    let mut bare = good.clone();
    bare.assets.clear();
    assert_eq!(refused(&person, &bare), Some(Unavailable::StaticSkeleton));
    let mut no_skeleton = person.clone();
    no_skeleton.assets.clear();
    assert_eq!(refused(&no_skeleton, &good), Some(Unavailable::NoSkeleton));
    let mut two = person.clone();
    two.assets.push(two.assets[0].clone());
    assert_eq!(refused(&two, &good), Some(Unavailable::MultipleSkeletons));

    let without = |names: &[&str]| {
        let mut still = good.clone();
        still.trajectories.retain(|track| !names.contains(&track.name.as_str()));
        angles(&person, &still).joints.map(|side| side.map(Result::err))
    };
    let missing = Some(Unavailable::StaticMarkers);
    assert_eq!(without(&["LKNE"]), [[missing; 3], [None; 3]]);
    assert_eq!(without(&["RTOE"]), [[None; 3], [missing; 3]]);
    assert_eq!(without(&["LPSI"]), [[missing; 3]; 2]);
    assert_eq!(without(&["LTHI", "RTIB", "LKNE inner", "RANK inner"]), [[None; 3]; 2]);
    // A walking take where the left toe is never seen.
    let mut toeless = person.clone();
    toeless.trajectories.retain(|track| track.name != "LTOE");
    let left = angles(&toeless, &good).joints.map(|side| side.map(Result::err))[0];
    assert_eq!(left, [None, None, Some(Unavailable::NeverComplete)]);
}

/// A hand pick is used for another person and day; the search still refuses it.
#[test]
fn manual_static_of_another_day_and_person_is_accepted() {
    let dir = TempDir::new("display_angles_manual");
    let walk = walk(&dir, |name, frame| Some(bending(name, frame)));
    let original = still(&dir);
    let expected = bits(&angles(&walk, &original));
    let mut other = original.clone();
    other.path = dir.join("000002_tstb_static.tak");
    assert_eq!(calibrate(&walk, None, 1.0, &other, false).err(), Some(Unavailable::StaticMismatch));
    let calibration = calibrate(&walk, None, 1.0, &other, true)
        .unwrap_or_else(|reason| panic!("manual: {reason:?}"));
    let found = display_angles(&walk, None, 1.0, &calibration, &|| false)
        .unwrap()
        .unwrap_or_else(|reason| panic!("walk: {reason:?}"));
    assert_eq!(bits(&found), expected);
}

#[test]
fn manual_static_with_another_marker_set_is_refused() {
    let dir = TempDir::new("display_angles_manual_set");
    let walk = walk(&dir, |name, frame| Some(bending(name, frame)));
    let lower = read(&dir, "000002_tstb_static.tak", crate::biomech::model::tests::command_lower_body(true));
    assert_eq!(calibrate(&walk, None, 1.0, &lower, true).err(), Some(Unavailable::StaticSkeleton));
}

#[test]
fn a_cancelled_run_gives_nothing() {
    let dir = TempDir::new("display_angles_cancel");
    let (walk, still) = (walk(&dir, |name, frame| Some(bending(name, frame))), still(&dir));
    let calibration = calibrate(&walk, None, 1.0, &still, false).ok().unwrap();
    let asked = std::cell::Cell::new(0);
    let after_a_few = || { asked.set(asked.get() + 1); asked.get() > 5 };
    assert!(display_angles(&walk, None, 1.0, &calibration, &after_a_few).is_none());
    assert!(asked.get() < FRAMES, "it stops within the frames, not after them");
}

/// Inner markers are the user's own. The official set has none, so no angle may depend on them.
#[test]
fn inner_markers_change_no_angle() {
    let dir = TempDir::new("display_angles_inner");
    let bare = read(&dir, "000001_tsta_static.tak", sample_full_body_tak(20, |name, _| Some(standing_marker(name, 0.0))));
    let with_inner = still(&dir);
    let person = |name: &str, frame: u32| Some(turning(name, frame));
    let expected = bits(&angles(&walk(&dir, person), &bare));
    let other = |name: &str| match name {
        "LKNE inner" => "RKNE inner", "RKNE inner" => "LKNE inner", "LANK inner" => "RANK inner", "RANK inner" => "LANK inner", _ => "",
    };
    type Place<'a> = &'a dyn Fn(&str, u32) -> Option<[f32; 3]>;
    let walks: [Place; 4] = [
        &person,
        &|name, frame| person(if other(name).is_empty() { name } else { other(name) }, frame),
        &|name, frame| person(name, frame).map(|[x, y, z]| if name.ends_with("inner") { [x, y + 0.03, z - 0.02] } else { [x, y, z] }),
        &|name, frame| if name.ends_with("inner") && frame % 9 < 4 { None } else { person(name, frame) },
    ];
    assert!(bits(&angles(&walk(&dir, person), &with_inner)) == expected, "the static's inner markers");
    for (case, at) in walks.into_iter().enumerate() {
        let walk = walk_with_inner(&dir, at);
        assert!(bits(&angles(&walk, &bare)) == expected && bits(&angles(&walk, &with_inner)) == expected, "walk {case}");
    }
}

/// They sit on moving skin and would turn the thigh and shank with it.
#[test]
fn thigh_and_tibia_markers_change_no_angle() {
    let dir = TempDir::new("display_angles_skin");
    let (whole, still) = (walk(&dir, |name, frame| Some(turning(name, frame))), still(&dir));
    let expected = bits(&angles(&whole, &still));
    let skin = |name: &str| matches!(name, "LTHI" | "RTHI" | "LTIB" | "RTIB");
    let slipped = walk(&dir, |name, frame| Some(turning(name, frame)).map(|[x, y, z]| if skin(name) { [x, y - 0.01, z + 0.03] } else { [x, y, z] }));
    let gone = walk(&dir, |name, frame| (!skin(name)).then(|| turning(name, frame)));
    let mut plain = still.clone();
    plain.trajectories.retain(|track| !skin(&track.name));
    for (walk, still) in [(&slipped, &still), (&gone, &still), (&whole, &plain)] {
        assert!(bits(&angles(walk, still)) == expected);
    }
}

#[test]
fn a_person_standing_as_in_the_static_reads_zero_at_the_ankles() {
    let dir = TempDir::new("display_angles_standing");
    let found = angles(&walk(&dir, |name, _| Some(crooked(name))), &crooked_still(&dir));
    for (side, joints) in found.joints.iter().enumerate() {
        let ankle = row(&joints[2], 7);
        assert!(ankle.iter().all(|value| value.abs() < 0.001), "{side}: {ankle:?}");
    }
}

/// Numbers of the numpy version, `experiments/biomech_viewer_20261127/m13_angle_official/study/rust_test_values.py`.
#[test]
fn a_crooked_person_who_bends_and_turns_matches_the_reference() {
    let dir = TempDir::new("display_angles_reference");
    let hidden = |name: &str, frame: u32| name == "LTOE" && (20..30).contains(&frame) || matches!(name, "RASI" | "LPSI") && frame == 34;
    let found = angles(&walk(&dir, |name, frame| (!hidden(name, frame)).then(|| turning(name, frame))), &crooked_still(&dir));
    for (frame, side, joint, expected) in REFERENCE {
        let actual = row(&found.joints[side][joint], frame);
        assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.002), "frame {frame}, {side} {joint}: {actual:?} {expected:?}");
    }
}

/// The side axis of the leg needs the pelvis and the whole foot. While one is hidden it goes on.
#[test]
fn a_hidden_foot_or_pelvis_makes_no_step_and_no_gap_elsewhere() {
    let dir = TempDir::new("display_angles_carried");
    let gaps: [&dyn Fn(u32) -> bool; 6] =
        [&|f| (6..9).contains(&f), &|f| (5..35).contains(&f), &|f| f < 25, &|f| f >= 12, &|f| f != 17 && f != 30, &|_| true];
    let hidden: [(&[&str], &[usize]); 3] = [(&["LTOE"], &[0, 1]), (&["LHEE", "RTOE"], &[0, 1]), (&["LASI", "RASI"], &[2])];
    // How far the angles with a gap are from those without, by frame.
    let off = |person: &dyn Fn(&str, u32) -> [f32; 3], still: &Take, gap: &dyn Fn(u32) -> bool, gone: &[&str], joints: &[usize]| {
        let whole = angles(&walk(&dir, |name, frame| Some(person(name, frame))), still);
        let found = angles(&walk(&dir, |name, frame| (!(gone.contains(&name) && gap(frame))).then(|| person(name, frame))), still);
        (0..2).flat_map(|side| joints.iter().map(move |&joint| (side, joint))).map(|(side, joint)| {
            (0..FRAMES).map(|frame| {
                let (now, all) = (row(&found.joints[side][joint], frame), row(&whole.joints[side][joint], frame));
                std::array::from_fn::<_, 3, _>(|i| now[i] - all[i])
            }).collect::<Vec<_>>()
        }).collect::<Vec<_>>()
    };
    for (gone, joints) in hidden {
        // The axis keeps its place in the pelvis and the foot: any gap gives the same angles.
        for (case, gap) in gaps.iter().enumerate() {
            for joint in off(&bending, &still(&dir), gap, gone, joints) {
                assert!(joint.iter().flatten().all(|v| v.abs() < 0.01), "gap {case} of {gone:?}: {joint:?}");
            }
        }
        // The pelvis turns over the feet: the angles come back to the seen ones without a step.
        for (case, gap) in gaps[..2].iter().enumerate() {
            for joint in off(&turning, &crooked_still(&dir), gap, gone, joints) {
                let step = joint.windows(2).flat_map(|pair| (0..3).map(|i| (pair[1][i] - pair[0][i]).abs())).fold(0.0, f32::max);
                assert!(step < 0.3, "gap {case} of {gone:?}: {step}");
                assert!((0..FRAMES).filter(|&f| !gap(f)).all(|f| joint[f as usize].iter().all(|v| v.abs() < 0.001)), "seen frames stay");
            }
        }
    }
}

/// In some lab takes ANK sits on the inner ankle. The foot then looks rolled over by far more than
/// a leg turns, and must not pull hip and knee along.
#[test]
fn a_foot_over_60_degrees_from_the_pelvis_counts_as_hidden_for_hip_and_knee_only() {
    let dir = TempDir::new("display_angles_rolled_foot");
    let still = crooked_still(&dir);
    let wrong = |frame: u32| (8..14).contains(&frame) || (20..33).contains(&frame);
    let place = |name: &str, frame: u32| {
        let [x, y, z] = turning(name, frame);
        [if name == "LANK" && wrong(frame) { x - 0.1 } else { x }, y, z]
    };
    let found = angles(&walk(&dir, |name, frame| Some(place(name, frame))), &still);
    // The same take with the heel hidden there, so the foot is really gone.
    let hidden = angles(&walk(&dir, |name, frame| (name != "LHEE" || !wrong(frame)).then(|| place(name, frame))), &still);
    let whole = angles(&walk(&dir, |name, frame| Some(turning(name, frame))), &still);
    for frame in 0..FRAMES {
        for joint in [0, 1] {
            assert_eq!(row(&found.joints[0][joint], frame), row(&hidden.joints[0][joint], frame), "{joint}, frame {frame}");
        }
        let [hip, right] = [row(&found.joints[0][0], frame), row(&whole.joints[0][0], frame)];
        assert!((hip[0] - right[0]).abs() < 0.2, "hip X, frame {frame}: {hip:?} {right:?}");
        // The ankle is the foot's own angle. It stays, and shows that something is wrong there.
        let ankle = row(&found.joints[0][2], frame);
        assert_eq!(ankle.iter().any(|v| v.abs() > 45.0), wrong(frame), "ankle, frame {frame}: {ankle:?}");
    }
    for joint in 0..3 {
        assert_eq!(bits(&found)[3 + joint], bits(&whole)[3 + joint], "the other leg");
    }
}

/// Around the limit the foot counts on one frame and not on the next. The axis goes from one good
/// frame to the next, not back to the pelvis, so nothing flickers.
#[test]
fn a_foot_that_hovers_around_the_limit_makes_no_flicker() {
    let dir = TempDir::new("display_angles_hovering_foot");
    // The left foot turned out, a little less and a little more than the limit in turn.
    let hovering = |name: &str, frame: u32| {
        let at = standing_marker(name, 0.0);
        let out = if frame.is_multiple_of(2) { 57.0 } else { 63.0 };
        if matches!(name, "LHEE" | "LTOE") { turned(at, [0.13, 0.0], out) } else { at }
    };
    let found = angles(&walk(&dir, |name, frame| Some(hovering(name, frame))), &still(&dir));
    let hip: Vec<_> = (0..FRAMES).map(|frame| row(&found.joints[0][0], frame)).collect();
    // About half of the turn reaches the thigh. Falling back to the pelvis would switch it to 0.
    assert!(hip.iter().all(|[_, _, z]| (20.0..35.0).contains(&z.abs())), "{hip:?}");
    let step = hip.windows(2).flat_map(|pair| (0..3).map(|i| (pair[1][i] - pair[0][i]).abs())).fold(0.0, f32::max);
    assert!(step < 0.1, "{step}");
}

const REFERENCE: [(u32, usize, usize, [f32; 3]); 25] = [
    (0, 0, 0, [7.3631, 2.6808, 0.0014]),
    (0, 0, 1, [6.3378, -4.6043, -0.3018]),
    (0, 0, 2, [-0.0043, -0.0017, -0.0042]),
    (0, 1, 0, [0.8824, 2.1203, 0.0000]),
    (0, 1, 1, [-4.2205, -3.3731, 0.1560]),
    (0, 1, 2, [-0.0000, 0.0000, -0.0000]),
    (12, 0, 0, [8.6936, 3.3651, 3.2071]),
    (12, 0, 1, [25.6325, -7.7136, -1.8224]),
    (12, 0, 2, [-0.0920, -0.0557, 2.5360]),
    (12, 1, 0, [-0.5512, 2.2669, -2.9800]),
    (12, 1, 1, [-5.8457, -3.0898, 0.1939]),
    (12, 1, 2, [-0.1462, 0.0039, -2.9969]),
    (24, 0, 0, [9.8868, 4.1956, 6.7456]),
    (24, 0, 1, [44.7132, -11.3102, -3.9369]),
    (24, 1, 0, [-1.9502, 2.5852, -5.9397]),
    (24, 1, 1, [-7.4444, -2.8305, 0.2213]),
    (24, 1, 2, [-0.2920, 0.0154, -5.9939]),
    (34, 0, 2, [-0.9960, -0.2908, 3.7271]),
    (34, 1, 2, [-0.4129, 0.0308, -8.4916]),
    (38, 0, 0, [11.1087, 5.3285, 11.1360]),
    (38, 0, 1, [67.0193, -15.0668, -6.5092]),
    (38, 0, 2, [-1.2540, -0.3384, 3.2885]),
    (38, 1, 0, [-3.5116, 3.1653, -9.3619]),
    (38, 1, 1, [-9.2687, -2.5599, 0.2424]),
    (38, 1, 2, [-0.4610, 0.0385, -9.4907]),
];
