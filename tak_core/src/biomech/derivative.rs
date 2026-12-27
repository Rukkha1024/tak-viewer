//! Centered differences for biomechanical reference calculations.

/// Centered difference used for model COM. A missing center invalidates the row.
/// Set `skip_second` when computing the first derivative of COM itself.
pub(super) fn central_difference_f64<const N: usize>(
    values: &[[f64; N]],
    rate_hz: f64,
    skip_second: bool,
) -> Result<Vec<[f64; N]>, String> {
    check_rate(rate_hz)?;
    let mut output = vec![[f64::NAN; N]; values.len()];
    for (i, window) in values.windows(3).enumerate().skip(usize::from(skip_second)) {
        if window[1].iter().all(|value| value.is_finite()) {
            output[i + 1] = std::array::from_fn(|axis| {
                let change = (window[2][axis] - window[0][axis]) * (rate_hz / 2.0);
                if change.is_finite() { change } else { f64::NAN }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_model_derivative_preserves_edges_and_missing_center_rows() {
        let input = [[0., 1.], [0.25, f64::NAN], [1., 3.], [2.25, 4.], [4., 5.]];
        assert!(central_difference_f64(&input, 0.0, false).is_err());
        let actual = central_difference_f64(&input, 2.0, false).unwrap();
        for index in [0, 1, 4] {
            assert!(actual[index].iter().all(|v| v.is_nan()));
        }
        assert_eq!(actual[2][0], 2.0);
        assert!(actual[2][1].is_nan());
        assert_eq!(actual[3], [3., 2.]);
        let velocity =
            central_difference_f64(&[[0.], [0.25], [1.], [2.25], [4.], [6.25]], 2.0, true).unwrap();
        let acceleration = central_difference_f64(&velocity, 2.0, false).unwrap();
        assert!(acceleration[..3].iter().all(|row| row[0].is_nan()));
        assert_eq!(acceleration[3], [2.]);
    }
}
