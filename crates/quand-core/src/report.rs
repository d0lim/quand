use crate::Asset;

const YEAR: f64 = 365.25 * 86_400.0;

/// One execution. `qty` is positive for buys and negative for sells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub ts: i64,
    pub asset: Asset,
    pub qty: f64,
    /// Execution price, slippage included.
    pub price: f64,
    /// Fee plus tax.
    pub cost: f64,
}

/// One asset from flat to flat again, however many fills that took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trade {
    pub asset: Asset,
    pub entry_ts: i64,
    /// `None` if still open at the last bar; `pnl` is then marked to its close.
    pub exit_ts: Option<i64>,
    /// Total spent on buys, fees included.
    pub invested: f64,
    /// Net of costs, dividends included.
    pub pnl: f64,
}

impl Trade {
    pub fn return_rate(&self) -> f64 {
        self.pnl / self.invested
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub initial_cash: f64,
    /// Equity at the close of each bar from the configured start.
    pub equity: Vec<(i64, f64)>,
    pub fills: Vec<Fill>,
    pub trades: Vec<Trade>,
    /// Dividends received, after tax.
    pub dividends: f64,
    /// An order was still waiting when the data ended.
    pub unfilled: bool,
}

impl Report {
    pub fn final_equity(&self) -> f64 {
        self.equity.last().map_or(self.initial_cash, |e| e.1)
    }

    pub fn total_return(&self) -> f64 {
        self.final_equity() / self.initial_cash - 1.0
    }

    pub fn years(&self) -> f64 {
        match (self.equity.first(), self.equity.last()) {
            (Some(a), Some(b)) => (b.0 - a.0) as f64 / YEAR,
            _ => 0.0,
        }
    }

    /// Compound annual growth rate. Timestamps must be epoch seconds.
    pub fn cagr(&self) -> f64 {
        (self.final_equity() / self.initial_cash).powf(1.0 / self.years()) - 1.0
    }

    /// Annualised standard deviation of bar-to-bar returns.
    pub fn volatility(&self) -> f64 {
        let returns: Vec<f64> = self.equity.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
        let n = returns.len() as f64;
        let mean = returns.iter().sum::<f64>() / n;
        let variance = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
        (variance * n / self.years()).sqrt()
    }

    /// Annualised mean return over volatility, with cash earning nothing.
    pub fn sharpe(&self) -> f64 {
        let sum: f64 = self.equity.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).sum();
        sum / self.years() / self.volatility()
    }

    /// Largest peak-to-trough loss at bar closes, as a positive fraction.
    pub fn max_drawdown(&self) -> f64 {
        let mut peak = self.initial_cash;
        self.equity.iter().fold(0.0, |worst: f64, &(_, e)| {
            peak = peak.max(e);
            worst.max(1.0 - e / peak)
        })
    }

    /// Share of closed trades that made money.
    pub fn win_rate(&self) -> Option<f64> {
        let closed = self.trades.iter().filter(|t| t.exit_ts.is_some());
        let (n, wins) = closed.fold((0, 0), |(n, w), t| (n + 1, w + usize::from(t.pnl > 0.0)));
        (n > 0).then(|| wins as f64 / n as f64)
    }

    pub fn total_costs(&self) -> f64 {
        self.fills.iter().map(|f| f.cost).sum()
    }
}
