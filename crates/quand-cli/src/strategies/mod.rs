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
use monthly::Monthly;
use quand_core::Strategy;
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

pub struct AllocationArgs {
    /// Percent; 0 turns DGA's valuation check off.
    pub min_dividend_yield: f64,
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

    pub fn build(self, dir: &Path, args: &AllocationArgs) -> anyhow::Result<Box<dyn Strategy>> {
        Ok(match self {
            Allocation::BaaAggressive => Box::new(Monthly::new(self.symbols(), momentum::BaaAggressive)),
            Allocation::VaaAggressive => Box::new(Monthly::new(self.symbols(), momentum::VaaAggressive)),
            Allocation::Adm => Box::new(Monthly::new(self.symbols(), momentum::AcceleratingDual)),
            Allocation::Dga => {
                let yield_curve: MonthlySeries = data::read_fred(&dir.join(format!("{YIELD_CURVE}.csv")))?;
                let rule = momentum::Dga { yield_curve, min_dividend_yield: args.min_dividend_yield };
                Box::new(Monthly::new(self.symbols(), rule))
            }
            Allocation::AllWeather => Box::new(Fixed::yearly(&fixed::ALL_WEATHER)),
            Allocation::Permanent => Box::new(Fixed::yearly_outside(&fixed::PERMANENT, 0.15, 0.35)),
            Allocation::SixtyForty => Box::new(Fixed::yearly(&[("SPY", 0.6), ("IEF", 0.4)])),
            Allocation::Spy => Box::new(Fixed::yearly(&[("SPY", 1.0)])),
        })
    }
}
