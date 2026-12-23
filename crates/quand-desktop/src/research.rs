//! Turns a parameter study into what the research screen draws. Knows nothing
//! about the GUI.

use quand_cli::study::{Metrics, Outcome, RankBy, Results};
use serde_json::Value;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Folders with a `study.toml`, by name.
pub fn studies(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<_> =
        entries.flatten().map(|e| e.path()).filter(|p| p.join("study.toml").is_file()).collect();
    out.sort();
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Sharpe,
    Cagr,
    Drawdown,
}

impl Metric {
    pub const ALL: [(Metric, &str); 3] =
        [(Metric::Sharpe, "샤프 지수"), (Metric::Cagr, "연수익률"), (Metric::Drawdown, "최대 낙폭")];

    /// Higher is better, so drawdowns are negative.
    pub fn of(self, m: &Metrics) -> f64 {
        match self {
            Metric::Sharpe => m.sharpe,
            Metric::Cagr => m.cagr,
            Metric::Drawdown => -m.max_drawdown,
        }
    }
}

pub fn rank_label(by: RankBy) -> &'static str {
    match by {
        RankBy::Sharpe => "샤프 지수",
        RankBy::Cagr => "연수익률",
        RankBy::Calmar => "연수익률 ÷ 최대 낙폭",
    }
}

/// A parameter with more than one value, and its values in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub name: String,
    pub values: Vec<Value>,
}

/// What was varied. Parameters with more values come first.
pub fn axes(variants: &[Outcome]) -> Vec<Axis> {
    let Some(first) = variants.first() else { return Vec::new() };
    let mut out: Vec<Axis> = first
        .params
        .keys()
        .map(|name| {
            let mut values: Vec<Value> = Vec::new();
            for v in variants {
                if !values.contains(&v.params[name]) {
                    values.push(v.params[name].clone());
                }
            }
            values.sort_by(order);
            Axis { name: name.clone(), values }
        })
        .filter(|axis| axis.values.len() > 1)
        .collect();
    out.sort_by_key(|axis| std::cmp::Reverse(axis.values.len()));
    out
}

/// Numbers by size, lists like words: [1], [1, 3], [3].
fn order(a: &Value, b: &Value) -> Ordering {
    let numbers = |v: &Value| -> Vec<f64> {
        match v {
            Value::Array(items) => items.iter().filter_map(Value::as_f64).collect(),
            other => other.as_f64().into_iter().collect(),
        }
    };
    numbers(a).partial_cmp(&numbers(b)).unwrap_or(Ordering::Equal)
}

/// `[1,3,6]` as "1, 3, 6".
pub fn value_text(v: &Value) -> String {
    match v {
        Value::Array(items) => items.iter().map(value_text).collect::<Vec<_>>().join(", "),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Median over the variants that share this cell.
    pub value: f64,
    /// Position in the ranking of the best of them.
    pub best: usize,
}

/// One cell per combination of a row and a column value. Without a column
/// axis there is a single column.
pub fn grid(
    variants: &[Outcome],
    row: &Axis,
    column: Option<&Axis>,
    metric: Metric,
) -> Vec<Vec<Option<Cell>>> {
    let cell = |r: &Value, c: Option<&Value>| {
        let here = |v: &Outcome| {
            v.params[&row.name] == *r && column.zip(c).is_none_or(|(axis, c)| v.params[&axis.name] == *c)
        };
        let inside: Vec<_> = variants.iter().enumerate().filter(|(_, v)| here(v)).collect();
        let best = inside.first()?.0;
        let mut values: Vec<f64> =
            inside.iter().map(|(_, v)| metric.of(&v.total)).filter(|v| v.is_finite()).collect();
        values.sort_by(f64::total_cmp);
        let middle = values.len() / 2;
        let value = match values.len() {
            0 => return None,
            n if n % 2 == 0 => (values[middle - 1] + values[middle]) / 2.0,
            _ => values[middle],
        };
        Some(Cell { value, best })
    };
    let columns: Vec<Option<&Value>> = match column {
        Some(axis) => axis.values.iter().map(Some).collect(),
        None => vec![None],
    };
    row.values.iter().map(|r| columns.iter().map(|c| cell(r, *c)).collect()).collect()
}

/// Whether following the ranking would have paid off.
pub enum Verdict {
    /// Following it beat the published values.
    Helped,
    Hurt,
    /// The same choice, or nothing to choose from.
    Same,
}

pub fn verdict(r: &Results) -> Verdict {
    let Some(walk) = &r.walk_forward else { return Verdict::Same };
    let (chosen, published) = (walk.chosen.score(r.rank_by), walk.published.score(r.rank_by));
    match chosen - published {
        d if d.abs() < 5e-3 || d.is_nan() => Verdict::Same,
        d if d > 0.0 => Verdict::Helped,
        _ => Verdict::Hurt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn outcome(params: Value, sharpe: f64) -> Outcome {
        let Value::Object(params) = params else { panic!("not a table") };
        let total = Metrics { cagr: 0.1, volatility: 0.1, max_drawdown: 0.2, sharpe };
        Outcome { params, total, folds: vec![], trades: 0, costs: 0.0, equity: vec![] }
    }

    #[test]
    fn axes_are_what_varies_in_order() {
        let all = [
            outcome(json!({"a": [3], "b": 10, "c": 1}), 0.0),
            outcome(json!({"a": [1, 3], "b": 9, "c": 1}), 0.0),
            outcome(json!({"a": [1], "b": 10, "c": 1}), 0.0),
        ];
        let axes = axes(&all);
        assert_eq!(axes.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(axes[0].values, [json!([1]), json!([1, 3]), json!([3])]);
        assert_eq!(axes[1].values, [json!(9), json!(10)], "by size, not as text");
        assert_eq!(value_text(&axes[0].values[1]), "1, 3");
    }

    #[test]
    fn cells_take_the_median_and_remember_the_best() {
        // Ranked best first, as in the results.
        let all = [
            outcome(json!({"a": 1, "b": 1, "c": 1}), 0.9),
            outcome(json!({"a": 1, "b": 1, "c": 2}), 0.8),
            outcome(json!({"a": 1, "b": 1, "c": 3}), 0.1),
            outcome(json!({"a": 2, "b": 2, "c": 1}), f64::NAN),
            outcome(json!({"a": 2, "b": 1, "c": 1}), f64::NEG_INFINITY),
        ];
        let axis = |name: &str| Axis { name: name.into(), values: vec![json!(1), json!(2)] };
        let g = grid(&all, &axis("a"), Some(&axis("b")), Metric::Sharpe);
        assert_eq!(g[0], [Some(Cell { value: 0.8, best: 0 }), None]);
        assert_eq!(g[1], [None, None], "never invested, so there is no figure");
        let single = grid(&all, &axis("a"), None, Metric::Drawdown);
        assert_eq!(single[1], [Some(Cell { value: -0.2, best: 3 })]);
    }
}
