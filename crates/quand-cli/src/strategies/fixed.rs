use quand_core::{Asset, BarCtx, Error, InitCtx, Strategy};

pub const ALL_WEATHER: [(&str, f64); 5] =
    [("VTI", 0.30), ("TLT", 0.40), ("IEF", 0.15), ("GLD", 0.075), ("DBC", 0.075)];
/// Browne's cash quarter is Treasury bills, here BIL.
pub const PERMANENT: [(&str, f64); 4] = [("VTI", 0.25), ("TLT", 0.25), ("GLD", 0.25), ("BIL", 0.25)];

/// Constant weights: bought on the first bar, checked at each year-end.
pub struct Fixed {
    weights: Vec<(&'static str, f64)>,
    /// Rebalance only if some asset's weight has left this range.
    band: Option<(f64, f64)>,
    assets: Vec<(Asset, f64)>,
    bought: bool,
}

impl Fixed {
    /// Back to the weights every year-end.
    pub fn yearly(weights: &[(&'static str, f64)]) -> Self {
        Fixed { weights: weights.to_vec(), band: None, assets: Vec::new(), bought: false }
    }

    /// Back to the weights at year-end, if any asset is below `low` or above `high`.
    pub fn yearly_outside(weights: &[(&'static str, f64)], low: f64, high: f64) -> Self {
        Fixed { band: Some((low, high)), ..Self::yearly(weights) }
    }
}

impl Strategy for Fixed {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        self.bought = false;
        self.assets =
            self.weights.iter().map(|(s, w)| Ok((ctx.asset(s)?, *w))).collect::<Result<_, Error>>()?;
        Ok(())
    }

    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        let year_end = ctx.is_month_end() && ctx.year_month().1 == 12;
        let drifted = self.band.is_none_or(|(low, high)| {
            self.assets.iter().any(|(a, _)| !(low..=high).contains(&ctx.weight(*a)))
        });
        if !self.bought || (year_end && drifted) {
            self.bought = true;
            ctx.rebalance(&self.assets)?;
        }
        Ok(())
    }
}
