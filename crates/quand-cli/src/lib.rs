//! What the `quand` command and the desktop app share: data files and strategies.

pub mod compare;
pub mod data;
pub mod fetch;
pub mod strategies;
pub mod study;

/// Money put in at the start, unless told otherwise.
pub const CASH: f64 = 10_000_000.0;
