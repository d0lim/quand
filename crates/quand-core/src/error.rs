use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// `index` is the position of the offending bar.
    InvalidBar {
        index: usize,
        reason: &'static str,
    },
    NoBars,
    InvalidConfig(&'static str),
    InvalidPeriod,
    UnknownAsset(String),
    /// Weights are fractions of equity; shorting and leverage are not modelled.
    InvalidWeights {
        ts: i64,
    },
    /// Raised by a strategy that cannot go on.
    Strategy(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidBar { index, reason } => write!(f, "bar #{index}: {reason}"),
            Error::NoBars => write!(f, "no bars to run on"),
            Error::InvalidConfig(reason) => write!(f, "invalid config: {reason}"),
            Error::InvalidPeriod => write!(f, "indicator period must be at least 1"),
            Error::UnknownAsset(symbol) => write!(f, "no data for {symbol}"),
            Error::InvalidWeights { ts } => {
                write!(
                    f,
                    "weights at {ts} must each be at least 0 and add up to at most 1 (no shorting or leverage)"
                )
            }
            Error::Strategy(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}
