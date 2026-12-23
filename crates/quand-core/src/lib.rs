//! Backtest engine. Knows nothing about files, networks or strategy languages.
//!
//! Strategies see the market only through [`BarCtx`], which cannot reach past
//! the current bar. Keep it that way: it is what rules out look-ahead, and it
//! is the surface a TypeScript/V8 adapter will have to reproduce.

mod bars;
mod engine;
mod error;
mod indicators;
mod market;
mod report;
mod strategy;

pub use bars::{Bar, Bars, Price};
pub use engine::{Config, Costs, run};
pub use error::Error;
pub use indicators::{ema, sma};
pub use market::{Asset, Market};
pub use report::{Fill, Report, Trade};
pub use strategy::{BarCtx, Indicator, InitCtx, Strategy};
