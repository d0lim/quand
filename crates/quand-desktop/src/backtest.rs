//! Loads the data files once and turns engine reports into what the views draw.
//! Knows nothing about the GUI.

use crate::catalog::StrategyId;
use anyhow::Context;
use chrono::{DateTime, NaiveDate};
use clap::ValueEnum;
use quand_cli::data;
use quand_cli::strategies::{Allocation, AllocationArgs, BuyAndHold, all_symbols, sma_cross};
use quand_core::{Asset, Config, Costs, Market, Report, Strategy};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The same defaults as the command line, so both print the same numbers.
const CASH: f64 = 10_000_000.0;
/// What the synthetic data file is called in the app.
const SAMPLE: &str = "가짜 종목";
const DGA_MIN_YIELD: f64 = 1.6;
const SMA: sma_cross::Args = sma_cross::Args { fast: 10, slow: 30 };

struct Dataset {
    market: Arc<Market>,
    dates: Arc<Vec<NaiveDate>>,
    /// First bar to trade; earlier ones are history for the momentum rules.
    start: Option<i64>,
}

impl Dataset {
    fn new(market: Market, utc_offset: i32, start: Option<i64>) -> Self {
        let date = |ts: &i64| {
            let local = DateTime::from_timestamp(ts + i64::from(utc_offset), 0);
            local.expect("came from a parsed timestamp").date_naive()
        };
        let dates = market.timestamps().iter().map(date).collect();
        Dataset { market: Arc::new(market), dates: Arc::new(dates), start }
    }
}

/// Everything read from disk. A missing file fails only the strategies that need it.
pub struct Datasets {
    etf_dir: PathBuf,
    etf: Result<Dataset, String>,
    sample: Result<Dataset, String>,
}

pub type Results = HashMap<StrategyId, Result<Arc<Run>, String>>;

impl Datasets {
    /// `dir` is laid out like the repository's `data/`.
    pub fn load(dir: &Path) -> Self {
        let etf_dir = dir.join("us");
        let etf = || -> anyhow::Result<Dataset> {
            // One market for all of them, so that they are compared over the same days.
            let market = data::read_market(&etf_dir, &all_symbols(Allocation::value_variants()))?;
            let start = market.warmed_up_after(12).context("less than 12 months of shared history")?;
            Ok(Dataset::new(market, 0, Some(start)))
        };
        let sample = || -> anyhow::Result<Dataset> {
            let data = data::read_file(&dir.join("synthetic-daily.csv"))?;
            let offset = data.offset.local_minus_utc();
            Ok(Dataset::new(Market::new([(SAMPLE.into(), data.bars)], offset)?, offset, None))
        };
        let text = |e: anyhow::Error| format!("{e:#}");
        Datasets { etf: etf().map_err(text), sample: sample().map_err(text), etf_dir }
    }

    pub fn etf_error(&self) -> Option<&str> {
        self.etf.as_ref().err().map(String::as_str)
    }

    pub fn run_all(&self, costs: Costs) -> Results {
        let benchmark = self.run(Allocation::Spy.into(), costs, None).ok();
        StrategyId::ALL
            .iter()
            .map(|id| {
                let result = match id {
                    StrategyId::Etf(_) => self.run(*id, costs, benchmark.clone()),
                    StrategyId::SmaCross => self.run(*id, costs, None),
                };
                (*id, result.map(Arc::new))
            })
            .collect()
    }

    fn run(&self, id: StrategyId, costs: Costs, benchmark: Option<Run>) -> Result<Run, String> {
        let text = |e: anyhow::Error| format!("{e:#}");
        let (set, mut strategy): (&Dataset, Box<dyn Strategy>) = match id {
            StrategyId::Etf(a) => {
                let set = self.etf.as_ref().map_err(String::clone)?;
                let options = AllocationArgs { min_dividend_yield: DGA_MIN_YIELD };
                (set, a.build(&self.etf_dir, &options).map_err(text)?)
            }
            StrategyId::SmaCross => {
                let set = self.sample.as_ref().map_err(String::clone)?;
                (set, Box::new(sma_cross::SmaCross::new(SMA).map_err(text)?))
            }
        };
        let config = Config { cash: CASH, costs, lot: 1.0, start: set.start };
        let run = |s: &mut dyn Strategy| quand_core::run(&set.market, s, config).map_err(|e| e.to_string());
        let mut out = Run::new(set, run(&mut *strategy)?);
        match id {
            StrategyId::Etf(Allocation::Spy) => {}
            StrategyId::Etf(_) => {
                out.benchmark = benchmark.map(|b| Benchmark::new("SPY", b.report));
            }
            StrategyId::SmaCross => {
                let report = run(&mut BuyAndHold::default())?;
                out.benchmark = Some(Benchmark::new("매수 후 보유", report));
                let asset = set.market.asset(SAMPLE).expect("the only asset");
                let closes: Vec<f64> = (0..out.len()).map(|i| out.bar(asset, i).close).collect();
                out.overlays =
                    [SMA.fast, SMA.slow].map(|n| (format!("{n}일 평균"), quand_core::sma(&closes, n))).into();
            }
        }
        Ok(out)
    }
}

#[derive(Clone)]
pub struct Benchmark {
    pub name: &'static str,
    pub report: Report,
    pub growth: Vec<f64>,
    pub drawdown: Vec<f64>,
}

impl Benchmark {
    fn new(name: &'static str, report: Report) -> Self {
        Benchmark { name, growth: growth(&report), drawdown: drawdown(&report), report }
    }
}

/// A stretch of bars over which the portfolio hardly changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub bars: Range<usize>,
    /// Shares of equity in market order; what is missing from 1 is cash.
    pub weights: Vec<(Asset, f32)>,
    /// Different assets are held right after it.
    pub switches: bool,
}

/// One finished backtest. Every series is indexed by bar, starting at the
/// first bar that could trade.
#[derive(Clone)]
pub struct Run {
    market: Arc<Market>,
    all_dates: Arc<Vec<NaiveDate>>,
    first: usize,
    pub report: Report,
    /// Equity as a multiple of the money put in.
    pub growth: Vec<f64>,
    /// Loss from the highest equity so far, zero or negative.
    pub drawdown: Vec<f64>,
    /// Share of equity per asset that was ever held, in market order.
    holdings: Vec<(Asset, Vec<f32>)>,
    pub blocks: Vec<Block>,
    pub benchmark: Option<Benchmark>,
    /// Lines the strategy decides on, drawn over the price.
    pub overlays: Vec<(String, Vec<f64>)>,
}

impl Run {
    fn new(set: &Dataset, report: Report) -> Self {
        let market = set.market.clone();
        let first = market.len() - report.equity.len();
        let mut fills = report.fills.iter().peekable();
        let mut held: Vec<(Asset, f64, Vec<f32>)> = Vec::new();
        for (i, &(ts, equity)) in report.equity.iter().enumerate() {
            while let Some(fill) = fills.next_if(|f| f.ts == ts) {
                match held.iter_mut().find(|h| h.0 == fill.asset) {
                    Some(h) => h.1 += fill.qty,
                    None => held.push((fill.asset, fill.qty, vec![0.0; i])),
                }
            }
            for (asset, qty, weights) in &mut held {
                let close = market.bars(*asset).get(first + i).expect("equity has a bar").close;
                weights.push((*qty * close / equity) as f32);
            }
        }
        held.sort_by_key(|h| market.symbols().position(|s| s == market.symbol(h.0)));
        let holdings: Vec<_> = held.into_iter().map(|(a, _, w)| (a, w)).collect();
        Run {
            all_dates: set.dates.clone(),
            first,
            growth: growth(&report),
            drawdown: drawdown(&report),
            blocks: blocks(&holdings, report.equity.len()),
            holdings,
            report,
            market,
            benchmark: None,
            overlays: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.report.equity.len()
    }

    pub fn dates(&self) -> &[NaiveDate] {
        &self.all_dates[self.first..]
    }

    /// What is held at the close of bar `i`, largest first.
    pub fn held(&self, i: usize) -> Vec<(Asset, f32)> {
        let mut out: Vec<_> = self.holdings.iter().map(|(a, w)| (*a, w[i])).filter(|h| h.1 > 0.0).collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out
    }

    /// Every asset that was ever held.
    pub fn assets(&self) -> impl Iterator<Item = Asset> + '_ {
        self.holdings.iter().map(|h| h.0)
    }

    pub fn symbol(&self, asset: Asset) -> &str {
        self.market.symbol(asset)
    }

    pub fn bar(&self, asset: Asset, i: usize) -> quand_core::Bar {
        self.market.bars(asset).get(self.first + i).expect("i is in range")
    }

    /// Bar index of a fill's timestamp.
    pub fn index_of(&self, ts: i64) -> usize {
        self.report.equity.partition_point(|e| e.0 < ts)
    }
}

fn growth(report: &Report) -> Vec<f64> {
    report.equity.iter().map(|e| e.1 / report.initial_cash).collect()
}

fn drawdown(report: &Report) -> Vec<f64> {
    let mut peak = report.initial_cash;
    let below_peak = |&(_, e): &(i64, f64)| {
        peak = peak.max(e);
        e / peak - 1.0
    };
    report.equity.iter().map(below_peak).collect()
}

/// Splits where an asset comes or goes, or where weights have drifted enough
/// to be seen.
fn blocks(holdings: &[(Asset, Vec<f32>)], len: usize) -> Vec<Block> {
    const DRIFT: f32 = 0.02;
    let same_assets = |i: usize, j: usize| holdings.iter().all(|(_, w)| (w[i] > 0.0) == (w[j] > 0.0));
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=len {
        let switches = i < len && !same_assets(from, i);
        if i < len && !switches && holdings.iter().all(|(_, w)| (w[i] - w[from]).abs() <= DRIFT) {
            continue;
        }
        let weights = holdings.iter().map(|(a, w)| (*a, w[from])).filter(|h| h.1 > 0.0).collect();
        out.push(Block { bars: from..i, weights, switches });
        from = i;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    #[test]
    fn series_agree_with_the_report() {
        let sets = Datasets::load(&repo_data());
        let results = sets.run_all(Costs::default());
        assert_eq!(results.len(), StrategyId::ALL.len());
        let run = results[&StrategyId::SmaCross].as_ref().unwrap();
        assert_eq!(run.len(), 500);
        assert_eq!(run.dates()[0].to_string(), "2024-01-02", "dates are local, not UTC");
        assert_eq!(run.overlays.len(), 2);
        assert!((run.growth[499] - 1.0 - run.report.total_return()).abs() < 1e-12);
        let worst = run.drawdown.iter().fold(0.0, |a: f64, b| a.min(*b));
        assert!((worst + run.report.max_drawdown()).abs() < 1e-12);
    }

    #[test]
    fn blocks_cover_every_bar_and_match_the_trades() {
        let sets = Datasets::load(&repo_data());
        let results = sets.run_all(Costs::default());
        let run = results[&StrategyId::SmaCross].as_ref().unwrap();
        assert!(run.blocks.windows(2).all(|w| w[0].bars.end == w[1].bars.start));
        assert_eq!((run.blocks[0].bars.start, run.blocks.last().unwrap().bars.end), (0, run.len()));
        for t in &run.report.trades {
            let entry = run.index_of(t.entry_ts);
            assert_eq!(run.held(entry)[0].0, t.asset);
            assert!(entry == 0 || run.held(entry - 1).is_empty());
        }
    }

    #[test]
    fn missing_etf_data_leaves_the_sample_working() {
        let dir = std::env::temp_dir().join(format!("quand-desktop-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(repo_data().join("synthetic-daily.csv"), dir.join("synthetic-daily.csv")).unwrap();
        let sets = Datasets::load(&dir);
        let results = sets.run_all(Costs::default());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(sets.etf_error().unwrap().contains(".csv"));
        assert!(results[&Allocation::Spy.into()].is_err());
        assert!(results[&StrategyId::SmaCross].is_ok());
    }
}
