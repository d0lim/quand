use quand_core::*;

/// Runs a closure as a strategy over assets named "A", "B", ...
struct F<T> {
    f: T,
    assets: Vec<Asset>,
}
fn f<T: FnMut(&mut BarCtx, &[Asset]) -> Result<(), Error>>(f: T) -> F<T> {
    F { f, assets: vec![] }
}
impl<T: FnMut(&mut BarCtx, &[Asset]) -> Result<(), Error>> Strategy for F<T> {
    fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
        self.assets = ["A", "B", "C"].iter().map_while(|s| ctx.asset(s).ok()).collect();
        Ok(())
    }
    fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
        (self.f)(ctx, &self.assets)
    }
}

/// open, close, volume, dividend; high and low hug the body.
type Row = (f64, f64, f64, f64);

fn bar(ts: i64, (open, close, volume, dividend): Row) -> Bar {
    Bar { ts, open, high: open.max(close), low: open.min(close), close, volume, dividend }
}

/// One asset per slice, bars stamped 0, 1, 2, ...
fn market(assets: &[&[Row]]) -> Market {
    let bars = |rows: &[Row]| Bars::new(rows.iter().enumerate().map(|(i, r)| bar(i as i64, *r))).unwrap();
    Market::new(["A", "B", "C"].iter().zip(assets).map(|(s, r)| (s.to_string(), bars(r))), 0).unwrap()
}

fn config(cash: f64) -> Config {
    Config { cash, costs: Costs::default(), lot: 1.0, start: None, end: None }
}

/// (ts, qty, price) of every fill.
fn fills(r: &Report) -> Vec<(i64, f64, f64)> {
    r.fills.iter().map(|f| (f.ts, f.qty, f.price)).collect()
}

fn closes(r: &Report) -> Vec<f64> {
    r.equity.iter().map(|e| e.1).collect()
}

/// Buy at bar 0's close, sell at bar 2's close.
fn in_and_out(ctx: &mut BarCtx, a: &[Asset]) -> Result<(), Error> {
    match ctx.ts() {
        0 => ctx.set_weights(&[(a[0], 1.0)]),
        2 => ctx.set_weights(&[]),
        _ => Ok(()),
    }
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

#[test]
fn fills_at_the_next_open_and_accounts_by_hand() {
    let m = market(&[&[(10., 11., 1., 0.), (20., 21., 1., 0.), (22., 30., 1., 0.), (25., 26., 1., 0.)]]);
    let r = run(&m, &mut f(in_and_out), config(105.0)).unwrap();
    // 105 / 20 = 5 whole shares, 5 cash left over; sold at 25.
    assert_eq!(fills(&r), [(1, 5., 20.), (3, -5., 25.)]);
    assert_eq!(closes(&r), [105., 110., 155., 130.]);
    let asset = m.asset("A").unwrap();
    assert_eq!(r.trades, [Trade { asset, entry_ts: 1, exit_ts: Some(3), invested: 100., pnl: 25. }]);
    assert_eq!(r.trades[0].return_rate(), 0.25);
    assert_eq!(r.win_rate(), Some(1.0));
    near(r.max_drawdown(), 25. / 155.);
}

#[test]
fn costs_are_charged_on_the_right_side() {
    let m = market(&[&[(100., 100., 1., 0.); 4]]);
    let costs = Costs { fee: 0.01, sell_tax: 0.02, slippage: 0.1, dividend_tax: 0.0 };
    let r = run(&m, &mut f(in_and_out), Config { costs, ..config(1111.0) }).unwrap();
    // Buy at 110 (1.1 fee each): 10 shares cost 1111. Sell at 90, less 3%.
    near(r.fills[0].qty, 10.);
    near(r.fills[0].cost, 11.);
    near(r.fills[1].price, 90.);
    near(r.fills[1].cost, 27.);
    near(r.final_equity(), 873.);
    near(r.trades[0].pnl, 873. - 1111.);
}

#[test]
fn dividends_go_to_whoever_held_the_day_before() {
    // Ex-dates on bar 1 (bought that morning: no claim), 2, and 3 (sold that morning: paid).
    let m = market(&[&[(10., 10., 1., 0.), (10., 10., 1., 5.), (10., 10., 1., 1.), (10., 10., 1., 2.)]]);
    let costs = Costs { dividend_tax: 0.15, ..Costs::default() };
    let r = run(&m, &mut f(in_and_out), Config { costs, ..config(100.0) }).unwrap();
    near(r.dividends, 10. * 3. * 0.85);
    near(r.final_equity(), 125.5);
    near(r.trades[0].pnl, 25.5);
}

#[test]
fn rebalances_several_assets_selling_first() {
    // B doubles, so going back to half and half moves money from B to A.
    let m = market(&[
        &[(10., 10., 1., 0.); 4],
        &[(10., 10., 1., 0.), (10., 10., 1., 0.), (20., 20., 1., 0.), (20., 20., 1., 0.)],
    ]);
    let half = |always: bool| {
        f(move |c: &mut BarCtx, a: &[Asset]| {
            let w = [(a[0], 0.5), (a[1], 0.5)];
            if always { c.rebalance(&w) } else { c.set_weights(&w) }
        })
    };
    let r = run(&m, &mut half(true), config(400.)).unwrap();
    assert_eq!(fills(&r), [(1, 20., 10.), (1, 20., 10.), (2, -5., 20.), (2, 10., 10.)]);
    assert_eq!(closes(&r), [400., 400., 600., 600.]);
    let r = run(&m, &mut half(false), config(400.)).unwrap();
    assert_eq!(r.fills.len(), 2, "unchanged weights do not trade");
    assert_eq!(r.trades[1].pnl, 200.);
    assert_eq!((r.trades[1].exit_ts, r.win_rate()), (None, None));
}

#[test]
fn unaffordable_buys_shrink_alike() {
    let m = market(&[&[(10., 10., 1., 0.); 2], &[(10., 10., 1., 0.); 2]]);
    let costs = Costs { fee: 0.25, ..Costs::default() };
    let mut s = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], 0.5), (a[1], 0.5)]));
    let r = run(&m, &mut s, Config { costs, ..config(1000.) }).unwrap();
    assert_eq!(fills(&r), [(1, 40., 10.), (1, 40., 10.)]);
    near(r.final_equity(), 800.);
}

#[test]
fn past_results_do_not_depend_on_future_bars() {
    /// Trend following on A with the rest in B, and a monthly rule on top.
    struct Mixed(Option<(Asset, Asset, Indicator, Indicator)>);
    impl Strategy for Mixed {
        fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
            let (a, b) = (ctx.asset("A")?, ctx.asset("B")?);
            self.0 = Some((a, b, ctx.ema(a, Price::Close, 3)?, ctx.sma(a, Price::TotalReturn, 8)?));
            Ok(())
        }
        fn on_bar(&mut self, ctx: &mut BarCtx) -> Result<(), Error> {
            let (a, b, fast, slow) = self.0.unwrap();
            let w = if ctx.value(fast) > ctx.value(slow) { 0.7 } else { 0.0 };
            if ctx.is_month_end() && ctx.monthly(a, 0) > ctx.monthly(a, 1) {
                ctx.rebalance(&[(a, w), (b, 0.2)])
            } else {
                ctx.set_weights(&[(a, w), (b, 0.3)])
            }
        }
    }
    let day = 86_400;
    let rows = |phase: f64| -> Vec<Bar> {
        let p = |i: usize| 100. + (i as f64 * 0.31 + phase).sin() * 12. + (i as f64 * 0.07).cos() * 20.;
        let row = |i| (p(i), p(i + 1), if i % 11 == 0 { 0. } else { 1. }, if i % 20 == 5 { 0.8 } else { 0. });
        (0..300).map(|i| bar(i as i64 * day, row(i))).collect()
    };
    let (a, b) = (rows(0.), rows(2.));
    let build = |n: usize| {
        let bars = |r: &[Bar]| Bars::new(r[..n].iter().copied()).unwrap();
        Market::new([("A".to_string(), bars(&a)), ("B".to_string(), bars(&b))], 0).unwrap()
    };
    let costs = Costs { fee: 0.001, sell_tax: 0.002, slippage: 0.001, dividend_tax: 0.15 };
    let cfg = Config { costs, start: Some(20 * day), ..config(1e5) };
    let full = run(&build(300), &mut Mixed(None), cfg).unwrap();
    assert!(full.fills.len() > 30, "test needs trading to mean anything");
    for n in 21..300 {
        let market = build(n);
        let part = run(&market, &mut Mixed(None), cfg).unwrap();
        assert_eq!(part.equity, full.equity[..n - 20]);
        assert_eq!(part.fills, full.fills[..part.fills.len()]);
        // Stopping early is the same as not having the later bars.
        let stopped = Config { end: Some((n as i64 - 1) * day), ..cfg };
        let stopped = run(&build(300), &mut Mixed(None), stopped).unwrap();
        assert_eq!((stopped.equity, stopped.fills), (part.equity.clone(), part.fills.clone()));
        assert_eq!((stopped.trades, stopped.dividends), (part.trades.clone(), part.dividends));
        // Cash and shares rebuilt from the fills must agree with the engine.
        let mut cash = cfg.cash + part.dividends;
        let mut worth = 0.0;
        for (symbol, last) in [("A", a[n - 1].close), ("B", b[n - 1].close)] {
            let mine = part.fills.iter().filter(|f| market.symbol(f.asset) == symbol);
            let qty: f64 = mine.clone().map(|f| f.qty).sum();
            assert!(qty >= 0.0);
            cash -= mine.map(|f| f.qty * f.price + f.cost).sum::<f64>();
            worth += qty * last;
        }
        assert!(cash > -1e-6);
        assert!((cash + worth - part.final_equity()).abs() < 1e-6);
        let pnl: f64 = part.trades.iter().map(|t| t.pnl).sum();
        assert!((cfg.cash + pnl - part.final_equity()).abs() < 1e-6);
    }
}

#[test]
fn strategy_cannot_see_past_the_current_bar() {
    let m = market(&[&[(1., 1., 1., 0.), (2., 2., 1., 0.), (3., 3., 1., 0.)]]);
    let mut seen = vec![];
    let mut look = f(|c: &mut BarCtx, a: &[Asset]| {
        seen.push((c.ago(a[0], 0).unwrap().close, c.ago(a[0], 1).map(|b| b.close), c.ago(a[0], 9)));
        Ok(())
    });
    run(&m, &mut look, config(1.)).unwrap();
    assert_eq!(seen, [(1., None, None), (2., Some(1.), None), (3., Some(2.), None)]);
}

#[test]
fn trailing_dividends() {
    let day = 86_400;
    let rows = [(0, 1.), (1, 2.), (365, 4.), (366, 8.)];
    let bars = Bars::new(rows.map(|(d, div)| bar(d * day, (1., 1., 1., div)))).unwrap();
    let mut seen = vec![];
    let m = Market::new([("A".to_string(), bars)], 0).unwrap();
    let mut look = f(|c: &mut BarCtx, a: &[Asset]| {
        seen.push(c.dividends(a[0], 365));
        Ok(())
    });
    run(&m, &mut look, config(1.)).unwrap();
    assert_eq!(seen, [1., 3., 6., 12.]);
}

#[test]
fn orders_wait_until_everything_they_touch_trades() {
    let m =
        market(&[&[(10., 10., 1., 0.), (10., 10., 0., 0.), (12., 12., 1., 0.)], &[(10., 10., 1., 0.); 3]]);
    let mut both = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], 0.5), (a[1], 0.5)]));
    let r = run(&m, &mut both, config(240.)).unwrap();
    assert_eq!(fills(&r), [(2, 10., 12.), (2, 12., 10.)]);
    let mut only_b = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[1], 1.0)]));
    assert_eq!(fills(&run(&m, &mut only_b, config(240.)).unwrap()), [(1, 24., 10.)]);
}

#[test]
fn scaling_down_keeps_the_trade_open() {
    let m = market(&[&[(10., 10., 1., 0.), (10., 10., 1., 0.), (20., 20., 1., 0.), (20., 20., 1., 0.)]]);
    let mut s =
        f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], [1.0, 0.5, 0.0, 0.0][c.ts() as usize])]));
    let r = run(&m, &mut s, config(100.)).unwrap();
    assert_eq!(fills(&r), [(1, 10., 10.), (2, -5., 20.), (3, -5., 20.)]);
    assert_eq!((r.trades.len(), r.trades[0].exit_ts, r.trades[0].pnl), (1, Some(3), 100.));
}

#[test]
fn retries_when_nothing_was_affordable() {
    let m = market(&[&[(50., 50., 1., 0.), (200., 200., 1., 0.), (80., 80., 1., 0.)]]);
    let mut s = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], 1.0)]));
    assert_eq!(fills(&run(&m, &mut s, config(100.)).unwrap()), [(2, 1., 80.)]);
}

#[test]
fn fractional_lots() {
    let m = market(&[&[(3., 3., 1., 0.), (3., 3., 1., 0.)]]);
    let mut s = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], 1.0)]));
    let r = run(&m, &mut s, Config { lot: 1e-6, ..config(100.) }).unwrap();
    near(r.fills[0].qty, 33.333333);
}

#[test]
fn order_on_the_last_bar_is_reported_unfilled() {
    let m = market(&[&[(10., 10., 1., 0.)]]);
    let mut s = f(|c: &mut BarCtx, a: &[Asset]| c.set_weights(&[(a[0], 1.0)]));
    let r = run(&m, &mut s, config(100.)).unwrap();
    assert_eq!((r.fills.len(), r.unfilled), (0, true));
}

#[test]
fn growth_and_volatility_are_annualised() {
    let year = 365.25 * 86_400.0;
    let r = |values: &[f64]| Report {
        initial_cash: 100.,
        equity: values.iter().enumerate().map(|(i, v)| ((i as f64 * year / 2.0) as i64, *v)).collect(),
        fills: vec![],
        trades: vec![],
        dividends: 0.,
        unfilled: false,
    };
    near(r(&[100., 105., 110., 115., 121.]).cagr(), 0.1);
    // Half-yearly returns of +10%, -10%: deviation sqrt(0.02), two per year.
    near(r(&[100., 110., 99.]).volatility(), 0.2);
}

#[test]
fn bad_input_is_an_error() {
    let m = market(&[&[(10., 10., 1., 0.), (10., 10., 1., 0.)]]);
    for bad in [vec![1.5], vec![-0.1], vec![f64::NAN], vec![0.6, 0.6], vec![1.2, -0.3]] {
        let mut s = f(|c: &mut BarCtx, a: &[Asset]| {
            c.set_weights(&bad.iter().map(|w| (a[0], *w)).collect::<Vec<_>>())
        });
        assert_eq!(run(&m, &mut s, config(1.)), Err(Error::InvalidWeights { ts: 0 }), "{bad:?}");
    }
    struct Init(fn(&mut InitCtx) -> Result<(), Error>);
    impl Strategy for Init {
        fn init(&mut self, ctx: &mut InitCtx) -> Result<(), Error> {
            (self.0)(ctx)
        }
        fn on_bar(&mut self, _: &mut BarCtx) -> Result<(), Error> {
            Ok(())
        }
    }
    let mut zero_period = Init(|c| c.sma(c.only_asset(), Price::Close, 0).map(|_| ()));
    assert_eq!(run(&m, &mut zero_period, config(1.)), Err(Error::InvalidPeriod));
    let mut unknown = Init(|c| c.asset("Z").map(|_| ()));
    assert_eq!(run(&m, &mut unknown, config(1.)), Err(Error::UnknownAsset("Z".into())));
    let mut idle = Init(|_| Ok(()));
    assert!(matches!(run(&m, &mut idle, config(0.)), Err(Error::InvalidConfig(_))));
    assert_eq!(run(&m, &mut idle, Config { start: Some(9), ..config(1.) }), Err(Error::NoBars));
    assert_eq!(Market::new([], 0).err(), Some(Error::NoBars));

    let good = bar(1, (1., 1., 0., 0.));
    for bad in [
        Bar { ts: 0, ..good },
        good,
        Bar { ts: 2, high: 0.5, ..good },
        Bar { ts: 2, close: f64::NAN, ..good },
        Bar { ts: 2, volume: -1., ..good },
        Bar { ts: 2, dividend: -1., ..good },
    ] {
        assert!(matches!(Bars::new([good, bad]), Err(Error::InvalidBar { index: 1, .. })), "{bad:?}");
    }
}
