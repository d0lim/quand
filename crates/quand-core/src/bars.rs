use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// Epoch seconds, as labelled by the data source. The engine only relies on
    /// the order, so start- and end-stamped bars both work.
    pub ts: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    /// Cash per share for holders of record, on the bar where the price goes ex.
    pub dividend: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Price {
    Open,
    High,
    Low,
    Close,
    Volume,
    /// Close with dividends reinvested. Built forwards from the first bar, so
    /// unlike a back-adjusted price it never changes when newer bars arrive.
    TotalReturn,
}

/// Validated bars of one asset in time order, stored by column.
#[derive(Clone, Debug, Default)]
pub struct Bars {
    pub(crate) ts: Vec<i64>,
    pub(crate) open: Vec<f64>,
    pub(crate) high: Vec<f64>,
    pub(crate) low: Vec<f64>,
    pub(crate) close: Vec<f64>,
    pub(crate) volume: Vec<f64>,
    pub(crate) dividend: Vec<f64>,
}

impl Bars {
    pub fn new(bars: impl IntoIterator<Item = Bar>) -> Result<Self, Error> {
        let mut out = Bars::default();
        for (index, b) in bars.into_iter().enumerate() {
            let fail = |reason| Err(Error::InvalidBar { index, reason });
            if out.ts.last().is_some_and(|&prev| prev >= b.ts) {
                return fail("timestamps must be strictly increasing (oldest first)");
            }
            if ![b.open, b.high, b.low, b.close].iter().all(|p| p.is_finite() && *p > 0.0) {
                return fail("prices must be finite and positive");
            }
            if b.high < b.open.max(b.close) || b.low > b.open.min(b.close) {
                return fail("open and close must lie within low..=high");
            }
            if ![b.volume, b.dividend].iter().all(|v| v.is_finite() && *v >= 0.0) {
                return fail("volume and dividend must be finite and non-negative");
            }
            out.push(b);
        }
        Ok(out)
    }

    pub(crate) fn push(&mut self, b: Bar) {
        self.ts.push(b.ts);
        self.open.push(b.open);
        self.high.push(b.high);
        self.low.push(b.low);
        self.close.push(b.close);
        self.volume.push(b.volume);
        self.dividend.push(b.dividend);
    }

    pub fn len(&self) -> usize {
        self.ts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ts.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<Bar> {
        (i < self.len()).then(|| Bar {
            ts: self.ts[i],
            open: self.open[i],
            high: self.high[i],
            low: self.low[i],
            close: self.close[i],
            volume: self.volume[i],
            dividend: self.dividend[i],
        })
    }
}
