use super::*;
use serde_json::Value;

fn near(a: f64, b: f64) {
    assert!(
        (a - b).abs() <= 1e-9 * (1.0 + b.abs()),
        "{a:.17e} != {b:.17e}, error {:.3e}",
        (a - b).abs()
    );
}

/// Written by checks/check_device_filter.py --write-fixture.
fn scipy_numbers() -> Value {
    serde_json::from_str(include_str!("device_filter_scipy.json")).unwrap()
}

/// Gaps are null.
fn samples(list: &Value) -> Vec<f64> {
    let list = list.as_array().unwrap();
    list.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect()
}

fn range(values: &[f64]) -> f64 {
    let finite = || values.iter().copied().filter(|v| v.is_finite());
    finite().fold(f64::MIN, f64::max) - finite().fold(f64::MAX, f64::min)
}

/// LP, HP, BP and BS inside 100 and 2,000 Hz.
fn two_way_steps(fs: f64, order: usize) -> [Step; 4] {
    let ((low, high), (stop_low, stop_high)) = if fs < 1000. {
        ((5., 38.), (24., 26.))
    } else {
        ((20., 450.), (59., 61.))
    };
    let zero_phase = true;
    [
        Step::LowPass { cutoff_hz: 6., order, zero_phase },
        Step::HighPass { cutoff_hz: 20., order, zero_phase },
        Step::BandPass { low_hz: low, high_hz: high, order, zero_phase },
        Step::BandStop { low_hz: stop_low, high_hz: stop_high, order, zero_phase },
    ]
}

#[test]
fn every_order_and_phase_matches_committed_scipy_numbers() {
    let fixture = scipy_numbers();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 68);
    for case in cases {
        let fs = case["fs"].as_f64().unwrap();
        let n = case["order"].as_u64().unwrap_or(4) as usize;
        let lo = case["low"].as_f64().unwrap();
        let hi = case["high"].as_f64().unwrap_or(0.);
        let zero = case["zero_phase"].as_bool().unwrap();
        let f = match case["kind"].as_str().unwrap() {
            "lp" => butterworth(lo, fs, n, false),
            "hp" => butterworth(lo, fs, n, true),
            "bp" => band_pass(lo, hi, fs, n),
            "bs" => band_stop(lo, hi, fs, n),
            "notch" => notch(lo, case["q"].as_f64().unwrap(), fs),
            _ => unreachable!(),
        }
        .unwrap();
        let x = samples(&case["input"]);
        let expected = case["output"].as_array().unwrap();
        let y = apply_filter(&x, &f, zero).unwrap().unwrap();
        assert_eq!(y.len(), expected.len(), "{}", case["id"]);
        for (i, (&v, want)) in y.iter().zip(expected).enumerate() {
            let want = want.as_f64().unwrap();
            assert!(
                (v - want).abs() <= 1e-9 * (1. + want.abs()),
                "{} sample {i}: {v:.17e} vs {want:.17e}",
                case["id"]
            );
        }
    }
}

#[test]
fn full_mirror_matches_python() {
    // Reference: butterworth1 in src/trajectory.py of the parent repository.
    let cases: &[(f64, f64, &[f64], &[f64])] = &[
        (60., 0.05, &[-0., 1., -2.], &[-0., -0.9999862922474269, -2.]),
        (100., 6., &[3., 0., 4., 1.], &[3., 2.305369618857164, 1.6946303811428356, 1.]),
        (
            1000., 6., &[0., 1., 0., -1., 2.],
            &[0., 0.49875960102342504, 0.997517438118712, 1.497693809984309, 2.],
        ),
        (
            60., 29.999, &[1., -2., 3., 1.],
            &[1., -1.999999978981398, 2.99999997989525, 1.],
        ),
        (
            1000., 499.999, &[3., 1., -4., 2., 1.],
            &[3., 0.9999999999062392, -3.999999999842087, 1.9999999998865001, 1.],
        ),
        (
            100., 6.,
            &[1., 3., -2., 7., 2., 9., -1., 5., 3., 8., -4., 0., 3., -1., 8., -5., 2., 1., 9., 4.],
            &[
                1., 1.4769713402246167, 1.988227748646025, 2.5732332112049714,
                3.0182462741732285, 3.1639062929554824, 3.069979538981724,
                2.9866235172598614, 2.9012469161004155, 2.5366076313889483,
                1.9886798307524025, 1.7411512944082341, 1.7943953483450996,
                1.9298728315138534, 2.0169936288017754, 2.0311540851073175,
                2.3521297378036468, 3.028405440226487, 3.67120826194838, 4.,
            ],
        ),
    ];
    for &(fs, cutoff, input, expected) in cases {
        let actual = lowpass_full_mirror(input, cutoff, fs).unwrap();
        assert_eq!(actual.len(), expected.len());
        for (i, (&got, &want)) in actual.iter().zip(expected).enumerate() {
            assert!(
                (got - want).abs() <= 1e-12 * want.abs(),
                "fs={fs} cutoff={cutoff} sample {i}: {got} vs {want}"
            );
        }
    }
}

#[test]
fn full_mirror_matches_first_order_graph_filter_on_repeated_reflections() {
    let run = [2., 5., -1., 4., 2.];
    // Both ends are 2. Reflect the interior in reverse order about 2,
    // then repeat this period for at least 128 samples on either side.
    let period = [2., 5., -1., 4., 2., 0., 5., -1.];
    let extended = period.repeat(33);
    let start = 16 * period.len();
    let filter = butterworth(6., 100., 1, false).unwrap();
    let graph = apply_filter(&extended, &filter, true).unwrap().unwrap();
    let smooth = lowpass_full_mirror(&run, 6., 100.).unwrap();
    for (i, &value) in smooth.iter().enumerate() {
        assert!((value - graph[start + i]).abs() < 1e-12);
    }
    // Smooth keeps its own solution. The general one must give the same curve.
    for (fs, cutoff) in [(60., 0.5), (100., 6.), (100., 25.), (1000., 1.), (2000., 980.)] {
        let filter = butterworth(cutoff, fs, 1, false).unwrap();
        for n in 3..=400 {
            let run: Vec<_> = (0..n)
                .map(|i| (i as f64 * 0.7).sin() + f64::from(i * i % 11))
                .collect();
            let graph = two_way_odd(&run, &filter, &|| false).unwrap();
            let smooth = lowpass_full_mirror(&run, cutoff, fs).unwrap();
            for (a, b) in graph.iter().zip(&smooth) {
                assert!((a - b).abs() <= 1e-9 * range(&run), "{fs} Hz, {cutoff} Hz, n={n}");
            }
        }
    }
}

#[test]
fn shown_14_three_samples_work_for_every_two_way_filter() {
    let x = [0., 1., 0.];
    for order in 1..=8 {
        for step in two_way_steps(2000., order) {
            let (filter, _) = step.filter(2000.).unwrap().unwrap();
            let done = process(&x, 2000., std::slice::from_ref(&step)).unwrap();
            assert_eq!(done.skipped_runs, 0, "{step:?}");
            assert_eq!(done.values, apply_filter(&x, &filter, true).unwrap().unwrap());
            assert_ne!(done.values, x, "{step:?}");
        }
    }
    let notch = notch(60., 30., 2000.).unwrap();
    assert!(apply_filter(&x, &notch, true).unwrap().is_some());
}

#[test]
fn two_way_filters_keep_or_clear_the_end_samples() {
    let wave = |n: usize| -> Vec<f64> {
        (0..n).map(|i| 3. + (i as f64 * 0.9).sin() + 0.02 * i as f64).collect()
    };
    for fs in [100., 2000.] {
        for order in 1..=8 {
            for step in two_way_steps(fs, order) {
                let clears = matches!(step, Step::HighPass { .. } | Step::BandPass { .. });
                let (filter, _) = step.filter(fs).unwrap().unwrap();
                // The single filter and the chain take and leave the same runs.
                for n in [1, 2] {
                    let x = wave(n);
                    let chain = process(&x, fs, std::slice::from_ref(&step)).unwrap();
                    assert!(apply_filter(&x, &filter, true).unwrap().is_none());
                    assert_eq!((chain.values, chain.skipped_runs), (x, 1));
                }
                for n in [3, 4, 3 * filter.order, 3 * filter.order + 1, 401, 9000] {
                    let x = wave(n);
                    let y = apply_filter(&x, &filter, true).unwrap().unwrap();
                    let ends = if clears { [0., 0.] } else { [x[0], x[n - 1]] };
                    assert_eq!([y[0], y[n - 1]], ends, "{step:?}, {fs} Hz, n={n}");
                    let chain = process(&x, fs, std::slice::from_ref(&step)).unwrap();
                    assert_eq!((chain.values, chain.skipped_runs), (y, 0));
                }
            }
        }
        let x = wave(300);
        let [low, high, band, _] = two_way_steps(fs, 4);
        let hum = apply_filter(&x, &notch(fs / 5., 30., fs).unwrap(), true);
        let hum = hum.unwrap().unwrap();
        assert_eq!([hum[0], hum[299]], [x[0], x[299]]);
        let ends = |steps: &[Step]| {
            let y = process(&x, fs, steps).unwrap().values;
            [y[0], y[299]]
        };
        assert_eq!(ends(&[low.clone(), Step::Demean, high, low.clone()]), [0., 0.]);
        // The band-pass ends at 0. The envelope of the rectified curve must not.
        assert!(ends(&[band, Step::Rectify, low]).iter().all(|v| *v > 1e-3));
    }
}

#[test]
fn short_and_gapped_chains_match_a_long_copy() {
    // Whole chains with gaps against scipy on a literal copy, lengthened until nothing changes.
    let fixture = scipy_numbers();
    let chains = fixture["chains"].as_array().unwrap();
    assert_eq!(chains.len(), 30);
    for case in chains {
        let number = |step: &Value, key: &str| step[key].as_f64().unwrap();
        let steps: Vec<_> = case["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| {
                let order = step["order"].as_u64().unwrap_or(0) as usize;
                let zero_phase = step["zero_phase"].as_bool().unwrap_or(false);
                match step["kind"].as_str().unwrap() {
                    "demean" => Step::Demean,
                    "rect" => Step::Rectify,
                    "rms" => Step::MovingRms { window_ms: number(step, "window") },
                    "lp" => Step::LowPass { cutoff_hz: number(step, "low"), order, zero_phase },
                    "hp" => Step::HighPass { cutoff_hz: number(step, "low"), order, zero_phase },
                    kind => {
                        let (low_hz, high_hz) = (number(step, "low"), number(step, "high"));
                        match kind {
                            "bp" => Step::BandPass { low_hz, high_hz, order, zero_phase },
                            "bs" => Step::BandStop { low_hz, high_hz, order, zero_phase },
                            _ => unreachable!(),
                        }
                    }
                }
            })
            .collect();
        let x = samples(&case["input"]);
        let done = process(&x, case["fs"].as_f64().unwrap(), &steps).unwrap();
        assert_eq!(done.skipped_runs as u64, case["skipped_runs"].as_u64().unwrap());
        let expected = samples(&case["output"]);
        assert_eq!(done.values.len(), expected.len());
        for (i, (v, want)) in done.values.iter().zip(&expected).enumerate() {
            assert!(
                v.is_nan() && want.is_nan() || (v - want).abs() <= 1e-9 * range(&x),
                "{} sample {i}: {v:.17e} vs {want:.17e}",
                case["id"]
            );
        }
    }
    // The end rule on its own, also below the length that the app filters.
    for fs in [100., 2000.] {
        for order in [1, 2, 4, 8] {
            for step in two_way_steps(fs, order) {
                let (filter, _) = step.filter(fs).unwrap().unwrap();
                for n in [3, 4, 12, 13, 24, 25] {
                    let x: Vec<_> = (0..n).map(|i| (i as f64 * 1.7).sin() + 0.1 * i as f64).collect();
                    let y = two_way_odd(&x, &filter, &|| false).unwrap();
                    let pad = 2 * memory(&filter);
                    let mut long = continue_odd(&x, pad, pad, &|| false).unwrap();
                    for _ in 0..2 {
                        filter_pass(&mut long, &filter, true, &|| false).unwrap();
                        long.reverse();
                    }
                    for (a, b) in y.iter().zip(&long[pad..]) {
                        assert!((a - b).abs() <= 1e-9 * range(&x), "{step:?}, {fs} Hz, n={n}");
                    }
                }
            }
        }
    }
}

#[test]
fn every_1024_samples_of_filter_work_can_be_cancelled() {
    let low = |cutoff_hz| Step::LowPass { cutoff_hz, order: 4, zero_phase: true };
    let high = Step::HighPass { cutoff_hz: 20., order: 4, zero_phase: true };
    // Samples passed at least: a long run in its copy, a period that each of two sections passes
    // five times in both directions for 0.01 Hz, and the copy behind Rectify, where 0.01 Hz
    // reaches 1,664 s at order 4.
    let cases: [(usize, Vec<Step>, usize); 3] = [
        (50_000, vec![low(6.)], 2 * 50_000),
        (50_000, vec![low(0.01)], 5 * 2 * 2 * 2 * 49_999),
        (50_000, vec![high, Step::Rectify, low(0.01)], 4 * 2 * 1_600 * 200),
    ];
    for (n, steps, work) in cases {
        let x: Vec<_> = (0..n).map(|i| (i as f64 * 0.7).sin() + 1e-5 * i as f64).collect();
        let calls = std::cell::Cell::new(0usize);
        let stop_at = |limit: usize| {
            calls.set(0);
            process_cancellable(&x, 200., &steps, || {
                calls.set(calls.get() + 1);
                calls.get() == limit
            })
        };
        assert!(stop_at(0).is_ok());
        let all = calls.get();
        assert!(all >= work / 1024, "{steps:?}: {all} checks for {work} samples");
        for limit in [1, 2, all / 3, all / 2, all] {
            assert_eq!(stop_at(limit).unwrap_err(), "cancelled");
            assert_eq!(calls.get(), limit, "work went on after the cancellation");
        }
    }
}

#[test]
fn gaps_keep_their_bits_and_filter_runs_independently() {
    let mut values: Vec<_> = (0..100).map(|i| (i as f64 * 0.2).sin()).collect();
    values.extend([f64::from_bits(0x7ff8_0000_0000_1234), f64::INFINITY]);
    values.extend((0..100).map(|i| 7. + (i as f64 * 0.1).cos()));
    let raw = values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let s = Step::LowPass {
        cutoff_hz: 6.,
        order: 4,
        zero_phase: true,
    };
    let result = process(&values, 100., &[s.clone()]).unwrap();
    let a = process(&values[..100], 100., &[s.clone()]).unwrap();
    let b = process(&values[102..], 100., &[s]).unwrap();
    assert_eq!(result.values[..100], a.values);
    assert_eq!(result.values[102..], b.values);
    assert_eq!(result.values[100].to_bits(), raw[100]);
    assert_eq!(result.values[101].to_bits(), raw[101]);
    assert_eq!(
        values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        raw,
        "input immutable"
    );
}

#[test]
fn short_run_retains_entire_chain_and_reports_once_per_run() {
    let mut x = vec![2., -1., 3., f64::NAN];
    for n in 0..3 {
        assert_eq!(
            lowpass_full_mirror(&x[..n], 6., 100.).unwrap_err(),
            "fewer than three contiguous samples"
        );
    }
    let smooth = lowpass_full_mirror(&x[..3], 6., 100.).unwrap();
    assert_ne!(smooth[1], x[1]);
    x.extend([2., -1., f64::NAN, 3., f64::NAN]);
    x.extend((0..50).map(|i| i as f64));
    let out = process(
        &x,
        100.,
        &[
            Step::Demean,
            Step::Rectify,
            Step::LowPass {
                cutoff_hz: 6.,
                order: 4,
                zero_phase: true,
            },
        ],
    )
    .unwrap();
    assert_eq!(out.skipped_runs, 2);
    assert_ne!(&out.values[..3], &x[..3]);
    assert!(out.values[3].is_nan());
    assert_eq!(&out.values[4..6], &x[4..6]);
    assert_eq!(out.values[7], x[7]);
    assert_ne!(out.values[9], x[9]);
    for order in [1, 4] {
        let boundary = &x[4..6];
        let short = process(
            boundary,
            100.,
            &[Step::LowPass {
                cutoff_hz: 6.,
                order,
                zero_phase: true,
            }],
        )
        .unwrap();
        assert_eq!(short.skipped_runs, 1);
        assert_eq!(short.values, boundary);
    }
    assert_eq!(
        process(
            &[1.; 3],
            100.,
            &[Step::LowPass {
                cutoff_hz: 6.,
                order: 4,
                zero_phase: true
            }]
        )
        .unwrap()
        .skipped_runs,
        0
    );
}

#[test]
fn demean_uses_whole_record_mean_and_rectification_follows_order() {
    let x = [1., f64::NAN, 3., 8.];
    let out = process(&x, 100., &[Step::Demean, Step::Rectify]).unwrap();
    assert_eq!(out.values[0], 3.);
    assert_eq!(out.values[2], 1.);
    assert_eq!(out.values[3], 4.);
    let y = process(&[-2., 1.], 100., &[Step::Rectify, Step::Demean]).unwrap();
    assert_eq!(y.values, [0.5, -0.5]);
    assert!(out.values[1].is_nan());
}

#[test]
fn centered_rms_clips_edges_and_does_not_cross_gaps() {
    let x = [1., 2., 3., 4., f64::NAN, 10., 20.];
    let y = process(&x, 1000., &[Step::MovingRms { window_ms: 4. }])
        .unwrap()
        .values;
    for (actual, want) in [
        (y[0], (5_f64 / 2.).sqrt()),
        (y[1], (14_f64 / 3.).sqrt()),
        (y[2], (30_f64 / 4.).sqrt()),
        (y[3], (29_f64 / 3.).sqrt()),
        (y[5], (500_f64 / 2.).sqrt()),
        (y[6], (500_f64 / 2.).sqrt()),
    ] {
        near(actual, want);
    }
    assert!(y[4].is_nan());
    let z = process(&[-2., 3.], 1000., &[Step::MovingRms { window_ms: 0.1 }]).unwrap();
    assert_eq!(z.values, [2., 3.]);
    // The continuation in front of a run can grow to a million times its size. The means
    // inside the run must not feel that.
    let before = 100_000;
    let value = |i: usize| 10. * (i as f64 - before as f64) + 0.5;
    let mut steep: Vec<_> = (0..2 * before).map(value).collect();
    let rms = Step::MovingRms { window_ms: 4. };
    plain_step(&mut steep, before, &(&rms, None), 1000., 0., &|| false).unwrap();
    for (i, &got) in steep.iter().enumerate().skip(before).take(5) {
        let squares: f64 = (i - 2..=i + 1).map(|j| value(j).powi(2)).sum();
        near(got, (squares / 4.).sqrt());
    }
}

#[test]
fn rejects_every_invalid_parameter_without_mutating_input() {
    let x = [1., 2., 3.];
    for fs in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(process(&x, fs, &[]).is_err());
    }
    for fc in [0., -1., 50., 51., f64::NAN, f64::INFINITY] {
        assert!(butterworth(fc, 100., 4, false).is_err());
    }
    for n in [0, 9, usize::MAX] {
        assert!(butterworth(6., 100., n, false).is_err());
        assert!(band_stop(5., 10., 100., n).is_err());
    }
    for (lo, hi) in [(20., 10.), (10., 10.), (0., 10.), (10., 50.)] {
        assert!(band_pass(lo, hi, 100., 4).is_err());
        assert!(band_stop(lo, hi, 100., 4).is_err());
    }
    for window_ms in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(process(&x, 100., &[Step::MovingRms { window_ms }]).is_err());
    }
    assert!(notch(60., 0., 1000.).is_err());
    assert!(notch(60., 0.01, 1000.).is_err());
    assert_eq!(x, [1., 2., 3.]);
}

#[test]
fn constant_has_no_zero_phase_lp_edge_transient_and_hp_removes_it() {
    for n in 1..=8 {
        let x = vec![7.; 200];
        let lp = apply_filter(&x, &butterworth(6., 100., n, false).unwrap(), true)
            .unwrap()
            .unwrap();
        for value in lp {
            near(value, 7.);
        }
        let hp = apply_filter(&x, &butterworth(6., 100., n, true).unwrap(), true)
            .unwrap()
            .unwrap();
        for value in hp {
            near(value, 0.);
        }
    }
}

#[test]
fn all_nan_empty_identity_and_cancellation_are_explicit() {
    assert!(process(&[], 100., &[Step::Demean])
        .unwrap()
        .values
        .is_empty());
    assert!(process(&[f64::NAN], 100., &[Step::Rectify]).unwrap().values[0].is_nan());
    assert_eq!(process(&[2., -3.], 100., &[]).unwrap().values, [2., -3.]);
    assert_eq!(
        process_cancellable(&[1.; 50], 100., &[Step::Rectify], || true).unwrap_err(),
        "cancelled"
    );
    let calls = std::cell::Cell::new(0);
    let result = process_cancellable(
        &[1.; 5000],
        1000.,
        &[Step::LowPass {
            cutoff_hz: 6.,
            order: 4,
            zero_phase: true,
        }],
        || {
            calls.set(calls.get() + 1);
            calls.get() > 6
        },
    );
    assert_eq!(result.unwrap_err(), "cancelled");
}

#[test]
fn broad_band_stop_real_poles_are_paired_and_stable() {
    for n in 1..=8 {
        let f = band_stop(1., 490., 1000., n).unwrap();
        assert_eq!(f.sections.len(), n);
        let out = apply_filter(&vec![1.; 500], &f, true).unwrap().unwrap();
        for v in out {
            near(v, 1.);
        }
    }
}
