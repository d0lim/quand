use quand_core::{Asset, BarCtx, Error, Indicator, InitCtx, Price, Strategy};

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, default_value_t = 10)]
    pub fast: usize,
    #[arg(long, default_value_t = 30)]
    pub slow: usize,
}

pub struct SmaCross {
    args: Args,
    handles: Option<(Asset, Indicator, Indicator)>,
}

impl SmaCross {
    pub fn new(args: Args) -> anyhow::Result<Self> {
        anyhow::ensure!(args.fast < args.slow, "--fast must be shorter than --slow");
        Ok(SmaCross { args, handles: None })
    }
}

impl Strategy for SmaCross {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        let asset = ctx.only_asset();
        let fast = ctx.sma(asset, Price::Close, self.args.fast)?;
        let slow = ctx.sma(asset, Price::Close, self.args.slow)?;
        self.handles = Some((asset, fast, slow));
        Ok(())
    }

    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        let (asset, fast, slow) = self.handles.expect("init runs first");
        let weight = if ctx.value(fast) > ctx.value(slow) { 1.0 } else { 0.0 };
        ctx.set_weights(&[(asset, weight)])
    }
}
