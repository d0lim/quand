//! Published monthly rotation rules. Where a paper lists index proxies, its
//! tradable ETFs are used.

use super::monthly::{History, Rule, View};
use crate::data::MonthlySeries;
use quand_core::Error;

type Weights = Result<Vec<(&'static str, f64)>, Error>;

/// Return over the last `months` months.
fn ret(h: &History, months: usize) -> f64 {
    h.p[0] / h.p[months] - 1.0
}

/// Keller's fast momentum: 1, 3, 6 and 12-month returns weighted 12, 4, 2, 1.
fn w13612(h: &History) -> f64 {
    (12.0 * ret(h, 1) + 4.0 * ret(h, 3) + 2.0 * ret(h, 6) + ret(h, 12)) / 19.0
}

/// Price over the average of the last `n` month-end prices (now included), minus 1.
fn over_average(h: &History, n: usize) -> f64 {
    h.p[0] / (h.p[..n].iter().sum::<f64>() / n as f64) - 1.0
}

/// Symbols with scores, best first. Ties keep the listed order.
fn rank(view: &View, symbols: &[&'static str], score: impl Fn(&History) -> f64) -> Vec<(&'static str, f64)> {
    let mut out: Vec<_> = symbols.iter().map(|s| (*s, score(view.history(s)))).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

/// Keller (2022), "Relative and Absolute Momentum in Times of Rising/Low
/// Yields: Bold Asset Allocation", SSRN 4166845, section 4.
pub struct BaaAggressive;

impl BaaAggressive {
    const CANARY: [&str; 4] = ["SPY", "VWO", "VEA", "BND"];
    const OFFENSIVE: [&str; 4] = ["QQQ", "VWO", "VEA", "BND"];
    const DEFENSIVE: [&str; 7] = ["TIP", "DBC", "BIL", "IEF", "TLT", "LQD", "BND"];

    pub fn symbols() -> Vec<&'static str> {
        [&Self::CANARY[..], &Self::OFFENSIVE, &Self::DEFENSIVE].concat()
    }
}

impl Rule for BaaAggressive {
    fn weights(&self, view: &View) -> Weights {
        // The paper's SMA(12) spans lags 0 to 12, so 13 prices.
        let slow = |h: &History| over_average(h, 13);
        if Self::CANARY.iter().all(|s| w13612(view.history(s)) >= 0.0) {
            return Ok(vec![(rank(view, &Self::OFFENSIVE, slow)[0].0, 1.0)]);
        }
        let bills = slow(view.history("BIL"));
        let top3 = rank(view, &Self::DEFENSIVE, slow).into_iter().take(3);
        Ok(top3.map(|(s, m)| (if m < bills { "BIL" } else { s }, 1.0 / 3.0)).collect())
    }
}

/// Keller and Keuning (2017), "Breadth Momentum and Vigilant Asset
/// Allocation", SSRN 3002624, with B = 1 and T = 1.
pub struct VaaAggressive;

impl VaaAggressive {
    const OFFENSIVE: [&str; 4] = ["SPY", "VEA", "VWO", "BND"];
    const DEFENSIVE: [&str; 3] = ["LQD", "IEF", "SHY"];

    pub fn symbols() -> Vec<&'static str> {
        [&Self::OFFENSIVE[..], &Self::DEFENSIVE].concat()
    }
}

impl Rule for VaaAggressive {
    fn weights(&self, view: &View) -> Weights {
        let offensive = rank(view, &Self::OFFENSIVE, w13612);
        let all_good = offensive.iter().all(|(_, m)| *m > 0.0);
        // The best defensive asset is held even if its own momentum is negative.
        let pick = if all_good { offensive[0].0 } else { rank(view, &Self::DEFENSIVE, w13612)[0].0 };
        Ok(vec![(pick, 1.0)])
    }
}

/// https://engineeredportfolio.com/2018/05/02/accelerating-dual-momentum-investing/
/// with the article's optional TLT-or-TIP choice instead of always TLT.
pub struct AcceleratingDual;

impl AcceleratingDual {
    const STOCKS: [&str; 2] = ["SPY", "SCZ"];
    const BONDS: [&str; 2] = ["TLT", "TIP"];

    pub fn symbols() -> Vec<&'static str> {
        [Self::STOCKS, Self::BONDS].concat()
    }
}

impl Rule for AcceleratingDual {
    fn weights(&self, view: &View) -> Weights {
        let score = |h: &History| (ret(h, 1) + ret(h, 3) + ret(h, 6)) / 3.0;
        let (best, momentum) = rank(view, &Self::STOCKS, score)[0];
        let pick = if momentum > 0.0 { best } else { rank(view, &Self::BONDS, |h| ret(h, 1))[0].0 };
        Ok(vec![(pick, 1.0)])
    }
}

/// Choi (2023), "Balance Between Growth and Dividend: Dividend & Growth
/// Allocation (DGA)", SSRN 4633601. Written from Allocate Smartly's account of
/// the January 2024 revision, not from the paper itself:
/// https://allocatesmartly.com/chois-dividend-growth-allocation/
pub struct Dga {
    /// 10-year minus 3-month Treasury yield, percentage points (FRED T10Y3MM).
    pub yield_curve: MonthlySeries,
    pub min_dividend_yield: f64,
}

impl Dga {
    const STOCKS: [&str; 2] = ["QQQ", "SCHD"];
    const DEFENSIVE: [&str; 3] = ["BIL", "TLT", "PDBC"];
    /// SPY pays out what the index does minus its expense ratio, in percent.
    const SPY_EXPENSE: f64 = 0.0945;

    pub fn symbols() -> Vec<&'static str> {
        [&["TIP", "SPY"][..], &Self::STOCKS, &Self::DEFENSIVE].concat()
    }

    /// Inverted by more than half a point at any time 7 to 15 months ago.
    fn was_inverted(&self, view: &View) -> Result<bool, Error> {
        for lag in 7..=15 {
            let month = view.month_before(lag);
            let spread = self.yield_curve.get(&month).ok_or_else(|| {
                Error::Strategy(format!("the yield curve has no value for {}-{:02}", month.0, month.1))
            })?;
            if *spread < -0.5 {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Rule for Dga {
    fn weights(&self, view: &View) -> Weights {
        let tips_rising = over_average(view.history("TIP"), 12) > 0.0;
        let index_yield = view.history("SPY").dividend_yield + Self::SPY_EXPENSE;
        let fair_value = self.min_dividend_yield == 0.0 || index_yield >= self.min_dividend_yield;
        if tips_rising && fair_value && !self.was_inverted(view)? {
            let score = |h: &History| [1, 3, 6, 9, 12].map(|m| ret(h, m)).iter().sum::<f64>();
            return Ok(vec![(rank(view, &Self::STOCKS, score)[0].0, 1.0)]);
        }
        let (best, momentum) = rank(view, &Self::DEFENSIVE, |h| over_average(h, 6))[0];
        Ok(if momentum > 0.0 { vec![(best, 1.0)] } else { vec![] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every asset drifts by its own monthly rate; `last` overrides the latest month.
    fn view(rates: &[(&'static str, f64)], last: &[(&str, f64)]) -> View {
        let history = |s: &str, rate: f64| {
            let last = last.iter().find(|l| l.0 == s).map_or(rate, |l| l.1);
            let p = std::array::from_fn(|lag| {
                if lag == 0 { 100.0 * (1.0 + last) } else { 100.0 * (1.0 + rate).powi(1 - lag as i32) }
            });
            History { p, dividend_yield: 2.0 }
        };
        View { year_month: (2020, 3), assets: rates.iter().map(|&(s, r)| (s, history(s, r))).collect() }
    }

    #[test]
    fn formulas_by_hand() {
        let mut p = [100.0; 13];
        p[0] = 120.0;
        p[1] = 100.0;
        p[3] = 80.0;
        p[6] = 60.0;
        p[12] = 150.0;
        let h = History { p, dividend_yield: 0.0 };
        // (12 * 0.2 + 4 * 0.5 + 2 * 1.0 - 0.2) / 19
        assert!((w13612(&h) - 6.2 / 19.0).abs() < 1e-12);
        // Lags 0 to 12: 120 + 80 + 60 + 150 + nine times 100 = 1310.
        assert!((over_average(&h, 13) - (120.0 / (1310.0 / 13.0) - 1.0)).abs() < 1e-12);
        assert!((over_average(&h, 6) - (120.0 / (600.0 / 6.0) - 1.0)).abs() < 1e-12);
    }

    const BAA: [(&str, f64); 10] = [
        ("SPY", 0.01),
        ("QQQ", 0.02),
        ("VWO", 0.005),
        ("VEA", 0.004),
        ("BND", 0.003),
        ("TIP", 0.006),
        ("DBC", 0.03),
        ("BIL", 0.002),
        ("IEF", 0.001),
        ("TLT", -0.01),
    ];

    #[test]
    fn baa() {
        let mut rates = BAA.to_vec();
        rates.push(("LQD", -0.02));
        assert_eq!(BaaAggressive.weights(&view(&rates, &[])).unwrap(), [("QQQ", 1.0)]);
        // SPY is not in the offensive set, but as a canary it alone turns defensive.
        let third = 1.0 / 3.0;
        let scared = BaaAggressive.weights(&view(&rates, &[("SPY", -0.2)])).unwrap();
        assert_eq!(scared, [("DBC", third), ("TIP", third), ("BND", third)]);
        // Only DBC still beats bills, so they take the other two places.
        let falling = [("SPY", -0.2), ("TIP", -0.1), ("BND", -0.1)];
        let weights = BaaAggressive.weights(&view(&rates, &falling)).unwrap();
        assert_eq!(weights, [("DBC", third), ("BIL", third), ("BIL", third)]);
    }

    #[test]
    fn vaa() {
        let rates = [
            ("SPY", 0.01),
            ("VEA", 0.02),
            ("VWO", 0.005),
            ("BND", 0.001),
            ("LQD", -0.03),
            ("IEF", -0.01),
            ("SHY", -0.02),
        ];
        assert_eq!(VaaAggressive.weights(&view(&rates, &[])).unwrap(), [("VEA", 1.0)]);
        assert_eq!(VaaAggressive.weights(&view(&rates, &[("BND", -0.05)])).unwrap(), [("IEF", 1.0)]);
    }

    #[test]
    fn accelerating_dual_momentum() {
        let rates = [("SPY", 0.01), ("SCZ", 0.02), ("TLT", 0.005), ("TIP", 0.001)];
        let pick = |last: &[(&str, f64)]| AcceleratingDual.weights(&view(&rates, last)).unwrap()[0].0;
        assert_eq!(pick(&[]), "SCZ");
        // One loser does not matter while the other stock fund is positive.
        assert_eq!(pick(&[("SCZ", -0.5)]), "SPY");
        assert_eq!(pick(&[("SCZ", -0.5), ("SPY", -0.5)]), "TLT");
        assert_eq!(pick(&[("SCZ", -0.5), ("SPY", -0.5), ("TLT", -0.01)]), "TIP");
    }

    #[test]
    fn dga() {
        let rates = [
            ("TIP", 0.01),
            ("SPY", 0.0),
            ("QQQ", 0.01),
            ("SCHD", 0.02),
            ("BIL", 0.001),
            ("TLT", 0.005),
            ("PDBC", -0.01),
        ];
        // View is March 2020: lags 7 to 15 are August 2019 back to December 2018.
        let curve = |month: (i32, u32), spread: f64| {
            let mut c: MonthlySeries = (0..40).map(|i| ((2017 + i / 12, (i % 12) as u32 + 1), 1.0)).collect();
            c.insert(month, spread);
            c
        };
        let run = |curve: MonthlySeries, min: f64, last: &[(&str, f64)]| {
            Dga { yield_curve: curve, min_dividend_yield: min }.weights(&view(&rates, last))
        };
        let on = Ok(vec![("SCHD", 1.0)]);
        let off = Ok(vec![("TLT", 1.0)]);
        let flat = || curve((2017, 1), 1.0);
        assert_eq!(run(flat(), 1.6, &[]), on);
        assert_eq!(run(flat(), 1.6, &[("TIP", -0.2)]), off);
        assert_eq!(run(flat(), 2.2, &[]), off, "2% yield plus expenses is below 2.2%");
        assert_eq!(run(flat(), 0.0, &[]), on);
        for (month, want) in [((2018, 11), &on), ((2018, 12), &off), ((2019, 8), &off), ((2019, 9), &on)] {
            assert_eq!(&run(curve(month, -0.51), 1.6, &[]), want, "{month:?}");
        }
        assert_eq!(run(curve((2019, 1), -0.5), 1.6, &[]), on, "exactly half a point is not enough");
        let all_falling = [("TIP", -0.2), ("BIL", -0.1), ("TLT", -0.1)];
        assert_eq!(run(flat(), 1.6, &all_falling), Ok(vec![]), "cash");
        assert!(run(MonthlySeries::new(), 1.6, &[]).is_err());
    }
}
