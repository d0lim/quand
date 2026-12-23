use crate::{Asset, Bar, Error, Market, Price, indicators};

pub trait Strategy {
    /// Called once before the first bar. Look up assets and register indicators here.
    fn init(&mut self, _ctx: &mut InitCtx) -> Result<(), Error> {
        Ok(())
    }

    /// Called at the close of every bar. Orders fill on a later bar.
    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error>;
}

/// Handle to a registered indicator; read it with [`BarCtx::value`].
#[derive(Clone, Copy, Debug)]
pub struct Indicator(usize);

pub struct InitCtx<'a> {
    pub(crate) market: &'a Market,
    pub(crate) indicators: Vec<Vec<f64>>,
}

impl InitCtx<'_> {
    pub fn asset(&self, symbol: &str) -> Result<Asset, Error> {
        self.market.asset(symbol)
    }

    /// The first asset, for strategies that trade whatever they are given.
    pub fn only_asset(&self) -> Asset {
        Asset(0)
    }

    pub fn sma(&mut self, asset: Asset, price: Price, period: usize) -> Result<Indicator, Error> {
        self.register(asset, price, period, indicators::sma)
    }

    pub fn ema(&mut self, asset: Asset, price: Price, period: usize) -> Result<Indicator, Error> {
        self.register(asset, price, period, indicators::ema)
    }

    fn register(
        &mut self,
        asset: Asset,
        price: Price,
        period: usize,
        f: fn(&[f64], usize) -> Vec<f64>,
    ) -> Result<Indicator, Error> {
        if period == 0 {
            return Err(Error::InvalidPeriod);
        }
        self.indicators.push(f(self.market.column(asset, price), period));
        Ok(Indicator(self.indicators.len() - 1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    None,
    /// Trade only if the weights differ from the ones already ordered.
    IfChanged,
    Always,
}

/// Everything a strategy may know at the close of the current bar.
pub struct BarCtx<'a> {
    pub(crate) market: &'a Market,
    pub(crate) indicators: &'a [Vec<f64>],
    pub(crate) i: usize,
    pub(crate) cash: f64,
    pub(crate) positions: &'a [f64],
    pub(crate) equity: f64,
    /// Requested weights by asset; meaningful unless `request` is `None`.
    pub(crate) weights: &'a mut Vec<f64>,
    pub(crate) request: Request,
}

impl BarCtx<'_> {
    pub fn ts(&self) -> i64 {
        self.market.timestamps()[self.i]
    }

    /// (year, month 1 to 12) of the current bar.
    pub fn year_month(&self) -> (i32, u32) {
        self.market.year_month(self.i)
    }

    /// Whether this is the last trading day of the month.
    pub fn is_month_end(&self) -> bool {
        self.market.is_month_end(self.i)
    }

    pub fn bar(&self, asset: Asset) -> Bar {
        self.market.assets[asset.0].get(self.i).expect("current bar exists")
    }

    /// The bar `n` bars ago; `ago(asset, 0)` is the current one.
    pub fn ago(&self, asset: Asset, n: usize) -> Option<Bar> {
        self.market.assets[asset.0].get(self.i.checked_sub(n)?)
    }

    /// Total-return price now (`lag` 0) or at the month-end `lag` months ago.
    /// NaN before the data starts. Only ratios between these are meaningful.
    pub fn monthly(&self, asset: Asset, lag: usize) -> f64 {
        let prices = self.market.column(asset, Price::TotalReturn);
        self.market.month_end_before(self.i, lag).map_or(f64::NAN, |i| prices[i])
    }

    /// Dividends per share that went ex in the last `days` days, today included.
    pub fn dividends(&self, asset: Asset, days: i64) -> f64 {
        let (ts, bars) = (self.market.timestamps(), &self.market.assets[asset.0]);
        let from = ts.partition_point(|&t| t <= self.ts() - days * 86_400);
        bars.dividend[from..=self.i].iter().sum()
    }

    /// Indicator value at the current bar, NaN while warming up.
    pub fn value(&self, indicator: Indicator) -> f64 {
        self.indicators[indicator.0][self.i]
    }

    /// Indicator value `n` bars ago, NaN while warming up or before the first bar.
    pub fn value_ago(&self, indicator: Indicator, n: usize) -> f64 {
        self.i.checked_sub(n).map_or(f64::NAN, |i| self.indicators[indicator.0][i])
    }

    pub fn cash(&self) -> f64 {
        self.cash
    }

    /// Shares held.
    pub fn position(&self, asset: Asset) -> f64 {
        self.positions[asset.0]
    }

    /// Cash plus all positions valued at the current close.
    pub fn equity(&self) -> f64 {
        self.equity
    }

    /// Share of equity currently in `asset`.
    pub fn weight(&self, asset: Asset) -> f64 {
        self.position(asset) * self.bar(asset).close / self.equity
    }

    /// Ask for these fractions of equity; assets left out go to zero and the
    /// rest stays in cash. Naming an asset twice adds up.
    ///
    /// Does nothing if the weights are the ones already ordered, so calling this
    /// on every bar does not trade on every bar. The last request on a bar wins,
    /// and replaces an order still waiting to fill.
    pub fn set_weights(&mut self, weights: &[(Asset, f64)]) -> Result<(), Error> {
        self.request(weights, Request::IfChanged)
    }

    /// Like [`Self::set_weights`], but trades back to the weights even if they
    /// are unchanged and prices have drifted.
    pub fn rebalance(&mut self, weights: &[(Asset, f64)]) -> Result<(), Error> {
        self.request(weights, Request::Always)
    }

    fn request(&mut self, weights: &[(Asset, f64)], request: Request) -> Result<(), Error> {
        self.weights.fill(0.0);
        for (asset, w) in weights {
            self.weights[asset.0] += w;
        }
        // Written so that NaN fails too.
        let ok = weights.iter().all(|(_, w)| *w >= 0.0) && self.weights.iter().sum::<f64>() <= 1.0 + 1e-9;
        if !ok {
            return Err(Error::InvalidWeights { ts: self.ts() });
        }
        self.request = request;
        Ok(())
    }
}
