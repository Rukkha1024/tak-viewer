use super::*;
use crate::tak::channels::CHANNELS_HEADER;
use crate::tak::Uid;

const CORNERS: [Vector; 4] = [
    [0.2, 0.3, 0.0],
    [-0.2, 0.3, 0.0],
    [-0.2, -0.3, 0.0],
    [0.2, -0.3, 0.0],
];
const RANGE: PointRange = PointRange {
    rate_hz: 100.0,
    first_frame: 101,
    last_frame: 102,
};

fn assert_close<const N: usize>(actual: [f64; N], expected: [f64; N]) {
    assert_close_with_atol(actual, expected, 1e-7);
}

fn assert_close_with_atol<const N: usize>(actual: [f64; N], expected: [f64; N], atol: f64) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!(
            (actual - expected).abs() <= atol + 1e-7 * expected.abs(),
            "{actual} != {expected}"
        );
    }
}

fn assert_row<const N: usize>(series: &Series, index: usize, expected: [f64; N]) {
    let actual: [f32; N] = series.sample(index).unwrap().try_into().unwrap();
    assert!(series.valid[index]);
    assert_close(actual.map(f64::from), expected);
}

// Matches the reference's tilted Type-2 and surveyed-corner witnesses. The lab
// adapter itself refuses nonzero offsets; the private kernel can check their math.
#[test]
fn type2_tilted_plate_and_origin_polarity() {
    let cosine = 3.0f64.sqrt() / 2.0;
    let sine = 0.5;
    let center = [1.0, 2.0, 0.3];
    let corners = CORNERS.map(|[x, y, _]| add(center, [x, y * cosine, y * sine]));
    let moment = [3.2, 5.4, -0.75];
    let force = [-10.0, 5.0, -100.0];
    for sign in [1.0, -1.0] {
        let geo = Geometry::new(corners, scale([0.01, -0.02, -0.04], sign)).unwrap();
        let products = geo.type2(force, moment, transform(geo.rotation, force), THRESHOLD_N);
        assert_close(
            products.force,
            [-10.0, 5.0 * cosine + 50.0, -100.0 * cosine + 2.5],
        );
        assert_close(products.cop, [1.04, 2.0 - 0.01 * cosine, 0.295]);
        assert_close(products.free_moment, [0.0, 0.35, -0.7 * cosine]);
    }
}

#[test]
fn type2_rotated_skew_plate_keeps_raw_cross_magnitude() {
    let mut skew = CORNERS;
    skew[1][0] += 0.02;
    let corners = skew.map(|[x, y, z]| [-y, x, z]);
    let geo = Geometry::new(corners, [0.0; 3]).unwrap();
    let force = [0.0, 0.0, -100.0];
    let factor = 0.6 / 0.6f64.hypot(0.02);
    let products = geo.type2(force, [0.0, 0.0, -10.0], transform(geo.rotation, force), THRESHOLD_N);
    assert_close(products.force, [0.0, 0.0, -100.0 * factor]);
    assert_close(products.free_moment, [0.0, 0.0, -10.0 * factor]);
    assert_close(products.cop, [0.0, 0.005, 0.0]);
    assert_close(geo.floor().unwrap().x_c3d, [0.0, 1.0, 0.0]);
}

fn assert_missing_row(series: &Series, index: usize) {
    assert!(!series.valid[index]);
    assert!(series.sample(index).unwrap().iter().all(|v| v.is_nan()));
}

fn device(rows: &[[f32; 6]]) -> AnalogDevice {
    assert_eq!(rows.len() % 10, 0);
    let frames = (101..101 + (rows.len() / 10) as u32).collect::<Vec<_>>();
    let channels = (0..6)
        .map(|index| {
            let mut values = Vec::new();
            for block in rows.chunks_exact(10) {
                values.extend(block.iter().map(|row| row[index]));
                // Nonfinite padding is outside the ten declared valid subsamples.
                values.extend([f32::NAN; 6]);
            }
            AnalogChannel {
                name: format!("AnalogChannel{index}"),
                kind: "Float16Channel".into(),
                dim: STORAGE_WIDTH,
                frames: frames.clone().into(),
                values: values.into(),
            }
        })
        .collect();
    AnalogDevice { channels }
}

fn remove_block(channel: &mut AnalogChannel, frame: u32) {
    let index = channel.frames.binary_search(&frame).unwrap();
    channel.frames.remove(index);
    channel
        .values
        .drain(index * STORAGE_WIDTH..(index + 1) * STORAGE_WIDTH);
}

fn tak_corners(corners: [Vector; 4]) -> [[f32; 3]; 4] {
    corners.map(|[x, y, z]| [x as f32, z as f32, -y as f32])
}

fn input(order: u32, corners: [Vector; 4], analog: &AnalogDevice) -> PlateInput<'_> {
    PlateInput {
        source: PlateSource {
            uid: [order as u8; 16],
            order,
            name: if order == 1 {
                "AMTI 12361R"
            } else {
                "Bertec 0"
            }
            .into(),
        },
        corners_tak_m: tak_corners(corners),
        sampling: DeviceSampling {
            rate_hz: ANALOG_RATE_HZ,
            samples_per_frame: 10,
        },
        trailer_multiple: 10,
        use_world_origin: true,
        electrical_origin_m: [0.0; 3],
        descriptors: COMPONENTS,
        analog,
    }
}

fn variable<'a>(result: &'a CopResult, owner: VariableOwner, id: &str) -> &'a VariableResult {
    result
        .result
        .variables
        .iter()
        .find(|v| v.owner == owner && v.spec.id == id)
        .unwrap()
}

fn series<'a>(result: &'a CopResult, owner: VariableOwner, id: &str) -> &'a VariableSeries {
    variable(result, owner, id).series.as_ref().unwrap()
}

#[test]
fn threshold_misses_and_point_grid_uses_first_analog_subsample() {
    let mut samples = [[0.0; 6]; 20];
    samples[1] = [2.0, 3.0, 100.0, 3.0, -5.0, 0.5];
    samples[9] = [0.0, 0.0, -100.0, 0.0, 0.0, 0.0];
    samples[10] = [0.0, 0.0, 10.0, 0.0, 0.0, -2.0];
    samples[11] = [0.0, 0.0, 9.999, 0.0, 0.0, 0.0];
    let result = compute(RANGE, &[input(1, CORNERS, &device(&samples))], None).unwrap();
    let owner = VariableOwner::Plate(1);
    let cop = series(&result, owner, "plate.cop.lab");
    let force = series(&result, owner, "plate.grf");
    let torsion = series(&result, owner, "plate.free_moment");
    assert_eq!(cop.reference.analog.clock.rate_hz, 1000.0);
    assert_eq!(cop.reference.point.clock.rate_hz, 100.0);
    assert_eq!(cop.reference.analog.sample_position(19), Some((102, 9)));
    assert_eq!(cop.reference.point.sample_position(1), Some((102, 0)));
    assert_eq!(cop.reference.point.valid, [false, true]);
    assert_eq!(force.reference.point.valid, [true, true]);
    for index in [0, 9, 11] {
        assert!(cop
            .reference
            .analog
            .sample(index)
            .unwrap()
            .iter()
            .all(|v| v.is_nan()));
        assert_row(&force.reference.analog, index, [0.0; 3]);
        assert_row(&torsion.reference.analog, index, [0.0; 3]);
    }
    assert_row(&cop.reference.analog, 1, [0.05, 0.03, 0.0]);
    assert_row(&cop.tak.as_ref().unwrap().analog, 1, [0.05, 0.0, -0.03]);
    assert_row(&torsion.reference.analog, 1, [0.0, 0.0, -0.41]);
    assert_row(&force.tak.as_ref().unwrap().analog, 1, [-2.0, -100.0, 3.0]);
    assert_row(&force.reference.point, 1, [0.0, 0.0, -10.0]);
    assert_row(&torsion.reference.point, 1, [0.0, 0.0, 2.0]);
    assert!(
        variable(&result, VariableOwner::CombinedPlates, "combined.grf")
            .series
            .is_err()
    );
}

#[test]
fn missing_blocks_keep_grids_aligned_and_report_unique_frames() {
    let samples: [[f32; 6]; 120] =
        std::array::from_fn(|index| [2.0, 3.0, 100.0 + index as f32, 3.0, -5.0, 0.5]);
    let complete = device(&samples);
    let mut sparse = complete.clone();
    for channel in &mut sparse.channels {
        remove_block(channel, 102);
    }
    // Two channels share a gap. Other gaps affect different channels.
    for (channel, frame) in [(0, 104), (5, 104), (1, 105), (2, 107), (3, 109), (4, 111)] {
        remove_block(&mut sparse.channels[channel], frame);
    }
    // Gaps outside the requested window do not count.
    remove_block(&mut sparse.channels[0], 101);
    remove_block(&mut sparse.channels[5], 112);
    let range = PointRange {
        first_frame: 102,
        last_frame: 111,
        ..RANGE
    };
    let baseline = compute(range, &[input(1, CORNERS, &complete)], None).unwrap();
    let result = compute(range, &[input(1, CORNERS, &sparse)], None).unwrap();
    assert_eq!(
        result.result.missing_plate_blocks,
        [MissingPlateBlocks {
            plate_order: 1,
            plate_name: "AMTI 12361R".into(),
            missing_frame_count: 6,
            first_missing_frames: vec![102, 104, 105, 107, 109],
        }]
    );

    let owner = VariableOwner::Plate(1);
    for id in [
        "plate.cop.lab",
        "plate.cop.floor",
        "plate.grf",
        "plate.free_moment",
    ] {
        let actual = series(&result, owner, id);
        let expected = series(&baseline, owner, id);
        for (actual, expected) in [&actual.reference]
            .into_iter()
            .chain(actual.tak.as_ref())
            .zip(
                [&expected.reference]
                    .into_iter()
                    .chain(expected.tak.as_ref()),
            )
        {
            for (actual, expected, stride) in [
                (&actual.point, &expected.point, 1),
                (&actual.analog, &expected.analog, 10),
            ] {
                assert_eq!(actual.valid.len(), 10 * stride);
                for index in 0..actual.valid.len() {
                    let frame = range.first_frame + (index / stride) as i64;
                    assert_eq!(actual.sample_position(index), Some((frame, index % stride)));
                    if [102, 104, 105, 107, 109, 111].contains(&frame) {
                        assert_missing_row(actual, index);
                    } else {
                        assert!(actual.valid[index]);
                        assert_eq!(actual.sample(index), expected.sample(index));
                    }
                }
            }
        }
    }
}

#[test]
fn nonfinite_values_in_present_blocks_only_invalidate_their_subsamples() {
    let mut raw = device(&[[0.0, 0.0, 100.0, 0.0, -10.0, 0.0]; 20]);
    raw.channels[3].values[3] = f32::NAN;
    raw.channels[2].values[STORAGE_WIDTH] = f32::INFINITY;
    let result = compute(RANGE, &[input(1, CORNERS, &raw)], None).unwrap();
    assert!(result.result.missing_plate_blocks.is_empty());

    for id in [
        "plate.cop.lab",
        "plate.cop.floor",
        "plate.grf",
        "plate.free_moment",
    ] {
        let rates = &series(&result, VariableOwner::Plate(1), id).reference;
        assert_eq!(rates.point.valid, [true, false]);
        assert_missing_row(&rates.point, 1);
        assert_eq!(rates.analog.valid.len(), 20);
        for index in 0..20 {
            if [3, 10].contains(&index) {
                assert_missing_row(&rates.analog, index);
            } else {
                assert!(rates.analog.valid[index]);
            }
        }
    }
}

#[test]
fn combined_grid_is_missing_only_at_the_gapped_contributor_frame() {
    let mut one = device(&[[0.0, 0.0, 100.0, 0.0, 0.0, -2.0]; 30]);
    let two = device(&[[0.0, 0.0, 300.0, 0.0, 0.0, -2.0]; 30]);
    remove_block(&mut one.channels[5], 102);
    let range = PointRange {
        last_frame: 103,
        ..RANGE
    };
    let result = compute(
        range,
        &[
            input(1, CORNERS, &one),
            input(2, CORNERS.map(|point| add(point, [1.0, 0.0, 0.0])), &two),
        ],
        None,
    )
    .unwrap();
    assert_eq!(
        result.result.missing_plate_blocks,
        [MissingPlateBlocks {
            plate_order: 1,
            plate_name: "AMTI 12361R".into(),
            missing_frame_count: 1,
            first_missing_frames: vec![102],
        }]
    );
    assert_row(
        &series(&result, VariableOwner::Plate(2), "plate.grf")
            .reference
            .point,
        1,
        [0.0, 0.0, -300.0],
    );
    let owner = VariableOwner::CombinedPlates;
    for id in [
        "combined.cop.lab",
        "combined.cop.floor",
        "combined.grf",
        "combined.free_moment",
    ] {
        let series = series(&result, owner, id);
        for rates in std::iter::once(&series.reference).chain(&series.tak) {
            assert_eq!(rates.point.valid, [true, false, true]);
            assert_missing_row(&rates.point, 1);
            for index in 0..30 {
                if (10..20).contains(&index) {
                    assert_missing_row(&rates.analog, index);
                } else {
                    assert!(rates.analog.valid[index]);
                }
            }
        }
    }
    for index in [0, 2] {
        assert_row(
            &series(&result, owner, "combined.cop.lab").reference.point,
            index,
            [0.75, 0.0, 0.0],
        );
        assert_row(
            &series(&result, owner, "combined.grf").reference.point,
            index,
            [0.0, 0.0, -400.0],
        );
        assert_row(
            &series(&result, owner, "combined.free_moment").reference.point,
            index,
            [0.0, 0.0, 4.0],
        );
    }
}

#[test]
fn combined_requires_two_plates_and_lists_additional_plates_in_order() {
    let raw = device(&[[0.0, 0.0, 100.0, 0.0, 0.0, 0.0]; 20]);
    let mut middle = input(3, CORNERS, &raw);
    middle.source.name = "AMTI 10820M".into();
    let result = compute(
        RANGE,
        &[input(5, CORNERS, &raw), middle, input(1, CORNERS, &raw)],
        None,
    )
    .unwrap();
    for id in [
        "combined.cop.lab",
        "combined.cop.floor",
        "combined.grf",
        "combined.free_moment",
    ] {
        assert_eq!(
            variable(&result, VariableOwner::CombinedPlates, id).series.as_ref().unwrap_err(),
            "Combined products require exactly two forceplates. Detected #1 AMTI 12361R, #3 AMTI 10820M, #5 Bertec 0."
        );
    }
    for order in [1, 3, 5] {
        assert!(
            series(&result, VariableOwner::Plate(order), "plate.grf")
                .reference
                .point
                .valid[0]
        );
    }
}

#[test]
fn chosen_plates_of_a_take_with_three_are_combined_as_if_they_were_alone() {
    let raw = [100.0, 300.0, 200.0].map(|fz| device(&[[3.0, -4.0, fz, 1.0, -5.0, 2.0]; 20]));
    let at = |x: f64| CORNERS.map(|point| add(point, [x, 0.0, 0.0]));
    let plates = || [input(1, at(0.0), &raw[0]), input(3, at(1.0), &raw[1]), input(4, at(2.0), &raw[2])];
    let ids = ["combined.cop.lab", "combined.cop.floor", "combined.grf", "combined.free_moment"];
    let [one, _, four] = plates();
    let alone = compute(RANGE, &[one, four], None).unwrap();
    // The order of the numbers does not matter.
    let chosen = compute(RANGE, &plates(), Some(&[4, 1])).unwrap();
    let owner = VariableOwner::CombinedPlates;
    for id in ids {
        let values = |result| &series(result, owner, id).reference.analog.values;
        assert!(values(&chosen).iter().all(|v| v.is_finite()) && values(&chosen) == values(&alone), "{id}");
        let named: Vec<_> = variable(&chosen, owner, id).provenance.plates.iter().map(|p| p.order).collect();
        assert_eq!(named, [1, 4]);
    }
    // All three: forces add up, and the center of pressure is weighted by them.
    let all = compute(RANGE, &plates(), Some(&[1, 3, 4])).unwrap();
    assert_row(&series(&all, owner, "combined.grf").reference.point, 0, [-9.0, 12.0, -600.0]);
    let x = |order| f64::from(series(&all, VariableOwner::Plate(order), "plate.cop.lab").reference.point.values[0]);
    let mean = (100.0 * x(1) + 300.0 * x(3) + 200.0 * x(4)) / 600.0;
    let got = f64::from(series(&all, owner, "combined.cop.lab").reference.point.values[0]);
    assert!((got - mean).abs() < 1e-6, "{got} {mean}");
    let why = compute(RANGE, &plates(), Some(&[1, 2])).unwrap_err();
    assert!(["Detected #1 ", ", #3 ", ", #4 "].iter().all(|part| why.contains(part)), "{why}");
}

#[test]
fn combined_coplanar_cop_is_vertical_force_weighted_with_shear_and_skew() {
    let one = device(&[[7.0, 0.0, 100.0, 0.0, -5.0, 3.0]; 20]);
    let two = device(&[[0.0, 11.0, 300.0, 6.0, 0.0, -5.0]; 20]);
    let mut corners = CORNERS.map(|point| add(point, [1.0, 1.0, 0.0]));
    corners[1][0] += 0.03;
    let result = compute(RANGE, &[input(2, corners, &two), input(1, CORNERS, &one)], None).unwrap();
    let combined = VariableOwner::CombinedPlates;
    let point = |owner, id| {
        let values: [f32; 3] = series(&result, owner, id)
            .reference
            .point
            .sample(0)
            .unwrap()
            .try_into()
            .unwrap();
        values.map(f64::from)
    };
    let c1 = point(VariableOwner::Plate(1), "plate.cop.lab");
    let c2 = point(VariableOwner::Plate(2), "plate.cop.lab");
    let f1 = point(VariableOwner::Plate(1), "plate.grf");
    let f2 = point(VariableOwner::Plate(2), "plate.grf");
    let expected = scale(
        add(scale(c1, f1[2]), scale(c2, f2[2])),
        1.0 / (f1[2] + f2[2]),
    );
    assert_close(point(combined, "combined.cop.lab"), expected);
    assert_close(point(combined, "combined.grf"), add(f1, f2));
    let t1 = point(VariableOwner::Plate(1), "plate.free_moment");
    let t2 = point(VariableOwner::Plate(2), "plate.free_moment");
    let moment_about_origin = add(add(t1, cross(c1, f1)), add(t2, cross(c2, f2)));
    let torsion = point(combined, "combined.free_moment");
    assert_eq!(torsion[..2], [0.0, 0.0]);
    assert_close(add(torsion, cross(expected, add(f1, f2))), moment_about_origin);
    let plate_floor = result.floors[0].frame.as_ref().unwrap();
    assert_close(plate_floor.origin_c3d_m, [-0.2, -0.3, 0.0]);
    assert_close(plate_floor.size_m, [0.4, 0.6]);
    assert_row(
        &series(&result, VariableOwner::Plate(1), "plate.cop.floor")
            .reference
            .point,
        0,
        [0.25, 0.3],
    );
    let floor = result
        .floors
        .iter()
        .find(|f| f.owner == combined)
        .unwrap()
        .frame
        .as_ref()
        .unwrap();
    let center_delta = sub(scale(corners.into_iter().fold([0.; 3], add), 0.25), [0.; 3]);
    assert_close(floor.x_c3d, unit(center_delta).unwrap());
    assert_close(floor.y_c3d, [-floor.x_c3d[1], floor.x_c3d[0], 0.0]);
    let mut x_bounds = [f64::INFINITY, f64::NEG_INFINITY];
    let mut y_bounds = x_bounds;
    for corner in CORNERS.into_iter().chain(corners) {
        let [x, y] = floor.project_c3d(corner);
        x_bounds = [x_bounds[0].min(x), x_bounds[1].max(x)];
        y_bounds = [y_bounds[0].min(y), y_bounds[1].max(y)];
    }
    assert_close(x_bounds, [0.0, floor.size_m[0]]);
    assert_close(y_bounds, [0.0, floor.size_m[1]]);
    assert_row(
        &series(&result, combined, "combined.cop.floor")
            .reference
            .point,
        0,
        floor.project_c3d(expected),
    );
    assert_eq!(
        variable(&result, combined, "combined.cop.lab")
            .provenance
            .plates[0]
            .order,
        1
    );
}

#[test]
fn combined_transports_gated_products_to_mean_height_and_clips_to_floor() {
    let mut rows = [[10.0, 0.0, 100.0, 0.0, 0.0, 3.0]; 20];
    rows[2][4] = -200.0;
    let one = device(&rows);
    let mut rows = [[0.0, 0.0, 300.0, 0.0, 0.0, -5.0]; 20];
    rows[1] = [50.0, 10.0, 6.0, 30.0, 20.0, 10.0];
    rows[2] = [0.0; 6];
    let two = device(&rows);
    let high = CORNERS.map(|point| add(point, [1.0, 0.0, 0.4]));
    let result = compute(RANGE, &[input(1, CORNERS, &one), input(2, high, &two)], None).unwrap();
    let owner = VariableOwner::CombinedPlates;
    let cop = &series(&result, owner, "combined.cop.lab").reference.analog;
    let floor = &series(&result, owner, "combined.cop.floor").reference.analog;
    let force = &series(&result, owner, "combined.grf").reference.analog;
    let torsion = series(&result, owner, "combined.free_moment");
    let tak = torsion.tak.as_ref().unwrap();
    assert_eq!(torsion.reference.analog.clock.rate_hz, 1000.0);
    assert_eq!(torsion.reference.point.clock.rate_hz, 100.0);
    assert_eq!(torsion.reference.analog.sample_position(1), Some((101, 1)));
    assert_eq!(torsion.reference.point.sample_position(0), Some((101, 0)));
    assert_row(&torsion.reference.point, 0, [0.0, 0.0, 2.0]);
    assert_row(&tak.point, 0, [0.0, 2.0, 0.0]);
    for (index, mz) in [2.0, -3.0, 0.0].into_iter().enumerate() {
        assert_row(&torsion.reference.analog, index, [0.0, 0.0, mz]);
        assert_row(&tak.analog, index, [0.0, mz, 0.0]);
    }
    assert_row(cop, 0, [0.755, 0.0, 0.2]);
    assert_row(floor, 0, [0.955, 0.3]);
    assert_row(force, 0, [-10.0, 0.0, -400.0]);
    assert_row(cop, 1, [0.02, 0.0, 0.2]);
    assert_row(floor, 1, [0.22, 0.3]);
    assert_row(force, 1, [-10.0, 0.0, -100.0]);
    assert!(!cop.valid[2] && !floor.valid[2]);
    assert_row(force, 2, [0.0; 3]);
}

#[test]
fn combined_two_subthreshold_offsets_are_unloaded() {
    let one = device(&[[1.0, 2.0, 6.0, 0.0, 0.0, 0.0]; 20]);
    let two = device(&[[0.0, 0.0, 6.0, 0.0, 0.0, 0.0]; 20]);
    let shifted = CORNERS.map(|point| add(point, [1.0, 0.0, 0.0]));
    let result = compute(RANGE, &[input(1, CORNERS, &one), input(2, shifted, &two)], None).unwrap();
    let owner = VariableOwner::CombinedPlates;
    for id in ["combined.cop.lab", "combined.cop.floor"] {
        let cop = &series(&result, owner, id).reference;
        for (samples, count) in [(&cop.analog, 20), (&cop.point, 2)] {
            assert_eq!(samples.valid, vec![false; count]);
            assert!(samples.values.iter().all(|value| value.is_nan()));
        }
    }
    for id in ["combined.grf", "combined.free_moment"] {
        let rates = &series(&result, owner, id).reference;
        for (samples, count) in [(&rates.analog, 20), (&rates.point, 2)] {
            assert_eq!(samples.valid.len(), count);
            for index in 0..count {
                assert_row(samples, index, [0.0; 3]);
            }
        }
    }
}

fn square_surface() -> SurfaceFrame {
    SurfaceFrame::rectangle(
        [-1.0, -1.0, 0.0],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [2.0; 2],
    )
    .unwrap()
}

fn moment_about_origin(products: Products) -> Vector {
    add(products.free_moment, cross(products.cop, products.force))
}

#[test]
fn combined_tilted_translated_surface_conserves_wrench() {
    let cosine = 3.0_f64.sqrt() / 2.0;
    let rotate = |[x, y, z]: Vector| [x * cosine + z * 0.5, y, -x * 0.5 + z * cosine];
    let center = [2.0, 3.0, 0.5];
    let surface = SurfaceFrame::rectangle(
        add(center, rotate([-1.0, -1.0, 0.0])),
        [rotate([1.0, 0.0, 0.0]), rotate([0.0, 1.0, 0.0])],
        [2.0; 2],
    )
    .unwrap();
    let original = Products {
        force: rotate([10.0, 20.0, -100.0]),
        cop: add(center, rotate([0.1, 0.2, -1.0])),
        free_moment: rotate([0.0, 0.0, 2.0]),
    };
    // The reference fixture relocates both inputs to this point before combining.
    let moved = Products {
        cop: center,
        free_moment: add(
            original.free_moment,
            cross(sub(original.cop, center), original.force),
        ),
        ..original
    };
    let combined = surface.combine([moved; 2]);
    assert_close_with_atol(combined.force, scale(original.force, 2.0), 1e-13);
    assert_close_with_atol(combined.cop, center, 1e-13);
    assert_close_with_atol(
        combined.free_moment,
        scale(original.free_moment, 2.0),
        1e-13,
    );
    assert_close_with_atol(
        moment_about_origin(combined),
        scale(moment_about_origin(original), 2.0),
        1e-12,
    );
}

#[test]
fn combined_reference_weights_cop_and_sums_full_moments() {
    let first = Products {
        force: [10.0, 5.0, -100.0],
        cop: [-0.5, 0.0, 0.0],
        free_moment: [0.0, 0.0, 2.0],
    };
    let second = Products {
        force: [-5.0, -10.0, -300.0],
        cop: [0.5, 0.2, 0.0],
        free_moment: [0.0, 0.0, 3.0],
    };
    let combined = square_surface().combine([first, second]);
    assert_close_with_atol(combined.force, [5.0, -5.0, -400.0], 0.0);
    assert_close_with_atol(combined.cop, [0.25, 0.15, 0.0], 0.0);
    assert_close_with_atol(
        moment_about_origin(combined),
        add(moment_about_origin(first), moment_about_origin(second)),
        0.0,
    );
    assert_eq!(combined.free_moment[..2], [0.0, 0.0]);
}

#[test]
fn combined_ignores_unloaded_and_propagates_missing_active_products() {
    let surface = square_surface();
    let active = Products {
        force: [0.0, 0.0, -100.0],
        cop: [0.0; 3],
        free_moment: [0.0; 3],
    };
    let unloaded = Products {
        free_moment: MISSING,
        ..Products::unloaded()
    };
    let combined = surface.combine([active, unloaded]);
    assert_eq!(combined.force, active.force);
    assert_eq!(combined.cop, active.cop);
    assert_eq!(combined.free_moment, active.free_moment);
    for missing in [
        Products {
            force: [0.0, 0.0, -1.0],
            cop: MISSING,
            free_moment: [0.0; 3],
        },
        Products {
            force: MISSING,
            ..active
        },
        Products {
            free_moment: MISSING,
            ..active
        },
    ] {
        let combined = surface.combine([active, missing]);
        for values in [combined.force, combined.cop, combined.free_moment] {
            assert!(values.iter().all(|value| value.is_nan()));
        }
    }
}

#[test]
fn combined_accepts_products_from_plate_calculation() {
    let analog = device(&[[0.0, 0.0, 100.0, 0.0, 0.0, -2.0]; 20]);
    let mut plate = prepare(Clock::new(RANGE).unwrap(), &input(1, CORNERS, &analog)).unwrap();
    for frame in [101, 102] {
        let blocks = plate.take_blocks(frame).unwrap();
        let source = plate.sample(blocks, 0).for_combination();
        let combined = square_surface().combine([source; 2]);
        assert_close_with_atol(combined.force, [0.0, 0.0, -200.0], 0.0);
        assert_eq!(combined.cop, [0.0; 3]);
        assert_close_with_atol(combined.free_moment, [0.0, 0.0, 4.0], 0.0);
    }
}

#[test]
fn combined_surface_bounds_include_edges_and_apply_only_a_parallel_guard() {
    let surface = square_surface();
    let active = Products {
        force: [0.0, 0.0, 1e-6],
        cop: [1.0, -1.0, 0.0],
        free_moment: [0.0; 3],
    };
    for cop in [active.cop, [1.0 + 1e-8, -1.0, 0.0]] {
        let combined = surface.combine([Products { cop, ..active }, Products::unloaded()]);
        assert_close_with_atol(combined.cop, cop, 0.0);
        assert_eq!(combined.force, active.force);
    }
    for rejected in [
        Products {
            cop: [1.0 + 1e-6, -1.0, 0.0],
            ..active
        },
        Products {
            cop: [0.0, -1.0 - 1e-6, 0.0],
            ..active
        },
        Products {
            force: [1.0, 0.0, 1e-13],
            cop: [0.0; 3],
            ..active
        },
    ] {
        let combined = surface.combine([rejected, Products::unloaded()]);
        assert!(combined.cop.iter().all(|value| value.is_nan()));
        assert_eq!(combined.force, [0.0; 3]);
        assert_eq!(combined.free_moment, [0.0; 3]);
    }
}

#[test]
fn invalid_plate_returns_reasons_without_hiding_the_other_plate() {
    let raw = device(&[[0.0; 6]; 20]);
    let mut unknown = input(1, CORNERS, &raw);
    unknown.source.name = "Unknown plate".into();
    let result = compute(RANGE, &[unknown, input(2, CORNERS, &raw)], None).unwrap();
    assert!(variable(&result, VariableOwner::Plate(1), "plate.grf")
        .series
        .as_ref()
        .unwrap_err()
        .contains("polarity"));
    assert!(variable(&result, VariableOwner::Plate(2), "plate.grf")
        .series
        .is_ok());
    assert!(
        variable(&result, VariableOwner::CombinedPlates, "combined.grf")
            .series
            .is_err()
    );

    let mut invalid = raw.clone();
    invalid.channels[3].frames[1] = 101;
    let result = compute(RANGE, &[input(1, CORNERS, &invalid)], None).unwrap();
    assert!(variable(&result, VariableOwner::Plate(1), "plate.grf")
        .series
        .as_ref()
        .unwrap_err()
        .contains("Mx channel layout is invalid"));
    assert!(compute(
        PointRange {
            rate_hz: 200.0,
            ..RANGE
        },
        &[],
        None,
    )
    .is_err());
}

#[test]
fn plate_arrow_requires_zero_origin_and_matching_units() {
    let analog = device(&[[0.0; 6]; 10]);
    let source = input(1, CORNERS, &analog).source;
    let accepts = |unit, origin, offset| {
        let bytes = node(source.uid, &source.name, "1", unit, origin, offset);
        let records = nodes::biomech_device_nodes(&bytes).unwrap();
        display_profile(&records[0])
    };
    assert!(accepts("N m", "true", "0,0,0"));
    assert!(!accepts("N m", "true", "0,0,0.001"));
    assert!(!accepts("N m", "false", "0,0,0"));
    assert!(!accepts("N mm", "true", "0,0,0"));
}

fn write_text(raw: &mut Vec<u8>, text: &str) {
    let words: Vec<_> = text.encode_utf16().collect();
    raw.extend((words.len() as u16).to_le_bytes());
    raw.extend(words.into_iter().flat_map(u16::to_le_bytes));
}

fn node(
    uid: Uid,
    name: &str,
    order: &str,
    unit: &str,
    world_origin: &str,
    electrical_offset: &str,
) -> Vec<u8> {
    node_with_corners(
        uid,
        name,
        order,
        unit,
        world_origin,
        electrical_offset,
        CORNERS,
    )
}

fn node_with_corners(
    uid: Uid,
    name: &str,
    order: &str,
    unit: &str,
    world_origin: &str,
    electrical_offset: &str,
    corners: [Vector; 4],
) -> Vec<u8> {
    let mut props = vec![
        ("NodeName".to_owned(), name.to_owned()),
        ("DeviceNode_Order".into(), order.to_owned()),
        ("DeviceNode_DeviceType".into(), "2".into()),
        ("DeviceNode_UseWorldOrigin".into(), world_origin.to_owned()),
        (
            "DeviceNode_ElectricalOriginOffset".into(),
            electrical_offset.to_owned(),
        ),
        ("DeviceNode_ChannelCount".into(), "6".into()),
        ("DeviceNode_Rate".into(), "1000.0".into()),
        ("DeviceNode_Multiple".into(), "10".into()),
    ];
    for (index, [x, y, z]) in tak_corners(corners).into_iter().enumerate() {
        props.push((format!("DeviceNode_Corner {index}"), format!("{x},{y},{z}")));
    }
    let props: Vec<_> = props
        .into_iter()
        .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
        .collect();
    let mut raw = b"\x0a\x00ForcePlate".to_vec();
    write_text(
        &mut raw,
        &serde_json::json!({ "properties": props }).to_string(),
    );
    raw.extend([0; 16]);
    raw.extend([0x4b, 0x7d, 0x05]);
    raw.extend(uid);
    raw.push(5);
    raw.extend(10u32.to_le_bytes());
    raw.extend(6u32.to_le_bytes());
    for (index, (label, expected_unit)) in COMPONENTS.into_iter().enumerate() {
        raw.extend((index as u32).to_le_bytes());
        write_text(&mut raw, label);
        write_text(&mut raw, if index == 4 { unit } else { expected_unit });
        raw.extend([0; 20]);
    }
    raw
}

fn channel_stream(devices: &[(Uid, &AnalogDevice)]) -> Vec<u8> {
    let mut raw = CHANNELS_HEADER.to_vec();
    let count = devices.iter().map(|(_, d)| d.channels.len()).sum::<usize>();
    raw.extend((count as u32).to_le_bytes());
    // Interleave channel records by index to exercise UID binding independently of group order.
    for index in 0..6 {
        for (uid, dev) in devices {
            let channel = &dev.channels[index];
            raw.extend((channel.kind.len() as u16).to_le_bytes());
            raw.extend(channel.kind.as_bytes());
            raw.push(4);
            write_text(&mut raw, &channel.name);
            raw.extend(uid);
            raw.extend([0; 4 * STORAGE_WIDTH]);
            raw.extend((channel.frames.len() as u32).to_le_bytes());
            for (&frame, row) in channel
                .frames
                .iter()
                .zip(channel.values.chunks_exact(STORAGE_WIDTH))
            {
                raw.extend(frame.to_le_bytes());
                raw.extend(row.iter().flat_map(|value| value.to_le_bytes()));
            }
        }
    }
    raw
}

pub(crate) fn command_test_take(rate: u32) -> Vec<u8> {
    command_test_take_with_missing_block(rate, false)
}

pub(crate) fn command_test_take_with_missing_block(rate: u32, missing_block: bool) -> Vec<u8> {
    command_test_plates(rate, missing_block, false)
}

pub(crate) fn command_test_take_two_plates() -> Vec<u8> {
    command_test_plates(100, true, true)
}

fn command_test_plates(rate: u32, missing_block: bool, two_plates: bool) -> Vec<u8> {
    let uid = [1; 16];
    let mut forces = [[0.0, 0.0, 100.0, 0.0, -10.0, 0.0]; 20];
    forces[10] = [0.0; 6];
    let other = device(&forces);
    let mut device = other.clone();
    if missing_block {
        remove_block(&mut device.channels[5], 101);
    }
    let (mut nodes, marker_channel) = crate::sample_tak::marker_records(101..103);
    nodes.extend(node(uid, "AMTI 10820M", "1", "N m", "true", "0,0,0"));
    let mut devices = vec![(uid, &device)];
    if two_plates {
        let second_uid = [2; 16];
        let corners = CORNERS.map(|[x, y, z]| [x + 1., y, z]);
        nodes.extend(node_with_corners(
            second_uid, "Bertec 0", "2", "N m", "true", "0,0,0", corners,
        ));
        devices.push((second_uid, &other));
    }
    let mut channels = channel_stream(&devices);
    channels[6..10].copy_from_slice(&(6 * devices.len() as u32 + 1).to_le_bytes());
    channels.extend(marker_channel);
    let mut meta = vec![0; 6];
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>101</value></property>\
         <property><name>EndFrame</name><value>102</value></property>\
         <property><name>FrameRate</name><value>{rate}</value></property></properties>"
    );
    meta.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    crate::sample_tak::cfb(&[
        ("Nodes.dat", nodes),
        ("Channels.dat", channels),
        ("MetaData.dat", meta),
    ])
}

#[test]
fn raw_stream_adapter_matches_uids_and_checks_descriptor_and_origin() {
    let a = [1; 16];
    let b = [2; 16];
    let raw_a = device(&[[0.0, 0.0, 100.0, 0.0, -10.0, 0.0]; 20]);
    let raw_b = device(&[[0.0, 0.0, 300.0, 0.0, 60.0, 0.0]; 20]);
    let stream = channel_stream(&[(a, &raw_a), (b, &raw_b)]);
    let mut nodes = node(b, "Bertec 0", "2", "N m", "true", "0,0,0");
    nodes.extend(node(a, "AMTI 10820M", "1", "N m", "True", "-0,0,0"));
    let result = compute_from_streams(&nodes, &stream, RANGE, None).unwrap();
    assert_row(
        &series(&result, VariableOwner::Plate(1), "plate.cop.lab")
            .reference
            .point,
        0,
        [0.1, 0.0, 0.0],
    );
    assert_row(
        &series(&result, VariableOwner::Plate(2), "plate.cop.lab")
            .reference
            .point,
        0,
        [-0.2, 0.0, 0.0],
    );
    // Both nodes use identical corners, so they cannot define a combined floor axis.
    for id in ["combined.cop.floor", "combined.cop.lab", "combined.grf"] {
        assert!(
            variable(&result, VariableOwner::CombinedPlates, id)
                .series
                .as_ref()
                .unwrap_err()
                .contains("nonzero horizontal axis")
        );
    }

    for (unit, world, offset, expected) in [
        ("V", "true", "0,0,0", "labels or units"),
        ("N m", "false", "0,0,0", "UseWorldOrigin"),
        ("N m", "true", "0,0,.01", "zero electrical origin"),
    ] {
        let nodes = node(a, "AMTI 12361R", "1", unit, world, offset);
        let result = compute_from_streams(&nodes, &stream, RANGE, None).unwrap();
        assert!(variable(&result, VariableOwner::Plate(1), "plate.cop.lab")
            .series
            .as_ref()
            .unwrap_err()
            .contains(expected));
    }
}
