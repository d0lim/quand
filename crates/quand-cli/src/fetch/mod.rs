//! Builds the local data set: prices from Toss, dividends and splits from Yahoo,
//! the yield curve from FRED.
//!
//! Toss's own `adjusted=true` prices are not usable here. They correct only
//! some large distributions (DBC in 2024 but not the larger PDBC one in 2022)
//! and never ordinary ones, while these strategies compare bond funds whose
//! return is mostly dividends. So unadjusted prices are fetched and splits and
//! dividends applied explicitly.

mod toss;
mod yahoo;

use anyhow::{Context, ensure};
use chrono::{Duration, NaiveDate, Utc};
use std::{fs, path::Path, process::Command};
use toss::DailyBar;
use yahoo::Events;

pub const YIELD_CURVE: &str = "T10Y3MM";

pub fn run(dir: &Path, symbols: &[String]) -> anyhow::Result<()> {
    let env = |key: &str| std::env::var(key).with_context(|| format!("{key} is not set"));
    let toss = toss::Client::login(env("TOSS_CLIENT_ID")?.trim(), env("TOSS_CLIENT_SECRET")?.trim())?;
    fs::create_dir_all(dir)?;
    // New York is at most 5 hours behind UTC; its current day may still be trading.
    let today = (Utc::now() - Duration::hours(5)).date_naive();

    for symbol in symbols {
        let mut bars = toss.daily(symbol)?;
        bars.retain(|b| b.date < today);
        ensure!(!bars.is_empty(), "{symbol}: Toss has no finished daily candles");
        let events = yahoo::events(symbol)?;
        for date in drop_spikes(&mut bars) {
            println!("{symbol}: dropped {date}, its price is off by a factor for a single day");
        }
        for (date, ratio) in apply_splits(&mut bars, &events.splits) {
            println!("{symbol}: applied {ratio}:1 split of {date}");
        }
        let dividends = place_dividends(&bars, &events);
        write(&dir.join(format!("{symbol}.csv")), &bars, &dividends)?;
        let paid = dividends.iter().filter(|d| **d > 0.0).count();
        println!("{symbol}: {} bars from {}, {paid} dividends", bars.len(), bars[0].date);
    }

    fs::write(dir.join(format!("{YIELD_CURVE}.csv")), fred(YIELD_CURVE)?)?;
    println!("{YIELD_CURVE}: saved");
    Ok(())
}

/// Runs curl because FRED leaves requests from unknown HTTP clients hanging.
fn fred(series: &str) -> anyhow::Result<Vec<u8>> {
    let url = format!("https://fred.stlouisfed.org/graph/fredgraph.csv?id={series}");
    let out = Command::new("curl").args(["-sSf", "--max-time", "30", &url]).output().context("curl")?;
    ensure!(out.status.success(), "FRED: {}", String::from_utf8_lossy(&out.stderr).trim());
    ensure!(out.stdout.starts_with(b"observation_date,"), "FRED did not return the {series} series");
    Ok(out.stdout)
}

/// A close that jumps by half or more and comes straight back is a data error.
fn drop_spikes(bars: &mut Vec<DailyBar>) -> Vec<NaiveDate> {
    let big = |ratio: f64| !(1.0 / 1.5..=1.5).contains(&ratio);
    let bad: Vec<NaiveDate> = bars
        .windows(3)
        .filter(|w| {
            big(w[1].close / w[0].close) && big(w[2].close / w[1].close) && !big(w[2].close / w[0].close)
        })
        .map(|w| w[1].date)
        .collect();
    bars.retain(|b| !bad.contains(&b.date));
    bad
}

/// Toss already adjusts for old splits but not recent ones, so a split counts
/// only if the price actually drops by about its ratio that day.
fn apply_splits(bars: &mut [DailyBar], splits: &[(NaiveDate, f64)]) -> Vec<(NaiveDate, f64)> {
    let mut applied = Vec::new();
    for &(date, ratio) in splits {
        let i = bars.partition_point(|b| b.date < date);
        if i == 0 || i == bars.len() || (bars[i].close / bars[i - 1].close * ratio - 1.0).abs() > 0.2 {
            continue;
        }
        for b in &mut bars[..i] {
            for price in [&mut b.open, &mut b.high, &mut b.low, &mut b.close] {
                *price /= ratio;
            }
            b.volume *= ratio;
        }
        applied.push((date, ratio));
    }
    applied
}

/// One amount per bar. A dividend dated on a missing day moves to the next bar.
fn place_dividends(bars: &[DailyBar], events: &Events) -> Vec<f64> {
    let mut out = vec![0.0; bars.len()];
    for &(date, amount) in &events.dividends {
        let i = bars.partition_point(|b| b.date < date);
        if date >= bars[0].date && i < bars.len() {
            out[i] += amount;
        }
    }
    out
}

fn write(path: &Path, bars: &[DailyBar], dividends: &[f64]) -> anyhow::Result<()> {
    let mut w = csv::Writer::from_path(path)?;
    w.write_record(["timestamp", "open", "high", "low", "close", "volume", "dividend"])?;
    for (b, dividend) in bars.iter().zip(dividends) {
        // Some sources round the close outside the day's range by a tick.
        let high = b.high.max(b.open).max(b.close);
        let low = b.low.min(b.open).min(b.close);
        let numbers = [b.open, high, low, b.close, b.volume, *dividend].map(|v| v.to_string());
        w.write_record(std::iter::once(b.date.to_string()).chain(numbers))?;
    }
    Ok(w.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2024, 10, d).unwrap()
    }
    fn bars(closes: &[(u32, f64)]) -> Vec<DailyBar> {
        closes
            .iter()
            .map(|&(d, c)| DailyBar { date: day(d), open: c, high: c, low: c, close: c, volume: 30.0 })
            .collect()
    }

    #[test]
    fn split_is_applied_only_when_the_price_shows_it() {
        let mut b = bars(&[(9, 84.0), (10, 84.6), (11, 28.4)]);
        assert_eq!(apply_splits(&mut b, &[(day(11), 3.0)]), [(day(11), 3.0)]);
        assert_eq!((b[0].close, b[1].close, b[2].close), (28.0, 28.2, 28.4));
        assert_eq!((b[0].volume, b[2].volume), (90.0, 30.0));
        assert!(apply_splits(&mut b, &[(day(11), 3.0)]).is_empty(), "already adjusted");
        let mut reverse = bars(&[(9, 45.0), (10, 90.1)]);
        assert_eq!(apply_splits(&mut reverse, &[(day(10), 0.5)]).len(), 1);
        assert_eq!(reverse[0].close, 90.0);
    }

    #[test]
    fn one_day_spikes_are_dropped_but_splits_are_not() {
        let mut b = bars(&[(1, 53.0), (2, 106.0), (3, 53.2), (4, 26.0), (5, 26.1)]);
        assert_eq!(drop_spikes(&mut b), [day(2)]);
        assert_eq!(b.len(), 4);
    }

    #[test]
    fn dividends_move_to_the_next_bar_and_skip_the_time_before_listing() {
        let b = bars(&[(2, 1.0), (4, 1.0)]);
        let events = Events {
            dividends: vec![(day(1), 9.0), (day(3), 0.5), (day(4), 0.25), (day(9), 9.0)],
            splits: vec![],
        };
        assert_eq!(place_dividends(&b, &events), [0.0, 0.75]);
    }
}
