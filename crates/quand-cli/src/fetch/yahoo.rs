//! Dividend and split history from Yahoo Finance's chart endpoint. It is
//! unofficial and may change or refuse service; nothing else depends on it.

use anyhow::{Context, anyhow};
use chrono::{DateTime, NaiveDate};
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

pub struct Events {
    /// Ex-date and cash per share, in today's (split-adjusted) shares.
    pub dividends: Vec<(NaiveDate, f64)>,
    /// Date and new shares per old share.
    pub splits: Vec<(NaiveDate, f64)>,
}

#[derive(Deserialize)]
struct Response {
    chart: Chart,
}
#[derive(Deserialize)]
struct Chart {
    result: Option<Vec<ChartResult>>,
}
#[derive(Deserialize)]
struct ChartResult {
    #[serde(default)]
    events: RawEvents,
}
#[derive(Default, Deserialize)]
struct RawEvents {
    #[serde(default)]
    dividends: HashMap<String, Dividend>,
    #[serde(default)]
    splits: HashMap<String, Split>,
}
#[derive(Deserialize)]
struct Dividend {
    date: i64,
    amount: f64,
}
#[derive(Deserialize)]
struct Split {
    date: i64,
    numerator: f64,
    denominator: f64,
}

pub fn events(symbol: &str) -> anyhow::Result<Events> {
    let url = format!("https://query1.finance.yahoo.com/v8/finance/chart/{symbol}");
    let response: Response = ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("User-Agent", "Mozilla/5.0")
        .query("period1", "0")
        .query("period2", "9999999999")
        .query("interval", "1d")
        .query("events", "div,split")
        .call()
        .and_then(|mut r| r.body_mut().read_json())
        .with_context(|| format!("{symbol}: Yahoo dividends"))?;
    let result = response.chart.result.and_then(|r| r.into_iter().next());
    parse(result.ok_or_else(|| anyhow!("{symbol}: Yahoo knows no such symbol"))?.events)
}

fn parse(raw: RawEvents) -> anyhow::Result<Events> {
    // Stamped with the opening bell, which falls on the same date in UTC.
    let date = |s: i64| DateTime::from_timestamp(s, 0).map(|t| t.date_naive()).context("bad date from Yahoo");
    let mut dividends = raw
        .dividends
        .into_values()
        .map(|d| Ok((date(d.date)?, d.amount)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut splits = raw
        .splits
        .into_values()
        .map(|s| Ok((date(s.date)?, s.numerator / s.denominator)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    dividends.sort_by_key(|d| d.0);
    splits.sort_by_key(|s| s.0);
    Ok(Events { dividends, splits })
}
