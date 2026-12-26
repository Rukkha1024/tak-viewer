//! Centered differences for biomechanical reference calculations.

/// Centered difference used for model COM. A missing center invalidates the row.
/// Set `skip_second` when computing the first derivative of COM itself.
pub fn central_difference<const N: usize>(
    values: &[[f32; N]],
    rate_hz: f64,
    skip_second: bool,
) -> Result<Vec<[f32; N]>, String> {
    central_difference_with(values, rate_hz, skip_second, f64::from, finite_f32)
}

pub(super) fn central_difference_f64<const N: usize>(
    values: &[[f64; N]],
    rate_hz: f64,
    skip_second: bool,
) -> Result<Vec<[f64; N]>, String> {
    central_difference_with(
        values,
        rate_hz,
        skip_second,
        |v| v,
        |v| {
            if v.is_finite() {
                v
            } else {
                f64::NAN
            }
        },
    )
}

fn central_difference_with<T: Copy, const N: usize>(
    values: &[[T; N]],
    rate_hz: f64,
    skip_second: bool,
    to_f64: impl Fn(T) -> f64,
    store: impl Fn(f64) -> T,
) -> Result<Vec<[T; N]>, String> {
    check_rate(rate_hz)?;
    let mut output = vec![[store(f64::NAN); N]; values.len()];
    for (i, window) in values.windows(3).enumerate().skip(usize::from(skip_second)) {
        if window[1].iter().all(|&value| to_f64(value).is_finite()) {
            output[i + 1] = std::array::from_fn(|axis| {
                store((to_f64(window[2][axis]) - to_f64(window[0][axis])) * (rate_hz / 2.0))
            });
        }
    }
    Ok(output)
}

fn check_rate(rate_hz: f64) -> Result<(), String> {
    if rate_hz.is_finite() && rate_hz > 0.0 {
        Ok(())
    } else {
        Err("Sample rate must be positive and finite.".into())
    }
}

fn finite_f32(value: f64) -> f32 {
    let value = value as f32;
    if value.is_finite() {
        value
    } else {
        f32::NAN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_model_derivative_preserves_edges_and_missing_center_rows() {
        let input = [[0., 1.], [0.25, f32::NAN], [1., 3.], [2.25, 4.], [4., 5.]];
        assert!(central_difference(&input, 0.0, false).is_err());
        let actual = central_difference(&input, 2.0, false).unwrap();
        for index in [0, 1, 4] {
            assert!(actual[index].iter().all(|v| v.is_nan()));
        }
        assert_eq!(actual[2][0], 2.0);
        assert!(actual[2][1].is_nan());
        assert_eq!(actual[3], [3., 2.]);
        let velocity =
            central_difference(&[[0.], [0.25], [1.], [2.25], [4.], [6.25]], 2.0, true).unwrap();
        let acceleration = central_difference(&velocity, 2.0, false).unwrap();
        assert!(acceleration[..3].iter().all(|row| row[0].is_nan()));
        assert_eq!(acceleration[3], [2.]);
    }
}
