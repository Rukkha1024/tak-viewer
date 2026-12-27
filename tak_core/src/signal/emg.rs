//! Fixed EMG colour scale, independent of the editable graph chain.
use super::{butterworth, check_cancel, each_sample, finite_odd, Filter, LONGEST_REACH};

const ORDER: usize = 3;
const REFLECT: usize = 3 * (ORDER + 1);

#[derive(Debug)]
pub struct EmgTrace {
    /// One ratio per marker frame. Gaps are NaN. Only the renderer caps at one.
    pub strength: Vec<f32>,
    /// Largest eligible centred mean in the input signal's units.
    pub file_max: f64,
    /// First occurrence, relative to the first supplied marker frame.
    pub peak_frame: usize,
}

/// Process one complete channel on a worker. Supply only the declared slots,
/// with one validity bit per sample and placeholders for absent frame rows.
/// A non-finite value is always missing. Zero is a measurement, even for a
/// whole frame. The caller owns device identification and frame alignment.
pub fn trace(
    samples: &[f64],
    valid: &[bool],
    slots: usize,
    rate_hz: f64,
    cancelled: impl Fn() -> bool,
) -> Result<EmgTrace, String> {
    check_cancel(&cancelled)?;
    if slots == 0 || samples.len() != valid.len() || samples.len() % slots != 0 {
        return Err("근전도 표본 수와 프레임별 칸 수가 맞지 않습니다.".into());
    }
    if !rate_hz.is_finite() || rate_hz <= 70.0 || rate_hz > LONGEST_REACH as f64 {
        return Err("근전도 표본 속도를 확인하세요. 초당 70개를 넘어야 합니다.".into());
    }
    if samples.is_empty() {
        return Err("근전도 표본이 없습니다.".into());
    }
    let high = butterworth(35.0, rate_hz, ORDER, true)?;
    let low = butterworth(25.0, rate_hz, ORDER, false)?;
    let second = rate_hz.round() as usize;
    let (radius, lobe) = widths(&high, &low, second, &cancelled)?;
    let excluded = exclusions(samples, valid, slots, radius, lobe, &cancelled)?;
    if excluded.iter().all(|&skip| skip) {
        return Err("최댓값을 정할 수 있는 깨끗한 근전도 구간이 없습니다.".into());
    }

    let pad = second.min((samples.len() / 4).max(10));
    let frames = envelope(samples, valid, slots, pad, &high, &low, &cancelled)?;
    let means = centred_mean(&frames, rate_hz / slots as f64, &cancelled)?;
    let mut file_max = f64::NEG_INFINITY;
    let mut peak_frame = 0;
    for (i, &value) in means.iter().enumerate() {
        if i % 1024 == 0 {
            check_cancel(&cancelled)?;
        }
        if !excluded[i] && value > file_max {
            file_max = value;
            peak_frame = i;
        }
    }
    if !file_max.is_finite() {
        return Err("근전도 최댓값을 계산할 수 없습니다.".into());
    }
    let mut strength = Vec::with_capacity(means.len());
    for block in means.chunks(1024) {
        check_cancel(&cancelled)?;
        strength.extend(block.iter().map(|&value| {
            if file_max > 0.0 {
                (value / file_max) as f32
            } else if value == 0.0 {
                0.0
            } else {
                f32::NAN
            }
        }));
    }
    Ok(EmgTrace { strength, file_max, peak_frame })
}

/// Match the export's two distinct filtfilt calls. Reuse the whole padded
/// buffer, replacing its reflection before the second pass.
fn envelope(
    samples: &[f64],
    valid: &[bool],
    slots: usize,
    pad: usize,
    high: &Filter,
    low: &Filter,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<f64>, String> {
    let start = REFLECT + pad;
    let mut wide = vec![0.0; samples.len() + 2 * start];
    for (i, &x) in samples.iter().enumerate() {
        if i % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        if valid[i] && x.is_finite() {
            wide[start + i] = x;
        }
    }
    finite_odd(&mut wide, high, REFLECT, cancelled)?;
    let end = wide.len() - REFLECT;
    let padded = &mut wide[REFLECT..end];
    let mut sum = 0.0;
    for block in padded.chunks(1024) {
        check_cancel(cancelled)?;
        for x in block {
            sum += x;
        }
    }
    let mean = sum / padded.len() as f64;
    each_sample(padded, cancelled, |v| (v - mean).abs())?;
    finite_odd(&mut wide, low, REFLECT, cancelled)?;

    let mut frames = Vec::with_capacity(samples.len() / slots);
    let (mut sum, mut count) = (0.0, 0);
    for (i, &x) in samples.iter().enumerate() {
        if i % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        if valid[i] && x.is_finite() {
            sum += wide[start + i].max(0.0);
            count += 1;
        }
        if (i + 1) % slots == 0 {
            frames.push(if count == 0 { f64::NAN } else { sum / count as f64 });
            sum = 0.0;
            count = 0;
        }
    }
    Ok(frames)
}

/// A unit impulse, one second either side. Spike window ends at the first
/// low-pass zero. Find the smallest radius holding 99.9% of |HP| * |LP|.
fn widths(
    high: &Filter,
    low: &Filter,
    centre: usize,
    cancelled: &impl Fn() -> bool,
) -> Result<(usize, usize), String> {
    let impulse = |filter| -> Result<Vec<f64>, String> {
        let mut v = vec![0.0; 2 * (centre + REFLECT) + 1];
        v[centre + REFLECT] = 1.0;
        finite_odd(&mut v, filter, REFLECT, cancelled)?;
        Ok(v)
    };
    let hp = impulse(high)?;
    let mut lp = impulse(low)?;
    let n = 2 * centre + 1;
    let hp = &hp[REFLECT..REFLECT + n];
    let lp = &mut lp[REFLECT..REFLECT + n];
    let lobe = lp[centre..].iter().position(|&x| x <= 0.0)
        .ok_or("근전도 필터의 영향 구간을 계산할 수 없습니다.")?;

    // Integrate the convolution directly over an interval. For each HP
    // sample we need just one range sum from the LP prefix, not n products.
    let mut total = 0.0;
    for x in lp.iter_mut() {
        total += x.abs();
        *x = total;
    }
    let target = 0.999 * total * hp.iter().map(|x| x.abs()).sum::<f64>();
    let (mut left, mut right) = (0, n - 1);
    while left < right {
        let mid = (left + right) / 2;
        let mut mass = 0.0;
        for (i, &x) in hp.iter().rev().enumerate() {
            if i % 1024 == 0 {
                check_cancel(cancelled)?;
            }
            let before = if i > mid { lp[i - mid - 1] } else { 0.0 };
            mass += x.abs() * (lp[(i + mid).min(n - 1)] - before);
        }
        if mass >= target {
            right = mid;
        } else {
            left = mid + 1;
        }
    }
    Ok((left, lobe))
}

/// A strict majority of squared deviations requires a unique extreme.
/// Most centres can therefore skip the median selection entirely.
fn spike(window: &[f64], scratch: &mut [f64]) -> bool {
    let mid = window.len() / 2;
    let x = window[mid];
    let others = || window[..mid].iter().chain(&window[mid + 1..]);
    if others().any(|&y| y >= x) && others().any(|&y| y <= x) {
        return false;
    }
    scratch.copy_from_slice(window);
    let median = *scratch.select_nth_unstable_by(mid, f64::total_cmp).1;
    let energy = |v: f64| (v - median).powi(2);
    2.0 * energy(x) > window.iter().map(|&v| energy(v)).sum::<f64>()
}

fn exclusions(
    samples: &[f64],
    valid: &[bool],
    slots: usize,
    radius: usize,
    lobe: usize,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<bool>, String> {
    let n = samples.len();
    let mut skip = vec![false; n / slots];
    let edge = radius.div_ceil(slots).min(skip.len());
    skip[..edge].fill(true);
    skip[n / slots - edge..].fill(true);
    let width = 2 * lobe + 1;
    let mut scratch = vec![0.0; width];
    let mut run = 0;
    for (i, &x) in samples.iter().enumerate() {
        if i % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        let hit = if !valid[i] || !x.is_finite() {
            run = 0;
            i
        } else {
            run += 1;
            if run < width || !spike(&samples[i + 1 - width..=i], &mut scratch) {
                continue;
            }
            i - lobe
        };
        skip[hit.saturating_sub(radius) / slots..=(hit + radius).min(n - 1) / slots].fill(true);
    }
    Ok(skip)
}

/// Sum full bins in a running window, then add the fractional bin at either
/// end. Truncate the window and its divisor at each gap and recording end.
fn centred_mean(
    frames: &[f64],
    fps: f64,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<f64>, String> {
    let reach = 0.05 * fps + 0.5;
    let outer = reach.floor() as usize;
    if outer == 0 {
        return Ok(frames.to_vec());
    }
    let fraction = reach.fract();
    let mut result = vec![f64::NAN; frames.len()];
    let mut start = 0;
    while start < frames.len() {
        check_cancel(cancelled)?;
        if !frames[start].is_finite() {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < frames.len() && frames[end].is_finite() {
            if end % 1024 == 0 {
                check_cancel(cancelled)?;
            }
            end += 1;
        }
        let mut sum = 0.0;
        let (mut lo, mut hi) = (start, start);
        for i in start..end {
            if i % 1024 == 0 {
                check_cancel(cancelled)?;
            }
            if i >= start + outer {
                sum -= frames[lo];
                lo += 1;
            }
            while hi < (i + outer).min(end) {
                sum += frames[hi];
                hi += 1;
            }
            let (mut value, mut weight) = (sum, (hi - lo) as f64);
            if lo > start {
                value += fraction * frames[lo - 1];
                weight += fraction;
            }
            if hi < end {
                value += fraction * frames[hi];
                weight += fraction;
            }
            result[i] = (value / weight).max(0.0);
        }
        start = end;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_a_valid_zero_with_the_first_eligible_peak() {
        let y = trace(&[0.0; 1000], &[true; 1000], 10, 1000.0, || false).unwrap();
        assert_eq!((y.file_max, y.peak_frame), (0.0, 9));
        assert_eq!(y.strength, vec![0.0; 100]);
    }

    #[test]
    fn one_stray_sample_only_excludes_centres_from_the_peak_search() {
        let mut x = [0.0; 1000];
        x[500] = 1.0;
        let valid = [true; 1000];
        let skip = exclusions(&x, &valid, 10, 86, 21, &|| false).unwrap();
        for (i, &v) in skip.iter().enumerate() {
            assert_eq!(v, !(9..91).contains(&i) || (41..=58).contains(&i));
        }
        let y = trace(&x, &valid, 10, 1000.0, || false).unwrap();
        assert!(!skip[y.peak_frame]);
        assert!(y.strength[50] > 1.0);
        // No complete window if another slot in it is missing.
        let mut valid = valid;
        valid[520] = false;
        let skip = exclusions(&x, &valid, 10, 86, 21, &|| false).unwrap();
        assert!(!skip[41]);
    }

    #[test]
    fn gaps_in_the_middle_and_at_the_end_preserve_frame_indices() {
        let mut x = [1.0; 1000];
        let mut valid = [true; 1000];
        valid[500..510].fill(false);
        x[980..].fill(f64::NAN);
        let a = trace(&x, &valid, 10, 1000.0, || false).unwrap();
        x[500..510].fill(1e9);
        let b = trace(&x, &valid, 10, 1000.0, || false).unwrap();
        assert_eq!(a.strength.len(), 100);
        for (i, &v) in a.strength.iter().enumerate() {
            assert_eq!(v.is_nan(), matches!(i, 50 | 98 | 99));
            assert_eq!(v.to_bits(), b.strength[i].to_bits());
        }
        let skip = exclusions(&x, &valid, 10, 86, 21, &|| false).unwrap();
        assert!(skip[41..60].iter().all(|&b| b));
        assert!(!skip[40] && !skip[60] && !skip[88] && skip[89]);
    }

    #[test]
    fn average_stops_at_gaps_and_weights_both_partial_ends() {
        let gap = f64::NAN;
        let a = centred_mean(&[2.0, 4.0, gap, 8.0, 8.0, gap], 100.0, &|| false).unwrap();
        assert_eq!(a[..2], [3.0; 2]);
        assert_eq!(a[3..5], [8.0; 2]);
        assert!(a[2].is_nan() && a[5].is_nan());
        for fps in [100.0, 120.5, 200.0] {
            let mut x = [0.0; 51];
            x[25] = 1.0;
            let a = centred_mean(&x, fps, &|| false).unwrap();
            for (i, &v) in a.iter().enumerate() {
                let w = (0.05 * fps + 0.5 - i.abs_diff(25) as f64).clamp(0.0, 1.0);
                assert!((v - w / (0.1 * fps)).abs() < 1e-14);
            }
        }
    }

    #[test]
    fn invalid_slots_are_omitted_and_exclude_their_neighbourhood() {
        let mut valid = [true; 1000];
        valid[507] = false;
        let x = [0.0; 1000];
        let y = trace(&x, &valid, 10, 1000.0, || false).unwrap();
        assert_eq!(y.strength[50], 0.0);
        let skip = exclusions(&x, &valid, 10, 86, 21, &|| false).unwrap();
        assert!(!skip[41] && !skip[60]);
        assert!(skip[42..60].iter().all(|&b| b));
    }

    #[test]
    fn short_recording_and_all_missing_return_a_reason() {
        assert!(trace(&[1.0; 180], &[true; 180], 10, 1000.0, || false).is_err());
        assert!(trace(&[0.0; 1000], &[false; 1000], 10, 1000.0, || false).is_err());
        assert!(trace(&[], &[], 10, 1000.0, || false).is_err());
    }

    #[test]
    fn reject_unproven_slots_and_too_low_or_nonfinite_rates() {
        let x = [1.0; 1000];
        for hz in [70.0, 50.0, f64::NAN, f64::INFINITY] {
            assert!(trace(&x, &[true; 1000], 10, hz, || false).is_err());
        }
        for slots in [0, 9] {
            assert!(trace(&x, &[true; 1000], slots, 1000.0, || false).is_err());
        }
        assert!(trace(&x, &[true; 999], 10, 1000.0, || false).is_err());
    }

    #[test]
    fn constant_offset_matches_padded_scipy_on_a_short_recording() {
        // The two steps to/from the zero pad leave a transient. Keep it
        // in the numerator, even above 1. No resting level subtraction.
        let y = trace(&[3.0; 250], &[true; 250], 10, 1000.0, || false).unwrap();
        assert!((y.file_max - 0.00114417150713038).abs() < 1e-12);
        assert!((y.strength[0] - 123.69423).abs() < 1e-4);
        assert!((y.strength[12] - 0.04853657).abs() < 1e-6);
    }

    #[test]
    fn filter_widths_and_bursts_match_scipy_at_two_rates() {
        for (hz, expected, peak, maximum, centre) in [
            (1000.0, (86, 21), 55, 0.9034931349122527, 0.73365175),
            (2000.0, (172, 41), 110, 0.9081542924791455, 0.70779442),
        ] {
            let high = butterworth(35.0, hz, 3, true).unwrap();
            let low = butterworth(25.0, hz, 3, false).unwrap();
            assert_eq!(widths(&high, &low, hz as usize, &|| false).unwrap(), expected);
            let x: Vec<_> = (0..hz as usize).map(|i| {
                let t = (i as f64 / hz - 0.55) / 0.06;
                let sign = if i % 4 < 2 { 1.0 } else { -1.0 };
                sign * (0.1 + (-t * t).exp())
            }).collect();
            let y = trace(&x, &vec![true; x.len()], 10, hz, || false).unwrap();
            assert_eq!(y.peak_frame, peak);
            assert!((y.file_max - maximum).abs() < 1e-10);
            assert!((y.strength[x.len() / 20] - centre).abs() < 1e-6);
        }
    }

    #[test]
    fn cancellation_during_work_does_not_publish_a_partial_trace() {
        let calls = std::cell::Cell::new(0);
        let result = trace(&[0.0; 10000], &[true; 10000], 10, 1000.0, || {
            calls.set(calls.get() + 1);
            calls.get() >= 50
        });
        assert_eq!(result.unwrap_err(), "cancelled");
    }
}
