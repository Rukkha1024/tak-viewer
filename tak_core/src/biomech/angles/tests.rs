use super::*;

const IDENTITY: Axes = [V([1., 0., 0.]), V([0., 1., 0.]), V([0., 0., 1.])];
const CLOCK: SampleClock = SampleClock {
    first_frame: 101,
    rate_hz: 100.,
    samples_per_point_frame: 1,
};

fn rotation([x, y, z]: Degrees) -> Axes {
    let (sx, cx) = x.to_radians().sin_cos();
    let (sy, cy) = y.to_radians().sin_cos();
    let (sz, cz) = z.to_radians().sin_cos();
    // Columns of Rx * Ry * Rz, as in scipy Rotation.from_euler("XYZ", ...).
    [
        V([cy * cz, cx * sz + sx * sy * cz, sx * sz - cx * sy * cz]),
        V([-cy * sz, cx * cz - sx * sy * sz, sx * cz + cx * sy * sz]),
        V([sy, -sx * cy, cx * cy]),
    ]
}

fn assert_degrees(actual: Degrees, expected: Degrees) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-10),
        "got {actual:?}, expected {expected:?}"
    );
}

#[test]
fn each_axis_and_combined_reference_order() {
    for angles in [
        [23., 0., 0.],
        [0., -43., 0.],
        [0., 0., 71.],
        [17., 25., 31.],
        [33., -28., 67.],
    ] {
        assert_degrees(relative_degrees(IDENTITY, rotation(angles)), angles);
    }
    let proximal = rotation([40., 12., -27.]);
    let expected = [-20., 30., 40.];
    let distal =
        rotation(expected).map(|V([x, y, z])| proximal[0] * x + proximal[1] * y + proximal[2] * z);
    assert_degrees(relative_degrees(proximal, distal), expected);
}

#[test]
fn gimbal_edges_use_reference_fallback_and_zero_z() {
    assert_degrees(
        relative_degrees(IDENTITY, rotation([20., 90., 50.])),
        [70., 90., 0.],
    );
    assert_degrees(
        relative_degrees(IDENTITY, rotation([20., -90., 50.])),
        [-30., -90., 0.],
    );
    assert_degrees(
        relative_degrees(IDENTITY, rotation([20., 89.9, 50.])),
        [20., 89.9, 50.],
    );
    assert_degrees(
        relative_degrees(IDENTITY, rotation([20., 89.999997, 50.])),
        [70., 89.999997, 0.],
    );
}

#[test]
fn public_signs_for_every_joint_and_side() {
    let raw = [10., 20., 30.];
    for (joint, left, right) in [
        (AngleJoint::Hip, [10., -20., -30.], [10., 20., 30.]),
        (AngleJoint::Knee, [-10., -20., -30.], [-10., 20., 30.]),
        (AngleJoint::Ankle, [10., -20., -30.], [10., 20., 30.]),
    ] {
        assert_eq!(public_signs(Side::Left, joint, raw), left);
        assert_eq!(public_signs(Side::Right, joint, raw), right);
    }
}

#[test]
fn model_flexion_and_dorsiflexion_are_positive_on_both_sides() {
    for side in Side::ALL {
        for (joint, raw_x) in [
            // Rotation around rightward X moves the thigh's inferior axis forward,
            // the shank's inferior axis backward for a negative turn, and the toe up.
            (AngleJoint::Hip, 23.),
            (AngleJoint::Knee, -23.),
            (AngleJoint::Ankle, 23.),
        ] {
            let raw = relative_degrees(IDENTITY, rotation([raw_x, 0., 0.]));
            assert_degrees(public_signs(side, joint, raw), [23., 0., 0.]);
        }
    }
}

#[test]
fn ankle_angles_do_not_depend_on_previous_frames() {
    let rows = |z_values: [Option<f64>; 5]| {
        let mut series = AngleSeries::new(CLOCK, z_values.len());
        for z in z_values {
            append_angles(
                &mut series,
                Side::Left,
                AngleJoint::Ankle,
                z.map(|z| [1., 2., z]),
            );
        }
        series
    };
    let series = rows([Some(178.), None, Some(-179.), Some(177.), Some(-3.)]);
    let alternate = rows([Some(-173.), Some(-175.), Some(-179.), None, Some(3.)]);
    assert_eq!(series.raw.valid, [true, false, true, true, true]);
    assert_eq!(series.public.valid, series.raw.valid);
    assert_eq!(series.public.sample_position(2), Some((103, 0)));
    assert_eq!(series.raw.sample(2).unwrap(), [1., 2., -179.]);
    assert_eq!(series.public.sample(2).unwrap(), [1., -2., 179.]);
    assert_eq!(series.public.sample(2), alternate.public.sample(2));
}
