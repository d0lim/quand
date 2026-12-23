//! Each function is causal: `out[i]` depends on `x[..=i]` only. They are run
//! over the whole series up front, so breaking this would leak the future.
//! Values are NaN until enough bars exist, which makes every comparison false.

pub fn sma(x: &[f64], period: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(x.len());
    let mut sum = 0.0;
    for i in 0..x.len() {
        if i >= period && i % period == 0 {
            // Re-sum once per window so rounding error cannot accumulate.
            sum = x[i + 1 - period..=i].iter().sum();
        } else {
            sum += x[i];
            if i >= period {
                sum -= x[i - period];
            }
        }
        out.push(if i + 1 >= period { sum / period as f64 } else { f64::NAN });
    }
    out
}

/// Seeded with the SMA of the first `period` values.
pub fn ema(x: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; x.len()];
    if x.len() < period {
        return out;
    }
    let alpha = 2.0 / (period as f64 + 1.0);
    let mut value = x[..period].iter().sum::<f64>() / period as f64;
    out[period - 1] = value;
    for i in period..x.len() {
        value += alpha * (x[i] - value);
        out[i] = value;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sma_matches_direct_sum() {
        let x: Vec<f64> = (0..500).map(|i| 100.0 + (i as f64 * 0.7).sin() * 9.0).collect();
        for period in [1, 2, 7, 30] {
            let got = sma(&x, period);
            for i in 0..x.len() {
                if i + 1 < period {
                    assert!(got[i].is_nan());
                } else {
                    let want = x[i + 1 - period..=i].iter().sum::<f64>() / period as f64;
                    assert!((got[i] - want).abs() < 1e-9, "period {period}, i {i}");
                }
            }
        }
    }

    #[test]
    fn ema_by_hand() {
        // alpha = 0.5, seed = (1 + 2 + 3) / 3
        let got = ema(&[1.0, 2.0, 3.0, 4.0, 8.0], 3);
        assert!(got[0].is_nan() && got[1].is_nan());
        assert_eq!(&got[2..], &[2.0, 3.0, 5.5]);
    }

    #[test]
    fn series_shorter_than_period_is_all_nan() {
        assert!(sma(&[1.0, 2.0], 3).iter().all(|v| v.is_nan()));
        assert!(ema(&[1.0, 2.0], 3).iter().all(|v| v.is_nan()));
    }
}
