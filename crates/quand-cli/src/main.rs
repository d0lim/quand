use anyhow::{Context, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, Offset, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use quand_cli::compare::Library;
use quand_cli::strategies::{self, Allocation, BuyAndHold, Params, all_symbols};
use quand_cli::{CASH, data, fetch, study};
use quand_core::{Config, Costs, Market, Report};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "quand", version, about = "Backtest trading strategies")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a single-asset strategy over a CSV of bars
    Run(RunArgs),
    /// Run asset allocation strategies over fetched ETF data
    Allocate(AllocateArgs),
    /// Try many parameter values of one strategy, keeping recent years out of sight
    ///
    /// Reads <STUDY>/study.toml, writes results.json next to it and adds what
    /// was tried to log.jsonl.
    Study {
        /// Folder with a study.toml
        study: PathBuf,
        #[arg(long, default_value = "data/us")]
        dir: PathBuf,
        /// Show how variant N did in the held-out years. Do this once, at the very end.
        #[arg(long, value_name = "N")]
        open_holdout: Option<usize>,
    },
    /// Download daily ETF data (needs TOSS_CLIENT_ID and TOSS_CLIENT_SECRET)
    ///
    /// Logging in revokes any other token issued for the same client id.
    Fetch {
        #[arg(long, default_value = "data/us")]
        dir: PathBuf,
        /// Defaults to everything the allocation strategies use
        symbols: Vec<String>,
    },
}

#[derive(clap::Args)]
struct AccountArgs {
    #[arg(long, default_value_t = CASH)]
    cash: f64,
    /// Broker fee per side, as a fraction (0.00015 = 0.015%)
    #[arg(long, default_value_t = 0.0)]
    fee: f64,
    /// Transaction tax on sells, as a fraction
    #[arg(long, default_value_t = 0.0)]
    sell_tax: f64,
    /// How much worse than the open fills are, as a fraction
    #[arg(long, default_value_t = 0.0)]
    slippage: f64,
    /// Tax withheld from dividends, as a fraction
    #[arg(long, default_value_t = 0.0)]
    dividend_tax: f64,
    /// Smallest tradable quantity; use 0.000001 for fractional shares
    #[arg(long, default_value_t = 1.0)]
    lot: f64,
}

impl AccountArgs {
    fn config(&self, start: Option<i64>, end: Option<i64>) -> Config {
        let costs = Costs {
            fee: self.fee,
            sell_tax: self.sell_tax,
            slippage: self.slippage,
            dividend_tax: self.dividend_tax,
        };
        Config { cash: self.cash, costs, lot: self.lot, start, end }
    }
}

#[derive(clap::Args)]
struct RunArgs {
    /// CSV with timestamp,open,high,low,close,volume columns, oldest first
    #[arg(long)]
    data: PathBuf,
    #[command(flatten)]
    account: AccountArgs,
    #[command(subcommand)]
    strategy: strategies::StrategyArgs,
}

#[derive(clap::Args)]
struct AllocateArgs {
    /// One or more strategies; all of them if left out
    #[arg(value_enum)]
    strategies: Vec<Allocation>,
    #[arg(long, default_value = "data/us")]
    dir: PathBuf,
    /// First day to trade; by default as early as 12 months of history allow.
    /// Strategies that have less by then are left out, unless named
    #[arg(long)]
    start: Option<NaiveDate>,
    /// Last day to trade; by default the last day of the data
    #[arg(long)]
    end: Option<NaiveDate>,
    /// DGA goes defensive below this S&P 500 dividend yield (percent); 0 turns the check off
    #[arg(long, default_value_t = 1.6)]
    dga_min_yield: f64,
    #[command(flatten)]
    account: AccountArgs,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Run(args) => run(args),
        Command::Allocate(args) => allocate(args),
        Command::Study { study, dir, open_holdout } => study::run(&study, &dir, open_holdout),
        Command::Fetch { dir, symbols } if symbols.is_empty() => {
            let all: Vec<String> =
                all_symbols(Allocation::value_variants()).into_iter().map(String::from).collect();
            fetch::run(&dir, &all)
        }
        Command::Fetch { dir, symbols } => fetch::run(&dir, &symbols),
    }
}

fn run(args: RunArgs) -> anyhow::Result<()> {
    let mut strategy = args.strategy.build()?;
    let data = data::read_file(&args.data)?;
    let name = args.data.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let market = Market::new([(name, data.bars)], data.offset.local_minus_utc())?;
    let config = args.account.config(None, None);
    let report = quand_core::run(&market, &mut *strategy, config)?;
    print_trades(&market, &report, data.offset);
    println!();
    let hold = quand_core::run(&market, &mut BuyAndHold::default(), config)?;
    print_summary(&[("strategy".into(), report), ("buy and hold".into(), hold)]);
    print_cost_note(config);
    Ok(())
}

fn allocate(args: AllocateArgs) -> anyhow::Result<()> {
    let chosen = if args.strategies.is_empty() { Allocation::value_variants() } else { &args.strategies };
    let comparison = Library::load(&args.dir, chosen)?.compare(chosen, args.start, args.end)?;
    let market = &comparison.market;
    for (strategy, earliest) in &comparison.left_out {
        let name = strategy.name();
        ensure!(
            args.strategies.is_empty(),
            "--start is too early: {name} has enough history from {earliest}"
        );
        println!("left out: {name} has enough history only from {earliest}");
    }
    let config = args.account.config(Some(comparison.start), Some(comparison.end));

    let mut results = Vec::new();
    for strategy in &comparison.strategies {
        let name = strategy.name();
        let mut params = Params::new();
        if *strategy == Allocation::Dga {
            params.insert("min_dividend_yield".into(), args.dga_min_yield.into());
        }
        let mut built = strategy.build(&args.dir, &params)?;
        let report = quand_core::run(market, &mut *built, config).with_context(|| name.clone())?;
        results.push((name, report));
    }
    if let [(_, report)] = &results[..] {
        print_trades(market, report, Utc.fix());
        println!();
    }
    print_summary(&results);
    print_cost_note(config);
    Ok(())
}

fn day(ts: i64, offset: FixedOffset) -> String {
    DateTime::from_timestamp(ts, 0)
        .expect("came from a parsed timestamp")
        .with_timezone(&offset)
        .date_naive()
        .to_string()
}

fn print_trades(market: &Market, r: &Report, offset: FixedOffset) {
    let time = |ts: i64| {
        let t = DateTime::from_timestamp(ts, 0).expect("came from a parsed timestamp").with_timezone(&offset);
        t.format("%Y-%m-%d %H:%M").to_string()
    };
    let width = r.trades.iter().map(|t| market.symbol(t.asset).len()).max().unwrap_or(0).max(5);
    println!("{:<width$}  {:>16}  {:>16}  {:>14}  {:>8}", "asset", "entry", "exit", "pnl", "return");
    for t in &r.trades {
        let exit = t.exit_ts.map_or("(open)".into(), time);
        let (asset, entry) = (market.symbol(t.asset), time(t.entry_ts));
        println!(
            "{asset:<width$}  {entry:>16}  {exit:>16}  {:>14.2}  {:>7.2}%",
            t.pnl,
            t.return_rate() * 100.0
        );
    }
}

fn print_summary(results: &[(String, Report)]) {
    let first = &results[0].1;
    if let (Some(a), Some(b)) = (first.equity.first(), first.equity.last()) {
        println!(
            "{} to {} ({:.1} years, {} bars)\n",
            day(a.0, Utc.fix()),
            day(b.0, Utc.fix()),
            first.years(),
            first.equity.len()
        );
    }
    println!(
        "{:<16}{:>16}{:>10}{:>8}{:>8}{:>8}{:>8}{:>7}{:>14}",
        "", "final equity", "return", "CAGR", "vol", "max DD", "trades", "win", "costs"
    );
    let percent = |v: f64| format!("{:.1}%", v * 100.0);
    for (name, r) in results {
        println!(
            "{name:<16}{:>16.0}{:>10}{:>8}{:>8}{:>8}{:>8}{:>7}{:>14.0}{}",
            r.final_equity(),
            percent(r.total_return()),
            percent(r.cagr()),
            percent(r.volatility()),
            percent(r.max_drawdown()),
            r.trades.len(),
            r.win_rate().map_or("-".into(), |w| format!("{:.0}%", w * 100.0)),
            r.total_costs(),
            if r.unfilled { "  (last order unfilled)" } else { "" },
        );
    }
}

fn print_cost_note(config: Config) {
    if config.costs == Costs::default() {
        println!("\nnote: no costs or taxes applied; see --fee, --sell-tax, --slippage and --dividend-tax");
    }
}
