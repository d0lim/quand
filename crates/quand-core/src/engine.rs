use crate::strategy::Request;
use crate::{Asset, BarCtx, Error, Fill, InitCtx, Market, Report, Strategy, Trade};

/// All rates are fractions: 0.00015 is 0.015%.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Costs {
    /// Broker fee, charged on both sides.
    pub fee: f64,
    /// Transaction tax, charged on sells.
    pub sell_tax: f64,
    /// Fills are worse than the open by this much.
    pub slippage: f64,
    /// Withheld from dividends.
    pub dividend_tax: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub cash: f64,
    pub costs: Costs,
    /// Smallest tradable quantity: 1.0 for whole shares.
    pub lot: f64,
    /// Bars before this timestamp only serve as history: the strategy is not
    /// called and equity is not recorded.
    pub start: Option<i64>,
    /// Bars after this timestamp are left alone, as if the data ended here.
    pub end: Option<i64>,
}

impl Config {
    fn validate(&self) -> Result<(), Error> {
        let Costs { fee, sell_tax, slippage, dividend_tax } = self.costs;
        if !(self.cash.is_finite() && self.cash > 0.0) {
            return Err(Error::InvalidConfig("cash must be positive"));
        }
        if !(self.lot.is_finite() && self.lot > 0.0) {
            return Err(Error::InvalidConfig("lot must be positive"));
        }
        if ![fee, sell_tax, slippage, fee + sell_tax].iter().all(|r| (0.0..1.0).contains(r))
            || !(0.0..=1.0).contains(&dividend_tax)
        {
            return Err(Error::InvalidConfig("cost rates must be in 0..1"));
        }
        Ok(())
    }
}

struct Account<'a> {
    market: &'a Market,
    config: Config,
    cash: f64,
    positions: Vec<f64>,
    /// Index into `trades` of each asset's latest trade.
    open_trade: Vec<usize>,
    fills: Vec<Fill>,
    trades: Vec<Trade>,
    dividends: f64,
}

impl Account<'_> {
    fn equity(&self, prices: impl Fn(usize) -> f64) -> f64 {
        self.cash
            + self
                .positions
                .iter()
                .enumerate()
                .map(|(a, q)| if *q == 0.0 { 0.0 } else { q * prices(a) })
                .sum::<f64>()
    }

    /// Pay whoever held the asset going into bar `i`.
    fn receive_dividends(&mut self, i: usize) {
        for a in 0..self.positions.len() {
            let per_share = self.market.assets[a].dividend[i];
            if per_share > 0.0 && self.positions[a] > 0.0 {
                let paid = self.positions[a] * per_share * (1.0 - self.config.costs.dividend_tax);
                self.cash += paid;
                self.dividends += paid;
                self.trades[self.open_trade[a]].pnl += paid;
            }
        }
    }

    /// Whether every asset the order touches traded during bar `i`.
    fn can_fill(&self, i: usize, weights: &[f64]) -> bool {
        (0..weights.len())
            .all(|a| self.market.assets[a].volume[i] > 0.0 || (weights[a] == 0.0 && self.positions[a] == 0.0))
    }

    /// Trade to `weights` at the open of bar `i`, sells first.
    fn rebalance(&mut self, i: usize, weights: &[f64]) {
        let (market, lot, costs) = (self.market, self.config.lot, self.config.costs);
        let open = |a: usize| market.assets[a].open[i];
        let equity = self.equity(open);
        // Forgive rounding, so that 2.9999999999 lots counts as 3.
        let wanted = |a: usize| (equity * weights[a] / open(a) / lot * (1.0 + 1e-9)).floor() * lot;

        for a in 0..weights.len() {
            let (held, target) = (self.positions[a], wanted(a));
            if target == 0.0 && held > 0.0 {
                self.fill(i, a, -held);
            } else if held - target > lot * 0.5 {
                self.fill(i, a, target - held);
            }
        }

        let buys: Vec<(usize, f64)> = (0..weights.len())
            .map(|a| (a, wanted(a) - self.positions[a]))
            .filter(|(_, q)| *q > lot * 0.5)
            .collect();
        let spend = |a: usize, qty: f64| qty * open(a) * (1.0 + costs.slippage) * (1.0 + costs.fee);
        let needed: f64 = buys.iter().map(|&(a, q)| spend(a, q)).sum();
        // Costs can make the full order unaffordable; shrink every buy alike.
        let scale = (self.cash / needed).max(0.0);
        for (a, qty) in buys {
            let qty = if scale < 1.0 - 1e-12 { (qty * scale / lot).floor() * lot } else { qty };
            if qty > 0.0 {
                self.fill(i, a, qty);
            }
        }
    }

    fn fill(&mut self, i: usize, a: usize, qty: f64) {
        let Costs { fee, sell_tax, slippage, .. } = self.config.costs;
        let (ts, asset) = (self.market.timestamps()[i], Asset(a));
        let open = self.market.assets[a].open[i];
        let price = open * if qty > 0.0 { 1.0 + slippage } else { 1.0 - slippage };
        let value = qty.abs() * price;
        let cost = value * if qty > 0.0 { fee } else { fee + sell_tax };
        let flow = -qty * price - cost;

        if self.positions[a] == 0.0 {
            self.open_trade[a] = self.trades.len();
            self.trades.push(Trade { asset, entry_ts: ts, exit_ts: None, invested: 0.0, pnl: 0.0 });
        }
        self.cash += flow;
        // Selling exactly what is held leaves exactly zero.
        self.positions[a] += qty;
        self.fills.push(Fill { ts, asset, qty, price, cost });

        let trade = &mut self.trades[self.open_trade[a]];
        trade.pnl += flow;
        if qty > 0.0 {
            trade.invested -= flow;
        }
        if self.positions[a] == 0.0 {
            trade.exit_ts = Some(ts);
        }
    }
}

/// Run `strategy` over `market`.
///
/// Per bar: receive dividends, fill the waiting order at the open, mark equity
/// at the close, then call the strategy. A decision made at a close can
/// therefore never trade at that same close. An asset without volume had no
/// trades, so an order waits until everything it touches trades.
pub fn run<S: Strategy + ?Sized>(market: &Market, strategy: &mut S, config: Config) -> Result<Report, Error> {
    config.validate()?;
    let mut init = InitCtx { market, indicators: Vec::new() };
    strategy.init(&mut init)?;
    let indicators = init.indicators;

    let n = market.assets.len();
    let ts = market.timestamps();
    let first = config.start.map_or(0, |start| ts.partition_point(|t| *t < start));
    let end = config.end.map_or(ts.len(), |end| ts.partition_point(|t| *t <= end));
    if first >= end {
        return Err(Error::NoBars);
    }
    let mut account = Account {
        market,
        config,
        cash: config.cash,
        positions: vec![0.0; n],
        open_trade: vec![0; n],
        fills: Vec::new(),
        trades: Vec::new(),
        dividends: 0.0,
    };
    let mut equity = Vec::with_capacity(end - first);
    let mut ordered = vec![0.0; n];
    let mut waiting = vec![0.0; n];
    let mut is_waiting = false;
    let mut weights = vec![0.0; n];

    for (i, &now) in ts.iter().enumerate().take(end).skip(first) {
        account.receive_dividends(i);
        if is_waiting && account.can_fill(i, &waiting) {
            is_waiting = false;
            account.rebalance(i, &waiting);
            // If not even one lot was affordable, let the strategy try again.
            let flat = account.positions.iter().all(|q| *q == 0.0);
            if flat { ordered.fill(0.0) } else { ordered.copy_from_slice(&waiting) }
        }

        let marked = account.equity(|a| market.assets[a].close[i]);
        equity.push((now, marked));

        let mut ctx = BarCtx {
            market,
            indicators: &indicators,
            i,
            cash: account.cash,
            positions: &account.positions,
            equity: marked,
            weights: &mut weights,
            request: Request::None,
        };
        strategy.on_bar(&mut ctx)?;
        let request = ctx.request;
        if request != Request::None {
            is_waiting = request == Request::Always || weights != ordered;
            waiting.copy_from_slice(&weights);
        }
    }

    for a in 0..n {
        if account.positions[a] != 0.0 {
            let value = account.positions[a] * market.assets[a].close[end - 1];
            account.trades[account.open_trade[a]].pnl += value;
        }
    }
    Ok(Report {
        initial_cash: config.cash,
        equity,
        fills: account.fills,
        trades: account.trades,
        dividends: account.dividends,
        unfilled: is_waiting,
    })
}
