//! Puts strategies on the same days, so that their results can be compared.

use crate::data;
use crate::strategies::{Allocation, all_symbols};
use anyhow::{Context, ensure};
use chrono::{DateTime, NaiveDate, NaiveTime};
use quand_core::{Bars, Market};
use std::collections::BTreeMap;
use std::path::Path;

/// Months of history the momentum rules need before their first decision.
const WARM_UP: usize = 12;

/// Fetched bars, each symbol over its own full history.
pub struct Library {
    bars: BTreeMap<&'static str, Bars>,
    /// The first day each strategy could trade if it were alone.
    earliest: Vec<(Allocation, NaiveDate)>,
}

impl Library {
    pub fn load(dir: &Path, strategies: &[Allocation]) -> anyhow::Result<Self> {
        let load = |s| Ok((s, data::read_file(&dir.join(format!("{s}.csv")))?.bars));
        let bars = all_symbols(strategies).into_iter().map(load).collect::<anyhow::Result<_>>()?;
        let mut library = Library { bars, earliest: Vec::new() };
        for s in strategies {
            let start = library.start(&library.market(&s.symbols())?).with_context(|| s.name())?;
            library.earliest.push((*s, start));
        }
        Ok(library)
    }

    fn market(&self, symbols: &[&'static str]) -> anyhow::Result<Market> {
        Ok(Market::new(symbols.iter().map(|s| (s.to_string(), self.bars[s].clone())), 0)?)
    }

    fn start(&self, market: &Market) -> anyhow::Result<NaiveDate> {
        market.warmed_up_after(WARM_UP).map(day).context("less than 12 months of shared history")
    }

    /// In the order given to [`Library::load`].
    pub fn earliest(&self) -> &[(Allocation, NaiveDate)] {
        &self.earliest
    }

    /// The last day every symbol has.
    pub fn last_day(&self) -> NaiveDate {
        let last = |bars: &Bars| bars.get(bars.len() - 1).expect("bars are never empty").ts;
        day(self.bars.values().map(last).min().expect("loaded for at least one strategy"))
    }

    /// Compares `strategies` from `from` to `to`, both included.
    ///
    /// Without `from`, they all start once the last of them can. With it, those
    /// that would need to start later are left out, and so are their assets: a
    /// young ETF must not shorten the history of strategies that do not use it.
    pub fn compare(
        &self,
        strategies: &[Allocation],
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> anyhow::Result<Comparison> {
        let wanted = self.earliest.iter().copied().filter(|(s, _)| strategies.contains(s));
        let (ready, left_out): (Vec<_>, Vec<_>) =
            wanted.partition(|(_, earliest)| from.is_none_or(|from| *earliest <= from));
        if ready.is_empty() {
            let first = left_out.iter().map(|s| s.1).min().context("no strategies to compare")?;
            anyhow::bail!("too early: 12 months of history are there from {first} at the earliest");
        }
        let strategies: Vec<_> = ready.into_iter().map(|s| s.0).collect();
        let market = self.market(&all_symbols(&strategies))?;
        let ready = self.start(&market)?;
        let start = from.map_or(ready, |from| from.max(ready));
        let (start, end) = (midnight(start), to.map_or(i64::MAX, midnight));
        let bars = market.timestamps().iter().filter(|t| (start..=end).contains(*t)).count();
        ensure!(bars > 1, "there are not two trading days in this period");
        Ok(Comparison { market, start, end, strategies, left_out })
    }
}

pub struct Comparison {
    pub market: Market,
    /// For [`quand_core::Config`].
    pub start: i64,
    pub end: i64,
    pub strategies: Vec<Allocation>,
    /// Strategies without enough history, and when they have it.
    pub left_out: Vec<(Allocation, NaiveDate)>,
}

/// Daily bars are stamped with midnight UTC.
pub fn midnight(day: NaiveDate) -> i64 {
    day.and_time(NaiveTime::MIN).and_utc().timestamp()
}

pub fn day(ts: i64) -> NaiveDate {
    DateTime::from_timestamp(ts, 0).expect("came from a parsed timestamp").date_naive()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fetch::YIELD_CURVE;
    use chrono::Datelike;
    use std::fmt::Write;
    use std::path::PathBuf;

    pub fn date(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// Made-up prices on every weekday of 2010 to 2019, PDBC only from 2014.
    pub fn fake_data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quand-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let days = || {
            let days = date("2010-01-01").iter_days().take_while(|d| *d < date("2020-01-01"));
            days.filter(|d| d.weekday().number_from_monday() < 6)
        };
        use clap::ValueEnum;
        for (k, symbol) in all_symbols(Allocation::value_variants()).into_iter().enumerate() {
            let mut csv = "timestamp,open,high,low,close,volume,dividend\n".to_string();
            for (i, d) in days().enumerate().filter(|(_, d)| symbol != "PDBC" || d.year() >= 2014) {
                // A drift and two waves, different for every symbol.
                let (t, k) = (i as f64, k as f64);
                let p = 100.0
                    * (t * 1e-4 * (k % 5.0)
                        + (t / (60.0 + 9.0 * k)).sin() * 0.2
                        + (t * (k + 2.0)).sin() * 0.01)
                        .exp();
                writeln!(csv, "{d},{p},{p},{p},{p},1000,0").unwrap();
            }
            std::fs::write(dir.join(format!("{symbol}.csv")), csv).unwrap();
        }
        let months = (2008..2020).flat_map(|y| (1..=12).map(move |m| format!("{y}-{m:02}-01,1.5\n")));
        let curve = "observation_date,T10Y3MM\n".to_string() + &months.collect::<String>();
        std::fs::write(dir.join(format!("{YIELD_CURVE}.csv")), curve).unwrap();
        dir
    }

    #[test]
    fn a_young_etf_only_limits_those_who_use_it() {
        use Allocation::*;
        let dir = fake_data("compare");
        let library = Library::load(&dir, &[Dga, Adm, Spy]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let (early, late) = (date("2011-01-31"), date("2015-01-30"));
        assert_eq!(library.earliest(), [(Dga, late), (Adm, early), (Spy, early)]);

        let all = library.compare(&[Dga, Adm, Spy], None, None).unwrap();
        assert_eq!((day(all.start), all.strategies.len(), all.left_out.len()), (late, 3, 0));

        let long = library.compare(&[Dga, Adm, Spy], Some(early), Some(date("2018-12-31"))).unwrap();
        assert_eq!((day(long.start), day(long.end)), (early, date("2018-12-31")));
        assert_eq!((long.strategies, long.left_out), (vec![Adm, Spy], vec![(Dga, late)]));
        assert!(long.market.asset("PDBC").is_err());

        let error = |from: &str, to: &str| {
            library.compare(&[Dga, Adm], Some(date(from)), Some(date(to))).err().unwrap().to_string()
        };
        assert!(error("2010-06-01", "2018-01-01").contains("2011-01-31"));
        assert!(error("2016-01-02", "2016-01-03").contains("trading days"), "a weekend");
        assert!(error("2017-01-01", "2016-01-01").contains("trading days"));
    }
}
