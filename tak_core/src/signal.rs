//! Signal processing for device graphs and marker smoothing.
//!
//! Cutoffs are the one-pass design cutoffs: no forward/backward correction.
//! Graph and marker curves continue as their own copy, turned around each end
//! point, without end. The fixed EMG envelope uses finite reflection per stage.
//! See docs/device-filter.md for the chain, gap and display contracts.

use std::f64::consts::PI;

pub mod emg;

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Demean,
    LowPass {
        cutoff_hz: f64,
        order: usize,
        zero_phase: bool,
    },
    HighPass {
        cutoff_hz: f64,
        order: usize,
        zero_phase: bool,
    },
    BandPass {
        low_hz: f64,
        high_hz: f64,
        order: usize,
        zero_phase: bool,
    },
    BandStop {
        low_hz: f64,
        high_hz: f64,
        order: usize,
        zero_phase: bool,
    },
    Rectify,
    MovingRms {
        window_ms: f64,
    },
}

#[derive(Clone, Debug)]
pub struct Processed {
    pub values: Vec<f64>,
    /// Finite runs too short for a two-way stage, left raw for the entire chain.
    pub skipped_runs: usize,
}

/// Normalized second-order section, a[0] = 1. A first-order section has b[2] = a[2] = 0.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub b: [f64; 3],
    pub a: [f64; 3],
}

#[derive(Clone, Debug)]
pub struct Filter {
    pub sections: Vec<Section>,
    pub order: usize,
}

fn cutoff(fc: f64, fs: f64) -> Result<(), String> {
    if !fs.is_finite() || fs <= 0.0 {
        return Err("sampling rate must be positive".into());
    }
    if !fc.is_finite() || fc <= 0.0 {
        return Err("cutoff must be > 0 Hz".into());
    }
    if fc >= fs / 2.0 {
        return Err(format!("must be < fs/2 = {} Hz", fs / 2.0));
    }
    Ok(())
}
fn order(n: usize) -> Result<(), String> {
    if !(1..=8).contains(&n) {
        Err("order must be 1–8".into())
    } else {
        Ok(())
    }
}
fn band(lo: f64, hi: f64, fs: f64) -> Result<(), String> {
    cutoff(lo, fs)?;
    cutoff(hi, fs)?;
    if lo >= hi {
        return Err("Low must be < High".into());
    }
    Ok(())
}

/// Bilinear transform of the Butterworth prototype with prewarped cutoff.
pub fn butterworth(cutoff_hz: f64, fs: f64, n: usize, high_pass: bool) -> Result<Filter, String> {
    cutoff(cutoff_hz, fs)?;
    order(n)?;
    let k = (PI * cutoff_hz / fs).tan();
    let mut sections = Vec::with_capacity((n + 1) / 2);
    if n % 2 == 1 {
        let b0 = if high_pass {
            1.0 / (1.0 + k)
        } else {
            k / (1.0 + k)
        };
        sections.push(Section {
            b: [b0, if high_pass { -b0 } else { b0 }, 0.0],
            a: [1.0, (k - 1.0) / (k + 1.0), 0.0],
        });
    }
    // Low-Q sections first. Each complex-conjugate pole pair has damping 2*sin(theta).
    for j in (0..n / 2).rev() {
        let damping = 2.0 * (PI * (2 * j + 1) as f64 / (2 * n) as f64).sin();
        let den = 1.0 + damping * k + k * k;
        let b0 = if high_pass { 1.0 / den } else { k * k / den };
        sections.push(Section {
            b: [b0, if high_pass { -2.0 * b0 } else { 2.0 * b0 }, b0],
            a: [
                1.0,
                2.0 * (k * k - 1.0) / den,
                (1.0 - damping * k + k * k) / den,
            ],
        });
    }
    Ok(Filter { sections, order: n })
}

/// Band-pass = high-pass(Low) followed by low-pass(High), one combined SOS filter.
pub fn band_pass(low_hz: f64, high_hz: f64, fs: f64, n: usize) -> Result<Filter, String> {
    band(low_hz, high_hz, fs)?;
    let mut hp = butterworth(low_hz, fs, n, true)?;
    hp.sections
        .extend(butterworth(high_hz, fs, n, false)?.sections);
    hp.order = 2 * n;
    Ok(hp)
}

#[derive(Clone, Copy, Debug)]
struct Complex {
    re: f64,
    im: f64,
}
impl Complex {
    fn add(self, o: Self) -> Self {
        Self {
            re: self.re + o.re,
            im: self.im + o.im,
        }
    }
    fn sub(self, o: Self) -> Self {
        Self {
            re: self.re - o.re,
            im: self.im - o.im,
        }
    }
    fn scale(self, s: f64) -> Self {
        Self {
            re: self.re * s,
            im: self.im * s,
        }
    }
    fn mul(self, o: Self) -> Self {
        Self {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Self {
            re: (self.re * o.re + self.im * o.im) / d,
            im: (self.im * o.re - self.re * o.im) / d,
        }
    }
    fn sqrt(self) -> Self {
        let r = self.re.hypot(self.im);
        Self {
            re: ((r + self.re) * 0.5).max(0.0).sqrt(),
            im: ((r - self.re) * 0.5).max(0.0).sqrt().copysign(self.im),
        }
    }
}

/// Standard low-pass-prototype to band-stop transform; design N produces digital order 2N.
pub fn band_stop(low_hz: f64, high_hz: f64, fs: f64, n: usize) -> Result<Filter, String> {
    band(low_hz, high_hz, fs)?;
    order(n)?;
    // Normalize analog frequencies by 2*fs before applying z=(1+s)/(1-s).
    let lo = (PI * low_hz / fs).tan();
    let hi = (PI * high_hz / fs).tan();
    let bw = hi - lo;
    let w02 = lo * hi;
    let one = Complex { re: 1.0, im: 0.0 };
    let mut poles = Vec::with_capacity(2 * n);
    for j in 0..n {
        let theta = PI * (2 * j + 1) as f64 / (2 * n) as f64;
        let p = Complex {
            re: -theta.sin(),
            im: theta.cos(),
        };
        let t = Complex { re: bw, im: 0.0 }.div(p).scale(0.5);
        let r = t.mul(t).sub(Complex { re: w02, im: 0.0 }).sqrt();
        for s in [t.add(r), t.sub(r)] {
            poles.push(one.add(s).div(one.sub(s)));
        }
    }
    let zero = one
        .add(Complex {
            re: 0.0,
            im: w02.sqrt(),
        })
        .div(one.sub(Complex {
            re: 0.0,
            im: w02.sqrt(),
        }));
    let mut sections = Vec::with_capacity(n);
    // Each positive-imaginary pole pairs with its conjugate. Pair remaining real poles.
    let mut real = Vec::new();
    for p in poles {
        if p.im > 1e-12 {
            sections.push(Section {
                b: [1.0, -2.0 * zero.re, 1.0],
                a: [1.0, -2.0 * p.re, p.re * p.re + p.im * p.im],
            });
        } else if p.im.abs() <= 1e-12 {
            real.push(p.re);
        }
    }
    real.sort_by(f64::total_cmp);
    for pair in real.chunks_exact(2) {
        sections.push(Section {
            b: [1.0, -2.0 * zero.re, 1.0],
            a: [1.0, -pair[0] - pair[1], pair[0] * pair[1]],
        });
    }
    if sections.len() != n {
        return Err("unable to pair band-stop poles".into());
    }
    sections.sort_by(|a, b| a.a[2].total_cmp(&b.a[2]));
    // Normalize each section at DC. This distributes gain and avoids unnecessary peaks.
    for s in &mut sections {
        let gain = s.a.iter().sum::<f64>() / s.b.iter().sum::<f64>();
        for b in &mut s.b {
            *b *= gain;
        }
    }
    Ok(Filter {
        sections,
        order: 2 * n,
    })
}

/// scipy.signal.iirnotch convention: -3 dB bandwidth = centre_hz / Q.
pub fn notch(centre_hz: f64, q: f64, fs: f64) -> Result<Filter, String> {
    cutoff(centre_hz, fs)?;
    if !q.is_finite() || q <= 0.0 {
        return Err("Q must be > 0".into());
    }
    let w0 = 2.0 * PI * centre_hz / fs;
    let bw = w0 / q;
    if bw >= PI {
        return Err("notch bandwidth must be < fs/2".into());
    }
    let beta = (bw * 0.5).tan();
    let gain = 1.0 / (1.0 + beta);
    Ok(Filter {
        sections: vec![Section {
            b: [gain, -2.0 * gain * w0.cos(), gain],
            a: [1.0, -2.0 * gain * w0.cos(), 2.0 * gain - 1.0],
        }],
        order: 2,
    })
}

impl Step {
    pub fn filter(&self, fs: f64) -> Result<Option<(Filter, bool)>, String> {
        Ok(match *self {
            Self::LowPass {
                cutoff_hz,
                order,
                zero_phase,
            } => Some((butterworth(cutoff_hz, fs, order, false)?, zero_phase)),
            Self::HighPass {
                cutoff_hz,
                order,
                zero_phase,
            } => Some((butterworth(cutoff_hz, fs, order, true)?, zero_phase)),
            Self::BandPass {
                low_hz,
                high_hz,
                order,
                zero_phase,
            } => Some((band_pass(low_hz, high_hz, fs, order)?, zero_phase)),
            Self::BandStop {
                low_hz,
                high_hz,
                order,
                zero_phase,
            } => Some((band_stop(low_hz, high_hz, fs, order)?, zero_phase)),
            Self::MovingRms { window_ms } => {
                if !window_ms.is_finite()
                    || window_ms <= 0.0
                    || !(fs * window_ms / 1000.0).is_finite()
                {
                    return Err("window must be finite and > 0 ms".into());
                }
                None
            }
            _ => None,
        })
    }
}

pub fn validate(steps: &[Step], fs: f64) -> Result<(), String> {
    if !fs.is_finite() || fs <= 0.0 {
        return Err("sampling rate must be positive".into());
    }
    for step in steps {
        step.filter(fs)?;
    }
    Ok(())
}

fn check_cancel(cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}

/// One pass over all sections. `steady` starts as if the first value had always been there
/// (scipy sosfilt_zi), otherwise the filter starts from rest.
fn filter_pass(
    values: &mut [f64],
    filter: &Filter,
    steady: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    let initial = values[0];
    let mut scale = 1.0;
    let mut states: Vec<[f64; 2]> = filter
        .sections
        .iter()
        .map(|s| {
            let g = s.b.iter().sum::<f64>() / s.a.iter().sum::<f64>();
            let zi = if steady {
                [
                    (g - s.b[0]) * scale * initial,
                    (s.b[2] - s.a[2] * g) * scale * initial,
                ]
            } else {
                [0.0; 2]
            };
            scale *= g;
            zi
        })
        .collect();
    run_sections(values, &filter.sections, &mut states, cancelled)
}

/// `states` holds two numbers per section and ends as the states after the last value.
fn run_sections(
    values: &mut [f64],
    sections: &[Section],
    states: &mut [[f64; 2]],
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    for (i, value) in values.iter_mut().enumerate() {
        if i % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        for (s, z) in sections.iter().zip(&mut *states) {
            let x = *value;
            *value = s.b[0] * x + z[0];
            z[0] = s.b[1] * x - s.a[1] * *value + z[1];
            z[1] = s.b[2] * x - s.a[2] * *value;
        }
        if !value.is_finite() {
            return Err("filter produced a non-finite result".into());
        }
    }
    Ok(())
}

/// The odd continuation needs the two ends and at least one interior sample.
const MIN_TWO_WAY_SAMPLES: usize = 3;

/// Most samples of a changed continuation kept on each side of a run, so that a typed cutoff
/// cannot fill the memory. One order-4 filter needs more only below about 0.008 Hz at 2,000 Hz.
const LONGEST_REACH: usize = 1 << 22;

/// Samples until a section no longer feels what came before: its slowest pole has then faded
/// by exp(-40), below the rounding of f64.
fn section_memory(s: &Section) -> usize {
    let (a1, a2) = (s.a[1], s.a[2]);
    let square = a1 * a1 - 4.0 * a2;
    let radius = if square < 0.0 {
        a2.sqrt()
    } else {
        0.5 * (a1.abs() + square.sqrt())
    };
    ((40.0 / radius.ln().abs()).ceil() as usize).saturating_add(2)
}
fn memory(filter: &Filter) -> usize {
    filter.sections.iter().map(section_memory).max().unwrap_or(0)
}

/// A run with some samples of its endless continuation in front and behind: a straight line
/// through both end points plus a part that repeats every 2 * (n - 1) samples.
fn continue_odd(
    run: &[f64],
    before: usize,
    after: usize,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<f64>, String> {
    let last = run.len() - 1;
    let rise = run[last] - run[0];
    let mut values = vec![0.0; before + run.len() + after];
    values[before..=before + last].copy_from_slice(run);
    let outside = (0..before).chain(before + run.len()..values.len());
    for (done, at) in outside.enumerate() {
        if done % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        let i = at as isize - before as isize;
        let turns = i.div_euclid(2 * last as isize);
        let place = i.rem_euclid(2 * last as isize) as usize;
        let value = if place <= last {
            run[place]
        } else {
            2.0 * run[last] - run[2 * last - place]
        };
        values[at] = value + 2.0 * turns as f64 * rise;
    }
    Ok(values)
}

/// Finite odd reflection for a single forward/backward stage (SciPy filtfilt).
/// The caller reserves `pad` scratch samples on each side of the input.
fn finite_odd(
    wide: &mut [f64],
    filter: &Filter,
    pad: usize,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    if wide.len() <= 3 * pad {
        return Err("input shorter than odd reflection".into());
    }
    let last = wide.len() - pad - 1;
    for i in 1..=pad {
        wide[pad - i] = 2.0 * wide[pad] - wide[pad + i];
        wide[last + i] = 2.0 * wide[last] - wide[last - i];
    }
    for _ in 0..2 {
        filter_pass(wide, filter, true, cancelled)?;
        wide.reverse();
    }
    Ok(())
}

/// One pass over one period of a signal that repeats without end. Every section starts in the
/// state that the endless repeats before it have left.
fn repeating_pass(
    period: &mut [f64],
    filter: &Filter,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    for section in filter.sections.chunks(1) {
        let state_after = |values: &[f64], state: [f64; 2]| -> Result<[f64; 2], String> {
            let mut states = [state];
            run_sections(&mut values.to_vec(), section, &mut states, cancelled)?;
            Ok(states[0])
        };
        let memory = section_memory(&section[0]);
        let mut state = [0.0; 2];
        if memory < period.len() {
            state = state_after(&period[period.len() - memory..], state)?;
        } else {
            // One period turns state z into D z + c. Solve z = D z + c. The second round
            // takes out the rounding of the first.
            let silence = vec![0.0; period.len()];
            let [d00, d10] = state_after(&silence, [1.0, 0.0])?;
            let [d01, d11] = state_after(&silence, [0.0, 1.0])?;
            let det = (1.0 - d00) * (1.0 - d11) - d01 * d10;
            for _ in 0..2 {
                let end = state_after(period, state)?;
                let (e0, e1) = (end[0] - state[0], end[1] - state[1]);
                state[0] += ((1.0 - d11) * e0 + d01 * e1) / det;
                state[1] += (d10 * e0 + (1.0 - d00) * e1) / det;
            }
        }
        run_sections(period, section, &mut [state], cancelled)?;
    }
    Ok(())
}

/// Filter a run both ways inside its endless odd continuation. The line through the end points
/// passes low-pass and band-stop unchanged, high-pass and band-pass remove it. The rest is 0 at
/// both ends and repeats. A run shorter than the filter's memory is solved over one period.
fn two_way_odd(
    run: &[f64],
    filter: &Filter,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<f64>, String> {
    let last = run.len() - 1;
    let line = |i: usize| run[0] + (run[last] - run[0]) * (i as f64 / last as f64);
    let mut rest: Vec<f64> = run.iter().enumerate().map(|(i, v)| v - line(i)).collect();
    rest[0] = 0.0;
    rest[last] = 0.0;
    let memory = memory(filter);
    let repeats = memory >= last;
    let (before, after) = if repeats { (0, last - 1) } else { (memory, memory) };
    let mut wide = continue_odd(&rest, before, after, cancelled)?;
    for _ in 0..2 {
        if repeats {
            repeating_pass(&mut wide, filter, cancelled)?;
        } else {
            filter_pass(&mut wide, filter, true, cancelled)?;
        }
        wide.reverse();
    }
    let removes_line = filter
        .sections
        .iter()
        .any(|s| s.b.iter().sum::<f64>() == 0.0);
    let level = |i: usize| if removes_line { 0.0 } else { line(i) };
    let mut result: Vec<f64> = (0..=last).map(|i| wide[before + i] + level(i)).collect();
    result[0] = if removes_line { 0.0 } else { run[0] };
    result[last] = if removes_line { 0.0 } else { run[last] };
    Ok(result)
}

/// First-order low-pass in both directions for marker Smooth, by the same end rule. Kept beside
/// `two_way_odd` on purpose: saved coordinates must stay the same to the last bit. Solve for the
/// interior directly since this low-pass leaves both end samples unchanged.
pub fn lowpass_full_mirror(
    values: &[f64],
    cutoff_hz: f64,
    fs: f64,
) -> Result<Vec<f64>, String> {
    if values.len() < 3 {
        return Err("fewer than three contiguous samples".into());
    }
    if !values.iter().all(|v| v.is_finite()) {
        return Err("non-finite input".into());
    }
    let section = butterworth(cutoff_hz, fs, 1, false)?.sections[0];
    let (b0, a) = (section.b[0], section.a[1]);
    let (diag, scale) = (1.0 + a * a, b0 * b0);
    let n = values.len();
    let mut rhs: Vec<_> = (1..n - 1)
        .map(|i| scale * (values[i - 1] + 2.0 * values[i] + values[i + 1]))
        .collect();
    rhs[0] -= a * values[0];
    let last = rhs.len() - 1;
    rhs[last] -= a * values[n - 1];
    let mut upper: Vec<f64> = Vec::with_capacity(rhs.len());
    let mut solved: Vec<f64> = Vec::with_capacity(rhs.len());
    for r in rhs {
        let d = diag - a * upper.last().copied().unwrap_or(0.0);
        upper.push(a / d);
        solved.push((r - a * solved.last().copied().unwrap_or(0.0)) / d);
    }
    for i in (0..solved.len().saturating_sub(1)).rev() {
        solved[i] -= upper[i] * solved[i + 1];
    }
    let mut result = Vec::with_capacity(n);
    result.push(values[0]);
    result.extend(solved);
    result.push(values[n - 1]);
    if !result.iter().all(|v| v.is_finite()) {
        return Err("non-finite filtering result".into());
    }
    Ok(result)
}

/// Filter one finite run. In zero-phase mode, return None for a run that stays raw.
/// A one-way pass starts from rest and uses no continuation.
pub fn apply_filter(
    values: &[f64],
    filter: &Filter,
    zero_phase: bool,
) -> Result<Option<Vec<f64>>, String> {
    if values.is_empty() {
        return Ok(Some(Vec::new()));
    }
    if !values.iter().all(|v| v.is_finite()) {
        return Err("filter input must be one finite run".into());
    }
    if !zero_phase {
        let mut y = values.to_vec();
        filter_pass(&mut y, filter, false, &|| false)?;
        return Ok(Some(y));
    }
    if values.len() < MIN_TWO_WAY_SAMPLES {
        return Ok(None);
    }
    two_way_odd(values, filter, &|| false).map(Some)
}

/// A step with its filter. The flag is true for a two-way filter.
type Stage<'a> = (&'a Step, Option<(Filter, bool)>);

fn is_two_way((_, filter): &Stage) -> bool {
    matches!(filter, Some((_, true)))
}

fn rms_window(window_ms: f64, fs: f64) -> usize {
    (fs * window_ms / 1000.0)
        .round()
        .max(1.0)
        .min(usize::MAX as f64) as usize
}

fn each_sample(
    x: &mut [f64],
    cancelled: &impl Fn() -> bool,
    change: impl Fn(f64) -> f64,
) -> Result<(), String> {
    for block in x.chunks_mut(1024) {
        check_cancel(cancelled)?;
        for v in block {
            *v = change(*v);
        }
    }
    Ok(())
}

/// Any step but a two-way filter, in place. `x` holds `before` samples of the continuation in
/// front of the first real one. A one-way filter starts from rest at the first real sample.
fn plain_step(
    x: &mut [f64],
    before: usize,
    (step, filter): &Stage,
    fs: f64,
    mean: f64,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    if let Some((f, _)) = filter {
        x[..before].fill(0.0);
        return filter_pass(&mut x[before..], f, false, cancelled);
    }
    match **step {
        Step::Demean => each_sample(x, cancelled, |v| v - mean)?,
        Step::Rectify => each_sample(x, cancelled, f64::abs)?,
        Step::MovingRms { window_ms } => {
            let window = rms_window(window_ms, fs);
            let left = window / 2;
            let right = (window - 1) / 2;
            // Running sums outward from the first real sample. The continuation can grow
            // without end and must not take the small sums inside the run with it.
            let mut sums = vec![0.0; x.len() + 1];
            for i in before..x.len() {
                if i % 1024 == 0 {
                    check_cancel(cancelled)?;
                }
                sums[i + 1] = sums[i] + x[i] * x[i];
            }
            for i in (0..before).rev() {
                if i % 1024 == 0 {
                    check_cancel(cancelled)?;
                }
                sums[i] = sums[i + 1] - x[i] * x[i];
            }
            for (i, v) in x.iter_mut().enumerate() {
                if i % 1024 == 0 {
                    check_cancel(cancelled)?;
                }
                let a = i.saturating_sub(left);
                let b = i
                    .saturating_add(right)
                    .saturating_add(1)
                    .min(sums.len() - 1);
                *v = ((sums[b] - sums[a]).max(0.0) / (b - a) as f64).sqrt();
            }
        }
        _ => unreachable!(),
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err("processing produced a non-finite result".into());
    }
    Ok(())
}

/// Carry one run through `stages`, which begin with its first two-way filter. The curve is
/// continued once, there. Two-way filters and Demean keep the turned copy, so nothing is stored.
/// Any other step changes it: from then on the changed continuation itself goes along, as far
/// as the later steps can feel it.
fn two_way_chain(
    run: &[f64],
    stages: &[Stage],
    means: &[f64],
    fs: f64,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<f64>, String> {
    let mut y = run.to_vec();
    let mut turned_copy = true;
    let mut before = 0;
    for (i, stage) in stages.iter().enumerate() {
        check_cancel(cancelled)?;
        if let (_, Some((filter, true))) = stage {
            if turned_copy {
                y = two_way_odd(&y, filter, cancelled)?;
            } else {
                for _ in 0..2 {
                    filter_pass(&mut y, filter, true, cancelled)?;
                    y.reverse();
                }
            }
            continue;
        }
        if turned_copy && *stage.0 != Step::Demean {
            before = stages[i..]
                .iter()
                .map(|stage| match stage {
                    (_, Some((filter, true))) => memory(filter),
                    (Step::MovingRms { window_ms }, _) => rms_window(*window_ms, fs) / 2,
                    _ => 0,
                })
                .fold(0, usize::saturating_add)
                .min(LONGEST_REACH);
            y = continue_odd(&y, before, before, cancelled)?;
            turned_copy = false;
        }
        plain_step(&mut y, before, stage, fs, means[i], cancelled)?;
    }
    Ok(y[before..before + run.len()].to_vec())
}

/// Mean of every finite sample in the whole record, including runs that stay raw.
fn record_mean(values: &[f64]) -> f64 {
    let (sum, n) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((0.0, 0usize), |(s, n), &v| (s + v, n + 1));
    if n > 0 {
        sum / n as f64
    } else {
        0.0
    }
}

pub fn process(values: &[f64], fs: f64, steps: &[Step]) -> Result<Processed, String> {
    process_cancellable(values, fs, steps, || false)
}

/// Cancellation is checked between steps/runs and at least every 1024 samples of filter work,
/// the continuation included.
/// Neither success nor cancellation modifies the caller's raw samples.
pub fn process_cancellable(
    values: &[f64],
    fs: f64,
    steps: &[Step],
    cancelled: impl Fn() -> bool,
) -> Result<Processed, String> {
    validate(steps, fs)?;
    check_cancel(&cancelled)?;
    let stages: Vec<Stage> = steps
        .iter()
        .map(|s| Ok((s, s.filter(fs)?)))
        .collect::<Result<_, String>>()?;
    let first = stages.iter().position(is_two_way).unwrap_or(stages.len());
    let mut runs = Vec::new();
    let mut at = 0;
    let mut skipped_runs = 0;
    while at < values.len() {
        if !values[at].is_finite() {
            at += 1;
            continue;
        }
        let start = at;
        while at < values.len() && values[at].is_finite() {
            at += 1;
        }
        let skip = first < stages.len() && at - start < MIN_TWO_WAY_SAMPLES;
        skipped_runs += usize::from(skip);
        if !skip {
            runs.push(start..at);
        }
    }
    let mut output = values.to_vec();
    let mut means = vec![0.0; stages.len()];
    for (i, stage) in stages[..first].iter().enumerate() {
        check_cancel(&cancelled)?;
        if *stage.0 == Step::Demean {
            means[i] = record_mean(&output);
        }
        for range in &runs {
            check_cancel(&cancelled)?;
            plain_step(&mut output[range.clone()], 0, stage, fs, means[i], &cancelled)?;
        }
    }
    // Every run now goes through the rest of the chain on its own. A later Demean needs the mean
    // over all runs first, so the chain is taken up to that step and then from the start again.
    let entry = output.clone();
    for stop in first + 1..=stages.len() {
        if stages.get(stop).is_some_and(|stage| *stage.0 != Step::Demean) {
            continue;
        }
        for range in &runs {
            check_cancel(&cancelled)?;
            let done = two_way_chain(
                &entry[range.clone()],
                &stages[first..stop],
                &means[first..stop],
                fs,
                &cancelled,
            )?;
            output[range.clone()].copy_from_slice(&done);
        }
        if stop < stages.len() {
            means[stop] = record_mean(&output);
        }
    }
    Ok(Processed {
        values: output,
        skipped_runs,
    })
}

#[cfg(test)]
mod tests;
