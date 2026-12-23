use quand_core::{Asset, BarCtx, Error, InitCtx, Strategy};

/// Benchmark for single-asset strategies: everything in, once.
#[derive(Default)]
pub struct BuyAndHold(Option<Asset>);

impl Strategy for BuyAndHold {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        self.0 = Some(ctx.only_asset());
        Ok(())
    }

    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        ctx.set_weights(&[(self.0.expect("init runs first"), 1.0)])
    }
}
