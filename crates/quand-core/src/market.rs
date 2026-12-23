use crate::{Bars, Error, Price};

/// Index of an asset in a [`Market`]. Get one from [`Market::asset`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Asset(pub(crate) usize);

/// Several assets on one shared set of timestamps.
#[derive(Clone, Debug)]
pub struct Market {
    symbols: Vec<String>,
    pub(crate) assets: Vec<Bars>,
    total: Vec<Vec<f64>>,
    /// Months since year 0, per bar, on the local calendar.
    month: Vec<i32>,
    /// Last bar of each month, starting from `month[0]`; `None` for a month without bars.
    month_last: Vec<Option<usize>>,
}

impl Market {
    /// Keeps only the timestamps every asset has, so the market starts when the
    /// youngest asset does. `utc_offset` (seconds) decides which month a bar is in.
    pub fn new(assets: impl IntoIterator<Item = (String, Bars)>, utc_offset: i32) -> Result<Self, Error> {
        let (symbols, raw): (Vec<_>, Vec<_>) = assets.into_iter().unzip();
        let assets = align(raw);
        let ts = assets.first().map_or(&[][..], |b| &b.ts);
        if ts.is_empty() {
            return Err(Error::NoBars);
        }

        let month: Vec<i32> = ts.iter().map(|t| month_of(t + i64::from(utc_offset))).collect();
        let mut month_last = vec![None; (month[month.len() - 1] - month[0]) as usize + 1];
        for (i, m) in month.iter().enumerate() {
            month_last[(m - month[0]) as usize] = Some(i);
        }
        let total = assets.iter().map(total_return).collect();
        Ok(Market { symbols, assets, total, month, month_last })
    }

    pub fn len(&self) -> usize {
        self.month.len()
    }

    /// Always false: a market without bars cannot be built.
    pub fn is_empty(&self) -> bool {
        self.month.is_empty()
    }

    pub fn asset(&self, symbol: &str) -> Result<Asset, Error> {
        let i = self.symbols.iter().position(|s| s == symbol);
        i.map(Asset).ok_or_else(|| Error::UnknownAsset(symbol.into()))
    }

    pub fn symbol(&self, asset: Asset) -> &str {
        &self.symbols[asset.0]
    }

    pub fn symbols(&self) -> impl Iterator<Item = &str> {
        self.symbols.iter().map(String::as_str)
    }

    /// The asset's bars on the shared timestamps.
    pub fn bars(&self, asset: Asset) -> &Bars {
        &self.assets[asset.0]
    }

    pub fn timestamps(&self) -> &[i64] {
        &self.assets[0].ts
    }

    /// Timestamp of the first month-end that has `months` earlier month-ends.
    pub fn warmed_up_after(&self, months: usize) -> Option<i64> {
        let last = *self.month_last.get(months)?;
        last.map(|i| self.timestamps()[i])
    }

    pub(crate) fn column(&self, asset: Asset, price: Price) -> &[f64] {
        let bars = &self.assets[asset.0];
        match price {
            Price::Open => &bars.open,
            Price::High => &bars.high,
            Price::Low => &bars.low,
            Price::Close => &bars.close,
            Price::Volume => &bars.volume,
            Price::TotalReturn => &self.total[asset.0],
        }
    }

    /// (year, month 1 to 12) of bar `i`.
    pub(crate) fn year_month(&self, i: usize) -> (i32, u32) {
        (self.month[i].div_euclid(12), self.month[i].rem_euclid(12) as u32 + 1)
    }

    /// Whether the next bar is in another month. Looking at the next bar's date
    /// (never its price) stands in for the trading calendar, which is public in
    /// advance. The final bar has no successor and does not count.
    pub(crate) fn is_month_end(&self, i: usize) -> bool {
        self.month.get(i + 1).is_some_and(|next| *next != self.month[i])
    }

    /// Bar `i` itself for `lag` 0, else the last bar `lag` months earlier.
    pub(crate) fn month_end_before(&self, i: usize, lag: usize) -> Option<usize> {
        if lag == 0 {
            return Some(i);
        }
        let k = (self.month[i] - self.month[0]) as usize;
        self.month_last[k.checked_sub(lag)?]
    }
}

fn align(raw: Vec<Bars>) -> Vec<Bars> {
    let Some((first, rest)) = raw.split_first() else { return raw };
    if rest.iter().all(|b| b.ts == first.ts) {
        return raw;
    }
    let shared: Vec<i64> =
        first.ts.iter().copied().filter(|t| rest.iter().all(|b| b.ts.binary_search(t).is_ok())).collect();
    let keep = |bars: &Bars| {
        let mut out = Bars::default();
        let mut next = shared.iter().peekable();
        let mut owed = 0.0; // dividends from bars that are dropped
        for i in 0..bars.len() {
            let mut bar = bars.get(i).expect("i is in range");
            owed += bar.dividend;
            if next.next_if_eq(&&bar.ts).is_some() {
                // The first kept bar has no holders yet.
                bar.dividend = if out.is_empty() { 0.0 } else { owed };
                owed = 0.0;
                out.push(bar);
            }
        }
        out
    };
    raw.iter().map(keep).collect()
}

fn total_return(bars: &Bars) -> Vec<f64> {
    let mut out = Vec::with_capacity(bars.len());
    for i in 0..bars.len() {
        out.push(match i {
            0 => bars.close[0],
            _ => out[i - 1] * (bars.close[i] + bars.dividend[i]) / bars.close[i - 1],
        });
    }
    out
}

/// Months since year 0 in the proleptic Gregorian calendar.
/// Algorithm: https://howardhinnant.github.io/date_algorithms.html#civil_from_days
fn month_of(seconds: i64) -> i32 {
    let z = seconds.div_euclid(86_400) + 719_468;
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    ((z.div_euclid(146_097) * 400 + year_of_era) * 12 + from_march + 2) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bar;

    fn bar(day: i64, close: f64, dividend: f64) -> Bar {
        Bar { ts: day * 86_400, open: close, high: close, low: close, close, volume: 1.0, dividend }
    }

    #[test]
    fn months_from_seconds() {
        let ym = |s: i64| (month_of(s) / 12, month_of(s) % 12 + 1);
        assert_eq!(ym(0), (1970, 1));
        assert_eq!(ym(-1), (1969, 12));
        assert_eq!(ym(951_782_400), (2000, 2)); // 2000-02-29
        assert_eq!(ym(951_868_800), (2000, 3));
        assert_eq!(ym(1_798_761_599), (2026, 12)); // 2026-12-31T23:59:59Z
        assert_eq!(ym(1_798_761_600), (2027, 1));
    }

    #[test]
    fn offset_moves_a_bar_to_its_local_month() {
        // Midnight on 1 February in Seoul is still January in UTC.
        let feb = Bar { ts: 31 * 86_400 - 9 * 3600, ..bar(0, 1.0, 0.0) };
        let m =
            |offset| Market::new([("A".into(), Bars::new([feb]).unwrap())], offset).unwrap().year_month(0);
        assert_eq!((m(0), m(9 * 3600)), ((1970, 1), (1970, 2)));
    }

    #[test]
    fn assets_are_cut_to_shared_bars_without_losing_dividends() {
        let a = Bars::new([bar(1, 10., 0.), bar(2, 10., 0.), bar(3, 10., 0.5), bar(4, 10., 0.25)]).unwrap();
        let b = Bars::new([bar(2, 5., 9.), bar(4, 5., 0.)]).unwrap();
        let m = Market::new([("A".into(), a), ("B".into(), b)], 0).unwrap();
        assert_eq!(m.timestamps(), [2 * 86_400, 4 * 86_400]);
        assert_eq!(m.assets[0].dividend, [0., 0.75]);
        assert_eq!(m.column(Asset(0), Price::TotalReturn), [10., 10.75]);
        assert_eq!(m.assets[1].dividend, [0., 0.]);
    }

    #[test]
    fn month_ends() {
        // 30 Jan, 31 Jan, 2 Feb, 1 Apr 1970: March is missing.
        let m = Market::new([("A".into(), Bars::new([29, 30, 32, 90].map(|d| bar(d, 1., 0.))).unwrap())], 0)
            .unwrap();
        assert_eq!([0, 1, 2, 3].map(|i| m.is_month_end(i)), [false, true, true, false]);
        assert_eq!([0, 1, 2, 3].map(|lag| m.month_end_before(3, lag)), [Some(3), None, Some(2), Some(1)]);
        assert_eq!(m.month_end_before(3, 4), None);
        assert_eq!(m.month_end_before(0, 0), Some(0));
    }
}
