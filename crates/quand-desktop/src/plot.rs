//! Chart arithmetic: which bars are visible, how they are thinned to fit the
//! pixels, and where ticks go. No drawing and no GUI types.

use chrono::{Datelike, NaiveDate};
use quand_core::Bar;
use std::ops::Range;

/// The visible stretch of bars. Bar `i` covers `i..i + 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub start: f64,
    pub end: f64,
    len: f64,
}

const MIN_BARS: f64 = 15.0;

impl Viewport {
    pub fn all(len: usize) -> Self {
        Viewport { start: 0.0, end: len as f64, len: len as f64 }
    }

    /// From bar `first` to the last one.
    pub fn since(len: usize, first: usize) -> Self {
        let mut v = Self::all(len);
        v.start = (first as f64).min(v.len - MIN_BARS).max(0.0);
        v
    }

    pub fn is_all(&self) -> bool {
        self.start == 0.0 && self.end == self.len
    }

    pub fn span(&self) -> f64 {
        self.end - self.start
    }

    /// Scales the span by `factor`, keeping the bar at `anchor` (0 to 1 across) in place.
    pub fn zoom(&mut self, factor: f64, anchor: f64) {
        let span = (self.span() * factor).clamp(MIN_BARS.min(self.len), self.len);
        self.start += (self.span() - span) * anchor;
        self.end = self.start + span;
        self.pan(0.0);
    }

    /// Moves by `bars`, stopping at either end of the data.
    pub fn pan(&mut self, bars: f64) {
        let span = self.span();
        self.start = (self.start + bars).clamp(0.0, self.len - span);
        self.end = self.start + span;
    }

    /// Every bar at least partly visible.
    pub fn bars(&self) -> Range<usize> {
        self.start.floor() as usize..(self.end.ceil() as usize).min(self.len as usize)
    }

    /// The bar at `fraction` (0 to 1) across, if there is one.
    pub fn bar_at(&self, fraction: f64) -> Option<usize> {
        let i = self.start + self.span() * fraction;
        ((0.0..1.0).contains(&fraction) && i < self.len).then_some(i as usize)
    }

    /// Fraction across of the middle of bar `i`.
    pub fn x(&self, i: f64) -> f64 {
        (i + 0.5 - self.start) / self.span()
    }
}

/// Maps values to a height, 0 at the top and 1 at the bottom.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    lo: f64,
    hi: f64,
    log: bool,
}

impl Scale {
    /// Leaves `margin` (a fraction of the range) free at both ends. A
    /// logarithmic scale needs positive values and falls back to linear.
    pub fn new((lo, hi): (f64, f64), log: bool, margin: f64) -> Self {
        let log = log && lo > 0.0;
        let (a, b) = if log { (lo.ln(), hi.ln()) } else { (lo, hi) };
        let room = if b > a { (b - a) * margin } else { 0.5 };
        Scale { lo: a - room, hi: b + room, log }
    }

    pub fn y(&self, value: f64) -> f64 {
        let v = if self.log { value.ln() } else { value };
        (self.hi - v) / (self.hi - self.lo)
    }

    pub fn value(&self, y: f64) -> f64 {
        let v = self.hi - y * (self.hi - self.lo);
        if self.log { v.exp() } else { v }
    }

    pub fn ticks(&self, count: usize) -> Vec<f64> {
        match self.log {
            true => log_ticks(self.value(1.0), self.value(0.0), count),
            false => ticks(self.lo, self.hi, count),
        }
    }
}

/// Smallest and largest finite value.
pub fn extent(values: impl IntoIterator<Item = f64>) -> Option<(f64, f64)> {
    values.into_iter().filter(|v| v.is_finite()).fold(None, |range, v| match range {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// Points of a line over `bars`, at most about two per column: a column keeps
/// its lowest and highest value, so no spike disappears. NaN is skipped.
pub fn thin(values: &[f64], bars: Range<usize>, columns: usize) -> Vec<(usize, f64)> {
    let per_column = bars.len().div_ceil(columns.max(1));
    let present = |r: Range<usize>| r.map(|i| (i, values[i])).filter(|p| p.1.is_finite());
    if per_column <= 2 {
        return present(bars).collect();
    }
    let mut out = Vec::with_capacity(columns * 2 + 2);
    for from in bars.clone().step_by(per_column) {
        let column = from..(from + per_column).min(bars.end);
        let low = present(column.clone()).min_by(|a, b| a.1.total_cmp(&b.1));
        let high = present(column).max_by(|a, b| a.1.total_cmp(&b.1));
        if let (Some(a), Some(b)) = (low, high) {
            out.push(if a.0 < b.0 { a } else { b });
            if a.0 != b.0 {
                out.push(if a.0 < b.0 { b } else { a });
            }
        }
    }
    // The line must reach the newest bar whatever its column kept.
    if let Some(last) = present(bars).next_back()
        && out.last().is_some_and(|p| p.0 < last.0)
    {
        out.push(last);
    }
    out
}

/// Bars merged into one candle.
#[derive(Clone, Debug, PartialEq)]
pub struct Candle {
    pub bars: Range<usize>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

/// How many bars to merge so that at most `max` candles are drawn: roughly a
/// day, week, month, quarter or year of trading days.
pub fn candle_size(bars: usize, max: usize) -> usize {
    [1, 5, 21, 63].into_iter().find(|n| bars.div_ceil(*n) <= max).unwrap_or(252)
}

/// Groups start at multiples of `size`, so panning does not reshuffle them.
pub fn candles(bars: Range<usize>, size: usize, len: usize, bar: impl Fn(usize) -> Bar) -> Vec<Candle> {
    let first = bars.start / size * size;
    (first..bars.end)
        .step_by(size)
        .map(|from| {
            let group = from..(from + size).min(len);
            let head = bar(from);
            let mut c = Candle {
                bars: group.clone(),
                open: head.open,
                high: head.high,
                low: head.low,
                close: head.close,
                volume: 0.0,
            };
            for b in group.map(&bar) {
                c.high = c.high.max(b.high);
                c.low = c.low.min(b.low);
                c.close = b.close;
                c.volume += b.volume;
            }
            c
        })
        .collect()
}

/// About `count` round values within `lo..=hi`.
pub fn ticks(lo: f64, hi: f64, count: usize) -> Vec<f64> {
    if hi <= lo || !(hi - lo).is_finite() {
        return Vec::new();
    }
    let raw = (hi - lo) / count.max(1) as f64;
    let power = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].map(|m| m * power).into_iter().find(|s| *s >= raw * 0.999);
    let step = step.unwrap_or(10.0 * power);
    let from = (lo / step).ceil() as i64;
    let to = (hi / step).floor() as i64;
    (from..=to).map(|i| i as f64 * step).collect()
}

/// Round multiples for a logarithmic axis, falling back to [`ticks`] when the
/// range is too narrow to hold three of them.
pub fn log_ticks(lo: f64, hi: f64, count: usize) -> Vec<f64> {
    let decades = lo.log10().floor() as i32..=hi.log10().ceil() as i32;
    let multiples = |set: &[f64]| -> Vec<f64> {
        let all = decades.clone().flat_map(|d| set.iter().map(move |m| m * 10f64.powi(d)));
        all.filter(|v| (lo..=hi).contains(v)).collect()
    };
    let sets: [&[f64]; 3] = [&[1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.0], &[1.0, 2.0, 5.0], &[1.0]];
    let fitting = sets.map(multiples).into_iter().find(|t| t.len() <= count.max(3));
    match fitting {
        Some(t) if t.len() >= 3 => t,
        _ => ticks(lo, hi, count),
    }
}

/// First bars of months or years, `max` at most, with their labels.
pub fn date_ticks(dates: &[NaiveDate], bars: Range<usize>, max: usize) -> Vec<(usize, String)> {
    let month = |i: usize| dates[i].year() * 12 + dates[i].month0() as i32;
    let starts: Vec<usize> =
        bars.clone().filter(|&i| i > 0 && i > bars.start && month(i) != month(i - 1)).collect();
    let every = |n: i32| starts.iter().copied().filter(|&i| month(i) % n == 0).collect::<Vec<_>>();
    let picked = [1, 3, 6, 12, 24, 60, 120].map(every).into_iter().find(|t| t.len() <= max.max(1));
    if picked.as_ref().is_none_or(|t| t.len() < 2) && bars.len() > 1 {
        // Too close in for months: evenly spaced days.
        let step = bars.len().div_ceil(max.max(1));
        let days = bars.step_by(step).skip(1);
        return days.map(|i| (i, format!("{}.{}", dates[i].month(), dates[i].day()))).collect();
    }
    let label = |i: usize| match dates[i].month() {
        1 => dates[i].year().to_string(),
        m => format!("{m}월"),
    };
    picked.unwrap_or_default().into_iter().map(|i| (i, label(i))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_anchor_and_stays_inside() {
        let mut v = Viewport::all(1000);
        v.zoom(0.5, 0.25);
        assert_eq!((v.start, v.end), (125.0, 625.0));
        assert_eq!(v.bar_at(0.25), Some(250));
        v.zoom(0.0001, 0.5);
        assert_eq!(v.span(), MIN_BARS);
        v.zoom(1e9, 0.5);
        assert!(v.is_all());
        v.zoom(0.5, 0.0);
        v.pan(-10.0);
        assert_eq!(v.start, 0.0);
        v.pan(1e9);
        assert_eq!((v.start, v.end), (500.0, 1000.0));
    }

    #[test]
    fn a_viewport_wider_than_the_data_is_the_data() {
        let mut v = Viewport::all(5);
        v.zoom(0.1, 0.5);
        assert!(v.is_all());
        assert_eq!(Viewport::since(5, 3).bars(), 0..5);
        assert_eq!(v.bar_at(1.0), None);
    }

    #[test]
    fn scales_go_both_ways() {
        for log in [false, true] {
            let s = Scale::new((0.5, 4.0), log, 0.05);
            assert!((s.value(s.y(2.0)) - 2.0).abs() < 1e-12);
            assert!(s.y(4.0) > 0.0 && s.y(0.5) < 1.0 && s.y(4.0) < s.y(0.5));
        }
        assert!((Scale::new((1.0, 1.0), true, 0.05).y(1.0) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn thinning_keeps_spikes_and_the_last_bar() {
        let mut values = vec![1.0; 1000];
        values[333] = 9.0;
        values[777] = -9.0;
        values[0] = f64::NAN;
        values[999] = 2.0;
        let out = thin(&values, 0..1000, 50);
        assert!(out.len() <= 102, "{}", out.len());
        assert!(out.contains(&(333, 9.0)) && out.contains(&(777, -9.0)));
        assert_eq!(out.last(), Some(&(999, 2.0)));
        assert!(out.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(thin(&values, 330..335, 50).len(), 5);
    }

    #[test]
    fn candles_merge_whole_groups() {
        let bar = |i: usize| {
            let p = i as f64 + 1.0;
            Bar {
                ts: i as i64,
                open: p,
                high: p + 0.5,
                low: p - 0.5,
                close: p + 0.2,
                volume: 1.0,
                dividend: 0.0,
            }
        };
        let c = candles(7..12, 5, 12, bar);
        assert_eq!(c.iter().map(|c| c.bars.clone()).collect::<Vec<_>>(), [5..10, 10..12]);
        assert_eq!((c[0].open, c[0].high, c[0].low, c[0].close, c[0].volume), (6.0, 10.5, 5.5, 10.2, 5.0));
        assert_eq!((candle_size(300, 300), candle_size(301, 300), candle_size(1501, 300)), (1, 5, 21));
    }

    #[test]
    fn round_ticks() {
        assert_eq!(ticks(0.0, 100.0, 5), [0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
        assert_eq!(ticks(-0.31, 0.0, 3), [-0.2, 0.0]);
        assert!(ticks(1.0, 1.0, 3).is_empty());
        assert_eq!(log_ticks(0.8, 4.5, 6), [1.0, 1.5, 2.0, 3.0, 4.0]);
        assert!(log_ticks(1.02, 1.08, 4).len() >= 3);
    }

    #[test]
    fn date_ticks_never_exceed_the_limit() {
        let first = NaiveDate::from_ymd_opt(2015, 11, 30).unwrap();
        let dates: Vec<_> = first.iter_days().take(4000).collect();
        let years = date_ticks(&dates, 0..4000, 12);
        assert_eq!((years.len(), years[0].1.as_str()), (11, "2016"));
        let months = date_ticks(&dates, 0..200, 12);
        assert_eq!(
            months.iter().map(|m| m.1.as_str()).collect::<Vec<_>>(),
            ["12월", "2016", "2월", "3월", "4월", "5월", "6월"]
        );
        let days = date_ticks(&dates, 3..18, 5);
        assert!((2..=5).contains(&days.len()), "{days:?}");
        for width in [15, 40, 90, 700, 3000] {
            assert!(date_ticks(&dates, 0..width, 7).len() <= 7, "{width}");
        }
    }
}
