use super::log::Entry;
use super::{Holdout, Metrics, Outcome, Params, Results, text};
use chrono::NaiveDate;
use quand_core::Costs;
use std::path::Path;

/// The rest is in `results.json`.
const ROWS: usize = 15;

fn percent(v: f64) -> String {
    format!("{:.1}%", v * 100.0)
}

/// Parameters that differ between variants, with their column widths.
fn columns(results: &Results) -> Vec<(&String, usize)> {
    let all = || results.variants.iter().chain([&results.published]).map(|v| &v.params);
    let names = results.published.params.keys();
    let varied = names.filter(|name| all().any(|p| p[*name] != results.published.params[*name]));
    varied
        .map(|name| (name, all().map(|p| p[name].to_string().len()).max().unwrap_or(0).max(name.len())))
        .collect()
}

pub fn results(r: &Results, dir: &Path, opening: Option<&Entry>) {
    let columns = columns(r);
    let cells = |params: &Params| -> String {
        columns.iter().map(|(name, width)| format!("  {:>width$}", params[*name].to_string())).collect()
    };
    let label = |text: &str| {
        let width: usize = columns.iter().map(|c| c.1 + 2).sum();
        format!("{text:<0$}", width + 5)
    };
    let row = |name: String, o: &Outcome| {
        let Metrics { cagr, volatility, max_drawdown, sharpe } = o.total;
        let folds: String = o.folds.iter().map(|f| format!("{:>9}", percent(f.cagr))).collect();
        println!(
            "{name}{sharpe:>9.2}{:>8}{:>8}{:>8}{:>8}{:>12.0}  |{folds}",
            percent(cagr),
            percent(volatility),
            percent(max_drawdown),
            o.trades,
            o.costs
        );
    };

    println!(
        "{}: {} variants from {} to {}, best {} first",
        r.strategy,
        r.variants.len(),
        r.from,
        r.to,
        format!("{:?}", r.rank_by).to_lowercase()
    );
    println!("{} and later is held out and not part of any number below\n", r.holdout);
    let names: String = columns.iter().map(|(name, width)| format!("  {name:>width$}")).collect();
    let starts: String = r.folds.iter().map(|f| format!("{:>9}", f.from.format("%Y-%m"))).collect();
    println!(
        "{:>5}{names}{:>9}{:>8}{:>8}{:>8}{:>8}{:>12}  |{starts}  CAGR from",
        "", "sharpe", "CAGR", "vol", "max DD", "trades", "costs"
    );
    for (i, o) in r.variants.iter().enumerate().take(ROWS) {
        let mark = if o.params == r.published.params { '*' } else { ' ' };
        row(format!("{:>4}{mark}{}", i + 1, cells(&o.params)), o);
    }
    if r.variants.len() > ROWS {
        println!("      ... {} more in results.json", r.variants.len() - ROWS);
    }
    println!();
    row(format!("{:>4}*{}", "", cells(&r.published.params)), &r.published);
    row(label(&r.benchmark_name), &r.benchmark);
    println!("* the published parameters");

    let mut cagrs: Vec<f64> = r.variants.iter().map(|v| v.total.cagr).collect();
    cagrs.sort_by(f64::total_cmp);
    if let [worst, .., best] = cagrs[..] {
        let median = cagrs[cagrs.len() / 2];
        println!(
            "\nCAGR across variants: {} to {}, median {}",
            percent(worst),
            percent(best),
            percent(median)
        );
    }
    if let Some(walk) = &r.walk_forward {
        println!("\nWalk-forward: from each date on, the variant that ranked first until then");
        for (pick, fold) in walk.picks.iter().zip(&r.folds[1..]) {
            let params: Vec<_> =
                columns.iter().map(|(name, _)| format!("{name}={}", pick.params[*name])).collect();
            println!("  {}  {:>7}  {}", fold.from, percent(pick.cagr), params.join(" "));
        }
        compare_three(walk.from, r.to, &walk.chosen, &walk.published, &walk.benchmark, &r.benchmark_name);
    }

    println!("\n{} different variants tried in this study so far", r.tried);
    if Costs::from(r.costs) == Costs::default() {
        println!("note: no costs or taxes applied; see [costs] in study.toml");
    }
    match opening {
        Some(e) => println!(
            "note: the held-out years were opened on {}, so they cannot test anything chosen since",
            e.on
        ),
        None => println!(
            "Settled on one? Check it on the held-out years, once: quand study {} --open-holdout <number>",
            dir.display()
        ),
    }
}

fn compare_three(
    from: NaiveDate,
    to: NaiveDate,
    chosen: &Metrics,
    published: &Metrics,
    benchmark: &Metrics,
    benchmark_name: &str,
) {
    println!("\n{:<24}{:>9}{:>8}{:>8}{:>8}", format!("{from} to {to}"), "sharpe", "CAGR", "vol", "max DD");
    for (name, m) in [("chosen", chosen), ("published", published), (benchmark_name, benchmark)] {
        println!(
            "{name:<24}{:>9.2}{:>8}{:>8}{:>8}",
            m.sharpe,
            percent(m.cagr),
            percent(m.volatility),
            percent(m.max_drawdown)
        );
    }
}

pub fn holdout(h: &Holdout, r: &Results, chosen_until: Option<NaiveDate>) {
    println!("{} {}", r.strategy, text(&h.params));
    println!("picked from {} variants tried in this study", r.tried);
    compare_three(h.from, h.to, &h.chosen, &h.published, &h.benchmark, &r.benchmark_name);
    if let Some(variant) = r.variants.iter().find(|v| v.params == h.params) {
        let m = variant.total;
        println!("\nbefore the holdout it had a sharpe of {:.2} and a CAGR of {}", m.sharpe, percent(m.cagr));
    }
    if let Some(until) = chosen_until.filter(|until| *until >= h.from) {
        println!("note: earlier runs of this study used data up to {until}, so these years were not unseen");
    }
}
