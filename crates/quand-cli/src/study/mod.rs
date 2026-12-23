//! Runs one strategy with many parameter values and helps to tell a good
//! variant from a lucky one: results are split by period, the choice itself is
//! tested walk-forward, and the most recent years stay unseen until asked for.

mod log;
mod print;

use crate::CASH;
use crate::compare::{self, Comparison, Library};
use crate::strategies::{Allocation, Params};
use anyhow::{Context, bail, ensure};
use chrono::NaiveDate;
use clap::ValueEnum;
pub use log::Entry;
use log::Log;
use quand_core::{Config, Costs, Report};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Enough for a table of parameters, too few to search blindly.
const MOST_VARIANTS: usize = 2_000;

/// The contents of `study.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Study {
    #[serde(deserialize_with = "allocation")]
    strategy: Allocation,
    #[serde(default = "spy", deserialize_with = "allocation")]
    benchmark: Allocation,
    /// By default as early as the data allows.
    #[serde(default, deserialize_with = "some_date")]
    start: Option<NaiveDate>,
    /// Results from this day on stay hidden.
    #[serde(deserialize_with = "date")]
    holdout: NaiveDate,
    /// Equal parts that the years before `holdout` are split into.
    #[serde(default = "four")]
    folds: usize,
    #[serde(default)]
    rank_by: RankBy,
    #[serde(default)]
    costs: CostRates,
    /// Values to try for each parameter, in every combination.
    params: BTreeMap<String, Vec<Value>>,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum RankBy {
    /// Mean return over volatility.
    #[default]
    Sharpe,
    Cagr,
    /// CAGR over the largest drawdown.
    Calmar,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CostRates {
    pub fee: f64,
    pub sell_tax: f64,
    pub slippage: f64,
    pub dividend_tax: f64,
}

impl From<CostRates> for Costs {
    fn from(c: CostRates) -> Self {
        Costs { fee: c.fee, sell_tax: c.sell_tax, slippage: c.slippage, dividend_tax: c.dividend_tax }
    }
}

fn spy() -> Allocation {
    Allocation::Spy
}

fn four() -> usize {
    4
}

fn allocation<'de, D: Deserializer<'de>>(d: D) -> Result<Allocation, D::Error> {
    let name = String::deserialize(d)?;
    Allocation::from_str(&name, false).map_err(|_| {
        let names: Vec<_> = Allocation::value_variants().iter().map(|a| a.name()).collect();
        serde::de::Error::custom(format!("no strategy `{name}`; there are {}", names.join(", ")))
    })
}

fn date<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDate, D::Error> {
    let text = toml::value::Datetime::deserialize(d)?.to_string();
    text.parse().map_err(|_| serde::de::Error::custom(format!("`{text}` is not a date like 2023-01-01")))
}

fn some_date<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NaiveDate>, D::Error> {
    date(d).map(Some)
}

impl Study {
    fn read(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("cannot open {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("cannot read {}", path.display()))
    }

    /// Every combination of the listed values, with all parameters spelled out.
    fn variants(&self) -> anyhow::Result<Vec<Params>> {
        let count = self.params.values().try_fold(1usize, |n, values| n.checked_mul(values.len()));
        let count = count.unwrap_or(usize::MAX);
        ensure!(count > 0, "every parameter needs at least one value");
        ensure!(count <= MOST_VARIANTS, "{count} combinations; the most is {MOST_VARIANTS}");
        let mut all = vec![Params::new()];
        for (name, values) in &self.params {
            let with = |params: &Params, value: &Value| {
                let mut params = params.clone();
                params.insert(name.clone(), value.clone());
                params
            };
            all = all.iter().flat_map(|p| values.iter().map(move |v| with(p, v))).collect();
        }
        let mut out: Vec<Params> = Vec::new();
        for params in all {
            let full =
                self.strategy.complete(&params).with_context(|| format!("params {}", text(&params)))?;
            if !out.contains(&full) {
                out.push(full);
            }
        }
        Ok(out)
    }
}

fn text(params: &Params) -> String {
    serde_json::to_string(params).expect("maps with text keys are valid JSON")
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Metrics {
    pub cagr: f64,
    pub volatility: f64,
    pub max_drawdown: f64,
    pub sharpe: f64,
}

impl Metrics {
    /// Over `equity`, whose first value is what the period started with.
    fn of(equity: &[(i64, f64)]) -> Self {
        let r = Report {
            initial_cash: equity[0].1,
            equity: equity.to_vec(),
            fills: Vec::new(),
            trades: Vec::new(),
            dividends: 0.0,
            unfilled: false,
        };
        Metrics {
            cagr: r.cagr(),
            volatility: r.volatility(),
            max_drawdown: r.max_drawdown(),
            sharpe: r.sharpe(),
        }
    }

    /// Higher is better. Never holding anything has no score, which is worst.
    pub fn score(&self, by: RankBy) -> f64 {
        let score = match by {
            RankBy::Sharpe => self.sharpe,
            RankBy::Cagr => self.cagr,
            RankBy::Calmar => self.cagr / self.max_drawdown,
        };
        if score.is_finite() { score } else { f64::NEG_INFINITY }
    }
}

/// One backtest up to the held-out years.
#[derive(Serialize)]
pub struct Outcome {
    pub params: Params,
    #[serde(flatten)]
    pub total: Metrics,
    pub folds: Vec<Metrics>,
    pub trades: usize,
    pub costs: f64,
    #[serde(skip)]
    pub equity: Vec<(i64, f64)>,
}

impl Outcome {
    fn new(params: Params, report: Report, folds: &[Fold]) -> Self {
        Outcome {
            params,
            total: Metrics::of(&report.equity),
            folds: folds.iter().map(|f| Metrics::of(f.of(&report.equity))).collect(),
            trades: report.trades.len(),
            costs: report.total_costs(),
            equity: report.equity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fold {
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(skip)]
    pub bars: std::ops::Range<usize>,
}

impl Fold {
    fn split(equity: &[(i64, f64)], count: usize) -> Vec<Fold> {
        let bound = |k: usize| k * equity.len() / count;
        let fold = |k: usize| {
            let bars = bound(k)..bound(k + 1);
            Fold { from: compare::day(equity[bars.start].0), to: compare::day(equity[bars.end - 1].0), bars }
        };
        (0..count).map(fold).collect()
    }

    /// The fold's equity, preceded by the last value before it.
    fn of<'a>(&self, equity: &'a [(i64, f64)]) -> &'a [(i64, f64)] {
        &equity[self.bars.start.saturating_sub(1)..self.bars.end]
    }
}

/// What following the ranking would have brought: in every fold but the first,
/// hold the variant that ranked first over everything before it.
#[derive(Serialize)]
pub struct WalkForward {
    pub from: NaiveDate,
    /// Per fold, from the second on.
    pub picks: Vec<Pick>,
    pub chosen: Metrics,
    pub published: Metrics,
    pub benchmark: Metrics,
}

#[derive(Serialize)]
pub struct Pick {
    pub params: Params,
    pub cagr: f64,
}

impl WalkForward {
    fn new(
        outcomes: &[Outcome],
        published: &Outcome,
        benchmark: &Outcome,
        folds: &[Fold],
        by: RankBy,
    ) -> Self {
        let later = &folds[1..];
        let from = later[0].bars.start - 1;
        let mut chained = vec![(outcomes[0].equity[from].0, 1.0)];
        let mut picks = Vec::new();
        for fold in later {
            let score = |o: &Outcome| Metrics::of(&o.equity[..fold.bars.start]).score(by);
            let best = first_max(outcomes, score);
            let part = fold.of(&best.equity);
            let scale = chained[chained.len() - 1].1 / part[0].1;
            chained.extend(part[1..].iter().map(|(ts, e)| (*ts, e * scale)));
            picks.push(Pick { params: best.params.clone(), cagr: Metrics::of(part).cagr });
        }
        WalkForward {
            from: later[0].from,
            picks,
            chosen: Metrics::of(&chained),
            published: Metrics::of(&published.equity[from..]),
            benchmark: Metrics::of(&benchmark.equity[from..]),
        }
    }
}

fn first_max<T>(items: &[T], score: impl Fn(&T) -> f64) -> &T {
    let mut best = (&items[0], score(&items[0]));
    for item in &items[1..] {
        let s = score(item);
        if s > best.1 {
            best = (item, s);
        }
    }
    best.0
}

/// The contents of `results.json`. Holds no prices, so it may be committed.
#[derive(Serialize)]
pub struct Results {
    pub strategy: String,
    pub benchmark_name: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub holdout: NaiveDate,
    pub rank_by: RankBy,
    pub costs: CostRates,
    /// Different variants tried in this study so far, this run included.
    pub tried: usize,
    pub folds: Vec<Fold>,
    /// Best first.
    pub variants: Vec<Outcome>,
    pub published: Outcome,
    pub benchmark: Outcome,
    pub walk_forward: Option<WalkForward>,
}

/// How a variant did after everything was decided.
pub struct Holdout {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub params: Params,
    pub chosen: Metrics,
    pub published: Metrics,
    pub benchmark: Metrics,
}

/// A study with its data, ready to run backtests.
struct Lab<'a> {
    study: Study,
    data: &'a Path,
    comparison: Comparison,
}

impl<'a> Lab<'a> {
    fn new(study: Study, data: &'a Path) -> anyhow::Result<Self> {
        let both = [study.strategy, study.benchmark];
        let comparison = Library::load(data, &both)?.compare(&both, study.start, None)?;
        if let Some((late, earliest)) = comparison.left_out.first() {
            bail!("start is too early: {} has enough history from {earliest}", late.name());
        }
        let (first, last) = (compare::day(comparison.start), Self::last_day(&comparison));
        ensure!(
            first < study.holdout && study.holdout <= last,
            "holdout must be between {first} and {last}, the days there is data for"
        );
        Ok(Lab { study, data, comparison })
    }

    fn last_day(comparison: &Comparison) -> NaiveDate {
        let ts = comparison.market.timestamps();
        compare::day(ts[ts.len() - 1])
    }

    fn report(&self, strategy: Allocation, params: &Params, end: Option<i64>) -> anyhow::Result<Report> {
        let config = Config {
            cash: CASH,
            costs: self.study.costs.into(),
            lot: 1.0,
            start: Some(self.comparison.start),
            end,
        };
        let mut built = strategy.build(self.data, params)?;
        quand_core::run(&self.comparison.market, &mut *built, config).with_context(|| text(params))
    }

    /// Everything that may be seen before the held-out years are opened.
    fn explore(&self) -> anyhow::Result<Results> {
        let Study { strategy, benchmark, holdout, folds, rank_by, costs, .. } = self.study;
        // Not even computed, so nothing about later years can leak out.
        let before = Some(compare::midnight(holdout) - 1);
        let params = self.study.variants()?;
        let report = self.report(benchmark, &Params::new(), before)?;
        let years = report.years();
        ensure!(folds >= 2, "folds must be 2 or more");
        ensure!(
            years / folds as f64 >= 0.99,
            "{years:.1} years before the holdout are too few for {folds} folds of at least a year"
        );
        let folds = Fold::split(&report.equity, folds);
        let benchmark_outcome = Outcome::new(Params::new(), report, &folds);
        let outcome = |params: Params| {
            let report = self.report(strategy, &params, before)?;
            Ok(Outcome::new(params, report, &folds))
        };
        let published = outcome(strategy.complete(&Params::new())?)?;
        let mut variants = params.into_iter().map(outcome).collect::<anyhow::Result<Vec<_>>>()?;
        let walk_forward = (variants.len() > 1)
            .then(|| WalkForward::new(&variants, &published, &benchmark_outcome, &folds, rank_by));
        variants.sort_by(|a, b| b.total.score(rank_by).total_cmp(&a.total.score(rank_by)));
        Ok(Results {
            strategy: strategy.name(),
            benchmark_name: benchmark.name(),
            from: folds[0].from,
            to: folds[folds.len() - 1].to,
            holdout,
            rank_by,
            costs,
            tried: 0,
            folds,
            variants,
            published,
            benchmark: benchmark_outcome,
            walk_forward,
        })
    }

    fn open(&self, params: &Params) -> anyhow::Result<Holdout> {
        let from = compare::midnight(self.study.holdout);
        let metrics = |strategy, params: &Params| -> anyhow::Result<Metrics> {
            let equity = self.report(strategy, params, None)?.equity;
            let first = equity.partition_point(|e| e.0 < from);
            Ok(Metrics::of(&equity[first - 1..]))
        };
        let strategy = self.study.strategy;
        Ok(Holdout {
            from: self.study.holdout,
            to: Self::last_day(&self.comparison),
            params: params.clone(),
            chosen: metrics(strategy, params)?,
            published: metrics(strategy, &strategy.complete(&Params::new())?)?,
            benchmark: metrics(self.study.benchmark, &Params::new())?,
        })
    }
}

/// Everything there is to show about a study.
pub struct Session {
    pub results: Results,
    /// When and for which variant the held-out years were opened.
    pub opening: Option<Entry>,
    /// Only once they were.
    pub holdout: Option<Holdout>,
}

/// Runs the study in `dir`, logs what it tried and updates `results.json`.
fn start<'a>(dir: &Path, data: &'a Path) -> anyhow::Result<(Lab<'a>, Log, Results)> {
    let lab = Lab::new(Study::read(&dir.join("study.toml"))?, data)?;
    let mut log = Log::read(log::path(dir))?;
    let mut results = lab.explore()?;
    let tried = results.variants.iter().map(|v| v.params.clone()).collect();
    log.add(Entry { tried, ..Entry::new(lab.study.strategy, results.to) })?;
    results.tried = log.variants();
    let path = dir.join("results.json");
    let json = serde_json::to_string_pretty(&results)? + "\n";
    if std::fs::read_to_string(&path).ok().as_ref() != Some(&json) {
        std::fs::write(&path, json).with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok((lab, log, results))
}

/// Same as `quand study <dir>`, for showing it elsewhere.
pub fn session(dir: &Path, data: &Path) -> anyhow::Result<Session> {
    let (lab, log, results) = start(dir, data)?;
    let opening = log.opening().cloned();
    let opened = opening.as_ref().filter(|e| e.strategy == results.strategy);
    let holdout = opened.and_then(|e| e.opened.as_ref()).map(|params| lab.open(params)).transpose()?;
    Ok(Session { results, opening, holdout })
}

/// Runs the study in `dir` over the fetched data in `data`. `open` is the rank
/// of the variant to check on the held-out years.
pub fn run(dir: &Path, data: &Path, open: Option<usize>) -> anyhow::Result<()> {
    let (lab, mut log, results) = start(dir, data)?;
    let Some(rank) = open else {
        print::results(&results, dir, log.opening());
        return Ok(());
    };
    let variant = rank.checked_sub(1).and_then(|i| results.variants.get(i));
    let params = &variant.with_context(|| format!("there is no variant {rank}"))?.params;
    if let Some(before) = log.opening()
        && (before.opened.as_ref() != Some(params) || before.strategy != results.strategy)
    {
        bail!(
            "the held-out years were already used on {} for {} {}. Picking another variant after \
             seeing them would make them ordinary data. Start a new study with a later `holdout`",
            before.on,
            before.strategy,
            before.opened.as_ref().map(text).unwrap_or_default(),
        );
    }
    // Written down first, so that seeing the result always leaves a trace.
    let until = Lab::last_day(&lab.comparison);
    log.add(Entry { opened: Some(params.clone()), ..Entry::new(lab.study.strategy, until) })?;
    let holdout = lab.open(params)?;
    print::holdout(&holdout, &results, log.chosen_until());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::tests::{date as day, fake_data};
    use std::path::PathBuf;

    const STUDY: &str = "
        strategy = \"adm\"
        holdout = 2018-01-01
        folds = 3
        [costs]
        fee = 0.001
        [params]
        lookbacks = [[1, 3, 6], [12], [3, 6, 12]]
        bond_lookback = [1, 6]
    ";

    fn folder(name: &str, study: &str) -> PathBuf {
        let dir = fake_data(name);
        std::fs::write(dir.join("study.toml"), study).unwrap();
        dir
    }

    fn explore(dir: &Path) -> Results {
        Lab::new(Study::read(&dir.join("study.toml")).unwrap(), dir).unwrap().explore().unwrap()
    }

    #[test]
    fn variants_are_all_combinations_once() {
        let study: Study = toml::from_str(STUDY).unwrap();
        let all = study.variants().unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(text(&all[0]), r#"{"bond_lookback":1,"lookbacks":[1,3,6]}"#);

        // The same number written differently is the same variant.
        let dga = "strategy = \"dga\"\nholdout = 2020-01-01\nparams.min_dividend_yield = [0, 0.0, 1.6]";
        assert_eq!(toml::from_str::<Study>(dga).unwrap().variants().unwrap().len(), 2);
    }

    #[test]
    fn mistakes_are_explained() {
        let error = |from: &str, to: &str| {
            assert!(STUDY.contains(from));
            let study = toml::from_str::<Study>(&STUDY.replace(from, to));
            match study {
                Err(e) => e.to_string(),
                Ok(study) => format!("{:#}", study.variants().unwrap_err()),
            }
        };
        assert!(error("\"adm\"", "\"adn\"").contains("vaa-aggressive"));
        assert!(error("2018-01-01", "2018-01-01T00:00:00").contains("not a date"));
        assert!(error("holdout = 2018-01-01", "").contains("holdout"));
        assert!(error("bond_lookback", "bond_loopback").contains("bond_loopback"));
        assert!(error("[1, 6]", "[]").contains("at least one value"));
        assert!(error("[12]", "[13]").contains("1 to 12"));
        assert!(error("\"adm\"", "\"spy\"").contains("no parameters"));
    }

    #[test]
    fn nothing_from_the_holdout_shows_before_it_is_opened() {
        let dir = folder("holdout", STUDY);
        let before = serde_json::to_string(&explore(&dir)).unwrap();
        // Ruin every price from the holdout on.
        for symbol in ["SPY", "SCZ", "TLT", "TIP"] {
            let path = dir.join(format!("{symbol}.csv"));
            let csv = std::fs::read_to_string(&path).unwrap();
            let ruin = |line: &str| match line.split_once(',') {
                Some((d, _)) if d.starts_with("20") && d >= "2018-01-01" => format!("{d},7,7,7,7,1000,0\n"),
                _ => format!("{line}\n"),
            };
            std::fs::write(&path, csv.lines().map(ruin).collect::<String>()).unwrap();
        }
        let after = serde_json::to_string(&explore(&dir)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn folds_cover_every_bar_once() {
        let equity: Vec<_> = (0..10).map(|i| (i * 86_400, 100.0 + i as f64)).collect();
        let folds = Fold::split(&equity, 3);
        assert_eq!(folds.iter().map(|f| f.bars.clone()).collect::<Vec<_>>(), [0..3, 3..6, 6..10]);
        assert_eq!((folds[1].from, folds[1].to), (day("1970-01-04"), day("1970-01-06")));
        assert_eq!(folds[1].of(&equity)[0].1, 102.0, "starts from the close before it");
        let grown: f64 = folds.iter().map(|f| f.of(&equity)).map(|e| e[e.len() - 1].1 / e[0].1).product();
        assert!((grown - 1.09).abs() < 1e-12);
    }

    #[test]
    fn walk_forward_only_uses_what_came_before() {
        // Per bar: `a` gains first and then loses, `b` the other way round.
        let outcome = |name: &str, rates: [f64; 3]| {
            let mut equity = vec![(0, 100.0)];
            for i in 1..300 {
                // A little noise, so that there is a volatility.
                let rate = rates[i / 100] + if i % 2 == 0 { 1e-4 } else { -1e-4 };
                equity.push((i as i64 * 86_400, equity[i - 1].1 * (1.0 + rate)));
            }
            let params = Params::from_iter([("name".to_string(), name.into())]);
            let total = Metrics::of(&equity);
            Outcome { params, total, folds: Vec::new(), trades: 0, costs: 0.0, equity }
        };
        let all = [outcome("a", [0.01, -0.02, 0.0]), outcome("b", [0.0, 0.01, 0.01])];
        let folds = Fold::split(&all[0].equity, 3);
        let walk = WalkForward::new(&all, &all[0], &all[1], &folds, RankBy::Cagr);
        let names: Vec<_> = walk.picks.iter().map(|p| p.params["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["a", "b"], "a is still ahead after the first fold, though about to lose");
        assert!(walk.picks[0].cagr < 0.0 && walk.picks[1].cagr > 0.0);
        let years = 200.0 / 365.25;
        let by_hand = (0.98f64.powi(100) * 1.01f64.powi(100)).powf(1.0 / years) - 1.0;
        assert!((walk.chosen.cagr - by_hand).abs() < 1e-4, "{} {by_hand}", walk.chosen.cagr);
    }

    #[test]
    fn the_holdout_opens_for_one_variant_only() {
        let dir = folder("open", STUDY);
        let log = || std::fs::read_to_string(dir.join("log.jsonl")).unwrap().lines().count();
        run(&dir, &dir, None).unwrap();
        run(&dir, &dir, None).unwrap();
        assert_eq!(log(), 1, "a repeated run is not a new try");
        let locked = session(&dir, &dir).unwrap();
        assert!(locked.opening.is_none() && locked.holdout.is_none());
        assert!(run(&dir, &dir, Some(7)).is_err(), "there are 6 variants");
        run(&dir, &dir, Some(2)).unwrap();
        run(&dir, &dir, Some(2)).unwrap();
        assert_eq!(log(), 2);
        let opened = session(&dir, &dir).unwrap();
        assert_eq!(opened.holdout.unwrap().params, opened.results.variants[1].params);
        assert!(run(&dir, &dir, Some(1)).unwrap_err().to_string().contains("already used"));

        // More values: only the new combinations count.
        std::fs::write(dir.join("study.toml"), STUDY.replace("[1, 6]", "[1, 6, 12]")).unwrap();
        run(&dir, &dir, None).unwrap();
        let results = std::fs::read_to_string(dir.join("results.json")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&results).unwrap()["tried"], 9);
    }
}
