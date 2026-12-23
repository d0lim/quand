use quand_core::{Asset, BarCtx, Error, InitCtx, Strategy};

/// What a monthly rule gets to see about one asset.
#[derive(Clone, Copy, Debug)]
pub struct History {
    /// Total-return prices: now, then the last 12 month-ends, newest first.
    pub p: [f64; 13],
    /// Dividends of the last 365 days over the current price, in percent.
    pub dividend_yield: f64,
}

pub struct View {
    pub year_month: (i32, u32),
    pub assets: Vec<(&'static str, History)>,
}

impl View {
    pub fn history(&self, symbol: &str) -> &History {
        let found = self.assets.iter().find(|(s, _)| *s == symbol);
        &found.unwrap_or_else(|| panic!("{symbol} is missing from the rule's symbols")).1
    }

    /// The month `lag` months before this one.
    pub fn month_before(&self, lag: i32) -> (i32, u32) {
        let months = self.year_month.0 * 12 + self.year_month.1 as i32 - 1 - lag;
        (months.div_euclid(12), months.rem_euclid(12) as u32 + 1)
    }
}

/// Decides the whole portfolio from month-end data.
pub trait Rule {
    /// Refuses parameters that make no sense.
    fn check(&self) -> Result<(), Error>;

    fn weights(&self, view: &View) -> Result<Vec<(&'static str, f64)>, Error>;
}

/// Applies a [`Rule`] on the last trading day of every month, rebalancing even
/// if the answer has not changed.
pub struct Monthly<R> {
    symbols: Vec<&'static str>,
    rule: R,
    assets: Vec<(&'static str, Asset)>,
}

impl<R> Monthly<R> {
    pub fn new(symbols: Vec<&'static str>, rule: R) -> Self {
        Monthly { symbols, rule, assets: Vec::new() }
    }
}

impl<R: Rule> Strategy for Monthly<R> {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        self.assets = self.symbols.iter().map(|s| Ok((*s, ctx.asset(s)?))).collect::<Result<_, Error>>()?;
        Ok(())
    }

    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        if !ctx.is_month_end() {
            return Ok(());
        }
        let year_month = ctx.year_month();
        let mut view = View { year_month, assets: Vec::with_capacity(self.assets.len()) };
        for &(symbol, asset) in &self.assets {
            let p = std::array::from_fn(|lag| ctx.monthly(asset, lag));
            if p.iter().any(|v| v.is_nan()) {
                let (y, m) = year_month;
                return Err(Error::Strategy(format!(
                    "{symbol} has less than 12 months of history at {y}-{m:02}"
                )));
            }
            let dividend_yield = ctx.dividends(asset, 365) / ctx.bar(asset).close * 100.0;
            view.assets.push((symbol, History { p, dividend_yield }));
        }
        let asset =
            |symbol| self.assets.iter().find(|(s, _)| *s == symbol).expect("rule uses its own symbols").1;
        let weights: Vec<_> = self.rule.weights(&view)?.into_iter().map(|(s, w)| (asset(s), w)).collect();
        ctx.rebalance(&weights)
    }
}
