//! Single-asset strategies are listed in [`StrategyArgs`], asset allocation
//! ones in [`Allocation`]. To add one, write it and add a variant and an arm.

mod fixed;
mod hold;
mod momentum;
mod monthly;
pub mod sma_cross;

pub use fixed::Fixed;
pub use hold::BuyAndHold;

use crate::data::{self, MonthlySeries};
use crate::fetch::YIELD_CURVE;
use clap::{Subcommand, ValueEnum};
use monthly::{Monthly, Rule};
use quand_core::Strategy;
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Subcommand)]
pub enum StrategyArgs {
    /// Hold while the fast moving average is above the slow one
    SmaCross(sma_cross::Args),
}

impl StrategyArgs {
    pub fn build(self) -> anyhow::Result<Box<dyn Strategy>> {
        Ok(match self {
            StrategyArgs::SmaCross(args) => Box::new(sma_cross::SmaCross::new(args)?),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueEnum)]
pub enum Allocation {
    /// Keller's Bold Asset Allocation, aggressive (BAA-G4)
    BaaAggressive,
    /// Keller and Keuning's Vigilant Asset Allocation, aggressive (VAA-G4)
    VaaAggressive,
    /// Accelerating Dual Momentum by Engineered Portfolio
    #[value(alias = "accelerating-dual-momentum")]
    Adm,
    /// Dalio's All Weather, as published by Tony Robbins
    AllWeather,
    /// Harry Browne's Permanent Portfolio
    Permanent,
    /// Paul Choi's Dividend & Growth Allocation
    Dga,
    /// Benchmark: 60% SPY, 40% IEF
    #[value(name = "60-40")]
    SixtyForty,
    /// Benchmark: SPY only
    Spy,
}

/// Strategy parameters by name. What is left out takes its published value.
pub type Params = serde_json::Map<String, serde_json::Value>;

fn rule<R: Rule + DeserializeOwned>(params: &Params) -> anyhow::Result<R> {
    let rule: R = serde_json::from_value(params.clone().into())?;
    rule.check()?;
    Ok(rule)
}

fn all_params<R: Rule + DeserializeOwned + Serialize>(params: &Params) -> anyhow::Result<Params> {
    match serde_json::to_value(rule::<R>(params)?)? {
        // In name order whatever serde_json was built with: the app turns on
        // its `preserve_order`, and both write the same files.
        serde_json::Value::Object(all) => Ok(BTreeMap::from_iter(all).into_iter().collect()),
        other => anyhow::bail!("parameters are not a table: {other}"),
    }
}

/// Every symbol the given strategies need, once each.
pub fn all_symbols(strategies: &[Allocation]) -> Vec<&'static str> {
    let mut all: Vec<_> = strategies.iter().flat_map(|s| s.symbols()).collect();
    all.sort();
    all.dedup();
    all
}

impl Allocation {
    pub fn symbols(self) -> Vec<&'static str> {
        let mut all: Vec<&'static str> = match self {
            Allocation::BaaAggressive => momentum::BaaAggressive::symbols(),
            Allocation::VaaAggressive => momentum::VaaAggressive::symbols(),
            Allocation::Adm => momentum::AcceleratingDual::symbols(),
            Allocation::Dga => momentum::Dga::symbols(),
            Allocation::AllWeather => fixed::ALL_WEATHER.iter().map(|w| w.0).collect(),
            Allocation::Permanent => fixed::PERMANENT.iter().map(|w| w.0).collect(),
            Allocation::SixtyForty => vec!["SPY", "IEF"],
            Allocation::Spy => vec!["SPY"],
        };
        all.sort();
        all.dedup();
        all
    }

    /// The name used on the command line.
    pub fn name(self) -> String {
        self.to_possible_value().expect("no variant is skipped").get_name().to_string()
    }

    /// `params` with everything left out filled in. Fails if a name or value is wrong.
    pub fn complete(self, params: &Params) -> anyhow::Result<Params> {
        match self {
            Allocation::BaaAggressive => all_params::<momentum::BaaAggressive>(params),
            Allocation::VaaAggressive => all_params::<momentum::VaaAggressive>(params),
            Allocation::Adm => all_params::<momentum::AcceleratingDual>(params),
            Allocation::Dga => all_params::<momentum::Dga>(params),
            Allocation::AllWeather | Allocation::Permanent | Allocation::SixtyForty | Allocation::Spy => {
                anyhow::ensure!(params.is_empty(), "{} has no parameters", self.name());
                Ok(Params::new())
            }
        }
    }

    /// `dir` is where `quand fetch` put the data.
    pub fn build(self, dir: &Path, params: &Params) -> anyhow::Result<Box<dyn Strategy>> {
        self.complete(params)?;
        let symbols = self.symbols();
        Ok(match self {
            Allocation::BaaAggressive => {
                Box::new(Monthly::new(symbols, rule::<momentum::BaaAggressive>(params)?))
            }
            Allocation::VaaAggressive => {
                Box::new(Monthly::new(symbols, rule::<momentum::VaaAggressive>(params)?))
            }
            Allocation::Adm => Box::new(Monthly::new(symbols, rule::<momentum::AcceleratingDual>(params)?)),
            Allocation::Dga => {
                let yield_curve: MonthlySeries = data::read_fred(&dir.join(format!("{YIELD_CURVE}.csv")))?;
                Box::new(Monthly::new(symbols, momentum::Dga { yield_curve, ..rule(params)? }))
            }
            Allocation::AllWeather => Box::new(Fixed::yearly(&fixed::ALL_WEATHER)),
            Allocation::Permanent => Box::new(Fixed::yearly_outside(&fixed::PERMANENT, 0.15, 0.35)),
            Allocation::SixtyForty => Box::new(Fixed::yearly(&[("SPY", 0.6), ("IEF", 0.4)])),
            Allocation::Spy => Box::new(Fixed::yearly(&[("SPY", 1.0)])),
        })
    }
}
