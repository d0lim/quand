//! cargo run --release -p quand-core --example throughput
use quand_core::*;
use std::time::Instant;

struct SmaCross(Option<(Asset, Indicator, Indicator)>);
impl Strategy for SmaCross {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        let a = ctx.only_asset();
        self.0 = Some((a, ctx.sma(a, Price::Close, 10)?, ctx.sma(a, Price::Close, 30)?));
        Ok(())
    }
    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        let (a, fast, slow) = self.0.unwrap();
        ctx.set_weights(&[(a, if ctx.value(fast) > ctx.value(slow) { 1.0 } else { 0.0 })])
    }
}

fn main() {
    let n = 1_000_000;
    let mut seed = 0x9E3779B97F4A7C15u64;
    let mut price = 100.0;
    let bars = Bars::new((0..n).map(|i| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let open = price;
        price *= 1.0 + ((seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.004;
        Bar {
            ts: i,
            open,
            high: open.max(price),
            low: open.min(price),
            close: price,
            volume: 1.0,
            dividend: 0.0,
        }
    }))
    .unwrap();
    let market = Market::new([("A".to_string(), bars)], 0).unwrap();
    let config = Config { cash: 1e7, costs: Costs::default(), lot: 1.0, start: None, end: None };
    let mut strategy: Box<dyn Strategy> = Box::new(SmaCross(None));
    let mut times: Vec<_> = (0..20)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(run(&market, &mut *strategy, config).unwrap());
            t.elapsed()
        })
        .collect();
    times.sort();
    let t = times[times.len() / 2];
    println!("{n} bars in {t:.2?} (median of 20), {:.1} ns/bar", t.as_nanos() as f64 / n as f64);
}
